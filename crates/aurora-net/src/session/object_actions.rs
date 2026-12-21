// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/lltoolgrab.cpp, newview/lltoolgrab.h, newview/llviewerobject.cpp,
//   newview/llviewerobject.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLToolGrab messages, LLViewerObject task inventory cap / legacy Xfer
//! (Firestorm indra/newview, originally LGPL 2.1).
use super::{Session, emit};
use crate::{NetCommand, NetEvent, task_inventory};
use aurora_msg::{IncomingPacket, Msg, field_str, msgs::*, str_field};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const LAST: u32 = 0x8000_0000;
const MAX_FILE: usize = 8 * 1024 * 1024;
#[derive(Default)]
pub(super) struct TaskRequests {
    pending: HashMap<Uuid, LegacyTaskRead>,
    caps: HashMap<Uuid, Arc<parking_lot::Mutex<bool>>>,
    xfers: HashMap<u64, TaskXfer>,
}
impl TaskRequests {
    fn replace_request(&mut self, object: Uuid) {
        self.caps.retain(|_, request| Arc::strong_count(request) > 1);
        if let Some(previous) = self.caps.remove(&object) {
            *previous.lock() = false;
        }
        // Finish acknowledging legacy packets, but discard the old result.
        for xfer in self.xfers.values_mut().filter(|xfer| xfer.object == object) {
            xfer.superseded = true;
        }
    }
}

/// ReplyTaskInventory identifies the object, not the request. Retain its
/// original slot until the reply or timeout, with at most one replacement.
struct LegacyTaskRead {
    sim: SocketAddr,
    sent: Instant,
    replacement: Option<DeferredTaskRead>,
}

struct DeferredTaskRead {
    handle: u64,
    local_id: u32,
    sim: SocketAddr,
}

struct TaskXfer {
    object: Uuid,
    /// ReplyTaskInventory serial of the listing.
    serial: i16,
    sim: SocketAddr,
    next: u32,
    size: usize,
    data: Vec<u8>,
    last: Instant,
    superseded: bool,
}

impl TaskXfer {
    /// Duplicate packets are acknowledged without appending twice. Out of
    /// order packets wait for retransmission; packet 0 carries a LE size.
    fn append(&mut self, packet: u32, data: &[u8]) -> Option<Result<bool, ()>> {
        let num = packet & !LAST;
        if num > self.next {
            return None;
        }
        self.last = Instant::now();
        if num == self.next {
            let data = if num == 0 {
                let Some(prefix) = data.get(..4) else { return Some(Err(())) };
                self.size = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]) as usize;
                &data[4..]
            } else {
                data
            };
            if self.size > MAX_FILE || self.data.len() + data.len() > self.size {
                return Some(Err(()));
            }
            self.data.extend_from_slice(data);
            self.next += 1;
        }
        Some(Ok(packet & LAST != 0 && num + 1 == self.next))
    }
}

impl Session<'_> {
    pub(super) fn expire_task_inventory(&mut self) {
        let mut expired = Vec::new();
        self.tasks.pending.retain(|id, read| {
            let keep = read.sent.elapsed() < Duration::from_secs(30);
            if !keep {
                expired.push(*id);
            }
            keep
        });
        self.tasks.xfers.retain(|_, x| {
            let keep = x.last.elapsed() < Duration::from_secs(30);
            if !keep && !x.superseded {
                expired.push(x.object);
            }
            keep
        });
        for object in expired {
            // A deferred read shares the original timeout. Do not open
            // another slot immediately for a potentially delayed reply.
            self.task_inventory_timeout(object);
        }
    }

    fn task_inventory_timeout(&self, object: Uuid) {
        emit(
            self.sh,
            NetEvent::TaskInventory {
                object,
                serial: None,
                result: Err(aurora_i18n::tr!("session-object-actions-the-simulator-did-not-respond-in-time").into()),
            },
        );
    }

    pub(super) fn on_object_action_command(&mut self, c: &NetCommand) -> bool {
        match c {
            NetCommand::ObjectGrab {
                handle,
                local_id,
                offset,
                surface,
            } => {
                if let Some(addr) = self.sim_for_handle(*handle) {
                    let mut m = ObjectGrab::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.object_data.local_id = *local_id;
                    m.object_data.grab_offset = *offset;
                    m.surface_info.push(object_grab::SurfaceInfo {
                        uv_coord: surface.uv,
                        st_coord: surface.st,
                        face_index: surface.face,
                        position: surface.position,
                        normal: surface.normal,
                        binormal: surface.binormal,
                    });
                    // sent once, unreliable, as send_ObjectGrab_message
                    // (indra/newview/lltoolgrab.cpp, sendMessage)
                    self.send(addr, &m, false);
                }
            }
            NetCommand::ObjectGrabUpdate {
                handle,
                object,
                offset,
                position,
                elapsed_ms,
                surface,
            } => {
                if let Some(addr) = self.sim_for_handle(*handle) {
                    let mut m = ObjectGrabUpdate::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.object_data.object_id = *object;
                    m.object_data.grab_offset_initial = *offset;
                    m.object_data.grab_position = *position;
                    m.object_data.time_since_last = *elapsed_ms;
                    m.surface_info.push(object_grab_update::SurfaceInfo {
                        uv_coord: surface.uv,
                        st_coord: surface.st,
                        face_index: surface.face,
                        position: surface.position,
                        normal: surface.normal,
                        binormal: surface.binormal,
                    });
                    self.send(addr, &m, false);
                }
            }
            NetCommand::ObjectRelease { handle, local_id, surface } => {
                if let Some(addr) = self.sim_for_handle(*handle) {
                    let mut m = ObjectDeGrab::default();
                    m.agent_data.agent_id = self.agent_id();
                    m.agent_data.session_id = self.session_id();
                    m.object_data.local_id = *local_id;
                    m.surface_info.push(object_de_grab::SurfaceInfo {
                        uv_coord: surface.uv,
                        st_coord: surface.st,
                        face_index: surface.face,
                        position: surface.position,
                        normal: surface.normal,
                        binormal: surface.binormal,
                    });
                    // once, unreliable (send_ObjectDeGrab_message)
                    self.send(addr, &m, false);
                }
            }
            NetCommand::RequestTaskInventory { handle, local_id, object } => self.request_task_inventory(*handle, *local_id, *object),
            _ => return false,
        }
        true
    }

    pub(super) fn request_task_inventory(&mut self, handle: u64, local_id: u32, object: Uuid) {
        let Some(addr) = self.sim_for_handle(handle) else { return };
        if let Some(read) = self.tasks.pending.get_mut(&object)
            && read.sim == addr
        {
            // Do not let an earlier uncorrelated UDP reply satisfy a fresh
            // read. Coalesce repeated replacements without extending the
            // original request's lifetime.
            read.replacement = Some(DeferredTaskRead {
                handle,
                local_id,
                sim: addr,
            });
            return;
        }
        // A reply must come from the pending read's simulator. The old
        // circuit cannot answer for the new one, so its slot need not delay
        // the new read (which may use a capability instead of UDP).
        self.tasks.pending.remove(&object);
        self.tasks.replace_request(object);
        if let Some(url) = self.sims.get(&addr).and_then(|s| s.caps.get("RequestTaskInventory")).cloned() {
            let http = self.sh.caps_http.clone();
            let events = self.sh.events.clone();
            let current = Arc::new(parking_lot::Mutex::new(true));
            self.tasks.caps.insert(object, Arc::clone(&current));
            tokio::spawn(async move {
                let result = async {
                    let mut url = reqwest::Url::parse(&url)
                        .map_err(|_| aurora_i18n::tr!("session-object-actions-invalid-inventory-capability").to_string())?;
                    url.query_pairs_mut().append_pair("task_id", &object.to_string());
                    let mut response = http
                        .get(url)
                        .timeout(Duration::from_secs(30))
                        .header("Accept", "application/llsd+xml")
                        .send()
                        .await
                        .map_err(|_| aurora_i18n::tr!("session-object-actions-could-not-load-the-object-s-inventory").to_string())?;
                    if !response.status().is_success() {
                        return Err(aurora_i18n::tr!(
                            "session-object-actions-inventory-rejected-http",
                            value0 = format!("{}", response.status().as_u16())
                        ));
                    }
                    if response.content_length().is_some_and(|n| n > MAX_FILE as u64) {
                        return Err(aurora_i18n::tr!("session-object-actions-inventory-too-large").into());
                    }
                    let mut data = Vec::new();
                    while let Some(chunk) = response
                        .chunk()
                        .await
                        .map_err(|_| aurora_i18n::tr!("session-object-actions-unreadable-inventory-response").to_string())?
                    {
                        if data.len() + chunk.len() > MAX_FILE {
                            return Err(aurora_i18n::tr!("session-object-actions-inventory-too-large").into());
                        }
                        data.extend_from_slice(&chunk);
                    }
                    let doc = aurora_llsd::from_xml(&data)
                        .map_err(|_| aurora_i18n::tr!("session-object-actions-invalid-inventory-response").to_string())?;
                    Ok((task_inventory::cap_serial(&doc), task_inventory::parse_cap(&doc)?))
                }
                .await;
                let (serial, result) = match result {
                    Ok((serial, items)) => (serial, Ok(items)),
                    Err(e) => (None, Err(e)),
                };
                // Order publication against a newer request for this object.
                let current = current.lock();
                if *current {
                    let _ = events.send(NetEvent::TaskInventory { object, serial, result });
                }
            });
        } else {
            if self.tasks.pending.len() >= 32 {
                emit(
                    self.sh,
                    NetEvent::TaskInventory {
                        object,
                        serial: None,
                        result: Err(aurora_i18n::tr!("session-object-actions-too-many-inventory-requests-in-progress").into()),
                    },
                );
                return;
            }
            self.tasks.pending.insert(
                object,
                LegacyTaskRead {
                    sim: addr,
                    sent: Instant::now(),
                    replacement: None,
                },
            );
            let mut m = RequestTaskInventory::default();
            m.agent_data.agent_id = self.agent_id();
            m.agent_data.session_id = self.session_id();
            m.inventory_data.local_id = local_id;
            self.send(addr, &m, true);
        }
    }

    pub(super) fn dispatch_object_actions(&mut self, from: SocketAddr, pkt: &IncomingPacket) -> Result<bool, aurora_msg::DecodeError> {
        if pkt.id == ReplyTaskInventory::ID {
            let m: ReplyTaskInventory = pkt.decode()?;
            let object = m.inventory_data.task_id;
            if !self.tasks.pending.get(&object).is_some_and(|read| read.sim == from) {
                return Ok(true);
            }
            let Some(read) = self.tasks.pending.remove(&object) else {
                return Ok(true);
            };
            if let Some(replacement) = read.replacement {
                // This reply belongs to the superseded request. Do not
                // publish it or start its Xfer; only now send the fresh read.
                if self.logout_started.is_none() && self.sim_for_handle(replacement.handle) == Some(replacement.sim) {
                    self.request_task_inventory(replacement.handle, replacement.local_id, object);
                } else {
                    self.task_inventory_timeout(object);
                }
                return Ok(true);
            }
            let filename = field_str(&m.inventory_data.filename);
            let serial = m.inventory_data.serial;
            if filename.is_empty() {
                emit(
                    self.sh,
                    NetEvent::TaskInventory {
                        object,
                        serial: Some(serial),
                        result: Ok(Vec::new()),
                    },
                );
            } else if self.tasks.xfers.len() < 16 {
                let id = Uuid::new_v4().as_u128() as u64;
                self.tasks.xfers.insert(
                    id,
                    TaskXfer {
                        object,
                        serial,
                        sim: from,
                        next: 0,
                        size: 0,
                        data: Vec::new(),
                        last: Instant::now(),
                        superseded: false,
                    },
                );
                let mut m = RequestXfer::default();
                m.xfer_id.id = id;
                m.xfer_id.filename = str_field(&filename);
                m.xfer_id.file_path = 4; // LL_PATH_CACHE on the simulator, never a local path
                m.xfer_id.delete_on_completion = true;
                m.xfer_id.v_file_type = -1;
                self.send(from, &m, true);
            } else {
                emit(
                    self.sh,
                    NetEvent::TaskInventory {
                        object,
                        serial: None,
                        result: Err(aurora_i18n::tr!("session-object-actions-too-many-inventory-transfers-in-progress").into()),
                    },
                );
            }
            return Ok(true);
        }
        if pkt.id == SendXferPacket::ID {
            let m: SendXferPacket = pkt.decode()?;
            let Some(x) = self.tasks.xfers.get_mut(&m.xfer_id.id).filter(|x| x.sim == from) else {
                return Ok(false);
            };
            let num = m.xfer_id.packet & !LAST;
            let Some(result) = x.append(m.xfer_id.packet, &m.data_packet.data) else {
                return Ok(true);
            };
            let mut ack = ConfirmXferPacket::default();
            ack.xfer_id.id = m.xfer_id.id;
            ack.xfer_id.packet = num;
            self.send(from, &ack, false);
            if !matches!(result, Ok(false))
                && let Some(x) = self.tasks.xfers.remove(&m.xfer_id.id)
                && !x.superseded
            {
                let result = if result.is_ok() && x.data.len() == x.size {
                    task_inventory::parse_legacy(&x.data)
                } else {
                    Err(aurora_i18n::tr!("session-object-actions-incomplete-or-invalid-inventory-transfer").into())
                };
                emit(
                    self.sh,
                    NetEvent::TaskInventory {
                        object: x.object,
                        serial: Some(x.serial),
                        result,
                    },
                );
            }
            return Ok(true);
        }
        if pkt.id == AbortXfer::ID {
            let m: AbortXfer = pkt.decode()?;
            if self.tasks.xfers.get(&m.xfer_id.id).is_some_and(|x| x.sim == from)
                && let Some(x) = self.tasks.xfers.remove(&m.xfer_id.id)
                && !x.superseded
            {
                emit(
                    self.sh,
                    NetEvent::TaskInventory {
                        object: x.object,
                        serial: None,
                        result: Err(aurora_i18n::tr!("session-object-actions-inventory-transfer-canceled-by-the-simulator").into()),
                    },
                );
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Sim;
    use super::super::script_dialog_tests::{received, test_session, test_shared};
    use super::*;
    use tokio::net::UdpSocket;

    fn legacy_reply(object: Uuid, serial: i16, filename: &str) -> IncomingPacket {
        let mut reply = ReplyTaskInventory::default();
        reply.inventory_data.task_id = object;
        reply.inventory_data.serial = serial;
        reply.inventory_data.filename = str_field(filename);
        let mut bytes = Vec::new();
        aurora_msg::build_packet(&reply, 1, true, false, &[], &mut bytes);
        aurora_msg::parse_packet(&bytes).unwrap()
    }

    #[tokio::test]
    async fn delayed_legacy_reply_cannot_satisfy_a_replacement_read() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let sim = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sim.local_addr().unwrap();
        let (events, results) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let mut session = test_session(&sh, sock.clone(), [(addr, Sim::new(addr, 10))].into(), addr);
        sock.writable().await.unwrap();
        let object = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);

        session.request_task_inventory(10, 11, object);
        assert_eq!(received::<RequestTaskInventory>(&sim, 1).await[0].inventory_data.local_id, 11);
        let sent = session.tasks.pending[&object].sent;
        session.request_task_inventory(10, 12, object);
        session.request_task_inventory(10, 13, object);
        session.request_task_inventory(10, 21, other);
        assert_eq!(received::<RequestTaskInventory>(&sim, 1).await[0].inventory_data.local_id, 21);
        assert_eq!(session.tasks.pending[&object].sent, sent);
        let mut packet = [0; 1500];
        assert!(sim.try_recv_from(&mut packet).is_err());

        // Neither a reply from another circuit nor the obsolete listing
        // may satisfy the new read. Only the latter releases the old slot.
        let old_reply = legacy_reply(object, 1, "obsolete-listing");
        let other_addr = SocketAddr::from(([127, 0, 0, 1], 1));
        assert!(session.dispatch_object_actions(other_addr, &old_reply).unwrap());
        assert_eq!(session.tasks.pending[&object].sent, sent);
        assert!(results.is_empty());
        assert!(session.dispatch_object_actions(addr, &old_reply).unwrap());
        assert_eq!(received::<RequestTaskInventory>(&sim, 1).await[0].inventory_data.local_id, 13);
        assert!(session.tasks.xfers.is_empty());
        assert!(results.is_empty());
        assert!(session.tasks.pending.contains_key(&other));
        assert!(session.tasks.pending[&object].replacement.is_none());

        assert!(session.dispatch_object_actions(addr, &legacy_reply(object, 2, "")).unwrap());
        assert!(matches!(
            results.try_recv().unwrap().1,
            NetEvent::TaskInventory { object: id, serial: Some(2), result: Ok(items) }
                if id == object && items.is_empty()
        ));
        assert!(!session.tasks.pending.contains_key(&object));
        assert!(results.is_empty());
        assert!(sim.try_recv_from(&mut packet).is_err());
    }

    #[tokio::test]
    async fn a_legacy_read_on_another_simulator_does_not_delay_a_new_read() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let old = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let new = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let old_addr = old.local_addr().unwrap();
        let new_addr = new.local_addr().unwrap();
        let (events, results) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let sims = [(old_addr, Sim::new(old_addr, 10)), (new_addr, Sim::new(new_addr, 20))].into();
        let mut session = test_session(&sh, sock.clone(), sims, old_addr);
        sock.writable().await.unwrap();
        let object = Uuid::from_u128(1);

        session.request_task_inventory(10, 11, object);
        assert_eq!(received::<RequestTaskInventory>(&old, 1).await[0].inventory_data.local_id, 11);
        session.request_task_inventory(20, 21, object);
        assert_eq!(received::<RequestTaskInventory>(&new, 1).await[0].inventory_data.local_id, 21);
        assert!(session.dispatch_object_actions(old_addr, &legacy_reply(object, 1, "")).unwrap());
        assert!(results.is_empty());
        assert!(session.dispatch_object_actions(new_addr, &legacy_reply(object, 2, "")).unwrap());
        assert!(matches!(
            results.try_recv().unwrap().1,
            NetEvent::TaskInventory { object: id, serial: Some(2), result: Ok(_) } if id == object
        ));
    }

    #[tokio::test]
    async fn expired_legacy_read_fails_the_deferred_read_once_without_sending_it() {
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let sim = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sim.local_addr().unwrap();
        let (events, results) = crossbeam_channel::unbounded();
        let sh = test_shared(events);
        let mut session = test_session(&sh, sock.clone(), [(addr, Sim::new(addr, 10))].into(), addr);
        sock.writable().await.unwrap();
        let object = Uuid::from_u128(1);

        session.request_task_inventory(10, 11, object);
        assert_eq!(received::<RequestTaskInventory>(&sim, 1).await[0].inventory_data.local_id, 11);
        session.tasks.pending.get_mut(&object).unwrap().sent = Instant::now() - Duration::from_secs(31);
        session.request_task_inventory(10, 12, object);
        session.expire_task_inventory();
        assert!(matches!(
            results.try_recv().unwrap().1,
            NetEvent::TaskInventory { object: id, serial: None, result: Err(_) } if id == object
        ));
        assert!(!session.tasks.pending.contains_key(&object));
        session.expire_task_inventory();
        assert!(session.dispatch_object_actions(addr, &legacy_reply(object, 1, "")).unwrap());
        assert!(results.is_empty());
        let mut packet = [0; 1500];
        assert!(sim.try_recv_from(&mut packet).is_err());

        session.request_task_inventory(10, 13, object);
        assert_eq!(received::<RequestTaskInventory>(&sim, 1).await[0].inventory_data.local_id, 13);
        assert!(session.dispatch_object_actions(addr, &legacy_reply(object, 2, "")).unwrap());
        assert!(matches!(
            results.try_recv().unwrap().1,
            NetEvent::TaskInventory { object: id, serial: Some(2), result: Ok(_) } if id == object
        ));
        assert!(results.is_empty());
    }

    fn xfer() -> TaskXfer {
        TaskXfer {
            object: Uuid::nil(),
            serial: 0,
            sim: SocketAddr::from(([127, 0, 0, 1], 1)),
            next: 0,
            size: 0,
            data: Vec::new(),
            last: Instant::now(),
            superseded: false,
        }
    }
    #[test]
    fn replaced_legacy_listing_can_finish_without_publishing() {
        let mut requests = TaskRequests::default();
        let mut old = xfer();
        let object = Uuid::from_u128(1);
        old.object = object;
        assert_eq!(old.append(0, &[2, 0, 0, 0, b'a']), Some(Ok(false)));
        requests.xfers.insert(42, old);
        requests.replace_request(object);
        let old = requests.xfers.get_mut(&42).unwrap();
        assert!(old.superseded);
        assert_eq!(old.append(LAST | 1, b"b"), Some(Ok(true)));
    }

    #[test]
    fn inventory_transfer_duplicate_order_last_and_bounds() {
        let mut x = xfer();
        let first = [3, 0, 0, 0, b'a'];
        assert_eq!(x.append(1, b"bc"), None);
        assert_eq!(x.append(0, &first), Some(Ok(false)));
        assert_eq!(x.append(0, &first), Some(Ok(false)));
        assert_eq!(x.data, b"a");
        assert_eq!(x.append(LAST | 1, b"bc"), Some(Ok(true)));
        assert_eq!(x.data, b"abc");
        assert_eq!(xfer().append(0, b"ab"), Some(Err(())));
        assert_eq!(xfer().append(LAST, &[1, 0, 0, 0, b'a', b'b']), Some(Err(())));
        assert_eq!(xfer().append(0, &((MAX_FILE + 1) as u32).to_le_bytes()), Some(Err(())));
    }
}

#[cfg(test)]
#[test]
fn replacing_task_inventory_request_retires_only_the_previous_listing_for_that_object() {
    let mut requests = TaskRequests::default();
    let object = Uuid::from_u128(1);
    let other = Uuid::from_u128(2);
    let previous = Arc::new(parking_lot::Mutex::new(true));
    let unrelated = Arc::new(parking_lot::Mutex::new(true));
    requests.caps.insert(object, Arc::clone(&previous));
    requests.caps.insert(other, Arc::clone(&unrelated));
    requests.replace_request(object);
    assert!(!*previous.lock());
    assert!(*unrelated.lock());
}
