//! Photo-posing consent, asked by our own bridge the way any posing HUD asks
//! it: a standard script dialog (llDialog) shows the resident a Yes / No
//! question, then once they accept how to stop, with a Stop button and
//! `stop` on [`POSE_STOP_CHANNEL`] in nearby chat (`world/bridge/query.lsl`).
//! It works whatever viewer the resident uses, and nothing goes from our
//! viewer to theirs (Second Life's shared experience policy; AGENTS.md, "No
//! data of our own in shared places"). The pose itself is drawn on our
//! screen only (`ik_edit::poser`). A consent holds while both stay in the
//! region: it ends when either leaves, when they stop it, or when we cancel.
//!
//! "Yes, always" outlives the region: the permission is kept on this computer
//! (`saved`) until they stop it or we remove it. Firestorm and Alchemy never
//! pose another resident (FSFloaterPoser::havePermissionToAnimateOtherAvatar
//! says no), so the rules here are Aurora's own:
//! - it can be used only once our bridge confirmed that it holds it again
//!   (`PoseAction::Hold`), so that their Stop is heard from the first second;
//!   a bridge that lost it (restarted, taken off) has [`UNHEARD`] to hold it
//!   again before what it allows ends;
//! - the first time it is used at a meeting, the bridge tells them so, with a
//!   Stop button (`in_use`); a meeting ends after [`MEETING`] apart;
//! - their Stop deletes it for good, posed or not.
//!
//! Whoever accepted may ask who can pose them: `who` on the same channel is
//! heard by the bridge of each poser near them, and each viewer has its own
//! answer with a notice that names it ([`who`]). A poser who is away is not
//! told of, and cannot pose them either: a list of everyone would need data
//! of our own on the grid.
use super::{World, names::NameOptions};
use aurora_net::{
    NetCommand,
    bridge::{
        Endpoint,
        query::{POSE_STOP_CHANNEL, PoseAction, PoseDialog, PoseHold, PoseKind, Query},
    },
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use uuid::Uuid;

const TIMEOUT: Duration = Duration::from_secs(60);
const COOLDOWN: Duration = Duration::from_secs(600);
/// The residents our bridge's script keeps the consent of (`query.lsl`: 64
/// list entries, two for each): it would drop the oldest for one more, whose
/// Stop it would no longer hear.
const KEPT: usize = 32;
/// What waits to be asked of the bridge, at most.
const QUEUE: usize = 128;
/// Apart for longer than this, two residents meet again: the next use of a
/// saved permission is told to its owner anew. A teleport together, or a walk
/// out of sight, is the same meeting.
const MEETING: Duration = Duration::from_secs(600);
/// Before a consent our bridge did not take is handed to it again.
const HOLD_RETRY: Duration = Duration::from_secs(5);
/// What a saved permission allows goes on this long while our bridge does not
/// hold it: the time its script takes to restart.
const UNHEARD: Duration = Duration::from_secs(30);
/// A query with no reply this late never has one: far past the HTTP timeout.
const BUSY: Duration = Duration::from_secs(120);
/// A resident who types `who` again sooner than this has their answer.
const WHO_PAUSE: Duration = Duration::from_secs(5);
/// Our name in that answer, in bytes: a longer one is given as the user name
/// alone, 63 bytes at most.
const NAME_BYTES: usize = 128;
/// How far nearby chat carries, and so `stop` and `who` typed there.
pub const CHAT_RANGE: f32 = 20.0;
/// The consents handed to the bridge at once: its script answers one query
/// after the other.
const HOLDS: usize = 4;

pub mod given;
pub mod saved;
#[derive(Clone, Copy)]
pub struct Request {
    pub id: Uuid,
    pub peer: Uuid,
    pub at: Instant,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ask,
    Pending,
    Accepted,
    /// They answered "Yes, always", now or at an earlier meeting.
    Always,
    /// The same, not to be used now: our bridge has not confirmed that it
    /// would hear their Stop.
    AlwaysWaiting,
    Refused,
    NoAnswer,
}
impl Status {
    /// They accepted, and may be posed once near enough.
    pub fn ready(self) -> bool {
        matches!(self, Self::Accepted | Self::Always)
    }
}
/// What our bridge is told to do: show a resident the dialog, tell them that
/// their saved permission is in use, or that we may pose them when they ask
/// who does, or forget what it asked them (cancelled, timed out, ended).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Out {
    Ask { request: Uuid, peer: Uuid },
    Tell { request: Uuid, peer: Uuid },
    Who { request: Uuid, peer: Uuid },
    Forget { request: Uuid, peer: Uuid },
}
impl Out {
    fn peer(self) -> Uuid {
        match self {
            Self::Ask { peer, .. } | Self::Tell { peer, .. } | Self::Who { peer, .. } | Self::Forget { peer, .. } => peer,
        }
    }
}
/// A consent in force in this region.
#[derive(Clone, Copy)]
struct Grant {
    /// The request it answers, as our bridge knows it.
    id: Uuid,
    /// "Yes, always".
    always: bool,
    /// It served since they came: its end is worth a notice.
    used: bool,
    /// A saved permission our bridge does not hold, and since when.
    unheard: Option<Instant>,
}
/// A bridge query without a reply yet.
struct Busy {
    /// The resident it is about.
    peer: Uuid,
    at: Instant,
    /// The request it has the bridge forget.
    forgets: Option<Uuid>,
    /// It has the bridge show a dialog.
    dialog: bool,
}
/// A consent handed to our bridge, until it answers.
#[derive(Clone, Copy)]
struct Holding {
    peer: Uuid,
    id: Uuid,
    /// It carries the notice of its use.
    tells: bool,
}
#[derive(Default)]
pub struct State {
    agent: Uuid,
    region: Option<u64>,
    outgoing: HashMap<Uuid, Request>,
    accepted: HashMap<Uuid, Grant>,
    refused: HashMap<Uuid, (Instant, bool)>,
    out: VecDeque<Out>,
    /// Who answered "Yes, always", on this account.
    pub saved: saved::Permissions,
    /// The session of our bridge's script the consents below are held in (its
    /// token): another one has forgotten them.
    bridge: Option<Uuid>,
    held: HashSet<Uuid>,
    /// By the id of the bridge query.
    holding: HashMap<Uuid, Holding>,
    /// The bridge queries without a reply yet, by their id. It is asked one
    /// thing at a time about a resident: each query is an HTTP request of its
    /// own, and a consent handed to it that arrived after its end would be
    /// held for good.
    busy: HashMap<Uuid, Busy>,
    /// Who the bridge is not asked anything about again before then.
    retry: HashMap<Uuid, Instant>,
    /// Who knows that their saved permission serves at this meeting, and when
    /// they were last here.
    told: HashMap<Uuid, Instant>,
    /// Who asked who may pose them, and when.
    who: HashMap<Uuid, Instant>,
    pub notice: Option<&'static str>,
}
#[cfg(test)]
mod tests;
pub fn present(world: &World, peer: Uuid) -> bool {
    let Some(own_index) = world.objects.index_of_uuid(&world.agent_id) else {
        return false;
    };
    let Some(other_index) = world.objects.index_of_uuid(&peer) else {
        return false;
    };
    let Some(own) = world.objects.get(own_index) else {
        return false;
    };
    let Some(other) = world.objects.get(other_index) else {
        return false;
    };
    peer != world.agent_id
        && other.is_avatar()
        && other.key.region == own.key.region
        && Some(other.key.region) == world.main_region
        && !world.mutes.is_muted_id(&peer)
}
pub fn distance(world: &World, peer: Uuid) -> Option<f32> {
    let own = world.objects.index_of_uuid(&world.agent_id)?;
    let other = world.objects.index_of_uuid(&peer)?;
    let now = Instant::now();
    let a = crate::scene::Scene::object_transform(world, own, now, 0)?;
    let b = crate::scene::Scene::object_transform(world, other, now, 0)?;
    Some(a.0.distance(b.0))
}
pub fn nearby(world: &World, peer: Uuid) -> bool {
    present(world, peer) && distance(world, peer).is_some_and(|d| d <= 50.0)
}
pub fn name(world: &World, peer: Uuid) -> String {
    world
        .social
        .avatar_names
        .complete(&peer)
        .or_else(|| world.person_name(&peer))
        .unwrap_or_else(|| aurora_i18n::tr!("poser-resident").to_string())
}
/// The dialog's texts, in our language: the resident reads what we wrote.
pub fn dialog() -> PoseDialog {
    use aurora_i18n::tr;
    let channel = POSE_STOP_CHANNEL.to_string();
    let always = tr!("poser-consent-dialog-always").to_string();
    PoseDialog {
        question: tr!(
            "poser-consent-dialog-ask",
            channel = channel.clone(),
            always = always.clone(),
            meters = CHAT_RANGE as i32
        )
        .to_string(),
        yes: tr!("poser-consent-dialog-yes").to_string(),
        always,
        no: tr!("poser-consent-dialog-no").to_string(),
        granted: tr!("poser-consent-dialog-granted", channel = channel.clone()).to_string(),
        always_granted: tr!("poser-consent-dialog-always-granted", channel = channel, meters = CHAT_RANGE as i32).to_string(),
        stop: tr!("poser-consent-dialog-stop").to_string(),
        stopped: tr!("poser-consent-dialog-stopped").to_string(),
    }
    .clipped()
}
/// Our own name as anyone reads it: the display name and the user name,
/// whatever this viewer shows and whatever we call ourselves in it (hence the
/// name without its alias: it is for the resident's screen, not ours).
fn own_name(world: &World) -> String {
    let full = match world.social.avatar_names.raw(&world.agent_id) {
        Some(n) => {
            let full = n.complete(&NameOptions {
                legacy_format: false,
                ..Default::default()
            });
            if full.len() > NAME_BYTES { n.user_name() } else { full }
        }
        None => world.own_name(),
    };
    if full.is_empty() || full.len() > NAME_BYTES {
        aurora_i18n::tr!("poser-resident").to_string()
    } else {
        full
    }
}
/// The notice that a saved permission is in use.
fn again() -> String {
    let channel = POSE_STOP_CHANNEL.to_string();
    aurora_i18n::tr!("poser-consent-dialog-again", channel = channel, meters = CHAT_RANGE as i32).to_string()
}
/// The answer to a resident who asks who may pose them: we do, until one of
/// us leaves the region or, after "Yes, always", at every meeting.
fn who(name: String, always: bool) -> String {
    use aurora_i18n::tr;
    let channel = POSE_STOP_CHANNEL.to_string();
    if always {
        let answer = tr!("poser-consent-dialog-always").to_string();
        tr!("poser-consent-dialog-who-always", name = name, always = answer, channel = channel).to_string()
    } else {
        tr!("poser-consent-dialog-who", name = name, channel = channel).to_string()
    }
}
/// The texts of a consent our bridge holds again, with what it tells the
/// resident (empty: nothing).
fn hold(notice: String) -> PoseHold {
    use aurora_i18n::tr;
    PoseHold {
        notice,
        stop: tr!("poser-consent-dialog-stop").to_string(),
        stopped: tr!("poser-consent-dialog-stopped").to_string(),
    }
    .clipped()
}
impl State {
    pub fn sync(&mut self, world: &World, now: Instant) {
        // a region change ends every consent; the bridge forgets them too
        // (the saved ones are handed to it again in the new region)
        if self.agent != world.agent_id || self.region != world.main_region || world.teleporting {
            let told = if self.agent == world.agent_id {
                std::mem::take(&mut self.told)
            } else {
                HashMap::new()
            };
            *self = Self {
                agent: world.agent_id,
                region: world.main_region,
                saved: std::mem::take(&mut self.saved),
                told,
                ..Default::default()
            };
        }
        let departed: Vec<_> = self
            .accepted
            .iter()
            .filter(|(p, _)| !present(world, **p))
            .map(|(p, grant)| (*p, *grant))
            .collect();
        for (p, grant) in departed {
            self.cancel(p);
            // a saved permission that did not serve ends nothing they see
            if grant.used || !grant.always {
                self.notice = Some("poser-consent-ended");
            }
        }
        self.told.retain(|p, seen| {
            if present(world, *p) {
                *seen = now;
            }
            now.duration_since(*seen) < MEETING
        });
        self.who.retain(|_, at| now.duration_since(*at) < WHO_PAUSE);
        let expired: Vec<_> = self
            .outgoing
            .values()
            .filter(|r| now.duration_since(r.at) >= TIMEOUT || !nearby(world, r.peer))
            .copied()
            .collect();
        for r in expired {
            self.cancel(r.peer);
            self.refused.insert(r.peer, (now, true));
        }
        self.refused.retain(|_, (at, _)| now.duration_since(*at) < COOLDOWN);
    }
    fn send(&mut self, out: Out) {
        if self.out.len() < QUEUE {
            self.out.push_back(out);
        }
    }
    pub fn request(&mut self, world: &World, peer: Uuid, now: Instant) -> bool {
        if !nearby(world, peer)
            || self.crowd() >= KEPT
            || self.status(peer) != Status::Ask && self.status(peer) != Status::NoAnswer
            || self.refused.contains_key(&peer)
        {
            return false;
        }
        let request = Request {
            id: Uuid::new_v4(),
            peer,
            at: now,
        };
        self.outgoing.insert(peer, request);
        self.send(Out::Ask { request: request.id, peer });
        true
    }
    /// How many residents our bridge's script may keep a request or a consent
    /// of: those it was told of, or is about to be, and those it has not
    /// confirmed that it forgot.
    fn crowd(&self) -> usize {
        let asked = self.accepted.keys().chain(self.outgoing.keys()).copied();
        let on_their_way = self.busy.values().map(|busy| busy.peer);
        let queued = self.out.iter().map(|out| out.peer());
        asked.chain(on_their_way).chain(queued).collect::<HashSet<_>>().len()
    }
    pub fn status(&self, peer: Uuid) -> Status {
        if let Some(grant) = self.accepted.get(&peer) {
            match (grant.always, grant.unheard) {
                (false, _) => Status::Accepted,
                (true, None) => Status::Always,
                (true, Some(_)) => Status::AlwaysWaiting,
            }
        } else if self.outgoing.contains_key(&peer) {
            Status::Pending
        } else if self.saved.contains(peer) {
            Status::AlwaysWaiting
        } else if let Some((_, timeout)) = self.refused.get(&peer) {
            if *timeout { Status::NoAnswer } else { Status::Refused }
        } else {
            Status::Ask
        }
    }
    /// The avatars whose owners accepted our request, nearby or not
    /// (`can_pose` says whether one may be posed now).
    pub fn accepted_peers(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.accepted.keys().copied()
    }
    pub fn can_pose(&self, world: &World, peer: Uuid) -> bool {
        self.accepted.contains_key(&peer) && nearby(world, peer)
    }
    /// The same for something new. What is `on` already goes on for
    /// [`UNHEARD`] while our bridge restarts, but nothing starts then: their
    /// Stop would not be heard.
    pub fn can_serve(&self, world: &World, peer: Uuid, on: bool) -> bool {
        self.can_pose(world, peer) && (on || self.status(peer).ready())
    }
    pub fn cancel(&mut self, peer: Uuid) {
        if let Some(r) = self.outgoing.remove(&peer) {
            // an ask not sent yet is simply dropped
            let queued = self.out.len();
            self.out.retain(|o| *o != Out::Ask { request: r.id, peer });
            if self.out.len() == queued {
                self.send(Out::Forget { request: r.id, peer });
            }
        }
        let granted = self.accepted.remove(&peer).map(|grant| grant.id);
        // handed to the bridge, not confirmed yet
        let on_its_way = self.holding.values().find(|h| h.peer == peer).map(|h| h.id);
        self.holding.retain(|_, h| h.peer != peer);
        self.held.remove(&peer);
        self.retry.remove(&peer);
        self.out
            .retain(|o| !matches!(o, Out::Tell { peer: told, .. } | Out::Who { peer: told, .. } if *told == peer));
        if let Some(id) = granted.or(on_its_way) {
            self.send(Out::Forget { request: id, peer });
        }
    }
    /// The saved permission of `peer` removed by us, and what it allowed
    /// now ended.
    pub fn forget_always(&mut self, peer: Uuid) {
        if self.saved.remove(peer) {
            log::info!("poser: a saved posing permission was removed");
        }
        self.told.remove(&peer);
        self.cancel(peer);
    }
    /// The residents posed or turned to the camera now: those whose saved
    /// permission serves for the first time at this meeting are told.
    pub fn in_use(&mut self, peers: impl IntoIterator<Item = Uuid>, now: Instant) {
        for peer in peers {
            let Some(grant) = self.accepted.get_mut(&peer) else { continue };
            grant.used = true;
            let (id, always) = (grant.id, grant.always);
            let ready = self.retry.get(&peer).is_none_or(|at| now >= *at);
            if always && ready && self.told.insert(peer, now).is_none() {
                self.send(Out::Tell { request: id, peer });
            }
        }
    }
    /// Called only after the worn bridge root and its owner/region were
    /// checked: `peer` is the avatar who answered our bridge's dialog.
    pub fn receive(&mut self, world: &World, text: &str, now: Instant) {
        if text.len() > 160 {
            return;
        }
        let Some(body) = text.strip_prefix("<auroraPose>").and_then(|s| s.strip_suffix("</auroraPose>")) else {
            return;
        };
        let fields: Vec<_> = body.split('|').collect();
        if fields.len() != 3 {
            return;
        }
        let (Ok(id), Some(kind), Ok(peer)) = (Uuid::parse_str(fields[0]), PoseKind::parse(fields[1]), Uuid::parse_str(fields[2])) else {
            return;
        };
        if id.is_nil() {
            return;
        }
        match kind {
            PoseKind::Accept | PoseKind::Always | PoseKind::Refuse => {
                if !present(world, peer) {
                    return;
                }
                let Some(r) = self
                    .outgoing
                    .get(&peer)
                    .filter(|r| r.id == id && now.duration_since(r.at) < TIMEOUT)
                    .copied()
                else {
                    return;
                };
                self.outgoing.remove(&peer);
                if kind == PoseKind::Refuse {
                    self.refused.insert(peer, (now, false));
                    return;
                }
                let always = kind == PoseKind::Always;
                self.accepted.insert(
                    peer,
                    Grant {
                        id: r.id,
                        always,
                        used: false,
                        unheard: None,
                    },
                );
                // the bridge holds what it just heard, and told them how to
                // stop it
                self.held.insert(peer);
                if always {
                    self.told.insert(peer, now);
                    self.saved.add(saved::Person {
                        id: peer,
                        name: name(world, peer),
                        since: chrono::Utc::now().timestamp(),
                    });
                }
            }
            PoseKind::Withdraw => {
                // Only the resident's own Stop gets here. It ends a saved
                // permission whichever request it was held for, and wherever
                // they stand: when in doubt, they are asked again.
                let saved = self.saved.remove(peer);
                if saved || self.accepted.get(&peer).is_some_and(|grant| grant.id == id) {
                    self.accepted.remove(&peer);
                    self.held.remove(&peer);
                    // a consent on its way crossed their Stop (they typed
                    // `who`, then `stop`): the bridge must not keep it
                    let on_its_way = self.holding.values().find(|h| h.peer == peer).map(|h| h.id);
                    self.holding.retain(|_, h| h.peer != peer);
                    if let Some(id) = on_its_way {
                        self.send(Out::Forget { request: id, peer });
                    }
                    self.told.remove(&peer);
                    self.notice = Some("poser-consent-ended");
                }
            }
            PoseKind::Who => {
                // The bridge hears whoever's consent it holds.
                let held = self.accepted.get(&peer).is_some_and(|grant| grant.id == id);
                if held && self.who.get(&peer).is_none_or(|at| now.duration_since(*at) >= WHO_PAUSE) {
                    self.who.insert(peer, now);
                    self.send(Out::Who { request: id, peer });
                }
            }
        }
    }
    /// The saved permissions our bridge does not hold, now that we know
    /// whether it is there (`listening`): not usable, and what they allow
    /// ends after [`UNHEARD`]. A plain Yes goes on, as it was given: for as
    /// long as both are here.
    fn end_unheard(&mut self, listening: bool, now: Instant) {
        let mut ended = Vec::new();
        for (peer, grant) in &mut self.accepted {
            if !grant.always || (listening && self.held.contains(peer)) {
                grant.unheard = None;
            } else if now.duration_since(*grant.unheard.get_or_insert(now)) >= UNHEARD {
                ended.push((*peer, grant.used));
            }
        }
        for (peer, used) in ended {
            log::info!("poser: a saved posing permission ended, the bridge does not hold it");
            self.cancel(peer);
            if used {
                self.notice = Some("poser-consent-ended");
            }
        }
    }
    /// The consents our bridge should hold and does not: any its script
    /// forgot (it was reset, or the bridge worn again), then the saved ones
    /// of the residents in this region, while it has room. As (resident,
    /// request).
    fn missing(&self, world: &World, now: Instant) -> Vec<(Uuid, Uuid)> {
        let handed: HashSet<Uuid> = self.holding.values().map(|h| h.peer).collect();
        let wanted = |peer: &Uuid| {
            !self.held.contains(peer)
                && !handed.contains(peer)
                && !self.is_busy(*peer)
                && !self.outgoing.contains_key(peer)
                && self.retry.get(peer).is_none_or(|at| now >= *at)
                && present(world, *peer)
        };
        let lost = self
            .accepted
            .iter()
            .filter(|(peer, _)| wanted(peer))
            .map(|(peer, grant)| (*peer, grant.id));
        let saved = self
            .saved
            .people()
            .iter()
            .filter(|p| !self.accepted.contains_key(&p.id) && wanted(&p.id))
            .take(KEPT.saturating_sub(self.crowd()))
            .map(|p| (p.id, Uuid::new_v4()));
        lost.chain(saved).take(HOLDS.saturating_sub(handed.len())).collect()
    }
    fn is_busy(&self, peer: Uuid) -> bool {
        self.busy.values().any(|busy| busy.peer == peer)
    }
    /// What our bridge is asked to do now; its answers come back through
    /// [`Self::reply`].
    pub fn commands(&mut self, world: &World, endpoint: Option<Endpoint>, now: Instant) -> Vec<NetCommand> {
        if let Some(endpoint) = &endpoint
            && self.bridge != Some(endpoint.token)
        {
            self.bridge = Some(endpoint.token);
            self.held.clear();
            self.holding.clear();
            self.busy.clear();
            self.retry.clear();
        }
        self.end_unheard(endpoint.is_some(), now);
        let Some(endpoint) = endpoint else { return Vec::new() };
        self.busy.retain(|_, busy| now.duration_since(busy.at) < BUSY);
        let mut commands = Vec::new();
        let mut query = |busy: &mut HashMap<Uuid, Busy>, request, target, action: PoseAction| {
            let id = Uuid::new_v4();
            let asked = Busy {
                peer: target,
                at: now,
                forgets: matches!(action, PoseAction::Forget).then_some(request),
                dialog: match &action {
                    PoseAction::Ask(_) => true,
                    PoseAction::Hold(hold) => !hold.notice.is_empty(),
                    PoseAction::Forget => false,
                },
            };
            busy.insert(id, asked);
            commands.push(NetCommand::BridgeQuery {
                request: id,
                endpoint: endpoint.clone(),
                query: Query::Pose { request, target, action },
            });
            id
        };
        for out in std::mem::take(&mut self.out) {
            let paused = self.retry.get(&out.peer()).is_some_and(|at| now < *at);
            // One dialog at a time, until the bridge replies (never until the
            // resident answers): llDialog sleeps its script for 1 s, and a
            // query with no reply after 3 s fails (`bridge::query::send`). The
            // last notices of a burst would be shown, taken for lost, then
            // shown again to the same residents. A question waits its turn
            // too: it delays the notices behind it as much.
            let waits = !matches!(out, Out::Forget { .. }) && self.busy.values().any(|busy| busy.dialog);
            if paused || waits || self.is_busy(out.peer()) {
                self.out.push_back(out);
                continue;
            }
            match out {
                Out::Ask { request, peer } => {
                    query(&mut self.busy, request, peer, PoseAction::Ask(Box::new(dialog())));
                }
                Out::Forget { request, peer } => {
                    query(&mut self.busy, request, peer, PoseAction::Forget);
                }
                Out::Tell { request, peer } => {
                    if !self.accepted.contains_key(&peer) {
                        continue;
                    }
                    let sent = query(&mut self.busy, request, peer, PoseAction::Hold(hold(again())));
                    let tells = Holding {
                        peer,
                        id: request,
                        tells: true,
                    };
                    self.holding.insert(sent, tells);
                }
                Out::Who { request, peer } => {
                    let Some(grant) = self.accepted.get(&peer) else { continue };
                    let notice = who(own_name(world), grant.always);
                    let sent = query(&mut self.busy, request, peer, PoseAction::Hold(hold(notice)));
                    let answers = Holding {
                        peer,
                        id: request,
                        tells: false,
                    };
                    self.holding.insert(sent, answers);
                }
            }
        }
        for (peer, id) in self.missing(world, now) {
            let sent = query(&mut self.busy, id, peer, PoseAction::Hold(hold(String::new())));
            self.holding.insert(sent, Holding { peer, id, tells: false });
        }
        commands
    }
    /// Our bridge answered the query `request`: false when it is not one of
    /// the consents handed to it. From here on it hears the resident's Stop,
    /// so their saved permission can serve.
    pub fn reply(&mut self, request: Uuid, taken: bool, now: Instant) -> bool {
        // a resident it did not hear that it should forget: said again, before
        // anything newer about them
        if let Some(Busy {
            peer,
            forgets: Some(request),
            ..
        }) = self.busy.remove(&request)
            && !taken
        {
            self.retry.insert(peer, now + HOLD_RETRY);
            self.out.push_front(Out::Forget { request, peer });
        }
        let Some(Holding { peer, id, tells }) = self.holding.remove(&request) else {
            return false;
        };
        if !taken {
            self.held.remove(&peer);
            self.retry.insert(peer, now + HOLD_RETRY);
            if tells {
                // told again, no sooner than the retry
                self.told.remove(&peer);
            }
            return true;
        }
        self.held.insert(peer);
        if !self.accepted.contains_key(&peer) && self.saved.contains(peer) {
            self.accepted.insert(
                peer,
                Grant {
                    id,
                    always: true,
                    used: false,
                    unheard: None,
                },
            );
        }
        true
    }
    /// Offline fixture only; callers gate this on the application's demo mode.
    /// The compact demo's stand-in for the peer: a request to `peer` older
    /// than `after` is accepted, as her answer to the dialog would be.
    pub fn demo_accept(&mut self, world: &World, peer: Uuid, after: Duration) {
        let now = Instant::now();
        if let Some(r) = self.outgoing.get(&peer).filter(|r| now.duration_since(r.at) >= after) {
            let id = r.id;
            self.receive(world, &format!("<auroraPose>{id}|accept|{peer}</auroraPose>"), now);
        }
    }
    /// The demo's stand-in for the worn bridge: it takes every consent handed
    /// to it. The notices it would show are returned.
    pub fn demo_bridge(&mut self, world: &World, now: Instant) -> Vec<(Uuid, String)> {
        let endpoint = Endpoint {
            url: String::new(),
            token: Uuid::from_u128(0x727),
        };
        let mut notices = Vec::new();
        for command in self.commands(world, Some(endpoint), now) {
            let NetCommand::BridgeQuery {
                request,
                query: Query::Pose { target, action, .. },
                ..
            } = command
            else {
                continue;
            };
            if let PoseAction::Hold(hold) = action
                && !hold.notice.is_empty()
            {
                notices.push((target, hold.notice));
            }
            self.reply(request, true, now);
        }
        notices
    }
    pub fn demo(&mut self, world: &World, peer: Uuid, mode: &str, frame: u64) {
        let now = Instant::now();
        // consent-reply: nothing asked by itself; whoever the user asks
        // accepts two seconds later, as a resident would
        if mode == "consent-reply" {
            let due: Vec<Request> = self
                .outgoing
                .values()
                .filter(|r| now.duration_since(r.at) >= Duration::from_secs(2))
                .copied()
                .collect();
            for r in due {
                self.receive(world, &format!("<auroraPose>{}|accept|{}</auroraPose>", r.id, r.peer), now);
            }
            return;
        }
        // consent-saved: she said "Yes, always" at an earlier meeting;
        // consent-given: she is the one who asks
        if frame == 450 && !matches!(mode, "consent-saved" | "consent-given") {
            self.request(world, peer, now);
        }
        if frame == 480 {
            if mode == "consent-timeout" {
                if let Some(r) = self.outgoing.get_mut(&peer) {
                    r.at = now - TIMEOUT - Duration::from_secs(1);
                }
                self.sync(world, now);
            } else if let Some(r) = self.outgoing.get(&peer) {
                let id = r.id;
                let kind = match mode {
                    "consent-refuse" => "refuse",
                    "consent-always" => "always",
                    _ => "accept",
                };
                self.receive(world, &format!("<auroraPose>{id}|{kind}|{peer}</auroraPose>"), now);
            }
        }
        // consent-withdraw: she presses Stop, or types stop in nearby chat;
        // consent-always: she types who there
        if frame == 560
            && let Some(id) = self.accepted.get(&peer).map(|grant| grant.id)
            && let Some(kind) = match mode {
                "consent-withdraw" => Some("withdraw"),
                "consent-always" => Some("who"),
                _ => None,
            }
        {
            self.receive(world, &format!("<auroraPose>{id}|{kind}|{peer}</auroraPose>"), now);
        }
    }
}
