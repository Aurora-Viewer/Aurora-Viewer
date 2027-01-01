//! The VMC protocol (Virtual Motion Capture's, OSC over UDP): what VTuber
//! tracking apps send (XR Animator, VSeeFace, phone face trackers such as
//! Waidayo), received on a port of this PC. Only the avatar's bones
//! (`/VMC/Ext/Bone/Pos`, Unity's humanoid names, local rotations in Unity's
//! axes) and expressions (`/VMC/Ext/Blend/Val`, applied at
//! `/VMC/Ext/Blend/Apply`) are read; nothing is ever sent back.

use glam::Quat;
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// VMC's usual port (the receiving side's default in every app).
pub const DEFAULT_PORT: u16 = 39539;

/// One OSC argument this reader keeps.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Int(i32),
    Float(f32),
    Text(String),
}

/// OSC's strings: zero-terminated, padded to four bytes.
fn text(data: &[u8], at: &mut usize) -> Option<String> {
    let rest = data.get(*at..)?;
    let end = rest.iter().position(|b| *b == 0)?;
    let s = std::str::from_utf8(&rest[..end]).ok()?.to_owned();
    *at += (end + 4) & !3;
    Some(s)
}

fn word(data: &[u8], at: &mut usize) -> Option<[u8; 4]> {
    let w = data.get(*at..*at + 4)?.try_into().ok()?;
    *at += 4;
    Some(w)
}

/// Every message of a packet (a bundle's, nested ones included), as its
/// address and arguments; whatever does not parse is left out.
pub fn messages(data: &[u8]) -> Vec<(String, Vec<Arg>)> {
    let mut out = Vec::new();
    parse(data, &mut out, 0);
    out
}

fn parse(data: &[u8], out: &mut Vec<(String, Vec<Arg>)>, depth: u32) {
    if depth > 8 {
        return;
    }
    if data.starts_with(b"#bundle\0") {
        // the tag, then the time tag, then sized elements
        let mut at = 16;
        while let Some(size) = word(data, &mut at) {
            let size = i32::from_be_bytes(size);
            let Ok(size) = usize::try_from(size) else { return };
            let Some(element) = data.get(at..at.saturating_add(size)) else {
                return;
            };
            parse(element, out, depth + 1);
            at += size;
        }
        return;
    }
    let mut at = 0;
    let Some(address) = text(data, &mut at) else { return };
    let Some(tags) = text(data, &mut at) else { return };
    let Some(tags) = tags.strip_prefix(',') else { return };
    let mut args = Vec::new();
    for tag in tags.chars() {
        match tag {
            'i' => match word(data, &mut at) {
                Some(w) => args.push(Arg::Int(i32::from_be_bytes(w))),
                None => return,
            },
            'f' => match word(data, &mut at) {
                Some(w) => args.push(Arg::Float(f32::from_be_bytes(w))),
                None => return,
            },
            's' => match text(data, &mut at) {
                Some(s) => args.push(Arg::Text(s)),
                None => return,
            },
            'd' | 'h' | 't' => at += 8,
            'b' => {
                let Some(len) = word(data, &mut at) else { return };
                let Ok(len) = usize::try_from(i32::from_be_bytes(len)) else {
                    return;
                };
                at += (len + 3) & !3;
            }
            'T' | 'F' | 'N' | 'I' => {}
            _ => return,
        }
    }
    out.push((address, args));
}

/// What the app sent last.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// Unity humanoid bone name → local rotation, Unity's axes (x right,
    /// y up, z forward, left-handed).
    pub bones: HashMap<String, Quat>,
    /// Expression name (VRM presets, or ARKit's 52 with "perfect sync")
    /// → 0..1.
    pub shapes: HashMap<String, f32>,
    pub at: Option<Instant>,
    pub from: Option<SocketAddr>,
    pub packets: u64,
}

impl State {
    /// One message into the state; `pending` holds the expressions until
    /// the app applies them.
    pub fn take(&mut self, address: &str, args: &[Arg], pending: &mut HashMap<String, f32>) {
        let f = |i: usize| match args.get(i) {
            Some(Arg::Float(v)) if v.is_finite() => Some(*v),
            _ => None,
        };
        match address {
            "/VMC/Ext/Bone/Pos" => {
                if let (Some(Arg::Text(name)), Some(x), Some(y), Some(z), Some(w)) = (args.first(), f(4), f(5), f(6), f(7)) {
                    let q = Quat::from_xyzw(x, y, z, w);
                    let norm = q.length_squared();
                    // finite parts can still have an infinite norm
                    if norm.is_finite() && norm > 0.5 {
                        bounded_insert(&mut self.bones, MAX_BONES, name, q.normalize());
                    }
                }
            }
            "/VMC/Ext/Blend/Val" => {
                if let (Some(Arg::Text(name)), Some(v)) = (args.first(), f(1)) {
                    bounded_insert(pending, MAX_SHAPES, name, v.clamp(0.0, 1.0));
                }
            }
            "/VMC/Ext/Blend/Apply" => {
                for (name, v) in pending.drain() {
                    bounded_insert(&mut self.shapes, MAX_SHAPES, &name, v);
                }
            }
            _ => {}
        }
    }
}

/// A humanoid has 55 bones, and ARKit's 52 expressions with the VRM presets
/// stay well under 256: the caps only stop a sender (anyone on the network
/// can reach the port) from growing the maps without end.
const MAX_BONES: usize = 128;
const MAX_SHAPES: usize = 256;

/// Updates a name already known, and adds a new one only while under `cap`.
fn bounded_insert<V>(map: &mut HashMap<String, V>, cap: usize, name: &str, value: V) {
    if let Some(slot) = map.get_mut(name) {
        *slot = value;
    } else if map.len() < cap {
        map.insert(name.to_owned(), value);
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<Arc<State>>,
    stop: AtomicBool,
}

/// The listening socket and its thread.
pub struct Receiver {
    shared: Arc<Shared>,
    pub port: u16,
}

impl Receiver {
    /// Listens on `port`, to the programs of this PC alone, or with
    /// `network` to its local network too (a phone sends over the Wi-Fi).
    pub fn start(port: u16, network: bool) -> Result<Self, String> {
        let address = if network { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST };
        // proxy-guard: a local listener: it only receives what a tracking app on
        // this PC or the home network sends, and never connects out
        let socket = UdpSocket::bind((address, port)).map_err(|e| format!("port {port}: {e}"))?;
        socket
            .set_read_timeout(Some(Duration::from_millis(250)))
            .map_err(|e| e.to_string())?;
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        std::thread::Builder::new()
            .name("vtuber vmc".into())
            .spawn(move || {
                let mut buffer = vec![0u8; 65536];
                let mut pending = HashMap::new();
                log::info!("vtuber: VMC listening on {address}, port {port}");
                while !s.stop.load(Ordering::Relaxed) {
                    let Ok((len, from)) = socket.recv_from(&mut buffer) else { continue };
                    let mut state = State::clone(&s.state.lock().unwrap_or_else(|e| e.into_inner()));
                    for (address, args) in messages(&buffer[..len]) {
                        state.take(&address, &args, &mut pending);
                    }
                    if state.from.is_none() {
                        log::info!("vtuber: VMC data from {from}");
                    }
                    state.at = Some(Instant::now());
                    state.from = Some(from);
                    state.packets += 1;
                    *s.state.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(state);
                }
                // the port first: `Closing` reads the end of `s` as the port free
                drop(socket);
                drop(s);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { shared, port })
    }

    /// Tells, once this receiver is dropped, when its port is free.
    pub fn closing(&self) -> Closing {
        Closing(Arc::downgrade(&self.shared))
    }

    pub fn latest(&self) -> Arc<State> {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// A receiver being dropped: its thread keeps the port for a moment more.
pub struct Closing(Weak<Shared>);

impl Closing {
    /// The port is free again.
    pub fn done(&self) -> bool {
        self.0.strong_count() == 0
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    fn message(address: &str, args: &[Arg]) -> Vec<u8> {
        let mut tags = String::from(",");
        let mut body = Vec::new();
        for a in args {
            match a {
                Arg::Int(i) => {
                    tags.push('i');
                    body.extend(i.to_be_bytes());
                }
                Arg::Float(f) => {
                    tags.push('f');
                    body.extend(f.to_be_bytes());
                }
                Arg::Text(s) => {
                    tags.push('s');
                    body.extend(pad(s));
                }
            }
        }
        let mut out = pad(address);
        out.extend(pad(&tags));
        out.extend(body);
        out
    }

    #[test]
    fn a_bundle_of_bones_and_expressions_is_read() {
        let bone = message(
            "/VMC/Ext/Bone/Pos",
            &[
                Arg::Text("Head".into()),
                Arg::Float(0.0),
                Arg::Float(1.5),
                Arg::Float(0.0),
                Arg::Float(0.0),
                Arg::Float(0.0),
                Arg::Float(0.0),
                Arg::Float(1.0),
            ],
        );
        let blend = message("/VMC/Ext/Blend/Val", &[Arg::Text("Blink_L".into()), Arg::Float(0.8)]);
        let apply = message("/VMC/Ext/Blend/Apply", &[]);
        let mut bundle = b"#bundle\0".to_vec();
        bundle.extend([0u8; 8]);
        for m in [&bone, &blend, &apply] {
            bundle.extend((m.len() as i32).to_be_bytes());
            bundle.extend(m);
        }
        let mut state = State::default();
        let mut pending = HashMap::new();
        for (a, args) in messages(&bundle) {
            state.take(&a, &args, &mut pending);
        }
        assert_eq!(state.bones.get("Head"), Some(&Quat::IDENTITY));
        assert_eq!(state.shapes.get("Blink_L"), Some(&0.8));
    }

    #[test]
    fn a_turn_with_an_infinite_norm_keeps_the_last_one() {
        let bone = |x: f32, w: f32| {
            let mut args = vec![Arg::Text("Head".into())];
            args.extend([0.0, 0.0, 0.0, x, 0.0, 0.0, w].map(Arg::Float));
            args
        };
        let mut state = State::default();
        let mut pending = HashMap::new();
        state.take("/VMC/Ext/Bone/Pos", &bone(1.0, 0.0), &mut pending);
        let kept = state.bones["Head"];
        state.take("/VMC/Ext/Bone/Pos", &bone(f32::MAX, 1.0), &mut pending);
        assert_eq!(state.bones["Head"], kept);
    }

    #[test]
    fn the_expressions_stay_bounded_and_known_ones_keep_updating() {
        let mut state = State::default();
        let mut pending = HashMap::new();
        for i in 0..1000 {
            state.take("/VMC/Ext/Blend/Val", &[Arg::Text(format!("x{i}")), Arg::Float(0.5)], &mut pending);
            state.take("/VMC/Ext/Blend/Apply", &[], &mut pending);
        }
        assert_eq!(state.shapes.len(), MAX_SHAPES);
        let known = state.shapes.keys().next().cloned().expect("a shape");
        state.take("/VMC/Ext/Blend/Val", &[Arg::Text(known.clone()), Arg::Float(0.9)], &mut pending);
        state.take("/VMC/Ext/Blend/Apply", &[], &mut pending);
        assert_eq!(state.shapes.get(&known), Some(&0.9));
    }

    #[test]
    fn broken_packets_are_left_out() {
        assert!(messages(b"").is_empty());
        assert!(messages(b"/VMC").is_empty());
        let mut bundle = b"#bundle\0".to_vec();
        bundle.extend([0u8; 8]);
        bundle.extend(1000i32.to_be_bytes());
        assert!(messages(&bundle).is_empty());
    }
}
