// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] llmessage/llcircuit.cpp, llmessage/llcircuit.h,
//   newview/llstartup.cpp, newview/llstartup.h, llmessage/message.cpp,
//   llmessage/message.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llmessage/llcircuit.cpp, llmessage/llcircuit.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llappviewer.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Reliable UDP circuit bookkeeping (port of the essentials of
//! `llmessage/llcircuit.cpp`, originally LGPL 2.1): sequence numbers,
//! resends, acks, dedupe.

use crate::circuit_socket::DatagramOut;
use crate::local_bakes::{Destination, Dispatch};
use crate::packet_loss::PacketLoss;
use crate::stats::NetStats;
use aurora_msg::packet::{PacketFlags, build_raw};
use aurora_msg::{Msg, Writer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Resends of an ordinary reliable packet before it is given up.
/// `LL_DEFAULT_RELIABLE_RETRIES` (indra/llmessage/message.h): three resends,
/// then one more wait (`LLCircuitData::resendUnackedPackets`).
const MAX_RESENDS: u8 = 3;
const DEDUPE_WINDOW: usize = 2048;
const ACK_FLUSH_INTERVAL: Duration = Duration::from_millis(100);
/// `mHeartbeatInterval` of `LLCircuitData`: the time between two pings, the
/// session's `PING_INTERVAL` (5 s, as `LLStartUp` sets it, llstartup.cpp).
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);

/// `LL_AVERAGED_PING_MAX` (indra/llmessage/llcircuit.h).
const PING_MAX: Duration = Duration::from_secs(2);
/// `LL_AVERAGED_PING_MIN`.
const PING_MIN: Duration = Duration::from_millis(100);
/// `INITIAL_PING_VALUE_MSEC`: the averaged ping of a new circuit.
const INITIAL_PING: Duration = Duration::from_secs(1);

/// Wait before an ordinary reliable packet is resent, from the averaged ping
/// known when it is sent or resent (`Circuit::ping_delay_averaged_at`).
///
/// `LLMessageSystem::sendReliable` (indra/llmessage/message.cpp) and
/// `LLCircuitData::resendUnackedPackets` (llcircuit.cpp) use
/// `max(LL_MINIMUM_RELIABLE_TIMEOUT_SECONDS, LL_RELIABLE_TIMEOUT_FACTOR *
/// getPingDelayAveraged())`: at least 1 s, five times the averaged ping
/// (at most 2 s, so 10 s at most). A new circuit (1 s) waits 5 s; after a
/// reply the average is at least 1.6 s (`Circuit::set_ping_delay`), so
/// 8 s or more; with a ping unanswered it is 2 s, so 10 s.
fn reliable_timeout(ping_delay_averaged: Duration) -> Duration {
    /// `LL_MINIMUM_RELIABLE_TIMEOUT_SECONDS`.
    const MINIMUM: Duration = Duration::from_secs(1);
    (ping_delay_averaged.min(PING_MAX) * 5).max(MINIMUM)
}

/// Resend policy of a reliable packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resend {
    /// Fixed resend timeout; `None` derives it from the ping time.
    pub timeout: Option<Duration>,
    /// Resends before the packet is given up on.
    pub max_retries: u8,
}

impl Resend {
    pub const DEFAULT: Resend = Resend {
        timeout: None,
        max_retries: MAX_RESENDS,
    };
    /// The login UseCircuitCode (llstartup.cpp STATE_WORLD_INIT: sendReliable
    /// with UseCircuitCodeMaxRetries = 3 and UseCircuitCodeTimeout = 5 s).
    pub const LOGIN_USE_CIRCUIT_CODE: Resend = Resend {
        timeout: Some(Duration::from_secs(5)),
        max_retries: 3,
    };
}

/// Kept on the packet so removing the circuit or exhausting its retries
/// closes the channel without confusing either case with an acknowledgment.
struct OfferReceipt {
    sender: crossbeam_channel::Sender<crate::InventoryOfferStatus>,
    transmitted: bool,
}

impl OfferReceipt {
    fn transmitted(&mut self) {
        if !self.transmitted {
            self.transmitted = true;
            let _ = self.sender.try_send(crate::InventoryOfferStatus::Transmitted);
        }
    }
}

/// Cache queries and appearances are revocable until the first socket
/// write succeeds. Only an appearance needs to report that write.
struct BakeReceipt {
    permit: std::sync::Arc<crate::local_bakes::Permit>,
    dispatched: Option<crossbeam_channel::Sender<Dispatch>>,
}

impl BakeReceipt {
    fn finish(&mut self, status: Dispatch) {
        if let Some(sender) = self.dispatched.take() {
            let _ = sender.try_send(status);
        }
    }
}

impl Drop for BakeReceipt {
    fn drop(&mut self) {
        // Expiry, circuit removal or an ACK before any successful write.
        self.finish(Dispatch::Unsent);
    }
}

enum Receipt {
    Offer(OfferReceipt),
    Bake(BakeReceipt),
}

impl Receipt {
    /// False means the bake was cancelled before this attempt. A socket
    /// error keeps the receipt for the next reliable send.
    fn attempt(receipt: &mut Option<Self>, send: impl FnOnce() -> bool) -> bool {
        let sent = if let Some(Self::Bake(bake)) = receipt {
            let Some(sent) = bake.permit.write(send) else {
                bake.finish(Dispatch::Stale);
                return false;
            };
            sent
        } else {
            send()
        };
        if !sent {
            return true;
        }
        match receipt {
            Some(Self::Offer(offer)) => offer.transmitted(),
            Some(Self::Bake(bake)) => {
                bake.finish(Dispatch::Sent);
                // Only inventory offers still need a receipt for the ACK.
                *receipt = None;
            }
            None => {}
        }
        true
    }
}

struct Unacked {
    payload: Vec<u8>,
    zerocoded: bool,
    sent: Instant,
    /// Wait after `sent` before the next resend, fixed when the packet is
    /// sent and at each resend from the ping known then, as the Legacy
    /// Viewer's `mExpirationTime` (message.cpp, llcircuit.cpp).
    wait: Duration,
    retries: u8,
    policy: Resend,
    receipt: Option<Receipt>,
}

pub struct Circuit {
    pub addr: SocketAddr,
    next_seq: u32,
    unacked: HashMap<u32, Unacked>,
    pending_acks: Vec<u32>,
    /// `mAckCreationTime` (llcircuit.cpp): when the first ack still waiting
    /// was collected, cleared once the acks go out in a PacketAck (acks
    /// carried on an outgoing packet leave it as it is, as in the Second
    /// Life viewer). Read by the last pass, [`Circuit::flush_collected_acks`].
    acks_since: Option<Instant>,
    last_ack_flush: Instant,
    recent: VecDeque<u32>,
    recent_set: HashSet<u32>,
    pub last_recv: Instant,
    /// Smoothed round trip of the answered pings, for the statistics and
    /// the packet-loss grace; not the Legacy average below.
    pub rtt: Duration,
    /// `mPingDelayAveraged` (llcircuit.cpp): fast attack, slow decay, between
    /// 100 ms and 2 s (`Circuit::set_ping_delay`). It sets the resend wait.
    ping_delay_averaged: Duration,
    /// `mLastPingID`: the id of the latest ping sent.
    ping_id: u8,
    /// When the latest ping went out, until it is answered: the round trip
    /// measured for `rtt`.
    ping_sent: Option<Instant>,
    /// Oldest ping still unanswered: new pings must not shorten the loss
    /// grace during a stall (getPingInTransitTime, llcircuit.cpp).
    ping_wait_started: Option<Instant>,
    /// `mPingsInTransit`: pings sent after the last answered one
    /// (`pingTimerStart` adds one, `pingTimerStop` sets it to how many
    /// were sent after the ping it answers).
    pings_in_transit: u32,
    /// `mPingTime`: when the latest ping went out.
    last_ping_at: Option<Instant>,
    buf: Vec<u8>,
    /// Reliable packets given up on since the last `take_dropped`.
    dropped: Vec<u32>,
    packet_loss: PacketLoss,
}

impl Circuit {
    /// Acks waiting to go out (tests).
    #[cfg(test)]
    pub fn pending_ack_count(&self) -> usize {
        self.pending_acks.len()
    }

    pub fn new(addr: SocketAddr) -> Self {
        Self {
            addr,
            next_seq: 1,
            unacked: HashMap::new(),
            pending_acks: Vec::new(),
            acks_since: None,
            last_ack_flush: Instant::now(),
            recent: VecDeque::with_capacity(DEDUPE_WINDOW),
            recent_set: HashSet::with_capacity(DEDUPE_WINDOW),
            last_recv: Instant::now(),
            rtt: Duration::from_millis(300),
            ping_delay_averaged: INITIAL_PING,
            ping_id: 0,
            ping_sent: None,
            ping_wait_started: None,
            pings_in_transit: 0,
            last_ping_at: None,
            buf: Vec::with_capacity(1500),
            dropped: Vec::new(),
            packet_loss: PacketLoss::default(),
        }
    }

    /// Record provisional holes and recoveries; only the circuit tick
    /// confirms losses after the ping-dependent grace period.
    pub fn note_sequence(&mut self, seq: u32, resent: bool, stats: &NetStats) {
        let (gaps, late) = self.packet_loss.receive(seq, resent, Instant::now());
        if gaps > 0 {
            stats.seq_gaps.fetch_add(gaps, Ordering::Relaxed);
        }
        if late > 0 {
            stats.seq_late.fetch_add(late, Ordering::Relaxed);
        }
    }

    fn raw_send(sock: &impl DatagramOut, stats: &NetStats, buf: &[u8], addr: SocketAddr) -> bool {
        match sock.try_send_to(buf, addr) {
            Ok(n) => {
                stats.packets_out.fetch_add(1, Ordering::Relaxed);
                stats.bytes_out.fetch_add(n as u64, Ordering::Relaxed);
                true
            }
            Err(e) => {
                log::trace!("udp send to {addr} failed: {e}");
                stats.send_errors.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// Encode and send a message, piggybacking pending acks. Returns the sequence number.
    pub fn send<M: Msg>(&mut self, sock: &impl DatagramOut, stats: &NetStats, msg: &M, reliable: bool) -> u32 {
        self.send_with(sock, stats, msg, reliable.then_some(Resend::DEFAULT), None)
    }

    /// Send a reliable message with its own resend policy.
    pub fn send_reliable_with<M: Msg>(&mut self, sock: &impl DatagramOut, stats: &NetStats, msg: &M, policy: Resend) -> u32 {
        self.send_with(sock, stats, msg, Some(policy), None)
    }

    pub(crate) fn send_offer<M: Msg>(
        &mut self,
        sock: &impl DatagramOut,
        stats: &NetStats,
        msg: &M,
        receipt: crossbeam_channel::Sender<crate::InventoryOfferStatus>,
    ) -> u32 {
        let offer = OfferReceipt {
            sender: receipt,
            transmitted: false,
        };
        self.send_with(sock, stats, msg, Some(Resend::DEFAULT), Some(Receipt::Offer(offer)))
    }

    pub(crate) fn send_bake<M: Msg>(
        &mut self,
        sock: &impl DatagramOut,
        stats: &NetStats,
        msg: &M,
        permit: std::sync::Arc<crate::local_bakes::Permit>,
        dispatched: Option<crossbeam_channel::Sender<Dispatch>>,
    ) -> u32 {
        let bake = BakeReceipt { permit, dispatched };
        self.send_with(sock, stats, msg, Some(Resend::DEFAULT), Some(Receipt::Bake(bake)))
    }

    fn send_with<M: Msg>(
        &mut self,
        sock: &impl DatagramOut,
        stats: &NetStats,
        msg: &M,
        reliable: Option<Resend>,
        mut receipt: Option<Receipt>,
    ) -> u32 {
        let mut w = Writer::new();
        M::ID.encode(&mut w.buf);
        msg.encode_body(&mut w);
        let payload = w.buf;
        let zerocoded = M::ZEROCODED;
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        let mut buf = std::mem::take(&mut self.buf);
        let n = build_raw(&payload, zerocoded, seq, reliable.is_some(), false, &self.pending_acks, &mut buf);
        self.buf = buf;
        if !Receipt::attempt(&mut receipt, || Self::raw_send(sock, stats, &self.buf, self.addr)) {
            return seq;
        }
        self.pending_acks.drain(..n);
        crate::probe::message_out(&payload, self.buf.len());
        if let Some(policy) = reliable {
            let now = Instant::now();
            // `sendReliable`: the expiry is fixed now, from the ping known now.
            let wait = policy.timeout.unwrap_or_else(|| reliable_timeout(self.ping_delay_averaged_at(now)));
            self.unacked.insert(
                seq,
                Unacked {
                    payload,
                    zerocoded,
                    sent: now,
                    wait,
                    retries: 0,
                    policy,
                    receipt,
                },
            );
        }
        seq
    }

    /// True while a reliable packet is still waiting for its ack.
    pub fn is_unacked(&self, seq: u32) -> bool {
        self.unacked.contains_key(&seq)
    }

    /// Process the header of an incoming packet (the acks it carries).
    /// Returns `false` for a resend of a packet already processed: it is
    /// acked again to stop further resends and must not be processed.
    /// A new packet is acked only once processed, see [`Circuit::accept`].
    pub fn on_receive(&mut self, flags: u8, seq: u32, acks: &[u32]) -> bool {
        self.last_recv = Instant::now();
        self.ack_received(acks.iter().copied());
        // Like LL (message.cpp), only packets flagged RESENT can be duplicates;
        // this also survives a simulator resetting its sequence numbers.
        if flags & PacketFlags::RESENT != 0 && self.recent_set.contains(&seq) {
            if flags & PacketFlags::RELIABLE != 0 {
                self.collect_ack(seq);
            }
            return false;
        }
        true
    }

    /// A packet was decoded and handled: ack it if reliable and remember it
    /// for duplicate suppression. Like LLMessageSystem::checkMessages, a
    /// packet that fails to decode is neither acked nor remembered, so the
    /// simulator resends it instead of it being lost for good.
    pub fn accept(&mut self, flags: u8, seq: u32) {
        if flags & PacketFlags::RELIABLE != 0 {
            self.collect_ack(seq);
        }
        if self.recent_set.contains(&seq) {
            return;
        }
        if self.recent.len() >= DEDUPE_WINDOW
            && let Some(old) = self.recent.pop_front()
        {
            self.recent_set.remove(&old);
        }
        self.recent.push_back(seq);
        self.recent_set.insert(seq);
    }

    /// LLCircuitData::collectRAck: the ack waits for the next PacketAck or
    /// outgoing packet; the first one waiting dates the wait.
    fn collect_ack(&mut self, seq: u32) {
        self.pending_acks.push(seq);
        self.acks_since.get_or_insert_with(Instant::now);
    }

    /// Reliable packets given up on since the last call.
    pub fn take_dropped(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.dropped)
    }

    pub fn ack_received(&mut self, ids: impl IntoIterator<Item = u32>) {
        for id in ids {
            if let Some(packet) = self.unacked.remove(&id)
                && let Some(Receipt::Offer(receipt)) = packet.receipt
                && receipt.transmitted
            {
                let _ = receipt.sender.try_send(crate::InventoryOfferStatus::Acknowledged);
            }
        }
    }

    pub fn unacked_count(&self) -> usize {
        self.unacked.len()
    }

    /// Resend timed-out reliable packets and flush standalone acks.
    pub fn tick(&mut self, sock: &impl DatagramOut, stats: &NetStats) {
        self.tick_with_bakes(sock, stats, |_| false);
    }

    pub(crate) fn tick_with_bakes(&mut self, sock: &impl DatagramOut, stats: &NetStats, can_dispatch: impl Fn(Destination) -> bool) {
        let now = Instant::now();
        let loss_rtt = self
            .ping_wait_started
            .map_or(self.rtt, |at| self.rtt.max(now.saturating_duration_since(at)));
        let lost = self.packet_loss.expire(now, loss_rtt);
        if lost > 0 {
            stats.packets_lost.fetch_add(lost, Ordering::Relaxed);
        }
        // Each packet waits what was fixed when it was sent or last resent
        // (`resendUnackedPackets`); a resend fixes the next wait from the
        // ping known now. A fixed policy (the login circuit code) keeps its own.
        let ping_timeout = reliable_timeout(self.ping_delay_averaged_at(now));
        let mut to_resend = Vec::new();
        let mut to_drop = Vec::new();
        for (seq, u) in &self.unacked {
            if now.duration_since(u.sent) > u.wait {
                if u.retries >= u.policy.max_retries {
                    to_drop.push(*seq);
                } else {
                    to_resend.push(*seq);
                }
            }
        }
        for seq in to_drop {
            if let Some(mut packet) = self.unacked.remove(&seq)
                && let Some(Receipt::Bake(bake)) = &mut packet.receipt
                && bake.permit.destination().is_none_or(|owner| !can_dispatch(owner))
            {
                bake.finish(Dispatch::Stale);
            }
            self.dropped.push(seq);
            stats.dropped_reliable.fetch_add(1, Ordering::Relaxed);
        }
        // in the order they were first sent (LLCircuitData keeps them in a map
        // by packet id; Second Life viewer, indra/llmessage/llcircuit.h): the
        // parts of a long message, or two edits of an object, lost together
        // do not arrive swapped. The next id is the farthest from the oldest,
        // also once the ids start again at 0
        let next = self.next_seq;
        to_resend.sort_unstable_by_key(|seq| seq.wrapping_sub(next));
        for seq in to_resend {
            let Some(u) = self.unacked.get_mut(&seq) else {
                continue;
            };
            // A first write on a retry still belongs to the original
            // outfit and main circuit. After it, normal reliability applies.
            if let Some(Receipt::Bake(bake)) = &mut u.receipt
                && bake.permit.destination().is_none_or(|owner| !can_dispatch(owner))
            {
                bake.finish(Dispatch::Stale);
                self.unacked.remove(&seq);
                continue;
            }
            u.retries += 1;
            // New expiration, as `resendUnackedPackets` sets after each resend.
            u.sent = now;
            u.wait = u.policy.timeout.unwrap_or(ping_timeout);
            let mut buf = std::mem::take(&mut self.buf);
            build_raw(&u.payload, u.zerocoded, seq, true, true, &[], &mut buf);
            self.buf = buf;
            if !Receipt::attempt(&mut u.receipt, || Self::raw_send(sock, stats, &self.buf, self.addr)) {
                self.unacked.remove(&seq);
                continue;
            }
            crate::probe::message_out(&u.payload, self.buf.len());
            stats.resent.fetch_add(1, Ordering::Relaxed);
        }
        if !self.pending_acks.is_empty() && now.duration_since(self.last_ack_flush) >= ACK_FLUSH_INTERVAL {
            self.flush_acks(sock, stats);
        }
    }

    /// The last ack pass, when the session ends: LLCircuit::sendAcks, which
    /// LLAppViewer::idleNetwork runs once more in the frame that read the
    /// LogoutReply (`processAcks(AckCollectTime)`, 0.1 s), sends a
    /// circuit's acks, all of them, only once the first of them has waited
    /// longer than that, counted from when the circuit's collection began.
    /// When it began more recently, they go with the circuits (usually the
    /// LogoutReply's own; LLMessageSystem::sendMessage's piggybacking can
    /// empty the list and keep `mAckCreationTime`, which collectRAck does
    /// not reset, and then the fresh ack goes out too): the main loop stops
    /// on `forceQuit`, and neither
    /// `end_messaging_system` nor ~LLCircuitData sends anything. True when
    /// acks were due and the socket took every PacketAck.
    pub fn flush_collected_acks(&mut self, now: Instant, sock: &impl DatagramOut, stats: &NetStats) -> bool {
        let waited = self.acks_since.is_some_and(|since| now.duration_since(since) > ACK_FLUSH_INTERVAL);
        waited && !self.pending_acks.is_empty() && self.flush_acks(sock, stats)
    }

    /// When the first ack still waiting was collected (tests).
    #[cfg(test)]
    pub fn date_acks(&mut self, since: Instant) {
        self.acks_since = Some(since);
    }

    /// Sends every pending ack in PacketAck batches and forgets them, each
    /// batch tried even when the socket refused an earlier one, as
    /// LLCircuit::sendAcks does. True when the socket took every batch.
    pub fn flush_acks(&mut self, sock: &impl DatagramOut, stats: &NetStats) -> bool {
        self.last_ack_flush = Instant::now();
        self.acks_since = None;
        let mut sent = true;
        while !self.pending_acks.is_empty() {
            let n = self.pending_acks.len().min(250);
            let ids: Vec<u32> = self.pending_acks.drain(..n).collect();
            let m = aurora_msg::msgs::PacketAck {
                packets: ids.into_iter().map(|id| aurora_msg::msgs::packet_ack::Packets { id }).collect(),
            };
            let mut w = Writer::new();
            aurora_msg::msgs::PacketAck::ID.encode(&mut w.buf);
            m.encode_body(&mut w);
            let seq = self.next_seq;
            self.next_seq = self.next_seq.wrapping_add(1);
            let mut buf = std::mem::take(&mut self.buf);
            build_raw(&w.buf, false, seq, false, false, &[], &mut buf);
            crate::probe::message_out(&w.buf, buf.len());
            self.buf = buf;
            sent &= Self::raw_send(sock, stats, &self.buf, self.addr);
        }
        sent
    }

    /// Start a ping; returns the ping id and the oldest unacked sequence.
    pub fn next_ping(&mut self) -> (u8, u32) {
        self.ping_id = self.ping_id.wrapping_add(1);
        let now = Instant::now();
        self.ping_sent = Some(now);
        self.ping_wait_started.get_or_insert(now);
        // LLCircuitData::pingTimerStart
        self.pings_in_transit += 1;
        self.last_ping_at = Some(now);
        let oldest = self.unacked.keys().min().copied().unwrap_or(self.next_seq);
        (self.ping_id, oldest)
    }

    /// `LLCircuitData::getPingInTransitTime` (indra/llmessage/llcircuit.cpp):
    /// with pings out, `pings × heartbeat − 1 s + time since the latest ping`,
    /// so one unanswered ping already counts 4 s; zero with none.
    fn ping_in_transit_time(&self, now: Instant) -> Duration {
        match self.last_ping_at {
            Some(at) if self.pings_in_transit > 0 => {
                (HEARTBEAT_INTERVAL * self.pings_in_transit).saturating_sub(Duration::from_secs(1)) + now.saturating_duration_since(at)
            }
            _ => Duration::ZERO,
        }
    }

    /// `LLCircuitData::getPingDelayAveraged`: the average, raised to the
    /// time a ping has been out, at most 2 s.
    fn ping_delay_averaged_at(&self, now: Instant) -> Duration {
        self.ping_in_transit_time(now).max(self.ping_delay_averaged).min(PING_MAX)
    }

    /// `LLCircuitData::setPingDelay`: the larger of the sample and
    /// `getPingDelayAveraged` (2 s while the answered ping was still counted
    /// in transit, which it always is), then 4/5 of that plus 1/5 of the
    /// sample, kept between 100 ms and 2 s.
    fn set_ping_delay(&mut self, ping: Duration, now: Instant) {
        let average = ping.max(self.ping_delay_averaged_at(now));
        self.ping_delay_averaged = ((average * 4 + ping) / 5).clamp(PING_MIN, PING_MAX);
    }

    /// A CompletePingCheck. Returns the round trip of the latest ping when
    /// it is the one answered, for the statistics.
    pub fn on_ping_reply(&mut self, id: u8) -> Option<Duration> {
        self.on_ping_reply_at(id, Instant::now())
    }

    /// Port of `LLCircuitData::pingTimerStop` (indra/llmessage/llcircuit.cpp):
    /// a reply to any of our pings counts, older ones included. The sample
    /// is `pings sent after it × heartbeat + time since the latest ping`,
    /// and those later pings are what is left in transit.
    fn on_ping_reply_at(&mut self, id: u8, now: Instant) -> Option<Duration> {
        // No ping sent yet: nothing to time the reply against.
        let latest = self.last_ping_at?;
        let delta = u32::from(self.ping_id.wrapping_sub(id));
        let sample = HEARTBEAT_INTERVAL * delta + now.saturating_duration_since(latest);
        // `U32Milliseconds`: whole milliseconds.
        let sample = Duration::from_millis(u64::try_from(sample.as_millis()).unwrap_or(u64::MAX));
        // Before `mPingsInTransit` is reset, as `pingTimerStop` does.
        self.set_ping_delay(sample, now);
        self.pings_in_transit = delta;
        if delta > 0 {
            // Later pings are still out: the loss grace keeps waiting, and
            // the round trip of this older ping is not known exactly.
            return None;
        }
        self.ping_wait_started = None;
        let at = self.ping_sent.take()?;
        let rtt = now.saturating_duration_since(at);
        // Smooth like TCP's SRTT.
        self.rtt = (self.rtt * 7 + rtt) / 8;
        Some(rtt)
    }
}

#[cfg(test)]
pub(crate) fn rewind(c: &mut Circuit, age: Duration) {
    let sent = Instant::now() - age;
    for packet in c.unacked.values_mut() {
        packet.sent = sent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_bakes::Round;
    use tokio::net::UdpSocket;

    const RELIABLE: u8 = PacketFlags::RELIABLE;
    const RESENT: u8 = PacketFlags::RELIABLE | PacketFlags::RESENT;

    fn circuit() -> Circuit {
        Circuit::new("127.0.0.1:9".parse().expect("address"))
    }

    struct Writable(bool);

    impl DatagramOut for Writable {
        fn try_send_to(&self, buf: &[u8], _: SocketAddr) -> std::io::Result<usize> {
            if self.0 {
                Ok(buf.len())
            } else {
                Err(std::io::ErrorKind::WouldBlock.into())
            }
        }
    }

    fn blocked_appearance(c: &mut Circuit, stats: &NetStats, owner: &Round) -> (u32, crossbeam_channel::Receiver<Dispatch>) {
        let (send, receipt) = crossbeam_channel::bounded(1);
        let message = aurora_msg::msgs::AgentSetAppearance::default();
        let seq = c.send_bake(&Writable(false), stats, &message, owner.permit(), Some(send));
        assert_eq!(receipt.try_recv(), Err(crossbeam_channel::TryRecvError::Empty));
        (seq, receipt)
    }

    #[test]
    fn an_appearance_reports_only_the_first_successful_write_even_on_a_resend() {
        let mut c = circuit();
        let stats = NetStats::default();
        let owner = Round::new(Destination::new(1));
        let (seq, receipt) = blocked_appearance(&mut c, &stats, &owner);
        rewind(&mut c, Duration::from_secs(6));
        c.tick_with_bakes(&Writable(true), &stats, |destination| destination == owner.destination());
        assert_eq!(receipt.try_recv(), Ok(Dispatch::Sent));
        assert!(c.is_unacked(seq));
        // The viewer releases the round on success. Reliability continues.
        drop(owner);
        rewind(&mut c, Duration::from_secs(6));
        c.tick(&Writable(true), &stats);
        assert_eq!(stats.packets_out.load(Ordering::Relaxed), 2);
        c.ack_received([seq]);
        assert_eq!(receipt.try_recv(), Err(crossbeam_channel::TryRecvError::Disconnected));
    }

    #[test]
    fn a_cancelled_bake_cannot_start_after_admission_or_after_the_retry_check() {
        let mut c = circuit();
        let stats = NetStats::default();
        let owner = Round::new(Destination::new(1));
        let permit = owner.permit();
        drop(owner);
        let (send, receipt) = crossbeam_channel::bounded(1);
        let message = aurora_msg::msgs::AgentSetAppearance::default();
        let seq = c.send_bake(&Writable(true), &stats, &message, permit, Some(send));
        assert_eq!(receipt.try_recv(), Ok(Dispatch::Stale));
        assert!(!c.is_unacked(seq));

        let owner = Round::new(Destination::new(1));
        let (seq, receipt) = blocked_appearance(&mut c, &stats, &owner);
        let round = std::cell::Cell::new(Some(owner));
        rewind(&mut c, Duration::from_secs(6));
        c.tick_with_bakes(&Writable(true), &stats, |_| {
            drop(round.take());
            true
        });
        assert_eq!(receipt.try_recv(), Ok(Dispatch::Stale));
        assert!(!c.is_unacked(seq));
        assert_eq!(stats.packets_out.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_handoff_after_the_last_failed_bake_write_expires_as_stale() {
        let mut c = circuit();
        let stats = NetStats::default();
        let owner = Round::new(Destination::new(1));
        let (seq, receipt) = blocked_appearance(&mut c, &stats, &owner);
        for _ in 0..MAX_RESENDS {
            rewind(&mut c, Duration::from_secs(6));
            c.tick_with_bakes(&Writable(false), &stats, |_| true);
        }
        assert_eq!(receipt.try_recv(), Err(crossbeam_channel::TryRecvError::Empty));
        rewind(&mut c, Duration::from_secs(6));
        c.tick_with_bakes(&Writable(true), &stats, |_| false);
        assert_eq!(receipt.try_recv(), Ok(Dispatch::Stale));
        assert_eq!(c.take_dropped(), [seq]);
        assert_eq!(stats.packets_out.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn an_unwritten_appearance_fails_on_expiry_circuit_removal_or_an_ack() {
        let stats = NetStats::default();
        let owner = Round::new(Destination::new(1));
        let mut c = circuit();
        let (seq, expiry) = blocked_appearance(&mut c, &stats, &owner);
        for _ in 0..=MAX_RESENDS {
            rewind(&mut c, Duration::from_secs(6));
            c.tick_with_bakes(&Writable(false), &stats, |_| true);
        }
        assert_eq!(c.take_dropped(), [seq]);
        assert_eq!(expiry.try_recv(), Ok(Dispatch::Unsent));
        let (seq, ack) = blocked_appearance(&mut c, &stats, &owner);
        c.ack_received([seq]);
        assert_eq!(ack.try_recv(), Ok(Dispatch::Unsent));
        let (_, removed) = blocked_appearance(&mut c, &stats, &owner);
        drop(c);
        assert_eq!(removed.try_recv(), Ok(Dispatch::Unsent));
        assert_eq!(stats.packets_out.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn an_unwritten_appearance_cannot_start_after_a_handoff_or_outfit_change() {
        let mut c = circuit();
        let stats = NetStats::default();
        let owner = Round::new(Destination::new(1));
        let replacement = Destination::new(1);
        let (_, handoff) = blocked_appearance(&mut c, &stats, &owner);
        rewind(&mut c, Duration::from_secs(6));
        c.tick_with_bakes(&Writable(true), &stats, |destination| destination == replacement);
        assert_eq!(handoff.try_recv(), Ok(Dispatch::Stale));
        let (_, cancelled) = blocked_appearance(&mut c, &stats, &owner);
        drop(owner);
        rewind(&mut c, Duration::from_secs(6));
        c.tick_with_bakes(&Writable(true), &stats, |_| true);
        assert_eq!(cancelled.try_recv(), Ok(Dispatch::Stale));
        assert_eq!(c.unacked_count(), 0);
        assert_eq!(stats.packets_out.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn inventory_offer_receipts_require_a_real_write_and_an_ack_on_the_same_circuit() {
        use crate::InventoryOfferStatus::{Acknowledged, Transmitted};
        use crossbeam_channel::{TryRecvError, unbounded};

        let socket = UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket");
        socket.writable().await.expect("writable socket");
        let peer = UdpSocket::bind("127.0.0.1:0").await.expect("simulator socket");
        let stats = NetStats::default();
        let packet = aurora_msg::msgs::ImprovedInstantMessage::default();
        // An IPv4 socket cannot write to an IPv6 address. The reliable packet
        // is still queued: a later successful retry is its first transmission.
        let mut circuit = Circuit::new("[::1]:9".parse().unwrap());
        let (send, receipt) = unbounded();
        let seq = circuit.send_offer(&socket, &stats, &packet, send);
        assert_eq!(receipt.try_recv(), Err(TryRecvError::Empty));
        circuit.addr = peer.local_addr().unwrap();
        circuit.unacked.get_mut(&seq).unwrap().sent -= Duration::from_secs(6);
        circuit.tick(&socket, &stats);
        assert_eq!(receipt.try_recv(), Ok(Transmitted));

        let mut neighbour = Circuit::new(peer.local_addr().unwrap());
        let (send, second) = unbounded();
        let other_seq = neighbour.send_offer(&socket, &stats, &packet, send);
        assert_eq!(other_seq, seq, "sequence numbers belong to the circuit");
        assert_eq!(second.try_recv(), Ok(Transmitted));
        neighbour.ack_received([seq, seq]);
        assert_eq!(second.try_recv(), Ok(Acknowledged));
        assert_eq!(second.try_recv(), Err(TryRecvError::Disconnected));
        assert_eq!(receipt.try_recv(), Err(TryRecvError::Empty));
        assert!(circuit.on_receive(0, 98, &[seq, seq])); // piggyback
        assert_eq!(receipt.try_recv(), Ok(Acknowledged));
        assert_eq!(receipt.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[tokio::test]
    async fn an_inventory_offer_circuit_drop_or_retry_exhaustion_cannot_emit_an_ack() {
        use crate::InventoryOfferStatus::Transmitted;
        use crossbeam_channel::{TryRecvError, unbounded};

        let socket = UdpSocket::bind("127.0.0.1:0").await.expect("viewer socket");
        socket.writable().await.expect("writable socket");
        let peer = UdpSocket::bind("127.0.0.1:0").await.expect("simulator socket");
        let stats = NetStats::default();
        for exhausted in [false, true] {
            let mut circuit = Circuit::new(peer.local_addr().unwrap());
            let (send, receipt) = unbounded();
            let seq = circuit.send_offer(&socket, &stats, &aurora_msg::msgs::ImprovedInstantMessage::default(), send);
            assert_eq!(receipt.try_recv(), Ok(Transmitted));
            if exhausted {
                for _ in 0..=MAX_RESENDS {
                    circuit.unacked.get_mut(&seq).unwrap().sent -= Duration::from_secs(6);
                    circuit.tick(&socket, &stats);
                }
                assert_eq!(circuit.take_dropped(), [seq]);
                circuit.ack_received([seq]); // a late ACK cannot revive an expired offer
            }
            drop(circuit);
            assert_eq!(receipt.try_recv(), Err(TryRecvError::Disconnected));
        }
    }

    #[test]
    fn undecodable_packet_is_not_acked_and_its_resend_is_processed() {
        let mut c = circuit();
        // first copy: received but its decode failed, so never accepted
        assert!(c.on_receive(RELIABLE, 7, &[]));
        assert!(c.pending_acks.is_empty(), "acked before being processed");
        // the simulator resends it: not a duplicate, processed this time
        assert!(c.on_receive(RESENT, 7, &[]));
        c.accept(RESENT, 7);
        assert_eq!(c.pending_acks, vec![7]);
    }

    #[test]
    fn duplicate_resend_is_acked_but_not_processed_again() {
        let mut c = circuit();
        assert!(c.on_receive(RELIABLE, 3, &[]));
        c.accept(RELIABLE, 3);
        // our ack was lost: the resend is acked again, not reprocessed
        assert!(!c.on_receive(RESENT, 3, &[]));
        assert_eq!(c.pending_acks, vec![3, 3]);
        // without RESENT a reused sequence number is a new packet
        assert!(c.on_receive(RELIABLE, 3, &[]));
    }

    #[test]
    fn sequence_numbers_count_gaps_and_late_packets() {
        let stats = NetStats::default();
        let mut c = circuit();
        let seen = |stats: &NetStats| (stats.seq_gaps.load(Ordering::Relaxed), stats.seq_late.load(Ordering::Relaxed));
        // the first packet is where the count starts, whatever its number
        c.note_sequence(10, false, &stats);
        c.note_sequence(11, false, &stats);
        assert_eq!(seen(&stats), (0, 0));
        // 12 and 13 are missing, then 12 arrives (resent): one still missing
        c.note_sequence(14, false, &stats);
        c.note_sequence(12, true, &stats);
        assert_eq!(seen(&stats), (2, 1));
        // the same number twice is neither
        c.note_sequence(14, false, &stats);
        assert_eq!(seen(&stats), (2, 1));
        // the simulator starts its numbers over: not a late packet
        c.note_sequence(500_000, false, &stats);
        let gaps = stats.seq_gaps.load(Ordering::Relaxed);
        c.note_sequence(1, false, &stats);
        c.note_sequence(2, false, &stats);
        assert_eq!(seen(&stats), (gaps, 1));
    }

    #[test]
    fn unreliable_packets_are_never_acked() {
        let mut c = circuit();
        assert!(c.on_receive(0, 1, &[]));
        c.accept(0, 1);
        assert!(c.pending_acks.is_empty());
    }

    #[tokio::test]
    async fn packet_loss_circuit_tick_confirms_a_loss_without_more_datagrams() {
        let sock = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let stats = NetStats::default();
        let mut c = circuit();
        let before = Instant::now() - Duration::from_secs(10);
        c.packet_loss.receive(1, false, before);
        c.packet_loss.receive(3, false, before);
        assert_eq!(stats.snapshot().packets_lost, 0);
        c.tick(&sock, &stats);
        assert_eq!(stats.snapshot().packets_lost, 1);
        c.tick(&sock, &stats);
        assert_eq!(stats.snapshot().packets_lost, 1);
    }

    #[tokio::test]
    async fn packet_loss_an_unanswered_ping_extends_the_grace_until_a_reply() {
        let sock = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let stats = NetStats::default();
        let mut c = circuit();
        c.rtt = Duration::from_millis(10);
        let before = Instant::now() - Duration::from_secs(2);
        c.packet_loss.receive(1, false, before);
        c.packet_loss.receive(3, false, before);
        c.ping_wait_started = Some(before);
        let (id, _) = c.next_ping();
        assert_eq!(c.ping_wait_started, Some(before), "a newer ping must not reset the wait");
        c.tick(&sock, &stats);
        assert_eq!(stats.snapshot().packets_lost, 0);
        assert!(c.on_ping_reply(id).is_some());
        assert!(c.ping_wait_started.is_none());
        c.tick(&sock, &stats);
        assert_eq!(stats.snapshot().packets_lost, 1);
    }

    #[tokio::test]
    async fn login_use_circuit_code_keeps_its_own_resend_policy() {
        let sock = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
        let stats = NetStats::default();
        let mut c = circuit();
        c.ping_delay_averaged = PING_MIN;
        let m = aurora_msg::msgs::UseCircuitCode::default();
        let login = c.send_reliable_with(&sock, &stats, &m, Resend::LOGIN_USE_CIRCUIT_CODE);
        let other = c.send(&sock, &stats, &m, true);
        // 4 s later: past the ping-based timeout (1 s), not yet the 5 s one
        for u in c.unacked.values_mut() {
            u.sent -= Duration::from_secs(4);
        }
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&login].retries, 0);
        assert_eq!(c.unacked[&other].retries, 1);
        // 3 resends 5 s apart, then given up on and reported
        for _ in 0..4 {
            c.unacked.get_mut(&login).expect("unacked").sent -= Duration::from_secs(6);
            c.tick(&sock, &stats);
        }
        assert!(!c.is_unacked(login));
        assert_eq!(c.take_dropped(), vec![login]);
        assert!(c.take_dropped().is_empty());
    }

    #[test]
    fn reliable_timeout_matches_the_legacy_formula() {
        // `LL_AVERAGED_PING_MIN` × 5 is under the 1 s minimum.
        assert_eq!(reliable_timeout(PING_MIN), Duration::from_secs(1));
        // A new circuit: `INITIAL_PING_VALUE_MSEC`.
        assert_eq!(reliable_timeout(INITIAL_PING), Duration::from_secs(5));
        // After the first reply to a 100 ms ping (1,620 ms averaged).
        assert_eq!(reliable_timeout(Duration::from_millis(1_620)), Duration::from_millis(8_100));
        // The averaged ping stops at 2 s, so five times that is 10 s.
        assert_eq!(reliable_timeout(PING_MAX), Duration::from_secs(10));
        assert_eq!(reliable_timeout(Duration::from_secs(9)), Duration::from_secs(10));
    }

    /// `getPingInTransitTime`: `pings × 5 s − 1 s + time since the latest
    /// ping`, zero once answered.
    #[test]
    fn ping_in_transit_time_follows_the_legacy_formula() {
        let mut c = circuit();
        let now = Instant::now();
        assert_eq!(c.ping_in_transit_time(now), Duration::ZERO);
        let _ = c.next_ping();
        let sent = c.last_ping_at.expect("ping time");
        // one ping out: 5 s − 1 s, plus the time since it went out
        assert_eq!(c.ping_in_transit_time(sent), Duration::from_secs(4));
        assert_eq!(
            c.ping_in_transit_time(sent + Duration::from_millis(300)),
            Duration::from_millis(4_300)
        );
        // a second ping without a reply: 2 × 5 s − 1 s from the latest one
        let (id2, _) = c.next_ping();
        let sent2 = c.last_ping_at.expect("ping time");
        assert_eq!(c.ping_in_transit_time(sent2), Duration::from_secs(9));
        // a reply to the latest ping: nothing in transit
        assert!(c.on_ping_reply(id2).is_some());
        assert_eq!(c.ping_in_transit_time(Instant::now()), Duration::ZERO);
    }

    /// `setPingDelay` runs while the answered ping still counts in transit,
    /// so the larger value is the 2 s cap: 0.8 × 2,000 + 0.2 × 100 ms.
    #[test]
    fn the_first_reply_to_a_100_ms_ping_averages_1620_ms() {
        let mut c = circuit();
        assert_eq!(c.ping_delay_averaged, INITIAL_PING);
        let (id, _) = c.next_ping();
        let sent = c.last_ping_at.expect("ping time");
        let reply = sent + Duration::from_millis(100);
        assert_eq!(c.on_ping_reply_at(id, reply), Some(Duration::from_millis(100)));
        assert_eq!(c.ping_delay_averaged, Duration::from_millis(1_620));
        assert_eq!(c.pings_in_transit, 0);
        assert_eq!(c.ping_delay_averaged_at(reply), Duration::from_millis(1_620));
        assert_eq!(reliable_timeout(c.ping_delay_averaged_at(reply)), Duration::from_millis(8_100));
        // a ping above 2 s is kept at the cap
        let (id, _) = c.next_ping();
        let sent = c.last_ping_at.expect("ping time");
        let _ = c.on_ping_reply_at(id, sent + Duration::from_secs(3));
        assert_eq!(c.ping_delay_averaged, PING_MAX);
    }

    /// `pingTimerStop` takes a reply to an older ping too: the pings sent
    /// after it are what is left in transit, and they count 5 s each.
    #[test]
    fn a_late_reply_to_an_older_ping_leaves_the_later_ones_in_transit() {
        let mut c = circuit();
        let (first, _) = c.next_ping();
        let started = c.ping_wait_started;
        let _ = c.next_ping();
        let _ = c.next_ping();
        assert_eq!(c.pings_in_transit, 3);
        let latest = c.last_ping_at.expect("ping time");
        let reply = latest + Duration::from_millis(50);
        assert_eq!(c.on_ping_reply_at(first, reply), None, "its round trip is not known exactly");
        assert_eq!(c.pings_in_transit, 2);
        // 2 × 5 s + 50 ms, kept at the 2 s cap
        assert_eq!(c.ping_delay_averaged, PING_MAX);
        assert_eq!(c.ping_wait_started, started, "the loss grace keeps waiting");
        assert_eq!(c.ping_in_transit_time(reply), Duration::from_millis(9_050));
        // the id wraps: ping 255 answered after ping 1 went out
        let mut c = circuit();
        c.ping_id = 254;
        let (old, _) = c.next_ping();
        let _ = c.next_ping();
        let _ = c.next_ping();
        assert_eq!((old, c.ping_id), (255, 1));
        let latest = c.last_ping_at.expect("ping time");
        let _ = c.on_ping_reply_at(old, latest);
        assert_eq!(c.pings_in_transit, 2);
    }

    async fn bound() -> UdpSocket {
        UdpSocket::bind("127.0.0.1:0").await.expect("bind")
    }

    fn one_reliable(c: &mut Circuit, sock: &UdpSocket, stats: &NetStats) -> u32 {
        let message = aurora_msg::msgs::UseCircuitCode::default();
        c.send(sock, stats, &message, true)
    }

    /// A 1 ms ping used to resend at 0.5 s (`rtt * 3` clamped up to 500 ms).
    /// The lowest average (100 ms) waits the 1 s minimum, and a resend
    /// starts that wait again.
    #[tokio::test]
    async fn lan_ping_does_not_resend_a_reliable_packet_before_one_second() {
        let sock = bound().await;
        let stats = NetStats::default();
        let mut c = circuit();
        c.ping_delay_averaged = PING_MIN;
        let seq = one_reliable(&mut c, &sock, &stats);
        rewind(&mut c, Duration::from_millis(600));
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&seq].retries, 0, "the lowest average still waits out the 1 s minimum");
        rewind(&mut c, Duration::from_millis(1_001));
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&seq].retries, 1);
        // Same moment: the resend's clock was just started.
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&seq].retries, 1, "a resend starts its wait again");
        rewind(&mut c, Duration::from_millis(600));
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&seq].retries, 1);
    }

    /// A new circuit (1 s averaged) waits 5 s; 1,620 ms waits 8.1 s; 2 s waits 10 s.
    #[tokio::test]
    async fn averaged_ping_sets_the_reliable_resend_wait() {
        let sock = bound().await;
        let stats = NetStats::default();
        for (average, wait) in [
            (INITIAL_PING, Duration::from_secs(5)),
            (Duration::from_millis(1_620), Duration::from_millis(8_100)),
            (PING_MAX, Duration::from_secs(10)),
        ] {
            let mut c = circuit();
            c.ping_delay_averaged = average;
            let seq = one_reliable(&mut c, &sock, &stats);
            assert_eq!(c.unacked[&seq].wait, wait);
            rewind(&mut c, wait - Duration::from_millis(100));
            c.tick(&sock, &stats);
            assert_eq!(c.unacked[&seq].retries, 0, "{average:?} waits {wait:?}");
            rewind(&mut c, wait + Duration::from_millis(1));
            c.tick(&sock, &stats);
            assert_eq!(c.unacked[&seq].retries, 1);
        }
    }

    /// `getPingDelayAveraged` is at least `getPingInTransitTime`: with one
    /// ping out it already counts 4 s, capped at 2 s, so a packet sent then
    /// waits 10 s. A packet sent before the ping keeps the wait it was given.
    #[tokio::test]
    async fn an_unanswered_ping_lengthens_the_reliable_resend_wait() {
        let sock = bound().await;
        let stats = NetStats::default();
        let mut c = circuit();
        c.ping_delay_averaged = PING_MIN;
        let before = one_reliable(&mut c, &sock, &stats);
        let _ = c.next_ping();
        let during = one_reliable(&mut c, &sock, &stats);
        assert_eq!(c.unacked[&before].wait, Duration::from_secs(1));
        assert_eq!(c.unacked[&during].wait, Duration::from_secs(10));
        rewind(&mut c, Duration::from_millis(9_900));
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&before].retries, 1, "its wait was fixed before the ping");
        assert_eq!(c.unacked[&during].retries, 0, "one unanswered ping makes the wait 10 s");
        // the resend of the first one was given the 10 s of the ping out
        assert_eq!(c.unacked[&before].wait, Duration::from_secs(10));
        rewind(&mut c, Duration::from_millis(10_001));
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&during].retries, 1);
    }

    /// The expiry is fixed at the send: a reply to the ping does not shorten
    /// the 10 s of a packet sent while it was out; its resend takes the new
    /// average (1,620 ms, so 8.1 s).
    #[tokio::test]
    async fn a_packet_sent_while_a_ping_is_out_keeps_its_wait_after_the_reply() {
        let sock = bound().await;
        let stats = NetStats::default();
        let mut c = circuit();
        let (id, _) = c.next_ping();
        let seq = one_reliable(&mut c, &sock, &stats);
        assert_eq!(c.unacked[&seq].wait, Duration::from_secs(10));
        let sent = c.last_ping_at.expect("ping time");
        let _ = c.on_ping_reply_at(id, sent + Duration::from_millis(100));
        assert_eq!(c.ping_delay_averaged, Duration::from_millis(1_620));
        rewind(&mut c, Duration::from_millis(9_000));
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&seq].retries, 0, "the reply does not shorten its 10 s");
        rewind(&mut c, Duration::from_millis(10_001));
        c.tick(&sock, &stats);
        assert_eq!(c.unacked[&seq].retries, 1);
        assert_eq!(c.unacked[&seq].wait, Duration::from_millis(8_100));
    }

    /// `LL_DEFAULT_RELIABLE_RETRIES` is 3: three resends, then one more wait, then give up.
    #[tokio::test]
    async fn three_resends_then_the_reliable_packet_is_given_up() {
        let sock = bound().await;
        let stats = NetStats::default();
        let mut c = circuit();
        c.ping_delay_averaged = PING_MIN;
        let seq = one_reliable(&mut c, &sock, &stats);
        for n in 1..=3 {
            rewind(&mut c, Duration::from_millis(1_001));
            c.tick(&sock, &stats);
            assert_eq!(c.unacked[&seq].retries, n);
        }
        rewind(&mut c, Duration::from_millis(1_001));
        c.tick(&sock, &stats);
        assert!(!c.is_unacked(seq), "given up after the third resend's wait");
        assert_eq!(c.take_dropped(), vec![seq]);
        assert_eq!(stats.resent.load(Ordering::Relaxed), 3);
    }

    /// Keeps the packet ids in the order they are written.
    #[derive(Default)]
    struct Order(std::cell::RefCell<Vec<u32>>);

    impl DatagramOut for Order {
        fn try_send_to(&self, buf: &[u8], _: SocketAddr) -> std::io::Result<usize> {
            let id = buf.get(1..5).and_then(|id| id.try_into().ok()).map(u32::from_be_bytes);
            self.0.borrow_mut().extend(id);
            Ok(buf.len())
        }
    }

    /// Packets lost together go again in the order they were first sent.
    #[test]
    fn packets_lost_together_are_resent_in_their_order() {
        let (out, stats) = (Order::default(), NetStats::default());
        let mut c = circuit();
        c.ping_delay_averaged = PING_MIN;
        let message = aurora_msg::msgs::UseCircuitCode::default();
        // (the second time over the end of the ids)
        for first in [1, u32::MAX - 10] {
            c.next_seq = first;
            c.unacked.clear();
            let sent: Vec<u32> = (0..40).map(|_| c.send(&out, &stats, &message, true)).collect();
            out.0.borrow_mut().clear();
            rewind(&mut c, Duration::from_millis(1_001));
            c.tick(&out, &stats);
            assert_eq!(*out.0.borrow(), sent);
        }
    }

    /// A socket that refuses the first `refused` datagrams and counts the
    /// writes tried.
    struct Refusing {
        refused: usize,
        tried: std::cell::Cell<usize>,
    }

    impl Refusing {
        fn new(refused: usize) -> Self {
            Self {
                refused,
                tried: Default::default(),
            }
        }
    }

    impl DatagramOut for Refusing {
        fn try_send_to(&self, buf: &[u8], _: SocketAddr) -> std::io::Result<usize> {
            let n = self.tried.get();
            self.tried.set(n + 1);
            if n < self.refused {
                Err(std::io::ErrorKind::WouldBlock.into())
            } else {
                Ok(buf.len())
            }
        }
    }

    /// The last ack pass says whether the socket took every PacketAck: a
    /// refused batch makes it false, and the later batches are still tried
    /// (LLCircuit::sendAcks sends each one), the acks forgotten either way.
    #[test]
    fn the_last_ack_pass_reports_a_refused_packet_ack() {
        let now = Instant::now();
        let long_ago = now.checked_sub(Duration::from_secs(1)).expect("uptime");
        for (refused, expected) in [(0, true), (1, false), (2, false)] {
            let stats = NetStats::default();
            let mut c = circuit();
            (0..300).for_each(|seq| c.collect_ack(seq));
            c.date_acks(long_ago);
            let sock = Refusing::new(refused);
            assert_eq!(c.flush_collected_acks(now, &sock, &stats), expected, "{refused} refused");
            assert_eq!(sock.tried.get(), 2, "both batches tried");
            assert_eq!(stats.send_errors.load(Ordering::Relaxed), refused as u64);
            assert_eq!(c.pending_ack_count(), 0);
        }
        // acks collected within the collection time wait for the circuit
        let stats = NetStats::default();
        let mut c = circuit();
        c.collect_ack(1);
        c.date_acks(now);
        let sock = Refusing::new(0);
        assert!(!c.flush_collected_acks(now, &sock, &stats));
        assert_eq!((sock.tried.get(), c.pending_ack_count()), (0, 1));
    }
}
