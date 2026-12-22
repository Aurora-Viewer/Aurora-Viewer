//! Shared mesh sections. Keep expanded levels available to other variants
//! while parsing, keyed by an immutable range in the same live HTTP reply.

use std::ops::Range;
use std::sync::{Arc, Mutex, Weak};

use super::{AssetError, MAX_DECOMPRESSED_SIZE, zlib};

const MAX_SCRATCH: usize = 5 << 19; // 2.5 MiB
const SKIN_LIMIT: usize = 512 << 10;
const SLOTS: usize = 4;
static LEVELS: Mutex<Vec<Buffer>> = Mutex::new(Vec::new());
static SKINS: Mutex<Vec<Buffer>> = Mutex::new(Vec::new());

/// A weak reference prevents address reuse without keeping the compressed
/// bytes alive. Even Arc::make_mut detaches it.
struct Section {
    part: Weak<Vec<u8>>,
    range: Range<usize>,
}

impl Section {
    fn matches(&self, other: &Self) -> bool {
        self.part.ptr_eq(&other.part) && self.range == other.range
    }
}

enum Lease {
    Hit(Arc<Vec<u8>>),
    Scratch(Vec<u8>),
}

struct Buffer {
    section: Option<Section>,
    bytes: Arc<Vec<u8>>,
}

impl Buffer {
    /// Promote a hit and share its bytes. On a miss, recycle expired
    /// entries first, then the least recently used level when full.
    fn take(pool: &mut Vec<Self>, key: Option<&Section>) -> Lease {
        if let Some(key) = key
            && let Some(i) = pool.iter().position(|b| b.section.as_ref().is_some_and(|s| s.matches(key)))
        {
            let hit = pool.remove(i);
            let bytes = hit.bytes.clone();
            pool.push(hit);
            return Lease::Hit(bytes);
        }
        let expired = pool
            .iter()
            .position(|b| b.section.as_ref().is_none_or(|s| s.part.strong_count() == 0));
        if let Some(i) = expired.or_else(|| (pool.len() == SLOTS).then_some(0)) {
            return Lease::Scratch(Arc::try_unwrap(pool.remove(i).bytes).unwrap_or_default());
        }
        Lease::Scratch(Vec::new())
    }
}

/// Keep at most 10 MiB of expanded levels and 2 MiB of skins. No worker
/// waits for a slot. Neither inflation nor parsing holds the pool lock.
pub(super) fn with_bytes<T>(input: &[u8], read: impl FnOnce(&[u8]) -> T) -> Result<T, AssetError> {
    use_buffer(&LEVELS, MAX_SCRATCH, input, None, read)
}

pub(super) fn with_skin<T>(input: &[u8], read: impl FnOnce(&[u8]) -> T) -> Result<T, AssetError> {
    use_buffer(&SKINS, SKIN_LIMIT, input, None, read)
}

pub(super) fn from_part<T>(part: &Arc<Vec<u8>>, range: Range<usize>, read: impl FnOnce(&[u8]) -> T) -> Result<T, AssetError> {
    let input = part.get(range.clone()).ok_or(AssetError::Truncated("compressed mesh section"))?;
    let key = Section {
        part: Arc::downgrade(part),
        range,
    };
    use_buffer(&LEVELS, MAX_SCRATCH, input, Some(key), read)
}

fn use_buffer<T>(
    pool: &Mutex<Vec<Buffer>>,
    limit: usize,
    input: &[u8],
    key: Option<Section>,
    read: impl FnOnce(&[u8]) -> T,
) -> Result<T, AssetError> {
    let lease = pool.try_lock().map(|mut slots| Buffer::take(&mut slots, key.as_ref()));
    let mut bytes = match lease {
        Ok(Lease::Hit(bytes)) => return Ok(read(&bytes)),
        Ok(Lease::Scratch(bytes)) => bytes,
        Err(_) => Vec::new(),
    };
    let guess = if limit == SKIN_LIMIT {
        input.len().saturating_mul(8).clamp(4096, SKIN_LIMIT)
    } else {
        input.len().saturating_add(input.len() / 2).clamp(4096, MAX_DECOMPRESSED_SIZE)
    };
    // Reuse initialized space. Only the prefix written by this decode
    // counts as history, and expand truncates it to the verified length.
    bytes.reserve_exact(guess.next_power_of_two().saturating_sub(bytes.len()));
    zlib::expand(input, &mut bytes)?;
    if bytes.capacity() <= limit
        && let Ok(mut slots) = pool.try_lock()
        && slots.len() < SLOTS
    {
        let shared = Arc::new(bytes);
        slots.push(Buffer {
            section: key,
            bytes: shared.clone(),
        });
        drop(slots);
        return Ok(read(&shared));
    }
    Ok(read(&bytes))
}

#[cfg(test)]
mod tests {
    use super::super::inflate_capped;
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
        let mut bytes = Vec::new();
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
            zlib::expand(&stream, &mut bytes).unwrap();
            assert_eq!(bytes, data);
        }
    }

    #[test]
    fn levels_can_outgrow_the_pool_without_changing_error_handling() {
        let repeated = vec![19u8; MAX_SCRATCH + 1];
        let stream = compressed(&repeated);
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
    fn dense_skins_can_outgrow_the_pool_and_do_not_expose_stale_bytes() {
        for n in [330_000, 61, 0] {
            let data = vec![33; n];
            assert!(with_skin(&compressed(&data), |bytes| bytes == data).unwrap());
        }
        let data = vec![40; SKIN_LIMIT + 1];
        let stream = compressed(&data);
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
        let mut pool = vec![Buffer {
            section: Some(key(&reply, 0..100)),
            bytes: Arc::new(vec![5; 61]),
        }];
        let exact = key(&reply, 0..100);
        let Lease::Hit(hit) = Buffer::take(&mut pool, Some(&exact)) else {
            panic!("miss")
        };
        assert_eq!(hit.len(), 61);
        assert!(Arc::ptr_eq(&hit, &pool[0].bytes));
        assert_eq!(Arc::strong_count(&reply), 1);
        assert!(matches!(Buffer::take(&mut pool, Some(&key(&reply, 100..200))), Lease::Scratch(_)));
        let replacement = Arc::new(vec![2; 200]);
        assert!(!exact.matches(&key(&replacement, 0..100)));
        Arc::make_mut(&mut reply)[0] = 3;
        assert!(exact.part.upgrade().is_none());
        let changed = key(&reply, 0..100);
        assert!(matches!(Buffer::take(&mut pool, Some(&changed)), Lease::Scratch(_)));
        assert_eq!(hit.as_slice(), [5; 61]);
    }

    #[test]
    fn four_interleaved_levels_remain_available_during_parsing() {
        let pool = Mutex::new(Vec::new());
        let reply = Arc::new(vec![1; 4]);
        let key = |i| {
            Some(Section {
                part: Arc::downgrade(&reply),
                range: i..i + 1,
            })
        };
        for i in 0..4 {
            use_buffer(&pool, MAX_SCRATCH, &compressed(&[i as u8; 100]), key(i), |outer| {
                use_buffer(&pool, MAX_SCRATCH, &[], key(i), |inner| {
                    assert!(std::ptr::eq(inner, outer));
                })
                .unwrap();
            })
            .unwrap();
        }
        for i in 0..4 {
            use_buffer(&pool, MAX_SCRATCH, &[], key(i), |bytes| assert_eq!(bytes, [i as u8; 100])).unwrap();
        }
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
