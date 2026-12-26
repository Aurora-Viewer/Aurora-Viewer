//! The file format of the disk cache store (`cache/store`): the assets the
//! viewer keeps on disk (textures, meshes, materials, animations, sounds,
//! objects, inventory), sealed under a key of the installation, which the
//! viewer draws at random once and keeps in the system's credential store
//! (`aurora-viewer/src/cache_key.rs`).
//!
//! Two ciphers, both of `ring` ([`Cipher`]): AES-256-GCM where the processor
//! has instructions for it, ChaCha20-Poly1305 where it has none. What is
//! sealed says with which, and opens on any processor.
//!
//! Layout of a file: the cipher's magic, 16 random bytes of salt and the plain
//! length (u64, little endian) make the header, which every chunk
//! authenticates; then the plain bytes in chunks of [`CHUNK`], each followed
//! by its 16-byte tag (at least one chunk: an empty file still has its tag).
//! Each file has its own key, HKDF-SHA256 of the installation key and its
//! salt, so a chunk's nonce can simply be its index without ever repeating
//! under a key. The chunks let a reader decrypt only what it reads
//! ([`Reader`]: the transcoded texture cache reads the coarse levels at the
//! end of a file).
//!
//! The store reads only its own format: [`Key::open`] and [`Reader::new`]
//! give an error for a file without the magic, a cache miss like a damaged
//! one. The `_or_plain` readers take such a file as it is, for the callers
//! whose sources are plain files (the demo's, the files tests write by
//! hand).
//!
//! With hardware AES and carry-less multiply: about 13 GB/s on one core, some
//! 12 µs for a texture of the cache.
//!
//! The store's file names derive from the installation key too
//! ([`Names`]): an HMAC-SHA256 of the asset id, under a key of its own
//! (HKDF of the installation key), so that a name says nothing of the asset
//! without the key.

use ring::aead::{self, Aad, LessSafeKey, Nonce};
use ring::rand::{SecureRandom, SystemRandom};
use ring::{hkdf, hmac};
use std::io::{self, Read, Seek, SeekFrom};

const SALT: usize = 16;
/// Magic, salt, plain length.
pub const HEADER: usize = 4 + SALT + 8;
/// Plain bytes per chunk.
pub const CHUNK: usize = 64 << 10;
const TAG: usize = 16;
/// How the salt of a run of the texture pack ends, when ChaCha20 seals it. (One
/// that ends so by chance is not drawn for AES.)
const PACK_CHACHA: &[u8; 4] = b"CC20";
const NAMES_SALT: &[u8] = b"aurora cache names";
const NAMES_INFO: &[u8] = b"aurora cache names v1";
const SEED_INFO: &[u8] = b"aurora cache seed v1";
const DEMO_INFO: &[u8] = b"aurora demo packs v1";
/// Hex digits of a store file name (128 bits of the HMAC).
pub const NAME_LEN: usize = 32;

/// What seals. A processor without instructions for AES takes 22 cycles a byte
/// for it, and 3.4 for ChaCha20 (a Core i3-3240, 2026-12-24): a texture read
/// from the disk took a tenth longer for it. One that has them takes 0.3, and
/// 1.2 for ChaCha20 (a 12900K).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cipher {
    Aes,
    ChaCha,
}

impl Cipher {
    /// The faster one on this processor, which the standard library asks only
    /// once. (Aurora's other processors have both.)
    fn here() -> Self {
        #[cfg(target_arch = "x86_64")]
        let has = [
            std::arch::is_x86_feature_detected!("aes"),
            std::arch::is_x86_feature_detected!("pclmulqdq"),
        ];
        #[cfg(not(target_arch = "x86_64"))]
        let has = [true, true];
        Self::with(has)
    }

    /// With hardware AES and carry-less multiply, or without.
    fn with(has: [bool; 2]) -> Self {
        if has == [true, true] { Cipher::Aes } else { Cipher::ChaCha }
    }

    fn algorithm(self) -> &'static aead::Algorithm {
        match self {
            Cipher::Aes => &aead::AES_256_GCM,
            Cipher::ChaCha => &aead::CHACHA20_POLY1305,
        }
    }

    /// How a file that it sealed begins.
    fn magic(self) -> &'static [u8; 4] {
        match self {
            Cipher::Aes => b"AUSL",
            Cipher::ChaCha => b"AUSC",
        }
    }

    /// The one that sealed the file of this header.
    fn of_file(head: &[u8]) -> Option<Self> {
        [Cipher::Aes, Cipher::ChaCha]
            .into_iter()
            .find(|cipher| head.starts_with(cipher.magic()))
    }

    /// The one that sealed the run of the texture pack of this salt.
    fn of_run(salt: &[u8; 16]) -> Self {
        if salt.ends_with(PACK_CHACHA) { Cipher::ChaCha } else { Cipher::Aes }
    }

    /// The salt of a run that it will seal, from 16 random bytes.
    fn mark_run(self, salt: &mut [u8; 16]) {
        match self {
            Cipher::Aes => salt[15] ^= u8::from(salt.ends_with(PACK_CHACHA)),
            Cipher::ChaCha => salt[12..].copy_from_slice(PACK_CHACHA),
        }
    }

    /// What its keys are for: a file, or a run of the texture pack.
    fn info(self, pack: bool) -> &'static [u8] {
        match (self, pack) {
            (Cipher::Aes, false) => b"aurora cache file v1",
            (Cipher::Aes, true) => b"aurora texture pack v1",
            (Cipher::ChaCha, false) => b"aurora cache file v1, ChaCha20",
            (Cipher::ChaCha, true) => b"aurora texture pack v1, ChaCha20",
        }
    }

    /// The key that a salt gives.
    fn key(self, installation: &Key, salt: &[u8], pack: bool) -> io::Result<LessSafeKey> {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(&installation.0);
        let info = [self.info(pack)];
        let okm = prk
            .expand(&info, self.algorithm())
            .map_err(|_| io::Error::other("sealed cache file: key derivation"))?;
        Ok(LessSafeKey::new(aead::UnboundKey::from(okm)))
    }
}

/// The installation key. Its bytes never reach a log (no `Debug` of them).
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("sealed cache file: {what}"))
}

fn chunks(len: u64) -> u64 {
    len.div_ceil(CHUNK as u64).max(1)
}

/// The size on disk of a sealed file of `len` plain bytes.
pub fn sealed_len(len: u64) -> u64 {
    HEADER as u64 + len + chunks(len) * TAG as u64
}

fn nonce(chunk: u64) -> Nonce {
    let mut n = [0u8; aead::NONCE_LEN];
    n[4..].copy_from_slice(&chunk.to_be_bytes());
    Nonce::assume_unique_for_key(n)
}

/// Whether these bytes start like a sealed file.
pub fn is_sealed(head: &[u8]) -> bool {
    head.len() >= HEADER && Cipher::of_file(head).is_some()
}

fn plain_len(header: &[u8; HEADER]) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&header[4 + SALT..]);
    u64::from_le_bytes(b)
}

impl Key {
    pub fn from_bytes(bytes: [u8; 32]) -> Key {
        Key(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// A new key from the system's random source (None if it fails).
    pub fn random() -> Option<Key> {
        let mut k = [0u8; 32];
        SystemRandom::new().fill(&mut k).ok()?;
        Some(Key(k))
    }

    fn file_key(&self, header: &[u8; HEADER]) -> io::Result<LessSafeKey> {
        let cipher = Cipher::of_file(header).ok_or_else(|| invalid("not in the store format"))?;
        cipher.key(self, &header[4..4 + SALT], false)
    }

    /// The key of the store's file names.
    pub fn names(&self) -> Names {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, NAMES_SALT).extract(&self.0);
        // (HKDF refuses only an output longer than 255 hashes: this one is one)
        let okm = prk.expand(&[NAMES_INFO], hmac::HMAC_SHA256).expect("one SHA-256 output");
        Names(hmac::Key::from(okm))
    }

    /// The secret of the names that the store makes from the content of what it
    /// keeps, with a hash of its own (`scene/tangent_cache/face_key.rs` in the
    /// viewer).
    pub fn seed(&self) -> [u64; 4] {
        self.derived(SEED_INFO).map(u64::from_le_bytes)
    }

    /// The key for the packs of the offline demo: nothing that the real sessions
    /// keep in theirs opens under it, nor the other way round.
    pub fn for_demo(&self) -> Key {
        let mut key = [0; 32];
        key.copy_from_slice(self.derived(DEMO_INFO).as_flattened());
        Key(key)
    }

    /// 32 bytes made from this key, for one use.
    fn derived(&self, info: &[u8]) -> [[u8; 8]; 4] {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, NAMES_SALT).extract(&self.0);
        let mut bytes = [[0; 8]; 4];
        let info = [info];
        // (as above, and this is the length of that one output)
        let okm = prk.expand(&info, hkdf::HKDF_SHA256).expect("one SHA-256 output");
        okm.fill(bytes.as_flattened_mut()).expect("32 bytes");
        bytes
    }

    /// The key of one run of the texture pack, from the salt of that run.
    pub fn pack(&self, salt: &[u8; 16]) -> Option<PackKey> {
        Cipher::of_run(salt).key(self, salt, true).ok().map(PackKey)
    }

    /// A salt for [`Key::pack`] from the system's random source, but for the
    /// mark of a cipher.
    pub fn pack_salt() -> Option<[u8; 16]> {
        let mut salt = [0; 16];
        SystemRandom::new().fill(&mut salt).ok()?;
        Cipher::here().mark_run(&mut salt);
        Some(salt)
    }

    /// A new file's header, with a fresh salt, and the key of that file.
    fn new_file(&self, cipher: Cipher, len: usize) -> io::Result<([u8; HEADER], LessSafeKey)> {
        let mut header = [0u8; HEADER];
        header[..4].copy_from_slice(cipher.magic());
        SystemRandom::new()
            .fill(&mut header[4..4 + SALT])
            .map_err(|_| io::Error::other("sealed cache file: no random source"))?;
        header[4 + SALT..].copy_from_slice(&(len as u64).to_le_bytes());
        let key = self.file_key(&header)?;
        Ok((header, key))
    }

    /// The sealed file of `plain`.
    pub fn seal(&self, plain: &[u8]) -> io::Result<Vec<u8>> {
        self.seal_with(Cipher::here(), plain)
    }

    fn seal_with(&self, cipher: Cipher, plain: &[u8]) -> io::Result<Vec<u8>> {
        let (header, key) = self.new_file(cipher, plain.len())?;
        let mut out = Vec::with_capacity(sealed_len(plain.len() as u64) as usize);
        out.extend_from_slice(&header);
        let mut parts: Vec<&[u8]> = plain.chunks(CHUNK).collect();
        if parts.is_empty() {
            parts.push(&[]);
        }
        for (i, part) in parts.into_iter().enumerate() {
            let start = out.len();
            out.extend_from_slice(part);
            let tag = key
                .seal_in_place_separate_tag(nonce(i as u64), Aad::from(&header), &mut out[start..])
                .map_err(|_| io::Error::other("sealed cache file: encryption"))?;
            out.extend_from_slice(tag.as_ref());
        }
        Ok(out)
    }

    /// [`Key::seal`] written to `out` one chunk at a time: the same file,
    /// without its sealed copy in memory, only one chunk's. For the large
    /// files (the inventory cache: a sealed copy of over 100 MB, on top of
    /// the encoding whose growth failed on a PC out of memory in #5389).
    pub fn seal_to(&self, plain: &[u8], out: &mut impl io::Write) -> io::Result<()> {
        self.seal_to_with(Cipher::here(), plain, out)
    }

    fn seal_to_with(&self, cipher: Cipher, plain: &[u8], out: &mut impl io::Write) -> io::Result<()> {
        let (header, key) = self.new_file(cipher, plain.len())?;
        out.write_all(&header)?;
        let mut chunk = Vec::with_capacity(plain.len().min(CHUNK) + TAG);
        for i in 0..chunks(plain.len() as u64) {
            let start = (i as usize).saturating_mul(CHUNK).min(plain.len());
            let end = start.saturating_add(CHUNK).min(plain.len());
            chunk.clear();
            chunk.extend_from_slice(&plain[start..end]);
            let tag = key
                .seal_in_place_separate_tag(nonce(i), Aad::from(&header), &mut chunk)
                .map_err(|_| io::Error::other("sealed cache file: encryption"))?;
            chunk.extend_from_slice(tag.as_ref());
            out.write_all(&chunk)?;
        }
        Ok(())
    }

    /// The plain bytes of a sealed file read whole, decrypted in place. An
    /// error for a file not in this format, a damaged one, or one sealed
    /// under another key (the store was reset): a cache miss.
    pub fn open(&self, file: Vec<u8>) -> io::Result<Vec<u8>> {
        if !is_sealed(&file) {
            return Err(invalid("not in the store format"));
        }
        self.open_sealed(file)
    }

    /// Like [`Key::open`], but a file without the magic is read as it is.
    pub fn open_or_plain(&self, file: Vec<u8>) -> io::Result<Vec<u8>> {
        if !is_sealed(&file) {
            return Ok(file);
        }
        self.open_sealed(file)
    }

    fn open_sealed(&self, mut file: Vec<u8>) -> io::Result<Vec<u8>> {
        let mut header = [0u8; HEADER];
        header.copy_from_slice(&file[..HEADER]);
        let len = plain_len(&header);
        if len > file.len() as u64 || file.len() as u64 != sealed_len(len) {
            return Err(invalid("size"));
        }
        let key = self.file_key(&header)?;
        let (mut read, mut write) = (HEADER, 0);
        for i in 0..chunks(len) {
            let n = (len - i * CHUNK as u64).min(CHUNK as u64) as usize;
            key.open_in_place(nonce(i), Aad::from(&header), &mut file[read..read + n + TAG])
                .map_err(|_| invalid("authentication"))?;
            // (the plain bytes move down over the header and the tags)
            file.copy_within(read..read + n, write);
            read += n + TAG;
            write += n;
        }
        file.truncate(write);
        Ok(file)
    }
}

/// Closes and opens the pieces of the texture pack ([`Key::pack`]), their
/// tags apart. The pack never gives the same nonce twice under a key: it is
/// the piece's place in a file whose places are written once.
pub struct PackKey(LessSafeKey);

impl std::fmt::Debug for PackKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PackKey(..)")
    }
}

impl PackKey {
    /// Closes `data` in place; the tag holds `bound` too.
    pub fn seal(&self, nonce: [u8; 12], bound: &[u8], data: &mut [u8]) -> Option<[u8; TAG]> {
        let tag = self
            .0
            .seal_in_place_separate_tag(Nonce::assume_unique_for_key(nonce), Aad::from(bound), data)
            .ok()?;
        tag.as_ref().try_into().ok()
    }

    /// Opens `data` in place; false when it is not what was closed.
    #[must_use]
    pub fn open(&self, nonce: [u8; 12], bound: &[u8], data: &mut [u8], tag: &[u8; TAG]) -> bool {
        let nonce = Nonce::assume_unique_for_key(nonce);
        self.0
            .open_in_place_separate_tag(nonce, Aad::from(bound), aead::Tag::from(*tag), data, 0..)
            .is_ok()
    }
}

/// The file names of the store ([`Key::names`]).
pub struct Names(hmac::Key);

impl std::fmt::Debug for Names {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Names(..)")
    }
}

impl Names {
    /// The stem of the file of `id`: [`NAME_LEN`] lowercase hex digits.
    pub fn name(&self, id: &uuid::Uuid) -> String {
        let tag = hmac::sign(&self.0, id.as_bytes());
        let mut out = String::with_capacity(NAME_LEN);
        for b in &tag.as_ref()[..NAME_LEN / 2] {
            out.push(char::from_digit(u32::from(b >> 4), 16).unwrap_or('0'));
            out.push(char::from_digit(u32::from(b & 15), 16).unwrap_or('0'));
        }
        out
    }
}

/// Random access to the plain bytes of a cache file: only the chunks read
/// are decrypted.
pub struct Reader<R> {
    inner: R,
    sealed: Option<Sealed>,
    len: u64,
    pos: u64,
}

struct Sealed {
    key: LessSafeKey,
    header: [u8; HEADER],
    /// The chunk held in `plain`.
    held: Option<u64>,
    plain: Vec<u8>,
}

impl<R: Read + Seek> Reader<R> {
    /// A reader of a sealed file; an error for a file not in this format
    /// (as [`Key::open`]).
    pub fn new(inner: R, key: &Key) -> io::Result<Self> {
        Self::with(inner, key, false)
    }

    /// Like [`Reader::new`], but a file without the magic is read as it is.
    pub fn new_or_plain(inner: R, key: &Key) -> io::Result<Self> {
        Self::with(inner, key, true)
    }

    fn with(mut inner: R, key: &Key, plain: bool) -> io::Result<Self> {
        let total = inner.seek(SeekFrom::End(0))?;
        inner.seek(SeekFrom::Start(0))?;
        let mut sealed = None;
        let mut len = total;
        if total >= HEADER as u64 {
            let mut header = [0u8; HEADER];
            inner.read_exact(&mut header)?;
            if is_sealed(&header) {
                len = plain_len(&header);
                if len > total || total != sealed_len(len) {
                    return Err(invalid("size"));
                }
                let key = key.file_key(&header)?;
                sealed = Some(Sealed {
                    key,
                    header,
                    held: None,
                    plain: Vec::new(),
                });
            } else {
                inner.seek(SeekFrom::Start(0))?;
            }
        }
        if sealed.is_none() && !plain {
            return Err(invalid("not in the store format"));
        }
        Ok(Reader {
            inner,
            sealed,
            len,
            pos: 0,
        })
    }

    /// Plain length.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The underlying stream, to ask about it: not to read from it, nor to move in it.
    pub fn get_ref(&self) -> &R {
        &self.inner
    }

    /// Return the underlying stream at its current physical position.
    /// This can differ from the plaintext position by a buffered chunk.
    pub fn into_inner(self) -> R {
        self.inner
    }
}

impl<R: Read + Seek> Read for Reader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let Some(s) = &mut self.sealed else {
            let n = self.inner.read(out)?;
            self.pos += n as u64;
            return Ok(n);
        };
        if self.pos >= self.len || out.is_empty() {
            return Ok(0);
        }
        let chunk = self.pos / CHUNK as u64;
        if s.held != Some(chunk) {
            let n = (self.len - chunk * CHUNK as u64).min(CHUNK as u64) as usize;
            s.plain.resize(n + TAG, 0);
            self.inner.seek(SeekFrom::Start(HEADER as u64 + chunk * (CHUNK + TAG) as u64))?;
            self.inner.read_exact(&mut s.plain)?;
            s.held = None;
            s.key
                .open_in_place(nonce(chunk), Aad::from(&s.header), &mut s.plain)
                .map_err(|_| invalid("authentication"))?;
            s.plain.truncate(n);
            s.held = Some(chunk);
        }
        let at = (self.pos - chunk * CHUNK as u64) as usize;
        let n = (s.plain.len() - at).min(out.len());
        out[..n].copy_from_slice(&s.plain[at..at + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for Reader<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        if self.sealed.is_none() {
            self.inner.seek(SeekFrom::Start(pos))?;
        }
        self.pos = pos;
        Ok(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const BOTH: [Cipher; 2] = [Cipher::Aes, Cipher::ChaCha];
    /// Around the ends of a chunk.
    const SIZES: [usize; 6] = [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK + 17];

    fn bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 31 + i / 7) as u8).collect()
    }

    #[test]
    fn a_processor_without_aes_seals_with_the_other_cipher() {
        assert_eq!(Cipher::with([true, true]), Cipher::Aes);
        for has in [[false, true], [true, false], [false, false]] {
            assert_eq!(Cipher::with(has), Cipher::ChaCha);
        }
        // what this PC seals, whichever way
        let key = Key::from_bytes([7; 32]);
        let mut to = Vec::new();
        key.seal_to(&bytes(100), &mut to).expect("seal");
        for sealed in [to, key.seal(&bytes(100)).expect("seal")] {
            assert_eq!(Cipher::of_file(&sealed), Some(Cipher::here()));
        }
        assert_eq!(Cipher::of_run(&Key::pack_salt().expect("random")), Cipher::here());
    }

    #[test]
    fn a_file_is_sealed_with_the_cipher_it_names_and_no_other_opens_it() {
        let key = Key::from_bytes([7; 32]);
        let named = [(b"AUSL", &aead::AES_256_GCM), (b"AUSC", &aead::CHACHA20_POLY1305)];
        for (cipher, (magic, algorithm)) in BOTH.into_iter().zip(named) {
            let sealed = key.seal_with(cipher, &bytes(100)).expect("seal");
            assert!(sealed.starts_with(magic));
            let header = sealed.first_chunk().expect("a header");
            assert_eq!(key.file_key(header).expect("key").algorithm(), algorithm);
            assert_eq!(key.open(sealed.clone()).expect("open"), bytes(100));
            let mut other = sealed;
            other[3] ^= b'L' ^ b'C';
            assert!(is_sealed(&other) && key.open(other).is_err());
            // nothing but its first bytes
            assert!(key.open(magic.to_vec()).is_err());
        }
    }

    #[test]
    fn the_files_written_before_there_were_two_ciphers_still_open() {
        // sealed by the version of 2026-12-23, under the key 0, 1, 2 ... 31
        let key = Key::from_bytes(std::array::from_fn(|i| i as u8));
        #[rustfmt::skip]
        let file = [0x41, 0x55, 0x53, 0x4c, 0x99, 0xf3, 0xbc, 0x17, 0x8e, 0x23, 0x17, 0x99, 0xd0, 0x94, 0x83, 0x39, 0xdb, 0xdf, 0x66, 0xfe, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x5a, 0x6f, 0xfa, 0x3a, 0x0d, 0xa8, 0xf8, 0x62, 0xb4, 0xd3, 0x62, 0x48, 0x2d, 0xda, 0x6a, 0x38, 0x2a, 0x47, 0x65, 0x9f, 0x3c, 0x5d, 0x32, 0x7e, 0xd5];
        assert_eq!(key.open(file.to_vec()).expect("open"), b"a texture");
        #[rustfmt::skip]
        let (mut piece, tag) = ([0x90, 0xf6, 0xdb, 0x54, 0xb2, 0xf5, 0x86], [0xb6, 0xd4, 0x00, 0xa9, 0xe9, 0xd8, 0xda, 0x46, 0x30, 0x58, 0xe5, 0xc6, 0x67, 0x6d, 0x3f, 0xd5]);
        let run = key.pack(&std::array::from_fn(|i| 3 * i as u8)).expect("key");
        assert!(run.open([5; 12], b"its place", &mut piece, &tag));
        assert_eq!(&piece, b"a piece");
    }

    #[test]
    fn a_piece_of_the_pack_opens_as_it_was_closed_and_not_otherwise() {
        let key = Key::from_bytes([7; 32]);
        for (cipher, algorithm) in BOTH.into_iter().zip([&aead::AES_256_GCM, &aead::CHACHA20_POLY1305]) {
            let mut salt = [1; 16];
            cipher.mark_run(&mut salt);
            assert_eq!(Cipher::of_run(&salt), cipher);
            assert!(salt.starts_with(&[1; 12]), "the rest is random");
            let run = key.pack(&salt).expect("key");
            assert_eq!(run.0.algorithm(), algorithm);
            let mut data = bytes(1000);
            let tag = run.seal([2; 12], b"its place", &mut data).expect("seal");
            assert_ne!(data, bytes(1000));
            let elsewhere = key.pack(&[2; 16]).expect("key");
            assert!(!elsewhere.open([2; 12], b"its place", &mut data.clone(), &tag));
            assert!(!run.open([3; 12], b"its place", &mut data.clone(), &tag));
            assert!(!run.open([2; 12], b"another", &mut data.clone(), &tag));
            let mut changed = data.clone();
            changed[999] ^= 1;
            assert!(!run.open([2; 12], b"its place", &mut changed, &tag));
            assert!(run.open([2; 12], b"its place", &mut data, &tag));
            assert_eq!(data, bytes(1000));
        }
        // a salt for AES that ends like those of the other by chance
        let mut salt = *b"by chance   CC20";
        Cipher::Aes.mark_run(&mut salt);
        assert_eq!(Cipher::of_run(&salt), Cipher::Aes);
    }

    #[test]
    fn the_packs_of_the_demo_and_those_of_the_sessions_do_not_open_for_each_other() {
        let key = Key::from_bytes([7; 32]);
        let demo = key.for_demo();
        assert!(demo == key.for_demo() && demo != Key::from_bytes([8; 32]).for_demo());
        for pair in [[&key, &demo], [&demo, &key]] {
            let salt = Key::pack_salt().expect("random");
            let [own, other] = pair.map(|key| key.pack(&salt).expect("key"));
            let mut data = bytes(100);
            let tag = own.seal([2; 12], b"its place", &mut data).expect("seal");
            assert!(!other.open([2; 12], b"its place", &mut data.clone(), &tag));
            assert!(own.open([2; 12], b"its place", &mut data, &tag));
        }
    }

    #[test]
    fn each_cipher_and_each_use_has_keys_of_its_own() {
        let mut info = BOTH.map(|cipher| [false, true].map(|pack| cipher.info(pack))).concat();
        info.sort_unstable();
        info.dedup();
        assert_eq!(info.len(), 4);
    }

    #[test]
    fn round_trip_at_chunk_edges() {
        let key = Key::random().expect("random");
        for (n, cipher) in SIZES.into_iter().flat_map(|n| BOTH.map(|cipher| (n, cipher))) {
            let plain = bytes(n);
            let sealed = key.seal_with(cipher, &plain).expect("seal");
            assert_eq!(sealed.len() as u64, sealed_len(n as u64));
            assert!(is_sealed(&sealed));
            assert_eq!(key.open(sealed).expect("open"), plain, "{n} bytes");
        }
    }

    #[test]
    fn sealing_to_a_writer_makes_the_same_file() {
        let key = Key::random().expect("random");
        for (n, cipher) in SIZES.into_iter().flat_map(|n| BOTH.map(|cipher| (n, cipher))) {
            let plain = bytes(n);
            let mut sealed = Vec::new();
            key.seal_to_with(cipher, &plain, &mut sealed).expect("seal");
            assert_eq!(sealed.len() as u64, sealed_len(n as u64));
            assert_eq!(key.open(sealed.clone()).expect("open"), plain, "{n} bytes");
            let mut reader = Reader::new(Cursor::new(sealed), &key).expect("reader");
            let mut read = Vec::new();
            reader.read_to_end(&mut read).expect("read");
            assert_eq!(read, plain, "{n} bytes read in chunks");
        }
    }

    #[test]
    fn hides_the_plain_bytes() {
        let key = Key::random().expect("random");
        // an Ogg page, a JPEG 2000 codestream start: none survive sealing
        let plain = [b"OggS".as_slice(), &[0xff, 0x4f, 0xff, 0x51], &bytes(1000)].concat();
        for cipher in BOTH {
            let sealed = key.seal_with(cipher, &plain).expect("seal");
            assert!(!sealed.windows(4).any(|w| w == b"OggS" || w == [0xff, 0x4f, 0xff, 0x51]));
            // two seals of the same bytes differ (each file has its salt)
            assert_ne!(key.seal_with(cipher, &plain).expect("seal"), sealed);
        }
    }

    #[test]
    fn another_key_or_a_changed_byte_is_refused() {
        let key = Key::random().expect("random");
        for cipher in BOTH {
            let sealed = key.seal_with(cipher, &bytes(CHUNK + 5)).expect("seal");
            assert!(Key::random().expect("random").open(sealed.clone()).is_err());
            for at in [5, HEADER + 3, sealed.len() - 1] {
                let mut bad = sealed.clone();
                bad[at] ^= 1;
                assert!(key.open(bad).is_err(), "byte {at} changed");
            }
            let mut cut = sealed.clone();
            cut.pop();
            assert!(key.open(cut).is_err(), "truncated");
            let mut bad = sealed;
            bad[HEADER - 8..HEADER].fill(0xff);
            assert!(key.open(bad.clone()).is_err());
            assert!(Reader::new(Cursor::new(bad), &key).is_err());
        }
    }

    #[test]
    fn the_store_reads_only_its_own_format() {
        let key = Key::random().expect("random");
        // short, long, and long with a magic of another format
        for file in [bytes(10), bytes(200), [b"AUSX".as_slice(), &bytes(200)].concat()] {
            assert!(key.open(file.clone()).is_err(), "{} bytes", file.len());
            assert!(Reader::new(Cursor::new(file.clone()), &key).is_err(), "{} bytes", file.len());
        }
        // a sealed file still reads through both
        let sealed = key.seal(&bytes(200)).expect("seal");
        assert_eq!(key.open(sealed.clone()).expect("open"), bytes(200));
        assert_eq!(Reader::new(Cursor::new(sealed), &key).expect("reader").len(), 200);
    }

    #[test]
    fn plain_files_read_as_they_are_when_asked() {
        let key = Key::random().expect("random");
        let plain = bytes(200);
        assert_eq!(key.open_or_plain(plain.clone()).expect("plain"), plain);
        let sealed = key.seal(&plain).expect("seal");
        assert_eq!(key.open_or_plain(sealed).expect("sealed"), plain);
        let mut r = Reader::new_or_plain(Cursor::new(plain.clone()), &key).expect("reader");
        assert_eq!(r.len(), 200);
        r.seek(SeekFrom::Start(150)).expect("seek");
        let mut tail = Vec::new();
        r.read_to_end(&mut tail).expect("read");
        assert_eq!(tail, plain[150..]);
    }

    #[test]
    fn names_are_stable_per_key_and_say_nothing_of_the_id() {
        let key = Key::random().expect("random");
        let names = key.names();
        let id = uuid::Uuid::from_u128(0x1234_5678_9abc_def0_0fed_cba9_8765_4321);
        let name = names.name(&id);
        assert_eq!(name.len(), NAME_LEN);
        assert!(name.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(key.names().name(&id), name, "same key, same name");
        assert_ne!(Key::random().expect("random").names().name(&id), name, "another key");
        assert_ne!(names.name(&uuid::Uuid::from_u128(1)), name, "another id");
        assert!(!name.contains(&id.simple().to_string()[..8]));
    }

    #[test]
    fn a_seed_is_stable_per_key_and_each_bit_of_the_key_changes_all_of_it() {
        let mut bytes = std::array::from_fn(|i| i as u8);
        let seed = Key::from_bytes(bytes).seed();
        // (what the store has under the names made with it would be lost with
        // another)
        let known = [
            0x93e8_c574_7b60_841f,
            0x8c53_0ab8_dc55_f75d,
            0x8774_76a3_f609_256b,
            0x54ca_b8e7_05f9_7b4c,
        ];
        assert_eq!(seed, known);
        let mut numbers = std::collections::HashSet::from(seed);
        for bit in 0..256 {
            bytes[bit / 8] ^= 1 << (bit % 8);
            numbers.extend(Key::from_bytes(bytes).seed());
            bytes[bit / 8] ^= 1 << (bit % 8);
        }
        assert_eq!(numbers.len(), 4 * 257);
    }

    #[test]
    fn reader_seeks_across_chunks() {
        let key = Key::random().expect("random");
        let plain = bytes(3 * CHUNK + 100);
        let mut r = Reader::new(Cursor::new(key.seal(&plain).expect("seal")), &key).expect("reader");
        assert_eq!(r.len(), plain.len() as u64);
        let mut head = [0u8; 10];
        r.read_exact(&mut head).expect("head");
        assert_eq!(head, plain[..10]);
        // a span over a chunk boundary, then the end, then back
        for start in [CHUNK - 5, 3 * CHUNK + 50, 7] {
            r.seek(SeekFrom::Start(start as u64)).expect("seek");
            let mut got = vec![0u8; 50.min(plain.len() - start)];
            r.read_exact(&mut got).expect("span");
            assert_eq!(got, plain[start..start + got.len()]);
        }
        r.seek(SeekFrom::End(0)).expect("end");
        assert_eq!(r.read(&mut head).expect("eof"), 0);
    }
}
