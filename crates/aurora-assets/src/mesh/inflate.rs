//! Whole zlib streams from the mesh repository. The size of an expanded
//! level is unknown, but for dense meshes the packed vertex and index
//! arrays usually need less than twice the compressed size.

use std::ops::Range;
use std::sync::{Arc, Mutex, Weak};

use libdeflater::Decompressor;

use super::{AssetError, MAX_DECOMPRESSED_SIZE, inflate_capped};

const MAX_SCRATCH: usize = 5 << 19; // 2.5 MiB
const SLOTS: usize = 4;
static IDLE: Mutex<Vec<Buffer>> = Mutex::new(Vec::new());
static SKINS: Mutex<Vec<Buffer>> = Mutex::new(Vec::new());
const SKIN_LIMIT: usize = 512 << 10;

#[derive(Clone, Copy)]
enum Block {
    Level,
    Skin,
}

/// Identify a section by the allocation holding the HTTP reply and its
/// range in that reply. A weak reference prevents address reuse without
/// keeping the compressed bytes alive. Even Arc::make_mut detaches it.
struct Section {
    part: Weak<Vec<u8>>,
    range: Range<usize>,
}

impl Section {
    fn matches(&self, other: &Self) -> bool {
        self.part.ptr_eq(&other.part) && self.range == other.range
    }
}

#[derive(Default)]
struct Buffer {
    last: Option<(Section, usize)>,
    decoder: Decompressor,
    bytes: Vec<u8>,
}

impl Buffer {
    /// Prefer a buffer with the requested bytes. Otherwise recycle the
    /// oldest one, even if the viewer has used fewer than four workers.
    fn take(idle: &mut Vec<Self>, key: Option<&Section>) -> Option<Self> {
        if let Some(key) = key
            && let Some(i) = idle.iter().position(|b| b.last.as_ref().is_some_and(|(s, _)| s.matches(key)))
        {
            return Some(idle.remove(i));
        }
        if idle.is_empty() {
            return None;
        }
        let mut buffer = idle.remove(0);
        buffer.last = None;
        Some(buffer)
    }

    fn decode(&mut self, input: &[u8], block: Block) -> Option<&[u8]> {
        let n = input.len().min(MAX_DECOMPRESSED_SIZE);
        let (size, limit) = match block {
            Block::Level => {
                // Predict packed attributes and the index stream.
                let guess = n + n / 2 + if n < 1 << 20 { n / 8 } else { 0 };
                (guess.clamp(4096, MAX_DECOMPRESSED_SIZE).next_multiple_of(4096), MAX_SCRATCH)
            }
            // Two sets of 110 matrices plus names fit in 64 KiB. Most
            // of the zeros disappear in the compressed representation.
            Block::Skin => ((n * 8).clamp(64 << 10, SKIN_LIMIT).next_power_of_two(), SKIN_LIMIT),
        };
        if self.bytes.len() < size {
            self.bytes = vec![0; size];
        }
        let written = match self.decoder.zlib_decompress(input, &mut self.bytes) {
            Ok(len) => len,
            Err(libdeflater::DecompressionError::InsufficientSpace) if self.bytes.len() < limit => {
                let more = match block {
                    Block::Level => (n * 2 + n / 2).max(self.bytes.len() + 1).next_power_of_two().min(MAX_SCRATCH),
                    Block::Skin => SKIN_LIMIT,
                };
                self.bytes = vec![0; more];
                self.decoder.zlib_decompress(input, &mut self.bytes).ok()?
            }
            Err(_) => return None,
        };
        self.bytes.get(..written)
    }
}

/// Keep at most 10 MiB of idle level buffers and 2 MiB for skins. No
/// worker waits for a slot, and neither inflation nor parsing holds a lock.
pub(super) fn with_bytes<T>(input: &[u8], read: impl FnOnce(&[u8]) -> T) -> Result<T, AssetError> {
    use_buffer(input, None, Block::Level, read)
}

/// A skin must not evict a level that another variant can still reuse.
pub(super) fn with_skin<T>(input: &[u8], read: impl FnOnce(&[u8]) -> T) -> Result<T, AssetError> {
    use_buffer(input, None, Block::Skin, read)
}

pub(super) fn from_part<T>(part: &Arc<Vec<u8>>, range: Range<usize>, read: impl FnOnce(&[u8]) -> T) -> Result<T, AssetError> {
    let input = part.get(range.clone()).ok_or(AssetError::Truncated("compressed mesh section"))?;
    let key = Section {
        part: Arc::downgrade(part),
        range,
    };
    use_buffer(input, Some(key), Block::Level, read)
}

fn use_buffer<T>(input: &[u8], key: Option<Section>, block: Block, read: impl FnOnce(&[u8]) -> T) -> Result<T, AssetError> {
    let pool = match block {
        Block::Level => &IDLE,
        Block::Skin => &SKINS,
    };
    let mut buffer = pool
        .try_lock()
        .ok()
        .and_then(|mut idle| Buffer::take(&mut idle, key.as_ref()))
        .unwrap_or_default();
    let bytes = if let Some((_, len)) = &buffer.last {
        &buffer.bytes[..*len]
    } else if let Some(bytes) = buffer.decode(input, block) {
        bytes
    } else {
        // Highly compressible or malformed. Drop the failed guess first.
        // The streaming path grows only as needed and preserves errors
        // for truncated, oversized and invalid data.
        drop(buffer);
        return inflate_capped(input).map(|raw| read(&raw));
    };
    let len = bytes.len();
    let result = read(bytes);
    if buffer.bytes.capacity() <= MAX_SCRATCH
        && let Ok(mut idle) = pool.try_lock()
        && idle.len() < SLOTS
    {
        buffer.last = key.map(|section| (section, len));
        idle.push(buffer);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    fn compressed(bytes: &[u8]) -> Vec<u8> {
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(bytes).unwrap();
        z.finish().unwrap()
    }

    #[test]
    fn a_reused_buffer_exposes_only_the_current_stream() {
        let mut b = Buffer::default();
        for n in [25000, 127, 16384, 0] {
            let mut state = 143u32;
            let data: Vec<_> = (0..n)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    (state >> 24) as u8
                })
                .collect();
            let mut stream = compressed(&data);
            stream.extend_from_slice(b"trailing data");
            assert_eq!(b.decode(&stream, Block::Level).unwrap(), data);
        }
    }

    #[test]
    fn the_streaming_fallback_preserves_limits_and_errors() {
        let repeated = vec![19u8; MAX_SCRATCH + 1];
        let stream = compressed(&repeated);
        assert!(Buffer::default().decode(&stream, Block::Level).is_none());
        assert!(with_bytes(&stream, |bytes| bytes == repeated).unwrap());
        for n in [0, 1, stream.len() / 2, stream.len() - 1] {
            let expected = inflate_capped(&stream[..n]).unwrap_err();
            let err = with_bytes(&stream[..n], |_| ()).unwrap_err();
            assert_eq!(err.to_string(), expected.to_string());
        }
        let mut broken = stream;
        *broken.last_mut().unwrap() ^= 1;
        assert!(with_bytes(&broken, |_| ()).is_err());
    }

    #[test]
    fn dense_skins_retry_once_then_stream_and_do_not_expose_stale_bytes() {
        let mut b = Buffer::default();
        for n in [330_000, 61, 0] {
            let data = vec![33; n];
            assert_eq!(b.decode(&compressed(&data), Block::Skin).unwrap(), data);
            assert!(b.bytes.len() <= SKIN_LIMIT);
        }
        let data = vec![40; SKIN_LIMIT + 1];
        let stream = compressed(&data);
        assert!(b.decode(&stream, Block::Skin).is_none());
        assert!(with_skin(&stream, |bytes| bytes == data).unwrap());
        for n in [0, stream.len() / 2, stream.len() - 1] {
            let expected = inflate_capped(&stream[..n]).unwrap_err();
            let actual = with_skin(&stream[..n], |_| ()).unwrap_err();
            assert_eq!(expected.to_string(), actual.to_string());
        }
    }

    #[test]
    fn only_the_same_range_of_the_same_reply_can_hit() {
        let mut reply = Arc::new(vec![2; 200]);
        let key = |reply: &Arc<Vec<u8>>, range| Section {
            part: Arc::downgrade(reply),
            range,
        };
        let first = key(&reply, 0..100);
        let mut idle = vec![
            Buffer::default(),
            Buffer {
                last: Some((first, 61)),
                ..Buffer::default()
            },
        ];
        let exact = key(&reply, 0..100);
        let hit = Buffer::take(&mut idle, Some(&exact)).expect("available");
        assert_eq!(hit.last.as_ref().map(|(_, n)| *n), Some(61));
        assert_eq!(Arc::strong_count(&reply), 1);
        idle.push(hit);
        let other = key(&reply, 100..200);
        assert!(Buffer::take(&mut idle, Some(&other)).unwrap().last.is_none());
        let replacement = Arc::new(vec![2; 200]);
        assert!(!exact.matches(&key(&replacement, 0..100)));
        Arc::make_mut(&mut reply)[0] = 3;
        assert!(exact.part.upgrade().is_none());
        let changed = key(&reply, 0..100);
        assert!(Buffer::take(&mut idle, Some(&changed)).unwrap().last.is_none());
    }

    #[test]
    fn a_later_read_never_sees_a_different_level() {
        let a = compressed(&[7; 600]);
        let b = compressed(&[10; 700]);
        let mut part = Arc::new([&a[..], &b[..]].concat());
        for _ in 0..3 {
            from_part(&part, 0..a.len(), |bytes| assert_eq!(bytes, [7; 600])).unwrap();
            from_part(&part, a.len()..part.len(), |bytes| assert_eq!(bytes, [10; 700])).unwrap();
            with_bytes(&b, |bytes| assert_eq!(bytes, [10; 700])).unwrap();
        }
        assert!(from_part(&part, a.len()..part.len() + 1, |_| ()).is_err());
        Arc::make_mut(&mut part)[0] ^= 1;
        assert!(from_part(&part, 0..a.len(), |_| ()).is_err());
    }

    #[test]
    fn a_nested_read_cannot_reuse_live_output() {
        let inner = compressed(&[2; 300]);
        let outer = compressed(&[1; 300]);
        with_bytes(&outer, |bytes| {
            assert_eq!(bytes, [1; 300]);
            with_bytes(&inner, |data| assert_eq!(data, [2; 300])).unwrap();
            assert_eq!(bytes, [1; 300]);
        })
        .unwrap();
    }
}
