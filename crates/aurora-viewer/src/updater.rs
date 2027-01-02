// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Second Life viewer] newview/llviewerstats.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! UI-owned update state; HTTP, hashing, extraction and helper startup run on
//! workers. Optional policy follows Firestorm's UpdaterServiceSetting (0/1/3).
//!
//! After the check at launch, a running viewer checks again every
//! `Settings::update_check_interval` (Aurora only: the Legacy Viewer checks
//! at launch). Such a check is quiet: it never blocks the login, never opens
//! the update window by itself and says nothing when it fails; a version it
//! finds becomes a `Notice` (downloaded first in the Automatic mode), shown
//! once per version and session.
//!
//! Below a new minimum supported version, the viewer may still sign in for
//! the release's grace period (12 hours unless the policy says otherwise),
//! counted from the first time this installation saw that minimum (#3014):
//! a show, a DJ set or a class under way ends before the update is needed.
//! The Legacy Viewer blocks at once; a policy with `grace_hours: 0` does too.

use crate::{
    settings::Settings,
    ui::news::{LoginInfo, VersionState},
};
use aurora_updater::{
    Cancel, Failure, Progress,
    feed::{Channel, Release, Source},
    install::Workspace,
};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    Disabled,
    #[default]
    Ask,
    Automatic,
}

/// How often a running viewer checks again (Preferences › Language and
/// updates). Each check is one request; while the list of releases has not
/// changed, GitHub answers it in a few bytes (`feed::Source`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Interval {
    #[default]
    Minutes10,
    Minutes30,
    Hour1,
    Hours6,
    /// Only the check at launch.
    Never,
}

impl Interval {
    pub fn duration(self) -> Option<Duration> {
        let minutes = match self {
            Interval::Minutes10 => 10,
            Interval::Minutes30 => 30,
            Interval::Hour1 => 60,
            Interval::Hours6 => 6 * 60,
            Interval::Never => return None,
        };
        Some(Duration::from_secs(minutes * 60))
    }
}

/// When this installation first saw a minimum supported version above its
/// own (`Settings::update_grace`): the grace period counts from there, and
/// a later release with the same minimum does not start it again.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GraceStart {
    pub minimum: String,
    /// Seconds since the Unix epoch.
    pub since: u64,
}

/// The end of the grace period of a release below its minimum, the start
/// recorded in `start` (set when this minimum is new to it): `None` when
/// the release is not required or gives no grace. Returns whether `start`
/// changed. A clock set back never stretches the grace beyond its length.
fn grace_deadline(release: &Release, start: &mut Option<GraceStart>, now: SystemTime) -> (Option<SystemTime>, bool) {
    let Some(minimum) = release.minimum.as_ref().filter(|_| release.required && !release.grace.is_zero()) else {
        return (None, false);
    };
    let now_secs = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (since, changed) = match start {
        Some(s) if &s.minimum == minimum => (s.since, false),
        _ => {
            *start = Some(GraceStart {
                minimum: minimum.clone(),
                since: now_secs,
            });
            (now_secs, true)
        }
    };
    let end = SystemTime::UNIX_EPOCH + Duration::from_secs(since) + release.grace;
    (Some(end.min(now + release.grace)), changed)
}

/// A new version a periodic check found, for the notice in the world (or
/// the update window on the login screen).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub version: String,
    /// Downloaded already (Automatic mode): the window installs it.
    pub ready: bool,
}

pub enum State {
    Idle,
    Checking,
    Offer,
    Downloading(Progress),
    Ready,
    Handoff,
    Error(Failure),
    Current,
    Rollback,
}
enum Event {
    /// The answer of the check numbered `generation`; one started later
    /// makes it stale.
    Checked {
        result: Result<Option<Release>, Failure>,
        generation: u64,
        /// With a release: why this installation cannot install it
        /// (`cannot_update_here`).
        blocked: Option<Failure>,
    },
    /// The check numbered `generation` found a release this version needs,
    /// told before the installation folder is asked: the login does not
    /// wait for that answer to know it.
    Required {
        release: Release,
        generation: u64,
    },
    Progress(Progress),
    Prepared(Result<Workspace, Failure>),
    Handoff(Result<(), Failure>),
}

pub struct Updater {
    pub state: State,
    pub release: Option<Release>,
    pub open: bool,
    pub enabled: bool,
    source: Source,
    /// The releases followed (Preferences); a change checks again at once.
    channel: Channel,
    tx: crossbeam_channel::Sender<Event>,
    rx: crossbeam_channel::Receiver<Event>,
    /// The events read from `rx` before their turn (`read_required`).
    unread: VecDeque<Event>,
    manual: bool,
    /// The user closed the window while the check runs: an update that is
    /// not required does not open it again.
    closed: bool,
    rollback_notice: bool,
    /// Why the update that restored this version failed, from its helper
    /// (`install::failed_update`); none from an older helper.
    pub rollback_reason: Option<aurora_updater::install::FailedUpdate>,
    policy_pending: bool,
    /// When that check started: the login waits for it [`LOGIN_WAIT`] at
    /// most, while the check itself goes on up to [`CHECK_TIMEOUT`].
    policy_since: Option<Instant>,
    /// The login screen is shown, no login under way (the app sets it
    /// before each `poll`, `update_notice::login_not_started`). A
    /// check at launch that ends once the login has gone on answers like a
    /// periodic one: a notice, never the update window over the world.
    pub on_login_screen: bool,
    cancel: Cancel,
    prepared: Option<Workspace>,
    /// The number of the last check started (`Event::Checked`).
    generation: u64,
    /// The checks changes of channel gave up for that one: a required update
    /// they tell of a moment later counts as one read just before, until the
    /// check of the channel followed has answered.
    replaced: Vec<u64>,
    /// The check whose required update counts now: an older one, told later,
    /// does not put its own back.
    required_by: u64,
    /// That check is a periodic one, still running.
    quiet_check: bool,
    /// The download running or prepared was started by a periodic check:
    /// its end becomes a notice instead of opening the window.
    quiet_download: bool,
    /// When the last check ended (the next periodic one counts from there).
    last_check: Option<Instant>,
    /// The version already offered this session (window or notice): a later
    /// check does not announce it again, "Later" means the next launch.
    announced: String,
    notice: Option<Notice>,
    /// Until when a release below its minimum still lets this version sign
    /// in (`grace_deadline`).
    grace_until: Option<SystemTime>,
    /// Why this installation cannot install the release offered, found by
    /// the check that offered it (`cannot_update_here`): the window then
    /// offers no Update, and the Automatic mode downloads nothing (#4290).
    pub blocked: Option<Failure>,
    /// A package manager installs this viewer's updates (`packaged`).
    pub packaged: bool,
}

pub fn checks_enabled() -> bool {
    std::env::var_os("AURORA_DEMO").is_none()
        && (aurora_updater::test_environment().is_some()
            || (env!("AURORA_BUILD_PROFILE") == "release" && published_version(aurora_version::version())))
}

/// Whether this viewer installs its own updates, for Linden Lab's viewer
/// statistics (`missing_updater` is its opposite). The Second Life viewer
/// reports whether it was built with its updater (LL_VELOPACK in
/// send_viewer_stats, indra/newview/llviewerstats.cpp), whatever the user
/// chose: so the update mode does not count here, only what the viewer can
/// do. Package-manager and sandbox installs are excluded because they cannot
/// replace themselves. Read once: neither changes while it runs.
pub fn installs_updates() -> bool {
    static INSTALLS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSTALLS.get_or_init(|| {
        has_updater(
            checks_enabled(),
            aurora_updater::installs_here(),
            packaged(),
            aurora_updater::install::sandboxed().is_some(),
        )
    })
}

/// A build that checks for releases (`checks_enabled`: a published one),
/// on a system whose package it installs in place (`installs_here`: not
/// macOS), and not left to a package manager or sandbox (`packaged` or
/// `sandboxed`).
fn has_updater(checks: bool, installs_here: bool, packaged: bool, sandboxed: bool) -> bool {
    checks && installs_here && !packaged && !sandboxed
}

/// A version the Release workflow published: a stable one, or a beta. A
/// development build (Git distance and commit after the tag) never updates.
fn published_version(version: &str) -> bool {
    aurora_updater::feed::version(version).is_some_and(|v| Channel::Beta.accepts(&v))
}

impl Updater {
    pub fn new(runtime: &tokio::runtime::Handle, channel: Channel) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let test = aurora_updater::test_environment();
        let enabled = checks_enabled();
        let rollback = std::env::var_os(aurora_updater::install::ROLLBACK_ENV).is_some();
        let rollback_reason = if rollback { aurora_updater::install::failed_update() } else { None };
        // what earlier updates left beside the folder; a viewer an update's
        // helper started leaves its own transaction to `acknowledge_frame`
        // or `failed_update`, and the rest to the next start
        if enabled
            && !rollback
            && !aurora_updater::install::started_by_update()
            && let Some(folder) = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
        {
            let spawned = std::thread::Builder::new()
                .name("aurora-update-sweep".into())
                .spawn(move || aurora_updater::install::sweep_leftovers(&folder));
            if let Err(e) = spawned {
                log::warn!("update: no thread to sweep earlier updates' folders ({e})");
            }
        }
        let source = test.map(|t| t.source.clone()).unwrap_or_default();
        let mut this = Self {
            state: if rollback { State::Rollback } else { State::Idle },
            release: None,
            open: rollback,
            enabled,
            source,
            channel,
            tx,
            rx,
            unread: VecDeque::new(),
            manual: false,
            rollback_notice: rollback,
            rollback_reason,
            closed: false,
            policy_pending: false,
            policy_since: None,
            on_login_screen: true,
            cancel: Cancel::default(),
            prepared: None,
            generation: 0,
            replaced: Vec::new(),
            required_by: 0,
            quiet_check: false,
            quiet_download: false,
            last_check: None,
            announced: String::new(),
            notice: None,
            grace_until: None,
            blocked: None,
            packaged: packaged(),
        };
        // Disabled still checks the minimum supported version, as Firestorm does.
        if enabled {
            this.check(runtime, false);
            if rollback {
                this.state = State::Rollback;
                this.open = true;
            }
        }
        this
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Checking | State::Downloading(_) | State::Handoff)
    }
    /// The update is needed to sign in: below the minimum, grace over.
    pub fn required(&self) -> bool {
        self.release.as_ref().is_some_and(|r| r.required) && self.grace_left().is_none()
    }

    /// Below the minimum, the time this version may still sign in.
    pub fn grace_left(&self) -> Option<Duration> {
        self.grace_left_at(SystemTime::now())
    }

    /// An updater that checks, its last check answered: nothing to update.
    #[cfg(test)]
    pub(crate) fn end_check_for_test(&mut self) {
        self.enabled = true;
        self.state = State::Idle;
        self.policy_pending = false;
        self.release = None;
    }

    #[cfg(test)]
    pub(crate) fn start_grace_for_test(&mut self, left: Duration) {
        self.grace_until = Some(SystemTime::now() + left);
    }

    /// A check under way, past the login's wait, that has found the release
    /// `v0.3.0` this version needs: not read yet.
    #[cfg(test)]
    pub(crate) fn find_required_for_test(&mut self, grace: Duration) {
        self.state = State::Checking;
        self.policy_pending = true;
        self.policy_since = Some(Instant::now() - LOGIN_WAIT);
        let release = Release {
            maintenance: Default::default(),
            tag: "v0.3.0".into(),
            version: "0.3.0".into(),
            notes: String::new(),
            url: aurora_updater::feed::RELEASE_PAGE.into(),
            archive: None,
            sha256: None,
            required: true,
            minimum: Some("0.3.0".into()),
            grace,
        };
        let generation = self.generation;
        self.tx.send(Event::Required { release, generation }).expect("event");
    }

    fn grace_left_at(&self, now: SystemTime) -> Option<Duration> {
        self.release.as_ref().filter(|r| r.required)?;
        self.grace_until?.duration_since(now).ok().filter(|left| !left.is_zero())
    }

    /// A release just answered: below its minimum, its grace period starts
    /// now unless this minimum was already seen (saved at once, so that a
    /// relaunch does not start it again).
    fn follow_grace(&mut self, settings: &mut Settings) {
        let Some(release) = &self.release else {
            self.grace_until = None;
            return;
        };
        let (until, changed) = grace_deadline(release, &mut settings.update_grace, SystemTime::now());
        self.grace_until = until;
        if changed && !cfg!(test) {
            settings.save();
        }
    }
    /// The update mode in force: a package manager's installation only
    /// hears of the updates it needs to sign in, whatever Preferences say.
    fn mode(&self, settings: &Settings) -> Mode {
        if self.packaged { Mode::Disabled } else { settings.update_mode }
    }

    /// A check answered with a release: say once why this installation
    /// cannot install it.
    fn follow_blocked(&mut self, blocked: Option<Failure>) {
        if let (Some(problem), Some(r)) = (blocked, &self.release)
            && self.blocked.is_none()
        {
            log::info!(
                "update: {} found; this installation cannot install it ({problem:?}), no download offered",
                r.tag
            );
        }
        self.blocked = blocked;
    }

    pub fn blocks_login(&self) -> bool {
        self.required() || self.policy_waits(Instant::now()) || matches!(self.state, State::Handoff)
    }

    /// The login still waits for the check under way: for [`LOGIN_WAIT`] at
    /// most, as long as it waited before the check had more time (#4168). A
    /// result that comes later still applies: a required update found then
    /// blocks a login not started yet (`read_required`).
    fn policy_waits(&self, now: Instant) -> bool {
        self.policy_pending
            && self
                .policy_since
                .is_none_or(|since| now.saturating_duration_since(since) < LOGIN_WAIT)
    }

    /// The required update the check under way has found counts from now on,
    /// before the frame's `poll` reads the rest: called where a login starts,
    /// and before another channel replaces that check. The other events keep
    /// their turn: an optional update holds no login.
    pub fn read_required(&mut self, settings: &mut Settings) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Required { release, generation } => self.require(release, generation, settings),
                event => self.unread.push_back(event),
            }
        }
    }

    /// `Event::Required`. (A periodic check's answer is a notice in world:
    /// it waits for the end of the check.)
    fn require(&mut self, release: Release, generation: u64, settings: &mut Settings) {
        let replaced = self.replaced.contains(&generation);
        // what the check under way finds stands: one it replaced, told
        // later, cannot put its own release back
        if generation == self.generation {
            self.replaced.clear();
        } else if !replaced || generation < self.required_by {
            return;
        }
        let asking = matches!(self.state, State::Checking | State::Rollback);
        // the check under way failed before the one it replaced has told
        // (and may have offered again what another one had told)
        let failed = replaced && matches!(self.state, State::Error(_) | State::Idle | State::Offer);
        if self.quiet_check || !(asking || failed) {
            return;
        }
        self.required_by = generation;
        self.release = Some(release);
        self.follow_grace(settings);
        if !failed {
            return;
        }
        if !self.offer_again() {
            // (not offered on this channel: as when the check fails after it)
            if matches!(self.state, State::Offer) {
                self.state = State::Error(Failure::Network);
            }
            return;
        }
        self.open |= self.on_login_screen;
        self.tell_in_world(settings);
    }

    /// The channel chosen in Preferences, followed at once: each frame, and
    /// where a login starts, since it may have changed earlier in that frame
    /// and the login waits for the new channel's answer.
    pub fn sync_channel(&mut self, settings: &Settings, runtime: &tokio::runtime::Handle) {
        let channel = settings.update_channel;
        // Joining the Beta channel shows its newest beta now; leaving it
        // forgets an offered beta (a stable newer than the installed one
        // comes at the next check). A check still under way, for up to
        // CHECK_TIMEOUT, is for the channel just left: it is given up, or
        // its answer could start a download the new one waits for. Either
        // way the release of the channel left goes.
        // What this version needs to sign in stays (`follow_channel`).
        if channel != self.channel && matches!(self.state, State::Checking) {
            self.follow_channel(channel);
            let (manual, open, closed) = (self.manual, self.open, self.closed);
            let left = self.generation;
            self.state = State::Idle;
            self.check(runtime, manual);
            self.replaced.push(left);
            self.open = open;
            self.closed = closed;
        }
        if channel != self.channel && !self.busy() {
            self.follow_channel(channel);
            if matches!(self.state, State::Offer | State::Ready) {
                self.prepared.take();
                self.state = State::Idle;
                self.open = false;
            }
            self.check(runtime, false);
        }
    }

    /// Another channel is followed: the release of the one left goes, and so
    /// does the notice that tells of it. Never shown, that notice may come
    /// back with the other channel's answer. A release this version needs to
    /// sign in stays, with its minimum, until that channel answers: a beta
    /// has the stable releases' minimum (docs/UPDATES.md), so the need is the
    /// same on both, also when the beta itself is no longer offered.
    fn follow_channel(&mut self, channel: Channel) {
        self.channel = channel;
        self.release = self.release.take().filter(|r| r.required);
        let kept = self.offered().map(|r| r.version.clone());
        if self.notice.as_ref().is_some_and(|n| Some(&n.version) != kept.as_ref()) {
            self.notice = None;
            self.announced.clear();
        }
    }

    /// The release found, when this channel offers it: a beta kept for its
    /// minimum on the Stable channel (`follow_channel`) is neither named nor
    /// linked there.
    pub fn offered(&self) -> Option<&Release> {
        self.release.as_ref().filter(|r| offered_on(r, self.channel))
    }

    /// A check has failed: a required update found before, still offered on
    /// this channel, can be installed all the same.
    fn offer_again(&mut self) -> bool {
        let offered = self.offered().is_some_and(|r| r.required);
        if offered {
            self.state = State::Offer;
            // read before the end of its check, which says what blocks it
            self.blocked = self
                .blocked
                .or_else(|| blocked_without_probe(self.packaged, aurora_updater::installs_here()))
                .or_else(|| PROBE.known());
        }
        offered
    }

    /// A required update offered after a check failed, over the world: a
    /// notice tells it, once, as for a late answer (`quiet_result`). The
    /// login screen has its window.
    fn tell_in_world(&mut self, settings: &Settings) {
        if self.open || self.on_login_screen {
            return;
        }
        if let Some(r) = &self.release
            && announces(r, &self.announced, &settings.ignored_update)
        {
            self.announced = r.tag.clone();
            self.notice = Some(Notice {
                version: r.version.clone(),
                ready: false,
            });
        }
    }

    pub fn login_block_reason(&self) -> Option<&'static str> {
        if self.required() {
            Some(aurora_i18n::tr!("update-login-required"))
        } else if self.policy_waits(Instant::now()) {
            Some(aurora_i18n::tr!("update-login-checking"))
        } else if matches!(self.state, State::Handoff) {
            Some(aurora_i18n::tr!("update-restarting"))
        } else {
            None
        }
    }

    /// The user closed the window of the check that found the update: on
    /// the login screen, where a notice opens that window, it waits for the
    /// world, unless the update is required.
    pub fn notice_held(&self) -> bool {
        self.closed && !self.release.as_ref().is_some_and(|r| r.required)
    }

    /// The new version a periodic check found, once.
    pub fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take()
    }

    /// The user closes the window. Closed while the check still runs, its
    /// answer is told as a launch check's: over the world, a notice
    /// (#4168).
    pub fn close(&mut self) {
        self.open = false;
        if matches!(self.state, State::Checking) {
            self.manual = false;
            self.closed = true;
        }
    }

    pub fn check(&mut self, runtime: &tokio::runtime::Handle, manual: bool) {
        if self.enabled && manual && matches!(self.state, State::Checking) {
            // the check at launch still runs, for up to CHECK_TIMEOUT: the
            // window shows it, and its answer
            self.manual = true;
            self.closed = false;
            self.open = true;
            return;
        }
        if !self.enabled || self.busy() {
            return;
        }
        self.manual = manual;
        self.closed = false;
        self.policy_pending = true;
        self.policy_since = Some(Instant::now());
        if manual {
            self.rollback_notice = false;
        }
        self.prepared.take();
        self.quiet_download = false;
        self.state = State::Checking;
        self.open = manual;
        self.quiet_check = false;
        self.spawn_check(runtime);
    }

    fn spawn_check(&mut self, runtime: &tokio::runtime::Handle) {
        self.generation += 1;
        let generation = self.generation;
        let source = self.source.clone();
        let channel = self.channel;
        let tx = self.tx.clone();
        let packaged = self.packaged;
        runtime.spawn(async move {
            let result = async { tokio::time::timeout(CHECK_TIMEOUT, source.check(aurora_version::version(), channel)).await? }
                .await
                .map_err(|e: anyhow::Error| {
                    log::warn!("release check: {e:#}");
                    Failure::Network
                });
            if let Ok(Some(release)) = &result
                && release.required
            {
                let _ = tx.send(Event::Required {
                    release: release.clone(),
                    generation,
                });
            }
            // Only a release found needs the answer, and only Linux can
            // answer Protected: the probe writes beside the installation. A
            // package manager's viewer, or a system with no package to
            // install in place (macOS), needs no probe. A probe stuck on a
            // hung mount runs on a thread of its own that nothing joins
            // (dropping the runtime waits for its blocking tasks), so
            // quitting never waits for it, and sign-in waits at most
            // PROBE_TIMEOUT more; Update then shows and the click's own
            // check decides. One probe for all the checks: one that replaces
            // another waits for the same answer.
            let blocked = match result {
                Ok(Some(_)) if packaged || !aurora_updater::installs_here() => {
                    blocked_without_probe(packaged, aurora_updater::installs_here())
                }
                Ok(Some(_)) if cfg!(target_os = "linux") => PROBE.ask(cannot_update_here, PROBE_TIMEOUT).await,
                _ => None,
            };
            let _ = tx.send(Event::Checked {
                result,
                generation,
                blocked,
            });
        });
    }

    /// A periodic check is due: checks enabled, an interval chosen and gone
    /// by since the last check, and nothing else going on (the window
    /// closed, no download, nothing prepared to install).
    fn periodic_due(&self, settings: &Settings, now: Instant) -> bool {
        let Some(every) = settings.update_check_interval.duration() else {
            return false;
        };
        self.enabled
            && self.mode(settings) != Mode::Disabled
            && !self.open
            && !self.quiet_check
            && !self.rollback_notice
            && matches!(self.state, State::Idle | State::Current | State::Error(_) | State::Offer)
            && self.last_check.is_some_and(|at| now.duration_since(at) >= every)
    }

    pub fn poll(&mut self, settings: &mut Settings, info: &mut LoginInfo, runtime: &tokio::runtime::Handle) -> bool {
        info.can_check_updates = self.enabled;
        // (first: an update both channels require outlives the check that
        // found it)
        self.read_required(settings);
        self.sync_channel(settings, runtime);
        if self.periodic_due(settings, Instant::now()) {
            self.quiet_check = true;
            self.spawn_check(runtime);
        }
        while let Some(event) = self.unread.pop_front().or_else(|| self.rx.try_recv().ok()) {
            if matches!(&event, Event::Checked { result: Ok(_), generation, .. } if *generation == self.generation) {
                self.replaced.clear();
            }
            match event {
                Event::Checked { generation, .. } if generation != self.generation => {}
                Event::Required { release, generation } => self.require(release, generation, settings),
                Event::Checked { result, blocked, .. } if self.quiet_check => {
                    self.quiet_check = false;
                    self.last_check = Some(Instant::now());
                    self.quiet_result(result, blocked, settings, info, runtime);
                }
                // the check at launch ended after the login went on past its
                // wait (#4168): no window over the world, a notice instead
                // (after an update taken back too: its window showed on the
                // login screen, and was closed for the login to start)
                // On the login screen too when the user closed the window
                // of that check, unless the update is required (the one
                // found before, when the check fails).
                Event::Checked { result, blocked, .. }
                    if !self.manual
                        && !self.open
                        && (!self.on_login_screen
                            || self.closed && !matches!(&result, Ok(Some(r)) if r.required) && !(result.is_err() && self.required())) =>
                {
                    self.last_check = Some(Instant::now());
                    self.policy_pending = false;
                    // (the update taken back was told on the login screen: its
                    // state would refuse the answer, a required update's too;
                    // `rollback_notice` stays, so nothing is downloaded alone.
                    // A window open now takes the answer below, as before)
                    if matches!(self.state, State::Checking | State::Rollback) {
                        self.state = State::Idle;
                    }
                    if result.is_err() {
                        info.version = VersionState::Failed;
                    }
                    self.quiet_result(result, blocked, settings, info, runtime);
                }
                Event::Checked {
                    result: Ok(release),
                    blocked,
                    ..
                } => {
                    self.last_check = Some(Instant::now());
                    self.policy_pending = false;
                    self.release = release;
                    self.follow_blocked(blocked);
                    self.follow_grace(settings);
                    self.state = if self.release.is_some() { State::Offer } else { State::Current };
                    if let Some(r) = &self.release {
                        info.version = VersionState::Available {
                            version: r.version.clone(),
                            url: String::new(),
                        };
                        self.open = should_offer(r.required, self.manual, self.mode(settings), &settings.ignored_update, &r.tag);
                        if self.open {
                            // the window tells it: no notice after it
                            self.announced = r.tag.clone();
                            self.notice = None;
                        }
                        if self.open
                            && !self.manual
                            && !self.rollback_notice
                            && !r.required
                            && self.blocked.is_none()
                            && self.mode(settings) == Mode::Automatic
                        {
                            self.download(runtime);
                        }
                    } else {
                        info.version = VersionState::UpToDate;
                        self.open = self.manual;
                    }
                    // Rollback still queries the release policy: restoring an
                    // obsolete binary must not bypass a required update.
                    if self.rollback_notice {
                        self.state = State::Rollback;
                        self.open = true;
                    }
                }
                Event::Checked { result: Err(error), .. } => {
                    self.last_check = Some(Instant::now());
                    self.policy_pending = false;
                    info.version = VersionState::Failed;
                    if self.offer_again() {
                        self.open = true;
                    } else {
                        self.state = State::Error(error);
                        self.open = self.manual;
                    }
                    if self.rollback_notice {
                        self.state = State::Rollback;
                        self.open = true;
                    }
                }
                Event::Progress(p) => {
                    if !self.cancel.is_cancelled() {
                        self.state = State::Downloading(p);
                    }
                }
                Event::Prepared(result) => {
                    if self.cancel.is_cancelled() {
                        drop(result);
                        self.state = State::Offer;
                    } else {
                        let quiet = std::mem::take(&mut self.quiet_download) && !self.open;
                        match result {
                            Ok(work) => {
                                self.prepared = Some(work);
                                self.state = State::Ready;
                                if quiet {
                                    self.notice = self.release.as_ref().map(|r| Notice {
                                        version: r.version.clone(),
                                        ready: true,
                                    });
                                } else {
                                    self.open = true;
                                }
                            }
                            // a quiet download that failed is offered as a
                            // plain new version: the window says why if it
                            // fails again
                            Err(error) if quiet => {
                                log::warn!("background update download: {error:?}");
                                self.state = State::Offer;
                                self.notice = self.release.as_ref().map(|r| Notice {
                                    version: r.version.clone(),
                                    ready: false,
                                });
                            }
                            Err(error) => {
                                self.state = State::Error(error);
                                self.open = true;
                            }
                        }
                    }
                }
                Event::Handoff(Ok(())) => return true,
                Event::Handoff(Err(error)) => {
                    self.state = State::Error(error);
                    self.open = true;
                }
            }
        }
        if matches!(self.state, State::Checking) {
            info.version = VersionState::Checking;
        }
        false
    }

    /// The answer of a periodic check: a version not announced yet becomes
    /// a notice (downloaded first in the Automatic mode); a failure is only
    /// logged, the next check tries again.
    fn quiet_result(
        &mut self,
        result: Result<Option<Release>, Failure>,
        blocked: Option<Failure>,
        settings: &mut Settings,
        info: &mut LoginInfo,
        runtime: &tokio::runtime::Handle,
    ) {
        // the user opened the window or started something meanwhile: theirs wins
        if self.open || !matches!(self.state, State::Idle | State::Current | State::Error(_) | State::Offer) {
            return;
        }
        let release = match result {
            Ok(release) => release,
            Err(_) => {
                if self.offer_again() {
                    self.tell_in_world(settings);
                }
                return;
            }
        };
        let Some(r) = release else {
            self.release = None;
            self.grace_until = None;
            self.state = State::Current;
            info.version = VersionState::UpToDate;
            return;
        };
        info.version = VersionState::Available {
            version: r.version.clone(),
            url: String::new(),
        };
        // "Required updates only" announces nothing else: a periodic check
        // never runs in that mode, a late check at launch does (#4168)
        let announce = announces(&r, &self.announced, &settings.ignored_update)
            && should_offer(r.required, false, self.mode(settings), &settings.ignored_update, &r.tag);
        let (tag, version, required) = (r.tag.clone(), r.version.clone(), r.required);
        self.release = Some(r);
        self.follow_grace(settings);
        self.follow_blocked(blocked);
        self.state = State::Offer;
        if !announce {
            return;
        }
        self.announced = tag;
        if !required && self.blocked.is_none() && !self.rollback_notice && self.mode(settings) == Mode::Automatic {
            self.quiet_download = true;
            self.start_download(runtime, false);
        } else {
            self.notice = Some(Notice { version, ready: false });
        }
    }

    pub fn download(&mut self, runtime: &tokio::runtime::Handle) {
        self.quiet_download = false;
        self.start_download(runtime, true);
    }

    /// `show`: the window shows the download (else it waits for the end).
    fn start_download(&mut self, runtime: &tokio::runtime::Handle, show: bool) {
        let Some(release) = self.release.clone() else { return };
        if self.busy() {
            return;
        }
        let refusal = self.blocked.or_else(|| {
            (!aurora_updater::installs_here() || release.archive.is_none() || release.sha256.is_none()).then_some(Failure::Unsupported)
        });
        if let Some(refusal) = refusal {
            if show {
                self.state = State::Error(refusal);
                self.open = true;
            } else {
                // no package to install here (macOS), or an installation
                // that cannot replace itself: the notice offers the version,
                // the window links its page
                self.quiet_download = false;
                self.notice = Some(Notice {
                    version: release.version.clone(),
                    ready: false,
                });
            }
            return;
        }
        self.state = State::Downloading(Progress::default());
        if show {
            self.open = true;
        }
        self.cancel = Cancel::default();
        let cancel = self.cancel.clone();
        let source = self.source.clone();
        let tx = self.tx.clone();
        runtime.spawn(async move {
            let result = async {
                let work = tokio::task::spawn_blocking(|| {
                    let parent = install_folder()?;
                    Workspace::new(&parent).map_err(|e| {
                        log::warn!("update prepare: {e:#}");
                        prepare_failure(&e)
                    })
                })
                .await
                .map_err(|_| Failure::Filesystem)??;
                let progress = tx.clone();
                aurora_updater::package::download(&source, &release, &work.root, &cancel, move |p| {
                    let _ = progress.send(Event::Progress(p));
                })
                .await?;
                Ok(work)
            }
            .await;
            let _ = tx.send(Event::Prepared(result));
        });
    }

    pub fn cancel(&mut self) {
        self.cancel.cancel();
    }
    pub fn restart(&mut self) {
        let Some(work) = self.prepared.take() else { return };
        let Some(release) = &self.release else { return };
        let version = release.version.clone();
        let maintenance = release.maintenance;
        let tx = self.tx.clone();
        self.state = State::Handoff;
        std::thread::spawn(move || {
            // the user's click gave this viewer the foreground: its helper's
            // update window (`splash/`) may take it once this one closes
            #[cfg(windows)]
            // SAFETY: no pointer; a refusal only leaves that window behind.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                    windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                );
            }
            let result = work.handoff(&version, maintenance).map_err(|e| {
                log::warn!("update handoff: {e:#}");
                Failure::Startup
            });
            let _ = tx.send(Event::Handoff(result));
        });
    }
}

/// Set by a distribution package's launcher (`AURORA_PACKAGED=1`): its
/// package manager installs the updates. The viewer still checks at
/// launch, for a release it needs to sign in, and then says to update
/// through the package manager; it announces no other release, checks no
/// more while it runs, downloads nothing and links no download (#4290).
pub const PACKAGED_ENV: &str = "AURORA_PACKAGED";

/// How long the check waits for `cannot_update_here` before showing
/// Update anyway.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// How long a check may take in all: the release list (about 170 KB on the
/// wire, 1.2 MB unpacked, in December 2026), then the signature files
/// of the newest release, each from a server of its own. It gave up after 8
/// seconds, which a slow link, or an antivirus that reads HTTPS, often
/// passes: every check then failed (#4168). The client's own limits still
/// end a connection that does not open (8 s) or stops sending (20 s).
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);

/// How long the login waits for the check at launch (or one asked for on
/// the login screen) before it may go on without its answer: the 8 seconds
/// the whole check had before.
const LOGIN_WAIT: Duration = Duration::from_secs(8);

/// `AURORA_PACKAGED`, or `--packaged` (the link entry of a packaged
/// viewer, `url_scheme.rs`). A test sees neither the shell's variable nor
/// its arguments.
pub fn packaged() -> bool {
    !cfg!(test) && (packaged_value(std::env::var_os(PACKAGED_ENV).as_deref()) || crate::cli::get().packaged)
}

fn packaged_value(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "0")
}

/// The folder of this installation, once it is known to be one the viewer
/// can replace in place; else why not.
fn install_folder() -> Result<std::path::PathBuf, Failure> {
    let path = std::env::current_exe().map_err(|e| {
        log::warn!("update install path: {e}");
        Failure::Filesystem
    })?;
    let parent = path.parent().ok_or(Failure::Filesystem)?;
    // a sandbox's folder is a read-only package: say so before the layout
    // check, which would otherwise answer "extract it into a dedicated
    // folder" first
    if let Some(problem) = aurora_updater::install::sandboxed() {
        return Err(problem);
    }
    if let Err(e) = Workspace::check_install(parent) {
        log::warn!("update: this folder cannot be updated in place: {e:#}");
        return Err(if aurora_updater::install::at_drive_root(parent) {
            Failure::DriveRoot
        } else {
            Failure::Unsupported
        });
    }
    // one this account may not write: the package manager or the bundle
    // owns the viewer
    if let Some(problem) = aurora_updater::install::self_update_problem(parent) {
        return Err(problem);
    }
    Ok(parent.to_owned())
}

/// The probe of the installation folder (`spawn_check`), once per run when it
/// finds nothing against an update: it writes beside the installation, and
/// periodic checks come every few minutes.
static PROBE: std::sync::LazyLock<FolderProbe> = std::sync::LazyLock::new(FolderProbe::default);

#[derive(Default)]
struct FolderProbe {
    started: AtomicBool,
    /// Set once answered: why this installation cannot be updated, if so.
    answer: tokio::sync::watch::Sender<Option<Option<Failure>>>,
    /// The refusal a check was last given, if any.
    refusal: parking_lot::Mutex<Option<Failure>>,
}

impl FolderProbe {
    /// Its answer: `look` runs on a thread of its own for the first check that
    /// asks, and the others wait for it too. None as well when it does not
    /// come within `wait`. After a refusal the next check looks again (the
    /// folder may have been made writable since); the refusal stands until
    /// that answer comes.
    async fn ask(&'static self, look: fn() -> Option<Failure>, wait: Duration) -> Option<Failure> {
        let told = self.refusal.lock().is_some();
        self.answer.send_if_modified(|answer| {
            let again = told && matches!(answer, Some(Some(_)));
            if again {
                *answer = None;
                self.started.store(false, Ordering::Release);
            }
            again
        });
        let mut answer = self.answer.subscribe();
        if !self.started.swap(true, Ordering::AcqRel) {
            let spawned = std::thread::Builder::new().name("update-probe".into()).spawn(move || {
                self.answer.send_replace(Some(look()));
            });
            if let Err(e) = spawned {
                log::warn!("update probe: {e}");
                self.started.store(false, Ordering::Release);
                return self.known();
            }
        }
        if tokio::time::timeout(wait, answer.wait_for(Option::is_some)).await.is_err() {
            log::warn!("update: the installation folder did not answer in time");
        }
        let found = self.known();
        *self.refusal.lock() = found;
        found
    }

    /// What is known now, without waiting: the last answer, or the refusal
    /// before it while the folder is looked at again.
    fn known(&self) -> Option<Failure> {
        let answer = *self.answer.borrow();
        answer.unwrap_or_else(|| *self.refusal.lock())
    }
}

/// Whether this installation cannot replace itself because something else
/// owns it (a system package, a sandbox: `Failure::Protected`), asked when
/// a check finds a release, so that the window says so before Update is
/// clicked (#4290). The other refusals keep coming from the click.
fn cannot_update_here() -> Option<Failure> {
    match install_folder() {
        Err(Failure::Protected) => Some(Failure::Protected),
        _ => None,
    }
}

/// What a found release cannot be installed by, known without touching the
/// disk: a package manager's (`AURORA_PACKAGED`), or a system with no package
/// to install in place (macOS, whose bundle is replaced by hand: the click
/// answered `Unsupported` already, the offer now says it first).
fn blocked_without_probe(packaged: bool, installs_here: bool) -> Option<Failure> {
    if packaged {
        Some(Failure::Protected)
    } else if !installs_here {
        Some(Failure::Unsupported)
    } else {
        None
    }
}

/// Whether `channel` offers this release: Beta has the stable ones too.
fn offered_on(release: &Release, channel: Channel) -> bool {
    channel == Channel::Beta || !release.version.contains('-')
}

fn should_offer(required: bool, manual: bool, mode: Mode, ignored: &str, tag: &str) -> bool {
    required || manual || (mode != Mode::Disabled && ignored != tag)
}

/// A periodic check announces a version once per session, unless it was
/// skipped ("Skip this version"); a required one even then.
fn announces(release: &Release, announced: &str, ignored: &str) -> bool {
    release.tag != announced && (release.required || release.tag != ignored)
}

/// Why preparing the transaction failed. On Linux, a folder this account
/// cannot write belongs to a sandbox or a system package: the window explains
/// that and links the release page. Windows installs in the user's own folder
/// and has no such bundled sandbox; its old message already says the folder
/// is not writable, so it must stay as it was.
fn prepare_failure(error: &anyhow::Error) -> Failure {
    let denied = matches!(
        error.downcast_ref::<std::io::Error>().map(std::io::Error::kind),
        Some(std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem)
    );
    if cfg!(target_os = "linux") && denied {
        Failure::Protected
    } else {
        Failure::Filesystem
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skipped_version_manual_check_and_required_policy() {
        assert!(!should_offer(false, false, Mode::Ask, "v0.3.0", "v0.3.0"));
        assert!(should_offer(false, true, Mode::Disabled, "v0.3.0", "v0.3.0"));
        assert!(should_offer(true, false, Mode::Disabled, "v0.3.0", "v0.3.0"));
        assert!(should_offer(false, false, Mode::Ask, "v0.3.0", "v0.3.1"));
        assert!(!should_offer(false, false, Mode::Disabled, "", "v0.3.1"));
    }
    #[test]
    fn only_a_published_build_that_installs_in_place_reports_an_updater() {
        // (checks for releases, installs here, packaged, sandboxed) → has an updater
        assert!(has_updater(true, true, false, false));
        // a development build, the demo
        assert!(!has_updater(false, true, false, false));
        // macOS: its bundle is replaced by hand
        assert!(!has_updater(true, false, false, false));
        // a package manager's viewer
        assert!(!has_updater(true, true, true, false));
        // a sandbox's read-only package
        assert!(!has_updater(true, true, false, true));
    }

    #[test]
    fn a_beta_keeps_checking_for_updates_a_development_build_does_not() {
        for (version, checks) in [
            ("0.7.6", true),
            ("0.7.7-beta.20261025.1", true),
            ("0.7.7-rc.1", false),
            ("0.7.6+3.gabcdef123", false),
            ("0.7.7-beta.20261025.1+2.gabcdef123", false),
            ("0.0.0+0.gunknown", false),
        ] {
            assert_eq!(published_version(version), checks, "{version}");
        }
    }

    fn release(tag: &str, required: bool) -> Release {
        Release {
            maintenance: Default::default(),
            tag: tag.into(),
            version: tag.trim_start_matches('v').into(),
            notes: String::new(),
            url: aurora_updater::feed::RELEASE_PAGE.into(),
            archive: None,
            sha256: None,
            required,
            minimum: required.then(|| tag.trim_start_matches('v').into()),
            // these tests are about the block itself
            grace: Duration::ZERO,
        }
    }

    #[test]
    fn a_new_minimum_still_lets_this_version_sign_in_for_its_grace_period() {
        let hour = Duration::from_secs(3600);
        let at = |secs: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        let start = 1_000_000;
        let mut r = release("v0.3.0", true);
        r.grace = 12 * hour;
        let mut seen = None;
        // the first sight starts the grace and records it
        let (end, changed) = grace_deadline(&r, &mut seen, at(start));
        assert_eq!((end, changed), (Some(at(start) + 12 * hour), true));
        assert_eq!(
            seen,
            Some(GraceStart {
                minimum: "0.3.0".into(),
                since: start
            })
        );
        // a relaunch, or a later release with the same minimum, keeps it
        let later = at(start + 5 * 3600);
        assert_eq!(grace_deadline(&r, &mut seen, later), (Some(at(start) + 12 * hour), false));
        let mut next = r.clone();
        next.tag = "v0.3.1".into();
        assert_eq!(grace_deadline(&next, &mut seen, later).0, Some(at(start) + 12 * hour));
        // a higher minimum starts a new one
        let mut raised = release("v0.4.0", true);
        raised.grace = 12 * hour;
        assert_eq!(grace_deadline(&raised, &mut seen, later), (Some(later + 12 * hour), true));
        // a clock set back does not stretch it
        let mut seen = Some(GraceStart {
            minimum: "0.3.0".into(),
            since: start,
        });
        assert_eq!(
            grace_deadline(&r, &mut seen, at(start - 100 * 3600)).0,
            Some(at(start - 100 * 3600) + 12 * hour)
        );
        // no grace: the policy of a release that cannot wait, or not required
        let mut none = None;
        assert_eq!(grace_deadline(&release("v0.3.0", true), &mut none, at(start)), (None, false));
        assert_eq!(grace_deadline(&release("v0.3.0", false), &mut none, at(start)), (None, false));
        assert_eq!(none, None);
    }

    #[test]
    fn sign_in_is_allowed_during_the_grace_and_blocked_after() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        let mut r = release("v0.3.0", true);
        r.grace = Duration::from_secs(12 * 3600);
        checked(&updater, Ok(Some(r)));
        let mut settings = Settings::default();
        updater.poll(&mut settings, &mut LoginInfo::preview_release("0.3.0"), rt.handle());
        assert!(settings.update_grace.is_some(), "the start is recorded");
        // the window is offered, but signing in is not blocked
        assert!(updater.open && !updater.required() && !updater.blocks_login());
        let left = updater.grace_left().expect("grace");
        assert!(left > Duration::from_secs(11 * 3600) && left <= Duration::from_secs(12 * 3600));
        // once it is over, the update is needed again
        let now = SystemTime::now();
        assert_eq!(updater.grace_left_at(now + Duration::from_secs(12 * 3600 + 1)), None);
        updater.grace_until = Some(now - Duration::from_secs(1));
        assert!(updater.required() && updater.blocks_login());
    }

    fn checked(updater: &Updater, result: Result<Option<Release>, Failure>) {
        checked_blocked(updater, result, None);
    }

    fn checked_blocked(updater: &Updater, result: Result<Option<Release>, Failure>, blocked: Option<Failure>) {
        let generation = updater.generation;
        updater
            .tx
            .send(Event::Checked {
                result,
                generation,
                blocked,
            })
            .expect("result");
    }

    #[test]
    fn initial_policy_check_blocks_login_until_a_result_or_network_failure() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.policy_pending = true;
        assert!(updater.blocks_login());
        assert!(updater.login_block_reason().is_some());
        checked(&updater, Err(Failure::Network));
        updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.3.0"), rt.handle());
        assert!(!updater.blocks_login());
        assert!(updater.login_block_reason().is_none());
    }

    /// #4168: the check goes on past the login's wait, and its answer still
    /// counts when it comes.
    #[test]
    fn a_slow_check_stops_blocking_login_after_the_wait_but_still_counts() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        let start = Instant::now();
        updater.policy_pending = true;
        updater.policy_since = Some(start);
        assert!(updater.policy_waits(start + LOGIN_WAIT - Duration::from_millis(1)));
        assert!(!updater.policy_waits(start + LOGIN_WAIT));
        assert!(!updater.policy_waits(start + CHECK_TIMEOUT));
        updater.policy_since = Some(Instant::now() - LOGIN_WAIT);
        assert!(!updater.blocks_login() && updater.login_block_reason().is_none());
        updater.find_required_for_test(Duration::ZERO);
        updater.read_required(&mut Settings::default());
        assert!(updater.required() && updater.blocks_login(), "read where the login starts");
        checked(&updater, Ok(Some(release("v0.3.0", true))));
        updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
        assert!(updater.required() && updater.blocks_login(), "a late required update still blocks");
    }

    /// Past its wait, a login is held neither by an optional answer waiting
    /// to be read, nor by a required one with grace left while the folder is
    /// still asked, nor by the answer of a check another one replaced.
    #[test]
    fn an_answer_that_requires_nothing_now_does_not_hold_the_login() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for (required, replaced) in [(false, false), (true, false), (true, true)] {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            if required {
                updater.find_required_for_test(if replaced { Duration::ZERO } else { Duration::from_secs(3600) });
            } else {
                updater.state = State::Checking;
                updater.policy_pending = true;
                updater.policy_since = Some(Instant::now() - LOGIN_WAIT);
                checked(&updater, Ok(Some(release("v0.3.0", false))));
            }
            updater.generation += u64::from(replaced);
            assert!(!updater.blocks_login());
            let mut settings = Settings::default();
            updater.read_required(&mut settings);
            assert!(!updater.blocks_login(), "required {required}, replaced {replaced}");
            assert_eq!(updater.grace_left().is_some(), required && !replaced);
            updater.poll(&mut settings, &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert_eq!(updater.release.is_some(), !replaced, "the answer keeps its turn");
        }
    }

    /// An update required on both channels, found but not read when the
    /// channel changes, still blocks once the new channel's check fails.
    #[test]
    fn a_required_update_not_read_yet_outlives_a_channel_change() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.enabled = true;
        updater.state = State::Idle;
        updater.check(rt.handle(), false);
        updater.find_required_for_test(Duration::ZERO);
        let mut settings = Settings {
            update_channel: Channel::Beta,
            ..Settings::default()
        };
        let mut info = LoginInfo::preview_release("0.2.0");
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.channel == Channel::Beta && updater.required());
        checked(&updater, Err(Failure::Network));
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.required() && updater.blocks_login());
    }

    /// The same when the check given up tells of it only after the change;
    /// once the new channel has answered, that answer decides.
    #[test]
    fn a_required_update_told_after_a_channel_change_counts_until_the_new_answer() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for answered in [false, true] {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.enabled = true;
            updater.state = State::Idle;
            updater.check(rt.handle(), false);
            let left = updater.generation;
            let mut settings = Settings {
                update_channel: Channel::Beta,
                ..Settings::default()
            };
            let mut info = LoginInfo::preview_release("0.2.0");
            updater.poll(&mut settings, &mut info, rt.handle());
            if answered {
                checked(&updater, Ok(None));
                updater.poll(&mut settings, &mut info, rt.handle());
            }
            let release = release("v0.3.0", true);
            updater.tx.send(Event::Required { release, generation: left }).expect("event");
            updater.poll(&mut settings, &mut info, rt.handle());
            assert_eq!(updater.required(), !answered);
            if !answered {
                checked(&updater, Err(Failure::Network));
                updater.poll(&mut settings, &mut info, rt.handle());
                assert!(updater.required() && updater.blocks_login());
            }
        }
    }

    /// The channel changed twice during the checks: the first check's
    /// required update still counts, told before or after the last one fails,
    /// but not once the last one has answered, a rolled back update's too.
    #[test]
    fn a_required_update_outlives_two_channel_changes() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for (answer, told_first, counts) in [
            (Err(Failure::Network), true, true),
            (Err(Failure::Network), false, true),
            (Ok(None), true, false),
            (Ok(None), false, false),
        ] {
            for rollback in [false, true] {
                let mut updater = Updater::new(rt.handle(), Channel::Stable);
                updater.enabled = true;
                updater.on_login_screen = true;
                updater.state = State::Idle;
                updater.check(rt.handle(), false);
                updater.rollback_notice = rollback;
                let first = updater.generation;
                let mut settings = Settings::default();
                let mut info = LoginInfo::preview_release("0.2.0");
                for channel in [Channel::Beta, Channel::Stable] {
                    settings.update_channel = channel;
                    updater.poll(&mut settings, &mut info, rt.handle());
                }
                assert_eq!(updater.generation, first + 2);
                let release = release("v0.3.0", true);
                let required = Event::Required {
                    release,
                    generation: first,
                };
                if told_first {
                    updater.tx.send(required).expect("event");
                    updater.poll(&mut settings, &mut info, rt.handle());
                    assert!(updater.required());
                    checked(&updater, answer.clone());
                } else {
                    checked(&updater, answer.clone());
                    updater.poll(&mut settings, &mut info, rt.handle());
                    updater.tx.send(required).expect("event");
                }
                updater.poll(&mut settings, &mut info, rt.handle());
                assert_eq!(updater.required(), counts, "told first: {told_first}, rollback: {rollback}");
                assert_eq!(updater.blocks_login(), counts);
            }
        }
    }

    /// Two replaced checks each tell of a required update, before or after
    /// the last check fails: the newer one's counts, in any order, and over
    /// the world a notice tells it.
    #[test]
    fn the_newest_replaced_checks_required_update_counts_in_any_order() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        // the last check fails before the first is told, between, or never
        for fails_at in [Some(0), Some(1), None] {
            for newest_first in [false, true] {
                for login in [true, false] {
                    let case = format!("{fails_at:?}, newest first {newest_first}, login {login}");
                    let mut updater = Updater::new(rt.handle(), Channel::Stable);
                    updater.enabled = true;
                    updater.on_login_screen = login;
                    updater.state = State::Idle;
                    updater.check(rt.handle(), false);
                    let first = updater.generation;
                    let mut settings = Settings::default();
                    let mut info = LoginInfo::preview_release("0.2.0");
                    for channel in [Channel::Beta, Channel::Stable] {
                        settings.update_channel = channel;
                        updater.poll(&mut settings, &mut info, rt.handle());
                    }
                    let mut told = [("v0.3.0", first), ("v0.4.0", first + 1)];
                    if newest_first {
                        told.reverse();
                    }
                    for (at, (tag, generation)) in told.into_iter().enumerate() {
                        if fails_at == Some(at) {
                            checked(&updater, Err(Failure::Network));
                            updater.poll(&mut settings, &mut info, rt.handle());
                        }
                        let release = release(tag, true);
                        updater.tx.send(Event::Required { release, generation }).expect("event");
                        updater.poll(&mut settings, &mut info, rt.handle());
                    }
                    assert_eq!(updater.release.as_ref().map(|r| r.tag.as_str()), Some("v0.4.0"), "{case}");
                    assert!(updater.required(), "{case}");
                    if fails_at.is_some() {
                        assert!(matches!(updater.state, State::Offer), "{case}");
                        assert_eq!(updater.open, login, "{case}");
                    }
                    if fails_at.is_some() {
                        let notice = updater.take_notice().map(|n| n.version);
                        assert_eq!(notice.as_deref(), (!login).then_some("0.4.0"), "{case}");
                    }
                }
            }
        }
    }

    /// The replaced check and the one under way both find a required update:
    /// the newer check's release stands, whichever is told last.
    #[test]
    fn the_new_channels_required_update_stands_over_the_replaced_checks() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for newest_first in [false, true] {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.enabled = true;
            updater.state = State::Idle;
            updater.check(rt.handle(), false);
            let left = updater.generation;
            let mut settings = Settings {
                update_channel: Channel::Beta,
                ..Settings::default()
            };
            let mut info = LoginInfo::preview_release("0.2.0");
            updater.poll(&mut settings, &mut info, rt.handle());
            let mut told = [("v0.3.0", left), ("v0.4.0", updater.generation)];
            if newest_first {
                told.reverse();
            }
            for (tag, generation) in told {
                let release = release(tag, true);
                updater.tx.send(Event::Required { release, generation }).expect("event");
            }
            updater.poll(&mut settings, &mut info, rt.handle());
            assert_eq!(updater.release.as_ref().map(|r| r.tag.as_str()), Some("v0.4.0"), "{newest_first}");
            assert!(updater.required());
        }
    }

    /// A notice still waiting for the world goes once the window of a check
    /// the user asked for has told of the update.
    #[test]
    fn a_manual_checks_window_replaces_the_notice_waiting() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.enabled = true;
        updater.state = State::Idle;
        updater.notice = Some(Notice {
            version: "0.3.0".into(),
            ready: false,
        });
        updater.check(rt.handle(), true);
        checked(&updater, Ok(Some(release("v0.3.0", false))));
        updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
        assert!(updater.open && updater.take_notice().is_none());
    }

    /// #4168: a check at launch that ends once the session has started
    /// gives a notice, never the update window over the world.
    #[test]
    fn a_late_launch_check_in_world_gives_a_notice_not_the_window() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.policy_pending = true;
        updater.policy_since = Some(Instant::now() - LOGIN_WAIT);
        updater.state = State::Checking;
        updater.on_login_screen = false;
        checked(&updater, Ok(Some(release("v0.3.0", true))));
        updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
        assert!(!updater.open, "no window over the world");
        assert!(updater.take_notice().is_some(), "a notice instead");
        assert!(!updater.policy_pending && matches!(updater.state, State::Offer));
        // a failure in world says nothing
        updater.state = State::Checking;
        updater.policy_pending = true;
        checked(&updater, Err(Failure::Network));
        updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
        assert!(!updater.open && !updater.policy_pending);
    }

    /// #4168: the window of a check the user started, closed while it runs,
    /// does not open again over the world when the late answer comes.
    #[test]
    fn a_check_closed_before_the_login_answers_with_a_notice() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for result in [Err(Failure::Network), Ok(None), Ok(Some(release("v0.3.0", false)))] {
            let found = matches!(&result, Ok(Some(_)));
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.enabled = true;
            updater.state = State::Idle;
            updater.check(rt.handle(), true);
            assert!(updater.open && matches!(updater.state, State::Checking));
            updater.close();
            updater.on_login_screen = false;
            checked(&updater, result);
            updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert!(!updater.open, "nothing opens over the world");
            assert_eq!(updater.take_notice().is_some(), found);
        }
    }

    /// The same on the login screen, where only a required update opens it.
    #[test]
    fn a_check_closed_on_the_login_screen_opens_for_a_required_update_only() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for required in [false, true] {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.enabled = true;
            updater.state = State::Idle;
            updater.check(rt.handle(), true);
            updater.close();
            checked(&updater, Ok(Some(release("v0.3.0", required))));
            updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert_eq!(updater.open, required);
            assert!(matches!(updater.state, State::Offer) && !updater.policy_pending);
            assert_eq!(updater.notice_held(), !required, "the notice does not open the window either");
            assert_eq!(updater.take_notice().is_some(), !required, "told once in world");
            // asked again, the window shows the answer
            updater.check(rt.handle(), true);
            checked(&updater, Ok(Some(release("v0.3.0", false))));
            updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert!(updater.open && !updater.notice_held());
        }
    }

    /// A required update blocks the login as soon as it is known, before the
    /// installation folder has answered.
    #[test]
    fn a_required_update_blocks_the_login_before_the_folder_answers() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.enabled = true;
        updater.state = State::Idle;
        updater.check(rt.handle(), false);
        updater.policy_since = Some(Instant::now() - LOGIN_WAIT);
        assert!(!updater.blocks_login());
        for (generation, blocks) in [(updater.generation - 1, false), (updater.generation, true)] {
            let release = release("v0.3.0", true);
            updater.tx.send(Event::Required { release, generation }).expect("event");
            updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert_eq!(updater.blocks_login(), blocks);
        }
        assert!(matches!(updater.state, State::Checking) && !updater.open, "the check goes on");
        checked(&updater, Ok(Some(release("v0.3.0", true))));
        updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
        assert!(updater.open && updater.blocks_login());
    }

    /// #4168: Stable or Beta chosen while a slow check still runs: its
    /// answer, for the channel left, counts for nothing, and the new channel
    /// is asked at once, for the user when they had asked.
    #[test]
    fn a_channel_changed_during_a_check_asks_the_new_one_at_once() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for manual in [false, true] {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.enabled = true;
            updater.state = State::Idle;
            updater.check(rt.handle(), manual);
            let left = updater.generation;
            checked(&updater, Ok(Some(release("v0.3.0", false))));
            let mut settings = Settings {
                update_channel: Channel::Beta,
                update_mode: Mode::Automatic,
                ..Settings::default()
            };
            updater.poll(&mut settings, &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert!(matches!(updater.state, State::Checking), "no download from the channel left");
            assert!(updater.channel == Channel::Beta && updater.release.is_none());
            assert_eq!(updater.generation, left + 1);
            assert_eq!((updater.manual, updater.open), (manual, manual));
        }
    }

    /// A beta this version needs still blocks the login on the Stable channel
    /// while its check fails, changed during a check or after a failed one:
    /// a beta's minimum is the stable releases'. That beta is not offered
    /// there, and Stable's own answer decides.
    #[test]
    fn a_minimum_found_on_beta_holds_until_stable_answers() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let failed = || Err(Failure::Network);
        for during in [true, false] {
            let mut updater = Updater::new(rt.handle(), Channel::Beta);
            updater.enabled = true;
            updater.state = State::Offer;
            updater.release = Some(release("v0.3.0-beta.1", true));
            updater.check(rt.handle(), true);
            let mut info = LoginInfo::preview_release("0.2.0");
            let mut settings = Settings {
                update_channel: Channel::Beta,
                ..Settings::default()
            };
            if !during {
                checked(&updater, failed());
                updater.poll(&mut settings, &mut info, rt.handle());
                assert!(updater.required() && updater.open && matches!(updater.state, State::Offer));
            }
            settings.update_channel = Channel::Stable;
            updater.poll(&mut settings, &mut info, rt.handle());
            checked(&updater, failed());
            updater.poll(&mut settings, &mut info, rt.handle());
            assert!(
                updater.blocks_login() && matches!(updater.state, State::Error(_)),
                "during {during}"
            );
            updater.check(rt.handle(), true);
            checked(&updater, Ok(None));
            updater.poll(&mut settings, &mut info, rt.handle());
            assert!(!updater.blocks_login() && updater.release.is_none(), "during {during}");
        }
    }

    /// A stable release this version needs is offered on both channels:
    /// changing it with no network does not let the login go on, and the
    /// update can still be installed.
    #[test]
    fn a_stable_release_required_stays_so_on_the_other_channel() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let (stable, beta) = (Channel::Stable, Channel::Beta);
        for (from, to, during) in [
            (stable, beta, true),
            (stable, beta, false),
            (beta, stable, true),
            (beta, stable, false),
        ] {
            let mut updater = Updater::new(rt.handle(), from);
            updater.enabled = true;
            updater.state = State::Offer;
            updater.release = Some(release("v0.3.0", true));
            if during {
                updater.check(rt.handle(), false);
            }
            let mut settings = Settings {
                update_channel: to,
                ..Settings::default()
            };
            let mut info = LoginInfo::preview_release("0.2.0");
            updater.poll(&mut settings, &mut info, rt.handle());
            assert!(updater.channel == to && matches!(updater.state, State::Checking));
            checked(&updater, Err(Failure::Network));
            updater.poll(&mut settings, &mut info, rt.handle());
            assert!(updater.blocks_login() && updater.open, "during {during}");
            assert!(matches!(updater.state, State::Offer), "during {during}");
        }
    }

    /// A notice held for later goes with the release of the channel left; one
    /// of an update both channels require stays.
    #[test]
    fn a_channel_left_takes_its_notice_along() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for (during, required) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.enabled = true;
            updater.state = State::Offer;
            let found = release("v0.3.0", required);
            updater.notice = Some(Notice {
                version: found.version.clone(),
                ready: false,
            });
            updater.announced = found.tag.clone();
            updater.release = Some(found);
            if during {
                updater.check(rt.handle(), false);
            }
            let mut settings = Settings {
                update_channel: Channel::Beta,
                ..Settings::default()
            };
            updater.poll(&mut settings, &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert_eq!(updater.take_notice().is_some(), required, "during {during}");
            assert_eq!(updater.announced.is_empty(), !required, "never shown: told again, during {during}");
        }
    }

    /// #4168: "Check for updates" while the check at launch still runs shows
    /// that check, then its answer, without starting another.
    #[test]
    fn a_manual_check_shows_the_launch_check_under_way() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.enabled = true;
        updater.state = State::Idle;
        updater.check(rt.handle(), false);
        assert!(!updater.open);
        let generation = updater.generation;
        updater.check(rt.handle(), true);
        assert!(updater.open && matches!(updater.state, State::Checking));
        assert_eq!(updater.generation, generation, "one check at a time");
        checked(&updater, Ok(None));
        updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
        assert!(
            updater.open && matches!(updater.state, State::Current),
            "the user asked: the answer shows"
        );
    }

    /// #4168: the window of an update taken back, closed before the login,
    /// does not open again over the world, whatever the late answer; a
    /// required update still applies.
    #[test]
    fn a_late_launch_check_does_not_reopen_the_rollback_window() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        for result in [Err(Failure::Network), Ok(None), Ok(Some(release("v0.3.0", true)))] {
            let required = matches!(&result, Ok(Some(_)));
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.rollback_notice = true;
            updater.open = false;
            updater.policy_pending = true;
            updater.state = State::Rollback;
            updater.on_login_screen = false;
            checked(&updater, result);
            updater.poll(&mut Settings::default(), &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert!(!updater.open, "nothing opens over the world");
            assert!(updater.rollback_notice, "no download on its own after an update taken back");
            assert!(!updater.policy_pending);
            assert_eq!(updater.required(), required);
        }
    }

    /// #4168: after an update taken back, a late optional release is told and
    /// not downloaded; with the window open, a late required one still counts.
    #[test]
    fn a_late_answer_downloads_nothing_after_a_rollback_and_counts_with_the_window_open() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut settings = Settings {
            update_mode: Mode::Automatic,
            ..Default::default()
        };
        let mut late = |rollback: bool, open: bool, required: bool| {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.rollback_notice = rollback;
            updater.open = open;
            updater.policy_pending = true;
            updater.state = if rollback { State::Rollback } else { State::Checking };
            updater.on_login_screen = false;
            // (one that can be installed: only the guard keeps it from
            // being downloaded; the address leads nowhere)
            let found = Release {
                archive: Some(aurora_updater::feed::Asset {
                    name: "aurora-viewer.zip".into(),
                    size: 1,
                    browser_download_url: "https://download.invalid/aurora-viewer.zip".into(),
                }),
                sha256: Some([0; 32]),
                ..release("v0.3.0", required)
            };
            checked(&updater, Ok(Some(found)));
            updater.poll(&mut settings, &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            updater
        };
        let otherwise = late(false, false, false);
        if aurora_updater::installs_here() {
            assert!(matches!(otherwise.state, State::Downloading(_)), "Automatic downloads otherwise");
        } else {
            // (macOS: no package to install here, the notice offers the version)
            assert!(matches!(otherwise.state, State::Offer), "nothing to download here");
            assert!(otherwise.notice.is_some_and(|notice| !notice.ready), "the version is offered");
        }
        let told = late(true, false, false);
        assert!(!told.open && matches!(told.state, State::Offer), "told, not downloaded");
        for rollback in [false, true] {
            assert!(late(rollback, true, true).required(), "the window open, rollback {rollback}");
        }
    }

    /// #4168: "Required updates only" still holds for a late check at launch.
    #[test]
    fn a_late_launch_check_keeps_required_updates_only() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let late = |required: bool| {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.policy_pending = true;
            updater.state = State::Checking;
            updater.on_login_screen = false;
            checked(&updater, Ok(Some(release("v0.3.0", required))));
            let mut settings = Settings {
                update_mode: Mode::Disabled,
                ..Default::default()
            };
            updater.poll(&mut settings, &mut LoginInfo::preview_release("0.2.0"), rt.handle());
            assert!(!updater.open);
            updater.take_notice().is_some()
        };
        assert!(!late(false), "an optional release is not announced");
        assert!(late(true), "a required one is");
    }

    #[test]
    fn rollback_keeps_required_update_blocking_login() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.rollback_notice = true;
        updater.state = State::Rollback;
        checked(&updater, Ok(Some(release("v0.3.0", true))));
        let mut settings = Settings {
            update_mode: Mode::Disabled,
            ignored_update: "v0.3.0".into(),
            ..Default::default()
        };
        let mut info = LoginInfo::preview_release("0.3.0");
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.blocks_login());
        assert!(updater.open && matches!(updater.state, State::Rollback));
    }

    #[test]
    fn the_check_interval_defaults_to_ten_minutes() {
        assert_eq!(Settings::default().update_check_interval.duration(), Some(Duration::from_secs(600)));
        assert_eq!(Interval::Never.duration(), None);
    }

    #[test]
    fn a_periodic_check_waits_its_interval_and_a_quiet_moment() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.enabled = true;
        updater.state = State::Current;
        let settings = Settings::default();
        let start = Instant::now();
        // the check at launch has not answered yet
        assert!(!updater.periodic_due(&settings, start));
        updater.last_check = Some(start);
        assert!(!updater.periodic_due(&settings, start + Duration::from_secs(599)));
        let later = start + Duration::from_secs(600);
        assert!(updater.periodic_due(&settings, later));
        // never over the open window, a download or an install waiting
        updater.open = true;
        assert!(!updater.periodic_due(&settings, later));
        updater.open = false;
        for state in [
            State::Checking,
            State::Downloading(Progress::default()),
            State::Ready,
            State::Rollback,
        ] {
            updater.state = state;
            assert!(!updater.periodic_due(&settings, later));
        }
        updater.state = State::Offer;
        assert!(updater.periodic_due(&settings, later));
        // nor when switched off
        let never = Settings {
            update_check_interval: Interval::Never,
            ..Default::default()
        };
        let disabled = Settings {
            update_mode: Mode::Disabled,
            ..Default::default()
        };
        assert!(!updater.periodic_due(&never, later));
        assert!(!updater.periodic_due(&disabled, later));
    }

    #[test]
    fn a_periodic_check_announces_a_new_version_once_without_blocking_or_opening() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.enabled = true;
        updater.state = State::Current;
        updater.last_check = Some(Instant::now() - Duration::from_secs(3600));
        let mut settings = Settings::default();
        let mut info = LoginInfo::preview_release("0.3.0");
        // the poll starts the periodic check; its answer comes back
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.quiet_check && !updater.blocks_login());
        checked(&updater, Ok(Some(release("v0.4.0", false))));
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(!updater.open && !updater.blocks_login());
        assert!(matches!(updater.state, State::Offer));
        let notice = updater.take_notice().expect("notice");
        assert_eq!((notice.version.as_str(), notice.ready), ("0.4.0", false));
        assert!(updater.take_notice().is_none());
        // the same version, checked again: no second notice
        assert!(!announces(&release("v0.4.0", false), &updater.announced, ""));
        // a newer one, a skipped one, a required skipped one
        assert!(announces(&release("v0.4.1", false), &updater.announced, ""));
        assert!(!announces(&release("v0.4.1", false), &updater.announced, "v0.4.1"));
        assert!(announces(&release("v0.4.1", true), &updater.announced, "v0.4.1"));
    }

    #[test]
    fn a_failed_periodic_check_stays_silent_and_a_manual_check_wins_over_it() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.enabled = true;
        updater.state = State::Current;
        updater.last_check = Some(Instant::now() - Duration::from_secs(3600));
        let mut settings = Settings::default();
        let mut info = LoginInfo::preview_release("0.3.0");
        updater.poll(&mut settings, &mut info, rt.handle());
        checked(&updater, Err(Failure::Network));
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(!updater.open && matches!(updater.state, State::Current));
        assert!(updater.take_notice().is_none());
        // a periodic check running, then the user checks: the periodic answer
        // is stale and the manual one opens the window
        updater.last_check = Some(Instant::now() - Duration::from_secs(3600));
        updater.poll(&mut settings, &mut info, rt.handle());
        let stale = updater.generation;
        updater.check(rt.handle(), true);
        updater
            .tx
            .send(Event::Checked {
                result: Ok(Some(release("v0.4.0", false))),
                generation: stale,
                blocked: None,
            })
            .expect("stale");
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.open && matches!(updater.state, State::Checking));
        checked(&updater, Ok(Some(release("v0.4.0", false))));
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.open && matches!(updater.state, State::Offer));
        assert!(updater.take_notice().is_none());
    }

    #[test]
    fn an_installation_that_cannot_replace_itself_is_offered_no_download() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut settings = Settings {
            update_mode: Mode::Automatic,
            ..Default::default()
        };
        let mut info = LoginInfo::preview_release("0.3.0");
        // the check at launch: the window opens on the offer, nothing downloads
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        let mut r = release("v0.4.0", false);
        // a release this system could install: only the installation refuses it
        let asset = |name: &str| aurora_updater::feed::Asset {
            name: name.into(),
            size: 1,
            browser_download_url: format!("http://127.0.0.1:9/{name}"),
        };
        r.archive = Some(asset("aurora.tar.zst"));
        r.sha256 = Some([0; 32]);
        checked_blocked(&updater, Ok(Some(r.clone())), Some(Failure::Protected));
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.open && matches!(updater.state, State::Offer));
        assert!(matches!(updater.blocked, Some(Failure::Protected)));
        // Update, had it been offered, says why at once
        updater.download(rt.handle());
        assert!(matches!(updater.state, State::Error(Failure::Protected)));
        // a periodic check: a plain notice, not a background download
        let mut updater = Updater::new(rt.handle(), Channel::Stable);
        updater.enabled = true;
        updater.state = State::Current;
        updater.last_check = Some(Instant::now() - Duration::from_secs(3600));
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.quiet_check);
        checked_blocked(&updater, Ok(Some(r)), Some(Failure::Protected));
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(matches!(updater.state, State::Offer) && !updater.open);
        let notice = updater.take_notice().expect("notice");
        assert!(!notice.ready);
        // a release this installation can install clears it
        checked(&updater, Ok(Some(release("v0.4.1", false))));
        updater.poll(&mut settings, &mut info, rt.handle());
        assert!(updater.blocked.is_none());
    }

    #[test]
    fn a_package_managers_installation_hears_only_of_a_required_update() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let mut settings = Settings {
            update_mode: Mode::Automatic,
            ..Default::default()
        };
        let mut info = LoginInfo::preview_release("0.3.0");
        for (required, opens) in [(false, false), (true, true)] {
            let mut updater = Updater::new(rt.handle(), Channel::Stable);
            updater.packaged = true;
            assert_eq!(updater.mode(&settings), Mode::Disabled);
            checked_blocked(&updater, Ok(Some(release("v0.4.0", required))), Some(Failure::Protected));
            updater.poll(&mut settings, &mut info, rt.handle());
            assert_eq!(updater.open, opens, "required: {required}");
            assert!(matches!(updater.state, State::Offer), "no download, required: {required}");
            // no periodic check while it runs
            updater.enabled = true;
            updater.last_check = Some(Instant::now() - Duration::from_secs(3600));
            updater.open = false;
            assert!(!updater.periodic_due(&settings, Instant::now()));
        }
        // a manual check still shows what is there
        assert!(should_offer(false, true, Mode::Disabled, "", "v0.4.0"));
        // the variable says so only when set to something
        for (value, set) in [
            (Some("1"), true),
            (Some("yes"), true),
            (Some("0"), false),
            (Some(""), false),
            (None, false),
        ] {
            assert_eq!(packaged_value(value.map(std::ffi::OsStr::new)), set, "{value:?}");
        }
    }

    /// A check given up for another one leaves its probe running: the new
    /// check gets that answer, and the folder is looked at once.
    #[test]
    fn a_check_that_replaces_another_gets_the_answer_of_its_probe() {
        static LOOKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        static ANSWERS: AtomicBool = AtomicBool::new(false);
        fn protected() -> Option<Failure> {
            LOOKS.fetch_add(1, Ordering::AcqRel);
            while !ANSWERS.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Some(Failure::Protected)
        }
        let probe: &'static FolderProbe = Box::leak(Box::default());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        rt.block_on(async {
            assert!(
                probe.ask(protected, Duration::from_millis(1)).await.is_none(),
                "not answered in time"
            );
            ANSWERS.store(true, Ordering::Release);
            let found = probe.ask(protected, Duration::from_secs(30)).await;
            assert!(matches!(found, Some(Failure::Protected)));
        });
        assert_eq!(LOOKS.load(Ordering::Acquire), 1);
    }

    /// A folder made writable after a refusal is found so by the next check;
    /// the refusal stands while that look has not answered. One that takes an
    /// update is not looked at again.
    #[test]
    fn a_refused_folder_is_looked_at_again_by_the_next_check() {
        static LOOKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        static ANSWERS: AtomicBool = AtomicBool::new(false);
        fn look() -> Option<Failure> {
            if LOOKS.fetch_add(1, Ordering::AcqRel) == 0 {
                return Some(Failure::Protected);
            }
            while !ANSWERS.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
            None
        }
        let probe: &'static FolderProbe = Box::leak(Box::default());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        rt.block_on(async {
            let wait = Duration::from_secs(30);
            assert!(matches!(probe.ask(look, wait).await, Some(Failure::Protected)));
            let slow = probe.ask(look, Duration::from_millis(1)).await;
            assert!(matches!(slow, Some(Failure::Protected)), "not answered in time");
            ANSWERS.store(true, Ordering::Release);
            for _ in 0..2 {
                assert!(probe.ask(look, wait).await.is_none());
            }
        });
        assert_eq!(LOOKS.load(Ordering::Acquire), 2);
    }

    /// Two checks that wait together (a channel changed twice) share one
    /// probe: both get its answer.
    #[test]
    fn checks_waiting_together_share_one_probe() {
        static LOOKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        static ANSWERS: AtomicBool = AtomicBool::new(false);
        fn protected() -> Option<Failure> {
            LOOKS.fetch_add(1, Ordering::AcqRel);
            while !ANSWERS.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Some(Failure::Protected)
        }
        let probe: &'static FolderProbe = Box::leak(Box::default());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        rt.block_on(async {
            let wait = Duration::from_secs(30);
            let (first, second, ()) = tokio::join!(probe.ask(protected, wait), probe.ask(protected, wait), async {
                // both wait by now: `join!` polls them in order
                assert_eq!(probe.answer.receiver_count(), 2);
                ANSWERS.store(true, Ordering::Release);
            });
            assert!(matches!((first, second), (Some(Failure::Protected), Some(Failure::Protected))));
        });
        assert_eq!(LOOKS.load(Ordering::Acquire), 1);
    }

    #[test]
    fn a_package_manager_or_a_system_without_a_package_blocks_the_offer_without_a_probe() {
        assert!(matches!(blocked_without_probe(true, true), Some(Failure::Protected)));
        assert!(matches!(blocked_without_probe(true, false), Some(Failure::Protected)));
        // macOS: no package to install here, said in the offer
        assert!(matches!(blocked_without_probe(false, false), Some(Failure::Unsupported)));
        // Windows and Linux: the probe (Linux) or the click decides
        assert!(blocked_without_probe(false, true).is_none());
    }

    #[test]
    fn a_folder_this_account_cannot_write_is_protected_only_on_linux() {
        let expected = cfg!(target_os = "linux");
        let denied = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        let read_only = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::ReadOnlyFilesystem));
        assert_eq!(matches!(prepare_failure(&denied), Failure::Protected), expected);
        assert_eq!(matches!(prepare_failure(&read_only), Failure::Protected), expected);
        let other = anyhow::anyhow!("disk full");
        assert!(matches!(prepare_failure(&other), Failure::Filesystem));
    }
}
