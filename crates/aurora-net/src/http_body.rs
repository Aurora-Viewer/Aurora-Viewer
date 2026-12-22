//! Bounded reads of XML, LLSD and XML-RPC replies and Object Export originals.
//!
//! `reqwest::Response::bytes` keeps whatever the server sends, for as long as
//! it sends it: a grid that is hostile (or a plain-http one with someone in
//! the middle) can answer a capability, the event queue or the login with an
//! endless body and the viewer would grow until the system gave up. Every
//! reply that is parsed as XML goes through [`read`] instead, which stops at
//! a limit chosen for what the reply is. Of the binary asset paths only
//! direct downloads for Object Export use this reader.
//!
//! The limits below are generous: a real reply stays far under them, and a
//! reply over one is refused with a clear error. The decoded size is counted,
//! so a compressed body cannot get past its limit either.

/// Small control replies: a status, a few ids, a short list (currency
/// helper, postcards, uploader answers, friendship offers, name lookups).
pub const SMALL_REPLY: usize = 4 * 1024 * 1024;

/// One event-queue poll. A poll carries the events queued since the last one
/// (a region crossing sends several large ones at once, such as the parcel
/// and the inventory updates), and a simulator that was slow for a while
/// stacks them; a real poll stays well under a megabyte.
pub const EVENT_QUEUE_REPLY: usize = 16 * 1024 * 1024;

/// Capability and region replies of an unknown size: the seed capability's
/// map, the search, land, offline-message, appearance and environment
/// answers. The largest are lists of a few thousand entries (about 1 MiB).
pub const CAPABILITY_REPLY: usize = 32 * 1024 * 1024;

/// The login reply. It holds the whole inventory skeleton, the gestures and
/// the buddy list. The skeleton is about 480 bytes of XML-RPC per folder: a
/// real reply measured 38,770,590 bytes for 80,633 folders (#5999), over the
/// 32 MiB this limit was at first, so that account could not log in. 256 MiB
/// is about 550,000 folders, seven times that account; the Second Life
/// viewer (and Firestorm) reads the login reply without any limit (see
/// `login::login_within`). The read still stops
/// at this limit, against an endless reply.
pub const LOGIN_REPLY: usize = 256 * 1024 * 1024;

/// The most bytes the parse of the login reply may hold at once. Every other
/// document is held to `aurora_llsd::xml::MAX_TREE_BYTES` (512 MiB), which a
/// login reply passes at about 120,000 folders: the parse of a skeleton asks
/// the allocator for about 9 times the size of its XML (test
/// `login::tests::a_login_reply_at_its_limit_fits_its_tree_budget`). 12 times
/// [`LOGIN_REPLY`] (3 GiB) leaves room for shorter folder names and for the
/// growth steps of the largest lists. The per-byte budget of the parser still
/// applies under it.
#[cfg(target_pointer_width = "64")]
pub const LOGIN_TREE_BYTES: usize = 12 * LOGIN_REPLY;

/// On 32-bit, half the largest block the allocator may give (1 GiB), well
/// inside the address space: the largest login replies are refused there.
#[cfg(not(target_pointer_width = "64"))]
pub const LOGIN_TREE_BYTES: usize = isize::MAX as usize / 2;

/// Inventory replies (AIS, inventory fetch capabilities, outfit and
/// category reads): the contents of a folder or of a whole subtree, about
/// 600 bytes per item, so tens of thousands of items still fit.
pub const INVENTORY_REPLY: usize = 64 * 1024 * 1024;

/// Why a reply could not be read.
#[derive(Debug, thiserror::Error)]
pub enum BodyError {
    /// The body is larger than the limit for this reply.
    #[error("reply too large")]
    TooLarge,
    /// The connection failed or was cut. The text never holds the URL: it can
    /// be a capability.
    #[error("{0}")]
    Transport(String),
}

/// The whole body of `response`, refused as soon as it passes `limit` bytes
/// (a `Content-Length` over it is refused before anything is read). The body
/// is read piece by piece, so no more than `limit` plus one piece is ever
/// held.
pub async fn read(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, BodyError> {
    if response.content_length().is_some_and(|len| len > limit as u64) {
        return Err(BodyError::TooLarge);
    }
    // a truthful length is worth reserving, a lie is not: no more than 1 MiB up front
    let announced = response.content_length().map_or(0, |len| len as usize);
    let mut bytes = Vec::with_capacity(announced.min(limit).min(1 << 20));
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| BodyError::Transport(e.without_url().to_string()))?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(BodyError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// How a gzip file starts: its two magic bytes, then the deflate method
/// (RFC 1952). No XML, LLSD or XML-RPC document starts with them.
const GZIP: &[u8] = &[0x1f, 0x8b, 8];

/// The document inside a body that is itself a gzip file, refused past
/// `limit` bytes; any other body as it came.
///
/// The HTTP client decodes `Content-Encoding: gzip`, but not its old name
/// `x-gzip`, which the grid gives a region's script keywords
/// (ScriptDefinitions); the Second Life viewer's curl knows both.
pub fn gunzip(bytes: Vec<u8>, limit: usize) -> Result<Vec<u8>, BodyError> {
    use std::io::Read;
    if !bytes.starts_with(GZIP) {
        return Ok(bytes);
    }
    let mut document = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes.as_slice())
        .take(limit as u64 + 1)
        .read_to_end(&mut document)
        .map_err(|_| BodyError::Transport("damaged gzip reply".to_owned()))?;
    if document.len() > limit {
        return Err(BodyError::TooLarge);
    }
    Ok(document)
}

#[cfg(test)]
pub(crate) fn gzip(document: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut file = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    file.write_all(document).expect("gzip");
    file.finish().expect("gzip")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn a_gzip_body_is_decompressed_and_any_other_is_kept() {
        assert_eq!(gunzip(gzip(b"<llsd/>"), 100).expect("document"), b"<llsd/>");
        for plain in [b"<llsd/>".as_slice(), b"", b"\x1f", b"\x1f\x8b"] {
            assert_eq!(gunzip(plain.to_vec(), 100).expect("body"), plain);
        }
    }

    #[test]
    fn a_gzip_body_is_held_to_the_limit_once_decompressed() {
        // 1 MB of zeros packs in about a kilobyte
        let packed = gzip(&vec![0; 1_000_000]);
        assert!(packed.len() < 5_000);
        assert!(matches!(gunzip(packed.clone(), 999_999), Err(BodyError::TooLarge)));
        assert_eq!(gunzip(packed, 1_000_000).expect("document").len(), 1_000_000);
    }

    #[test]
    fn a_damaged_gzip_body_is_refused() {
        let packed = gzip(b"<llsd><string>keywords</string></llsd>");
        assert!(matches!(
            gunzip(packed[..packed.len() - 9].to_vec(), 100),
            Err(BodyError::Transport(_))
        ));
        assert!(matches!(gunzip(b"\x1f\x8b\x08garbage".to_vec(), 100), Err(BodyError::Transport(_))));
    }

    /// Answers one request with `head` then `body`, split in pieces.
    async fn server(head: String, body: Vec<u8>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("local server");
        let url = format!("http://{}/", listener.local_addr().expect("local address"));
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request).await;
            let _ = socket.write_all(head.as_bytes()).await;
            for piece in body.chunks(4096) {
                if socket.write_all(piece).await.is_err() {
                    return;
                }
            }
            crate::test_http::finish(socket);
        });
        url
    }

    async fn get(url: &str) -> reqwest::Response {
        crate::test_http_client().get(url).send().await.expect("reply")
    }

    #[tokio::test]
    async fn a_body_within_the_limit_is_read_whole() {
        let body = vec![b'x'; 10_000];
        let url = server(
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()),
            body.clone(),
        )
        .await;
        assert_eq!(read(get(&url).await, 10_000).await.expect("body"), body);
    }

    #[tokio::test]
    async fn a_body_at_the_limit_is_read_and_one_byte_more_is_refused() {
        let body = vec![b'x'; 10_001];
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let url = server(head.clone(), body.clone()).await;
        assert!(matches!(read(get(&url).await, 10_000).await, Err(BodyError::TooLarge)));
        let url = server(head, body.clone()).await;
        assert_eq!(read(get(&url).await, 10_001).await.expect("body").len(), 10_001);
    }

    #[tokio::test]
    async fn a_body_without_a_length_is_cut_at_the_limit() {
        // no Content-Length: the end of the reply is the end of the connection
        let body = vec![b'x'; 200_000];
        let url = server("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_owned(), body).await;
        assert!(matches!(read(get(&url).await, 50_000).await, Err(BodyError::TooLarge)));
    }

    #[tokio::test]
    async fn a_lying_length_does_not_reserve_the_limit() {
        // a short body under a length it never reaches is a transport failure,
        // and the 64 MiB limit is not allocated for it
        let url = server(
            "HTTP/1.1 200 OK\r\nContent-Length: 30000000\r\nConnection: close\r\n\r\n".to_owned(),
            vec![b'x'; 10],
        )
        .await;
        assert!(matches!(read(get(&url).await, INVENTORY_REPLY).await, Err(BodyError::Transport(_))));
    }
}
