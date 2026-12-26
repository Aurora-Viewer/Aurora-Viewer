//! What closes the records. The viewer gives the implementation it has, a
//! cipher with nonces of 12 bytes and tags of 16, such as AES-256-GCM or
//! ChaCha20-Poly1305, under keys derived from the installation's.

/// The source of the keys: one for each run of a segment, which is what one
/// viewer writes there before it stops.
pub trait Seal: Send + Sync {
    /// 16 bytes that no other call has given. The first eight, of which a
    /// segment also makes its name, are from the system's random source. None:
    /// nothing gets written.
    fn salt(&self) -> Option<[u8; 16]>;

    /// The key that belongs to this salt: the same for the same salt and the
    /// same installation, and for nothing else. The salt comes back as it was
    /// given: it may tell which cipher closed the run.
    fn key(&self, salt: &[u8; 16]) -> Option<Box<dyn Key>>;
}

/// The key of one run. A nonce is a place in one of the two files of the
/// segment, and a place is written once: under one key, no nonce ever closes
/// two things.
pub trait Key: Send + Sync {
    /// Closes `data` in place. The tag holds `data`, `nonce` and `bound`
    /// together. None: it could not be done.
    fn seal(&self, nonce: [u8; 12], bound: &[u8], data: &mut [u8]) -> Option<[u8; 16]>;

    /// Opens `data` in place. False: these are not the bytes, the place or the
    /// texture that were closed under this tag, and `data` is worthless.
    #[must_use]
    fn open(&self, nonce: [u8; 12], bound: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool;
}

/// A place in one of the two files of a segment.
#[derive(Clone, Copy)]
pub enum Place {
    Data(u64),
    Index(u64),
}

impl Place {
    pub fn nonce(self) -> [u8; 12] {
        let (file, at) = match self {
            Place::Data(at) => (0u32, at),
            Place::Index(at) => (1, at),
        };
        let mut nonce = [0; 12];
        nonce[..4].copy_from_slice(&file.to_le_bytes());
        nonce[4..].copy_from_slice(&at.to_le_bytes());
        nonce
    }
}
