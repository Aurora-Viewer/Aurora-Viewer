//! Bytes of the caller, looked at once.

use super::order::Bytes;

/// What the caller shares, and where its bytes are. It is asked for them once: a type of the caller's may show others the next time, and
/// what was read of a file has to hold until its texture is over.
#[derive(Clone)]
pub struct Shared {
    bytes: *const [u8],
    _owner: Bytes,
}

// SAFETY: `Bytes` may go to other threads, and all that these do is to read what the pointer leads to.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

impl Shared {
    pub fn new(owner: Bytes) -> Shared {
        Shared {
            bytes: (*owner).as_ref(),
            _owner: owner,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the slice was lent for as long as its owner is; and he is lent for as long as somebody holds him.
        unsafe { &*self.bytes }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    /// Bytes that are others each time.
    struct Fickle([Vec<u8>; 2], AtomicUsize);

    impl AsRef<[u8]> for Fickle {
        fn as_ref(&self) -> &[u8] {
            &self.0[self.1.fetch_add(1, Relaxed) % 2]
        }
    }

    #[test]
    fn the_bytes_stay_the_same() {
        let shared = Shared::new(Arc::new(Fickle([vec![1; 5], vec![2; 3]], AtomicUsize::new(0))));
        let other = shared.clone();
        assert_eq!(shared.bytes(), [1; 5]);
        drop(shared);
        assert_eq!(other.bytes(), [1; 5]);
    }
}
