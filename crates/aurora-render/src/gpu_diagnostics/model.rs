//! The public part of the driver's fault report and of the pass markers:
//! fixed words, flags and bounded counts, nothing the driver wrote. Its
//! addresses and texts go to the private file only (recorder.rs).

/// What became of the driver's fault report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FaultStatus {
    /// The driver does not offer `VK_EXT_device_fault`.
    #[default]
    Unsupported,
    /// Offered, not asked for (`AURORA_GPU_DEVICE_FAULT=0`, or a device
    /// that did not open with it).
    Disabled,
    /// Lost, the report not read yet (the driver has not given it).
    Pending,
    /// Read: the driver gave no address, no record and no text.
    NoDetail,
    /// The driver's query failed.
    Failed,
    /// Read, cut to the limits ([`MAX_ADDRESSES`], [`MAX_VENDORS`]).
    Truncated,
    /// Read.
    Collected,
    /// Not read: the loss was simulated (`AURORA_DEMO_GPU_LOST`,
    /// `AURORA_GPU_START_FAIL=lost`).
    Simulated,
    /// Not read: wgpu called the device lost, Vulkan did not.
    Unconfirmed,
    /// Asked for; no loss.
    NotRequested,
    /// Asked for, but nothing to read it with after a loss: its fence was
    /// not made at device open (out of memory, vulkan.rs `Native::new`).
    Unreadable,
}

/// The fault statuses in the order of their numbers on disk.
const STATUSES: [FaultStatus; 11] = [
    FaultStatus::Unsupported,
    FaultStatus::Disabled,
    FaultStatus::Pending,
    FaultStatus::NoDetail,
    FaultStatus::Failed,
    FaultStatus::Truncated,
    FaultStatus::Collected,
    FaultStatus::Simulated,
    FaultStatus::Unconfirmed,
    FaultStatus::NotRequested,
    FaultStatus::Unreadable,
];

/// What became of the pass markers (after_loss.rs says when they are asked for).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum MarkerStatus {
    /// Not asked for: the crash report has no row for them.
    #[default]
    Off,
    /// Asked for; the driver does not offer `VK_AMD_buffer_marker`.
    NotOffered,
    /// Asked for and offered; the device did not open with them (XR, or a
    /// device that refused them).
    NotOnDevice,
    /// On; no loss.
    Running,
    /// Lost, not read yet.
    Pending,
    /// Not read: the loss was simulated.
    Simulated,
    /// Not read: wgpu called the device lost, Vulkan did not.
    Unconfirmed,
    /// Read: no pass had finished.
    NoPass,
    /// Read: the GPU stopped in [`Report::pass`].
    InPass,
    /// Read: every pass of the newest frame had finished.
    BetweenFrames,
    /// Read: values that no frame sent.
    Unreadable,
}

impl MarkerStatus {
    /// The markers said where the GPU stopped.
    pub(super) fn read(self) -> bool {
        matches!(self, Self::InPass | Self::BetweenFrames)
    }
}

/// The marker statuses in the order of their numbers on disk.
const MARKER_STATUSES: [MarkerStatus; 11] = [
    MarkerStatus::Off,
    MarkerStatus::NotOffered,
    MarkerStatus::NotOnDevice,
    MarkerStatus::Running,
    MarkerStatus::Pending,
    MarkerStatus::Simulated,
    MarkerStatus::Unconfirmed,
    MarkerStatus::NoPass,
    MarkerStatus::InPass,
    MarkerStatus::BetweenFrames,
    MarkerStatus::Unreadable,
];

/// The passes of a frame, in the order the GPU runs them. A marker is
/// written at the end of each (renderer.rs `gpu_pass_ending`), so the pass
/// after the last one written is the first the GPU had not finished: where
/// it stopped, as far as the markers tell (later passes can overlap it).
/// The token is for grouping reports (crash triage): it never changes.
pub(crate) const PASSES: [(&str, &str); PASS_COUNT] = [
    ("frame-start", "the frame's start (uploads, motion vectors, GPU culling)"),
    ("shadows", "the shadow maps"),
    ("weather-memory", "the weather's wetness and footprints"),
    ("depth", "the depth prepass and occlusion culling"),
    ("ssao", "ambient occlusion"),
    ("contact", "contact shadows"),
    ("ray-traced", "the ray-traced passes"),
    ("soft-shadows", "soft sun shadows"),
    ("planar-reflections", "planar reflections"),
    ("probe", "the water's exterior view and the reflection probe"),
    ("impostors", "the impostor pictures"),
    ("msaa-depth", "the multisampled depth prepass"),
    ("sky-maps", "the northern lights' map and the clouds"),
    ("weather-volumes", "the debris and the fog volume"),
    ("scene-a", "scene pass A (sky, terrain, objects, far terrain)"),
    ("snow", "deep snow's surface"),
    ("scene-copy", "the scene copy"),
    ("scene-b", "scene pass B (reflections, water, glow, blended faces, particles)"),
    ("upscaling", "the cursor's depth picks, then DLSS or MetalFX upscaling"),
    ("bloom", "anti-aliasing, sun shafts and bloom"),
    ("post", "post-processing and the HUDs"),
];
pub(crate) const PASS_COUNT: usize = 21;

/// The index in [`PASSES`] of the pass of `token`; a token not there does
/// not compile where it is used in a constant.
pub(crate) const fn pass(token: &str) -> usize {
    let mut i = 0;
    while i < PASS_COUNT {
        let (a, b) = (PASSES[i].0.as_bytes(), token.as_bytes());
        if a.len() == b.len() {
            let mut j = 0;
            while j < a.len() && a[j] == b[j] {
                j += 1;
            }
            if j == a.len() {
                return i;
            }
        }
        i += 1;
    }
    panic!("not a GPU pass")
}

/// The markers' outcome after a loss: `words[i]` is the newest frame
/// whose pass `i` had finished (0: none), `sent` the newest frame sent.
pub(super) fn pass_at_loss(words: &[u32; PASS_COUNT], sent: u32) -> (MarkerStatus, u8) {
    if words.iter().any(|&w| w > sent) {
        return (MarkerStatus::Unreadable, 0);
    }
    let newest = words.iter().copied().max().unwrap_or(0);
    if newest == 0 {
        return (MarkerStatus::NoPass, 0);
    }
    // markers are written in order: the last of the newest frame is where
    // it stopped. Its last pass written means the frame ended, or the next
    // one died before its first marker (its frame number counts sends, not
    // what the GPU started): the two read the same.
    let last = words.iter().rposition(|&w| w == newest).unwrap_or(0);
    match PASSES.get(last + 1) {
        Some(_) => (MarkerStatus::InPass, (last + 1) as u8),
        None => (MarkerStatus::BetweenFrames, 0),
    }
}

/// The words of a markers' row, `None` when they were not asked for.
fn pass_text(markers: MarkerStatus, pass: u8) -> Option<String> {
    let pass = PASSES.get(usize::from(pass)).copied().unwrap_or(PASSES[0]);
    Some(match markers {
        MarkerStatus::Off => return None,
        MarkerStatus::NotOffered => "asked for; the driver does not offer them".into(),
        MarkerStatus::NotOnDevice => "asked for; this device opened without them".into(),
        MarkerStatus::Running => "on; no loss".into(),
        MarkerStatus::Pending => "on; not read yet".into(),
        MarkerStatus::Simulated => "not read: the loss was simulated".into(),
        MarkerStatus::Unconfirmed => "not read: Vulkan did not confirm the loss".into(),
        MarkerStatus::NoPass => "none: no pass had finished".into(),
        MarkerStatus::InPass => format!("{} [{}]", pass.1, pass.0),
        MarkerStatus::BetweenFrames => "after the frame's last pass, or at the next frame's start (the markers cannot tell which)".into(),
        MarkerStatus::Unreadable => "unreadable: values no frame sent".into(),
    })
}

/// The markers' status and pass of their numbers on disk: a pass only with
/// [`MarkerStatus::InPass`], and one of the list.
fn markers_of(status: u32, pass: u32) -> Option<(MarkerStatus, u8)> {
    let markers = *MARKER_STATUSES.get(status as usize)?;
    if pass as usize >= PASS_COUNT || (pass != 0 && markers != MarkerStatus::InPass) {
        return None;
    }
    Some((markers, pass as u8))
}

/// The pass markers at a loss after the session's first, on a device a
/// recovery opened. The markers turn themselves on after a loss, so the
/// first one often has no pass and a later one has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaterLoss {
    /// Which loss of the process it was, from 2.
    number: u32,
    markers: MarkerStatus,
    pass: u8,
}

/// The highest loss number a report may name.
const MAX_LOSSES: u32 = 9999;

impl LaterLoss {
    /// Loss `number`, as its device's `report` stands; `None` when the
    /// markers were not asked for on it.
    pub(super) fn of(number: u32, report: &Report) -> Option<Self> {
        (report.markers != MarkerStatus::Off).then_some(Self {
            number: number.clamp(2, MAX_LOSSES),
            markers: report.markers,
            pass: report.pass,
        })
    }

    /// The markers said where the GPU stopped.
    pub fn pass_read(&self) -> bool {
        self.markers.read()
    }

    /// Both are of one loss, whatever was read of its markers so far.
    pub fn same_loss(&self, other: &Self) -> bool {
        self.number == other.number
    }

    /// Whether `self` takes the place of `held`, the later loss on record:
    /// the first one whose markers said where the GPU stopped stays (a
    /// loss soon after it runs with the safe graphics), until then the newest.
    pub(super) fn replaces(&self, held: Option<&Self>) -> bool {
        held.is_none_or(|held| !held.pass_read() && (self.pass_read() || self.number >= held.number))
    }

    /// The crash report's "GPU pass at a later loss" row.
    pub fn text(&self) -> String {
        format!("loss {}: {}", self.number, pass_text(self.markers, self.pass).unwrap_or_default())
    }

    /// On disk: numbers only, as [`Report::encode_public`], in a file of
    /// its own.
    pub fn encode_public(&self) -> String {
        format!("l1 {} {} {}\n", self.number, self.markers as u8, self.pass)
    }

    /// The loss of [`LaterLoss::encode_public`]; `None` for anything else.
    pub fn decode_public(text: &str) -> Option<Self> {
        if text.len() > 128 {
            return None;
        }
        let mut fields = text.split_whitespace();
        if fields.next() != Some("l1") {
            return None;
        }
        let numbers: Vec<u32> = fields.map(str::parse).collect::<Result<_, _>>().ok()?;
        let [number, markers, pass] = numbers[..] else {
            return None;
        };
        let (markers, pass) = markers_of(markers, pass)?;
        ((2..=MAX_LOSSES).contains(&number) && markers != MarkerStatus::Off).then_some(Self { number, markers, pass })
    }
}

/// The addresses and vendor records read at most: the driver's counts are
/// not trusted for the size of the arrays.
pub(super) const MAX_ADDRESSES: u32 = 1024;
pub(super) const MAX_VENDORS: u32 = 256;

/// The kinds of the faulting addresses, by bit of [`Report::address_kinds`].
const ADDRESS_KINDS: [&str; 5] = ["read-invalid", "write-invalid", "execute-invalid", "instruction pointer", "other"];

/// The driver's fault report as the crash report may publish it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The driver offers the extension and its `deviceFault` feature.
    pub(super) offered: bool,
    /// The device was opened with it.
    pub(super) enabled: bool,
    pub(super) fault: FaultStatus,
    /// Faulting addresses read (their values stay private).
    pub(super) addresses: u32,
    /// Vendor records read (their codes and texts stay private).
    pub(super) vendors: u32,
    /// The kinds of those addresses, one bit each of [`ADDRESS_KINDS`].
    pub(super) address_kinds: u32,
    /// The device was lost, whatever became of the report: a device that
    /// did not ask for it keeps its status (not offered, not asked for)
    /// and still shows its row in the crash report.
    pub(super) lost: bool,
    pub(super) markers: MarkerStatus,
    /// With [`MarkerStatus::InPass`]: the pass, an index of [`PASSES`].
    pub(super) pass: u8,
}

impl Report {
    /// The report before any loss, for a device opened with `enabled` on a
    /// driver that `offered` it.
    pub(super) fn at_start(offered: bool, enabled: bool) -> Self {
        Self {
            offered,
            enabled,
            markers: MarkerStatus::Off,
            fault: if enabled {
                FaultStatus::NotRequested
            } else if offered {
                FaultStatus::Disabled
            } else {
                FaultStatus::Unsupported
            },
            ..Self::default()
        }
    }

    /// The report of a device opened with it that has nothing to read it
    /// with ([`FaultStatus::Unreadable`]).
    pub(super) fn unreadable(mut self) -> Self {
        if self.enabled {
            self.fault = FaultStatus::Unreadable;
        }
        self
    }

    /// The status before the report is read, for a loss Vulkan may have
    /// `confirmed` (a simulated one is not).
    pub(super) fn at_loss(&self, confirmed: bool) -> Self {
        let mut report = self.clone();
        report.lost = true;
        if self.enabled && self.fault != FaultStatus::Unreadable {
            report.fault = if confirmed { FaultStatus::Pending } else { FaultStatus::Simulated };
        }
        if self.markers == MarkerStatus::Running {
            report.markers = if confirmed {
                MarkerStatus::Pending
            } else {
                MarkerStatus::Simulated
            };
        }
        report
    }

    /// The markers' row, `None` when they were not asked for.
    pub fn pass_text(&self) -> Option<String> {
        pass_text(self.markers, self.pass)
    }

    /// The markers said where the GPU stopped.
    pub fn pass_read(&self) -> bool {
        self.markers.read()
    }

    /// [`Report::pass_text`] where the session's own lines say the card
    /// was lost (as [`Report::text_at_known_loss`]).
    pub fn pass_text_at_known_loss(&self) -> Option<String> {
        if self.markers == MarkerStatus::Running {
            Some("on; not saved at the loss".into())
        } else {
            self.pass_text()
        }
    }

    /// Notes one faulting address of the `kind` (an index of
    /// [`ADDRESS_KINDS`]).
    pub(super) fn note_address_kind(&mut self, kind: usize) {
        self.address_kinds |= 1 << kind.min(ADDRESS_KINDS.len() - 1);
    }

    /// A loss was seen by this report's device.
    pub fn after_loss(&self) -> bool {
        self.lost
            || !matches!(
                self.markers,
                MarkerStatus::Off | MarkerStatus::NotOffered | MarkerStatus::NotOnDevice | MarkerStatus::Running
            )
    }

    /// The row where the session's own lines say the card was lost: a
    /// report still saying no loss is the one saved at the start, its write
    /// at the loss having failed (an open-file limit reached, #2970).
    pub fn text_at_known_loss(&self) -> String {
        if self.fault == FaultStatus::NotRequested {
            "asked for; not saved at the loss".into()
        } else {
            self.text()
        }
    }

    /// The crash report's "Driver fault report" row.
    pub fn text(&self) -> String {
        let kinds: Vec<&str> = ADDRESS_KINDS
            .iter()
            .enumerate()
            .filter(|(i, _)| self.address_kinds & (1 << i) != 0)
            .map(|(_, kind)| *kind)
            .collect();
        let read = || {
            let mut text = format!("{} address{}", self.addresses, if self.addresses == 1 { "" } else { "es" });
            if !kinds.is_empty() {
                text.push_str(&format!(" ({})", kinds.join(", ")));
            }
            text.push_str(&format!(
                ", {} vendor record{}",
                self.vendors,
                if self.vendors == 1 { "" } else { "s" }
            ));
            text
        };
        match self.fault {
            FaultStatus::Unsupported => "not offered by the driver".into(),
            FaultStatus::Disabled => "offered by the driver, not asked for".into(),
            FaultStatus::NotRequested => "asked for; no loss".into(),
            FaultStatus::Unreadable => "asked for; not readable after a loss (no fence for it at device open)".into(),
            FaultStatus::Pending => "asked for; not read yet".into(),
            FaultStatus::Simulated => "not read: the loss was simulated".into(),
            FaultStatus::Unconfirmed => "not read: Vulkan did not confirm the loss".into(),
            FaultStatus::Failed => "the driver's query failed".into(),
            FaultStatus::NoDetail => "read: the driver gave no detail".into(),
            FaultStatus::Collected => format!("read: {}", read()),
            FaultStatus::Truncated => format!("read, cut to the limit: {}", read()),
        }
    }

    /// The report on disk: numbers only, so that the reader rebuilds its
    /// words from the fixed ones here ([`Report::decode_public`]) and a
    /// changed file cannot publish a text of its own.
    /// Without the markers asked for, the line of the version before them.
    pub fn encode_public(&self) -> String {
        let fault = format!(
            "{} {} {} {} {} {} {}",
            u8::from(self.offered),
            u8::from(self.enabled),
            self.fault as u8,
            self.addresses,
            self.vendors,
            self.address_kinds,
            u8::from(self.lost)
        );
        if self.markers == MarkerStatus::Off {
            format!("f1 {fault}\n")
        } else {
            format!("f2 {fault} {} {}\n", self.markers as u8, self.pass)
        }
    }

    /// The report of [`Report::encode_public`], or of a version before the
    /// pass markers (`f1`, without them); `None` for anything else.
    pub fn decode_public(text: &str) -> Option<Self> {
        if text.len() > 128 {
            return None;
        }
        let mut fields = text.split_whitespace();
        let version = fields.next()?;
        let numbers: Vec<u32> = fields.map(str::parse).collect::<Result<_, _>>().ok()?;
        let (fault, markers) = match (version, numbers.as_slice()) {
            ("f1", fault) if fault.len() == 7 => (fault, [0, 0]),
            ("f2", [fault @ .., markers, pass]) if fault.len() == 7 => (fault, [*markers, *pass]),
            _ => return None,
        };
        let [offered, enabled, status, addresses, vendors, kinds, lost] = fault else {
            return None;
        };
        if *offered > 1
            || *enabled > 1
            || *lost > 1
            || *addresses > MAX_ADDRESSES
            || *vendors > MAX_VENDORS
            || *kinds >= 1 << ADDRESS_KINDS.len()
        {
            return None;
        }
        let [markers, pass] = markers;
        let (markers, pass) = markers_of(markers, pass)?;
        Some(Self {
            offered: *offered == 1,
            enabled: *enabled == 1,
            fault: *STATUSES.get(*status as usize)?,
            addresses: *addresses,
            vendors: *vendors,
            address_kinds: *kinds,
            lost: *lost == 1,
            markers,
            pass,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_saved_before_a_known_loss_never_says_no_loss() {
        let mut report = Report::at_start(true, true);
        assert_eq!(report.text(), "asked for; no loss");
        assert_eq!(report.text_at_known_loss(), "asked for; not saved at the loss");
        report.fault = FaultStatus::NoDetail;
        assert_eq!(report.text_at_known_loss(), report.text());
        assert_eq!(Report::at_start(false, false).text_at_known_loss(), "not offered by the driver");
    }

    #[test]
    fn statuses_are_numbered_in_their_order() {
        for (i, status) in STATUSES.iter().enumerate() {
            assert_eq!(*status as usize, i);
        }
    }

    #[test]
    fn the_fault_report_round_trips_and_refuses_text_and_unbounded_counts() {
        let mut report = Report {
            fault: FaultStatus::Collected,
            addresses: 3,
            vendors: 1,
            ..Report::at_start(true, true)
        };
        report.note_address_kind(1);
        report.note_address_kind(3);
        let encoded = report.encode_public();
        assert_eq!(encoded, "f1 1 1 6 3 1 10 0\n");
        assert_eq!(Report::decode_public(&encoded), Some(report.clone()));
        assert_eq!(
            report.text(),
            "read: 3 addresses (write-invalid, instruction pointer), 1 vendor record"
        );
        for bad in [
            "",
            "f1 1 1 6 3 1 10",
            "f1 1 1 6 3 1 10 0 0",
            "v1 1 1 6 3 1 10 0",
            "f1 2 1 6 3 1 10 0",
            "f1 1 1 11 3 1 10 0",
            "f1 1 1 6 1025 1 10 0",
            "f1 1 1 6 3 257 10 0",
            "f1 1 1 6 3 1 32 0",
            "f1 1 1 6 3 1 10 2",
            "f1 1 1 6 3 1 0xdeadbeef 0",
            "f1 1 1 6 3 1 10 private-text",
        ] {
            assert_eq!(Report::decode_public(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_loss_reads_the_report_only_where_it_was_asked_for_and_real() {
        let on = Report::at_start(true, true);
        assert!(!on.after_loss());
        assert_eq!(on.at_loss(true).fault, FaultStatus::Pending);
        assert_eq!(on.at_loss(false).fault, FaultStatus::Simulated);
        assert!(on.at_loss(false).after_loss());
        // offered but not asked for, or not offered: the loss changes nothing
        assert_eq!(Report::at_start(true, false).at_loss(true).fault, FaultStatus::Disabled);
        assert_eq!(Report::at_start(false, false).at_loss(true).fault, FaultStatus::Unsupported);
        assert_eq!(Report::at_start(false, false).text(), "not offered by the driver");
    }

    #[test]
    fn every_loss_is_kept_on_the_report_whatever_its_status() {
        for at_start in [
            Report::at_start(false, false),
            Report::at_start(true, false),
            Report::at_start(true, true),
            Report::at_start(true, true).unreadable(),
        ] {
            assert!(!at_start.after_loss(), "{at_start:?}");
            for confirmed in [true, false] {
                let lost = at_start.at_loss(confirmed);
                assert!(lost.after_loss(), "{lost:?}");
                assert_eq!(Report::decode_public(&lost.encode_public()), Some(lost.clone()));
            }
        }
        // not asked for, lost: the row keeps its words and is still shown
        let lost = Report::at_start(true, false).at_loss(true);
        assert_eq!(lost.encode_public(), "f1 1 0 1 0 0 0 1\n");
        assert_eq!(lost.text_at_known_loss(), "offered by the driver, not asked for");
    }

    #[test]
    fn a_report_with_nothing_to_read_it_says_so_and_never_not_asked_for() {
        let unreadable = Report::at_start(true, true).unreadable();
        assert_eq!(
            unreadable.text(),
            "asked for; not readable after a loss (no fence for it at device open)"
        );
        // the loss keeps the reason: nothing was read, and nothing is pending
        assert_eq!(unreadable.at_loss(true).fault, FaultStatus::Unreadable);
        assert_eq!(unreadable.at_loss(true).text_at_known_loss(), unreadable.text());
        // only a device opened with the report can lack its reader
        assert_eq!(Report::at_start(true, false).unreadable(), Report::at_start(true, false));
    }

    #[test]
    fn marker_statuses_and_passes_keep_their_numbers() {
        for (i, status) in MARKER_STATUSES.iter().enumerate() {
            assert_eq!(*status as usize, i);
        }
        // the tokens group reports: unique, and never renamed
        let tokens: std::collections::HashSet<_> = PASSES.iter().map(|p| p.0).collect();
        assert_eq!(tokens.len(), PASS_COUNT);
        assert_eq!((PASSES[0].0, PASSES[14].0, PASSES[20].0), ("frame-start", "scene-a", "post"));
    }

    #[test]
    fn the_pass_after_the_newest_frame_s_last_marker_is_where_the_gpu_stopped() {
        let mut words = [7u32; PASS_COUNT];
        // frame 8 finished its first five passes, then stopped
        words[..5].fill(8);
        assert_eq!(pass_at_loss(&words, 9), (MarkerStatus::InPass, 5));
        // a pass frame 8 skipped keeps frame 7's value: still the last of 8
        words[3] = 7;
        assert_eq!(pass_at_loss(&words, 9), (MarkerStatus::InPass, 5));
        // frame 8 stopped in its first pass
        let mut words = [7u32; PASS_COUNT];
        assert_eq!(pass_at_loss(&words, 8), (MarkerStatus::BetweenFrames, 0));
        words[0] = 8;
        assert_eq!(pass_at_loss(&words, 8), (MarkerStatus::InPass, 1));
        // nothing finished; a value no frame sent
        assert_eq!(pass_at_loss(&[0; PASS_COUNT], 3), (MarkerStatus::NoPass, 0));
        words[2] = 9;
        assert_eq!(pass_at_loss(&words, 8), (MarkerStatus::Unreadable, 0));
    }

    #[test]
    fn the_pass_row_round_trips_and_older_reports_still_read() {
        let mut report = Report::at_start(true, true);
        assert_eq!(report.pass_text(), None);
        assert_eq!(report.encode_public(), "f1 1 1 9 0 0 0 0\n");
        report.markers = MarkerStatus::Running;
        assert!(!report.after_loss());
        assert_eq!(report.pass_text_at_known_loss().as_deref(), Some("on; not saved at the loss"));
        let lost = report.at_loss(true);
        assert_eq!(lost.markers, MarkerStatus::Pending);
        assert!(lost.after_loss());
        assert_eq!(report.at_loss(false).markers, MarkerStatus::Simulated);
        report.markers = MarkerStatus::InPass;
        report.pass = 14;
        let encoded = report.encode_public();
        assert_eq!(encoded, "f2 1 1 9 0 0 0 0 8 14\n");
        assert_eq!(Report::decode_public(&encoded), Some(report.clone()));
        assert_eq!(
            report.pass_text().as_deref(),
            Some("scene pass A (sky, terrain, objects, far terrain) [scene-a]")
        );
        // markers alone, the fault report not offered
        let mut alone = Report::at_start(false, false);
        alone.markers = MarkerStatus::Pending;
        assert!(alone.after_loss());
        // a report of the version before the markers reads without them
        let old = Report::decode_public("f1 1 1 3 0 0 0 0\n").expect("f1 still reads");
        assert_eq!((old.markers, old.pass_text()), (MarkerStatus::Off, None));
        for bad in [
            "f2 1 1 9 0 0 0 0 8",
            "f2 1 1 9 0 0 0 0 8 14 0",
            "f2 1 1 9 0 0 0 0 11 0",
            "f2 1 1 9 0 0 0 0 8 21",
            "f2 1 1 9 0 0 0 0 9 3",
            "f1 1 1 9 0 0 0 0 8 14",
            "f2 1 1 9 0 0 0 2 8 14",
        ] {
            assert_eq!(Report::decode_public(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_later_loss_keeps_the_first_pass_read_and_refuses_text() {
        let at = |number, markers, pass| LaterLoss { number, markers, pass };
        let pending = |n| at(n, MarkerStatus::Pending, 0);
        // the newest, until one says where the GPU stopped
        assert!(pending(2).replaces(None));
        assert!(pending(3).replaces(Some(&pending(2))));
        assert!(!pending(2).replaces(Some(&pending(3))));
        assert!(at(2, MarkerStatus::Unconfirmed, 0).replaces(Some(&pending(2))));
        // loss 2 read while loss 3 waits, then kept
        let second = at(2, MarkerStatus::InPass, 6);
        assert!(second.replaces(Some(&pending(3))));
        assert!(!at(3, MarkerStatus::InPass, 1).replaces(Some(&second)));
        // a device whose markers were not asked for has nothing to say
        assert_eq!(LaterLoss::of(2, &Report::at_start(true, true)), None);

        assert_eq!(second.text(), "loss 2: the ray-traced passes [ray-traced]");
        assert_eq!(second.encode_public(), "l1 2 8 6\n");
        assert_eq!(LaterLoss::decode_public("l1 2 8 6\n"), Some(second));
        for bad in [
            "",
            "l1 2 8",
            "l1 2 8 6 0",
            "f1 2 8 6",
            "l1 1 8 6",
            "l1 10000 8 6",
            "l1 2 0 0",
            "l1 2 11 0",
            "l1 2 8 21",
            "l1 2 9 3",
            "l1 2 8 ray-traced",
        ] {
            assert_eq!(LaterLoss::decode_public(bad), None, "{bad:?}");
        }
    }
}
