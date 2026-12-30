// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/llmeshrepository.cpp, newview/llmeshrepository.h,
//     newview/llsnapshotlivepreview.cpp, newview/llsnapshotlivepreview.h,
//     newview/llviewerassetupload.cpp, newview/llviewerassetupload.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llviewerassetupload.cpp
//     Copyright (C) 2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llcorehttp/_httppolicy.cpp,
//     llcorehttp/httpcommon.cpp, llcorehttp/httpoptions.cpp
//     Copyright (C) 2012-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! LLResourceUploadInfo::generatePostBody and upload coroutine
//! (Firestorm indra/newview/llviewerassetupload.cpp, originally LGPL 2.1).
//! Only bounded error fields enter diagnostics, with URLs and paths removed.

use crate::fetch::RetryPolicy;
use aurora_llsd::{Llsd, llsd_map};
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Texture,
    Sound,
    Animation,
    Material,
    Mesh,
    /// A photo of the world: a texture asset in the inventory type
    /// IT_SNAPSHOT (LLSnapshotLivePreview::saveTexture).
    Snapshot,
}
impl Kind {
    pub fn asset_type(self) -> i32 {
        match self {
            Self::Texture | Self::Snapshot => 0,
            Self::Sound => 1,
            Self::Animation => 20,
            Self::Material => 57,
            Self::Mesh => 6,
        }
    }
    pub fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Texture => ("texture", "texture"),
            Self::Sound => ("sound", "sound"),
            Self::Animation => ("animatn", "animation"),
            Self::Material => ("material", "material"),
            Self::Mesh => ("mesh", "object"),
            Self::Snapshot => ("texture", "snapshot"),
        }
    }
    /// The upload folder chosen per type; a photo goes to the Photo Album
    /// instead (FT_SNAPSHOT_CATEGORY), its slot is the textures' one.
    pub fn folder_slot(self) -> usize {
        match self {
            Self::Texture | Self::Snapshot => 0,
            Self::Sound => 1,
            Self::Animation => 2,
            Self::Material => 4,
            Self::Mesh => 3,
        }
    }
}

/// Unknown costs stay unknown: opening the importer before login must never
/// promise a free upload. 2K pricing depends on area, not the longest side.
#[derive(Debug, Clone, Default)]
pub struct Prices {
    pub texture: Option<i32>,
    pub large_texture: Option<i32>,
    pub sound: Option<i32>,
    pub animation: Option<i32>,
}
impl Prices {
    pub fn with_fallback(mut self, cost: Option<i32>) -> Self {
        let cost = cost.filter(|n| *n >= 0);
        self.texture = self.texture.or(cost);
        self.large_texture = self.large_texture.or(cost);
        self.sound = self.sound.or(cost);
        self.animation = self.animation.or(cost);
        self
    }
    pub fn from_login(raw: &Llsd) -> Self {
        let benefits = &raw["account_level_benefits"];
        let price = |key| match &benefits[key] {
            Llsd::Integer(n) if *n >= 0 => Some(*n),
            _ => None,
        };
        let texture = price("texture_upload_cost");
        Self {
            texture,
            large_texture: benefits["large_texture_upload_cost"]
                .as_array()
                .iter()
                .filter_map(|v| match v {
                    Llsd::Integer(n) if *n >= 0 => Some(*n),
                    _ => None,
                })
                .min()
                .or(texture),
            sound: price("sound_upload_cost"),
            animation: price("animation_upload_cost"),
        }
    }
    pub fn cost(&self, kind: Kind, dimensions: (u32, u32)) -> Option<i32> {
        match kind {
            Kind::Texture | Kind::Snapshot if u64::from(dimensions.0) * u64::from(dimensions.1) > 1024 * 1024 => self.large_texture,
            Kind::Texture | Kind::Snapshot => self.texture,
            Kind::Sound => self.sound,
            Kind::Animation => self.animation,
            Kind::Material => Some(0),
            Kind::Mesh => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    pub next_owner: u32,
    pub group: u32,
    pub everyone: u32,
}
impl Default for Permissions {
    fn default() -> Self {
        Self {
            next_owner: crate::build::perm::MOVE | crate::build::perm::TRANSFER,
            group: 0,
            everyone: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub kind: Kind,
    pub folder: Uuid,
    pub name: String,
    pub description: String,
    pub permissions: Permissions,
    pub expected_cost: i32,
    pub data: Vec<u8>,
}
impl Request {
    pub fn body(&self) -> Result<Llsd, Error> {
        if self.folder.is_nil()
            || self.expected_cost < 0
            || self.name.trim().is_empty()
            || self.name.len() > 63
            || self.description.len() > 127
            || self.name.contains('\0')
            || self.description.contains('\0')
            || self.data.is_empty()
            || self.data.len() > 64 * 1024 * 1024
        {
            return Err(Error::Invalid);
        }
        let (asset, inventory) = self.kind.names();
        Ok(llsd_map! {
            "folder_id" => self.folder, "asset_type" => asset, "inventory_type" => inventory,
            "name" => self.name.as_str(), "description" => self.description.as_str(),
            "next_owner_mask" => self.permissions.next_owner as i32,
            "group_mask" => self.permissions.group as i32,
            "everyone_mask" => self.permissions.everyone as i32,
            "expected_upload_cost" => self.expected_cost,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Receipt {
    pub item: super::InvItem,
    pub cost: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub status: Option<u16>,
    pub identifier: String,
    pub messages: Vec<String>,
}

/// Hides local paths and URLs, drops control characters and caps the text at
/// 512 characters: a server message is shown and logged, never as it came.
fn clean_message(text: &str) -> String {
    text.split_whitespace()
        .map(|word| {
            let token = word.trim_start_matches(['\'', '"', '(', '[']);
            if token.contains(":/") || token.contains(":\\") || token.starts_with("\\\\") || token.starts_with('/') {
                "…"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect()
}

impl Rejection {
    /// A server or network error message, cleaned like [`Self::from_response`].
    pub fn from_message(message: &str) -> Self {
        let message = clean_message(message);
        Self {
            status: None,
            identifier: String::new(),
            messages: (!message.is_empty()).then_some(message).into_iter().collect(),
        }
    }

    // LLMeshUploadThread::log_upload_error reads error.message, identifier
    // and the per-model errors array. Never propagate the full LLSD response.
    pub(super) fn from_response(status: Option<u16>, value: &Llsd) -> Self {
        let error = &value["error"];
        let mut messages = Vec::new();
        for message in [error["message"].as_str(), error.as_str(), value["message"].as_str()] {
            let message = clean_message(message);
            if !message.is_empty() && !messages.contains(&message) {
                messages.push(message);
            }
        }
        if let Llsd::Array(errors) = &error["errors"] {
            for detail in errors.iter().take(8) {
                let message = clean_message(detail["message"].as_str());
                if !message.is_empty() && !messages.contains(&message) {
                    messages.push(message);
                }
            }
        }
        let identifier = error["identifier"].as_str();
        let identifier = if identifier.len() <= 96 && identifier.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
            identifier.to_owned()
        } else {
            String::new()
        };
        Self {
            status,
            identifier,
            messages,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid upload request")]
    Invalid,
    #[error("upload service unavailable")]
    Unavailable,
    #[error("upload refused")]
    Rejected,
    #[error("mesh upload permission denied")]
    MeshPermission,
    #[error("upload refused: {0:?}")]
    Refused(Rejection),
    #[error("upload response invalid")]
    Response,
    #[error("upload outcome unknown; check inventory before retrying")]
    Unknown,
    #[error("upload outcome unknown: {0:?}; check inventory before retrying")]
    Uncertain(Rejection),
    #[error("uploaded, but inventory could not be verified; reload inventory")]
    Verification,
    #[error("price changed; request a new confirmation")]
    PriceChanged(Option<i32>),
}

pub(super) async fn reply(mut response: reqwest::Response) -> Result<Llsd, Error> {
    if !response.status().is_success() {
        return Err(Error::Rejected);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Unknown)? {
        if bytes.len() + chunk.len() > 64 * 1024 {
            return Err(Error::Response);
        }
        bytes.extend_from_slice(&chunk);
    }
    aurora_llsd::from_xml(&bytes).map_err(|_| Error::Response)
}

pub(super) async fn mesh_reply(mut response: reqwest::Response) -> Result<Llsd, Error> {
    let status = (!response.status().is_success()).then_some(response.status().as_u16());
    let fallback = || Error::Refused(Rejection::from_response(status, &Llsd::Undef));
    let mut bytes = Vec::new();
    loop {
        let chunk = response
            .chunk()
            .await
            .map_err(|_| if status.is_some() { fallback() } else { Error::Unknown })?;
        let Some(chunk) = chunk else { break };
        if bytes.len() + chunk.len() > 64 * 1024 {
            return Err(if status.is_some() { fallback() } else { Error::Response });
        }
        bytes.extend_from_slice(&chunk);
    }
    let parsed = aurora_llsd::from_xml(&bytes);
    if status.is_some() {
        return Err(Error::Refused(Rejection::from_response(status, &parsed.unwrap_or(Llsd::Undef))));
    }
    parsed.map_err(|_| Error::Response)
}

pub(super) async fn reread(http: &reqwest::Client, fetch: &str, owner: Uuid, id: Uuid) -> Result<Llsd, Error> {
    let response = http
        .post(fetch)
        .header("Content-Type", "application/llsd+xml")
        .header("Accept", "application/llsd+xml")
        .body(aurora_llsd::to_xml(&super::fetch_items_body(&[id], owner)))
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|_| Error::Verification)?;
    reply(response).await.map_err(|_| Error::Verification)
}

/// Rounds of an upload, each with an uploader of its own
/// (`MAX_UPLOAD_RETRIES` + 1 of AssetInventoryUploadCoproc).
const UPLOAD_ROUNDS: u32 = 3;
/// Wait after a failed binary POST, before a new uploader is asked for.
const UPLOADER_RETRY_WAIT: Duration = Duration::from_secs(1);

pub async fn upload(http: &reqwest::Client, cap: &str, fetch: &str, owner: Uuid, request: Request) -> Result<Receipt, Error> {
    upload_with(http, cap, fetch, owner, request, RetryPolicy::FIRESTORM).await
}

/// [`upload`], its first stage asked again as `policy` says.
async fn upload_with(
    http: &reqwest::Client,
    cap: &str,
    fetch: &str,
    owner: Uuid,
    request: Request,
    policy: RetryPolicy,
) -> Result<Receipt, Error> {
    if matches!(request.kind, Kind::Material | Kind::Mesh) {
        return Err(Error::Invalid);
    }
    let body = aurora_llsd::to_xml(&request.body()?);

    // LLViewerAssetUpload::AssetInventoryUploadCoproc (Second Life viewer,
    // indra/newview/llviewerassetupload.cpp): an uploader is used once, so
    // a binary POST that fails or does not end "complete" asks the
    // capability for a new one, a second later. A first stage that still
    // fails after its own retries (`ask_uploader`) is final in every round;
    // past the first, its error is not reported as it is (below).
    let mut sent = None;
    for round in 1..=UPLOAD_ROUNDS {
        if round > 1 {
            tokio::time::sleep(UPLOADER_RETRY_WAIT).await;
        }

        sent = match send_once(http, cap, &body, &request, policy).await {
            Ok(ack) => ack,
            // An earlier round's data may have reached the server and been
            // paid for: never report it as "not uploaded".
            Err(_) if round > 1 => return Err(Error::Unknown),
            Err(error) => return Err(error),
        };
        if sent.is_some() {
            break;
        }
    }
    let ack = sent.ok_or(Error::Unknown)?;

    let item_id = ack["new_inventory_item"].as_uuid();
    let asset = ack["new_asset"].as_uuid();
    if item_id.is_nil() || asset.is_nil() {
        return Err(Error::Unknown);
    }
    // The re-read preserves the permissions actually granted by the server.
    let reread = reread(http, fetch, owner, item_id).await?;
    let item = super::parse_items_response(&reread)
        .into_iter()
        .find(|item| {
            item.id == item_id
                && item.asset_id == asset
                && item.asset_type == request.kind.asset_type()
                && item.parent == request.folder
                && item.owner == owner
        })
        .ok_or(Error::Verification)?;
    let cost = match &ack["upload_price"] {
        Llsd::Integer(n) if *n >= 0 => *n,
        _ => request.expected_cost,
    };
    if cost != request.expected_cost {
        log::warn!("import: {}: L$ {cost} paid, L$ {} confirmed", request.name, request.expected_cost);
    }
    Ok(Receipt { item, cost })
}

/// The first stage of an upload: asks the capability for an uploader. It
/// sends no data and spends nothing, so the Second Life viewer leaves it the
/// retries of any request (default HttpOptions in AssetInventoryUploadCoproc,
/// indra/newview/llviewerassetupload.cpp; HttpPolicy::stageAfterCompletion,
/// indra/llcorehttp/_httppolicy.cpp): a connection cut for a moment, or an
/// HttpStatus::isRetryable answer, is asked again. Each failure is in the log,
/// without the capability's URL.
async fn ask_uploader(http: &reqwest::Client, cap: &str, body: &[u8], name: &str, policy: RetryPolicy) -> Result<Llsd, Error> {
    let mut retry = 0;
    loop {
        let sent = http
            .post(cap)
            .header("Content-Type", "application/llsd+xml")
            .header("Accept", "application/llsd+xml")
            .body(body.to_vec())
            .timeout(Duration::from_secs(60))
            .send()
            .await;
        let (error, reason, again, retry_after) = match sent {
            Ok(response) => {
                let status = response.status().as_u16();
                let retry_after = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.trim().parse().ok());
                match reply(response).await {
                    // cut in the middle of its answer: no data was sent yet
                    Err(Error::Unknown) => (Error::Unavailable, "its answer was cut".to_owned(), true, None),
                    Err(Error::Rejected) => (
                        Error::Rejected,
                        format!("HTTP {status}"),
                        crate::fetch::status_retryable(status),
                        retry_after,
                    ),
                    answer => return answer,
                }
            }
            Err(error) => (
                Error::Unavailable,
                crate::fetch::describe_transport_error(&error),
                crate::fetch::transport_retryable(&error),
                None,
            ),
        };
        if !again || retry >= policy.retries {
            log::warn!("import: no uploader for {name} after {} tries: {reason}", retry + 1);
            return Err(error);
        }
        log::warn!(
            "import: no uploader for {name}: {reason}; retry {} of {}",
            retry + 1,
            policy.retries
        );
        tokio::time::sleep(policy.delay(retry, retry_after)).await;
        retry += 1;
    }
}

/// One round: asks the capability for an uploader, then posts the data to
/// it. The uploader's "complete" reply, or None when the binary POST
/// failed: the round to run again with a new uploader.
async fn send_once(http: &reqwest::Client, cap: &str, body: &[u8], request: &Request, policy: RetryPolicy) -> Result<Option<Llsd>, Error> {
    let offer = ask_uploader(http, cap, body, &request.name, policy).await?;
    if offer["state"].as_str() != "upload" || offer["uploader"].as_str().is_empty() {
        return Err(Error::Rejected);
    }
    // LLViewerAssetUpload::AssetInventoryUploadCoproc (Second Life viewer,
    // indra/newview/llviewerassetupload.cpp) never reads this answer's
    // upload_price, given before the server has the data: it can be the base
    // texture fee whatever the image or the account. It neither stops the
    // upload nor replaces the account's price: the server was sent the
    // confirmed one (expected_upload_cost), and its last answer says what was
    // paid. The log keeps it, to explain a price that surprises.
    if let Llsd::Integer(n) = &offer["upload_price"]
        && *n != request.expected_cost
    {
        log::info!(
            "import: {}: L$ {n} announced before the data, L$ {} confirmed",
            request.name,
            request.expected_cost
        );
    }
    let response = http
        .post(offer["uploader"].as_str())
        .header("Content-Type", "application/octet-stream")
        .body(request.data.clone())
        .timeout(Duration::from_secs(60))
        .send()
        .await;
    let Ok(response) = response else {
        return Ok(None);
    };
    let Ok(ack) = reply(response).await else {
        return Ok(None);
    };
    if ack["state"].as_str() != "complete" {
        return Ok(None);
    }

    Ok(Some(ack))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejection_messages_hide_paths_and_urls_and_stay_short() {
        let rejection = Rejection::from_message("refused (https://sim.example/cap/abc) C:\\Users\\x\\a.png /home/x/b.png ok\u{7}");
        assert_eq!(rejection.messages, vec!["refused … … … ok".to_owned()]);
        assert_eq!(Rejection::from_message(&"a".repeat(2000)).messages[0].chars().count(), 512);
        assert!(Rejection::from_message("  ").messages.is_empty());
    }
    #[test]
    fn account_prices_keep_unknown_values_and_use_area_threshold() {
        let raw = llsd_map! { "account_level_benefits" => llsd_map! {
            "texture_upload_cost" => 10, "sound_upload_cost" => 0, "animation_upload_cost" => -1,
            "large_texture_upload_cost" => Llsd::Array(vec![50.into(), 40.into()])
        }};
        let prices = Prices::from_login(&raw);
        assert_eq!(prices.cost(Kind::Texture, (2048, 512)), Some(10));
        assert_eq!(prices.cost(Kind::Texture, (2048, 1024)), Some(40));
        assert_eq!(prices.cost(Kind::Sound, (0, 0)), Some(0));
        assert_eq!(prices.cost(Kind::Animation, (0, 0)), None);
        assert_eq!(Prices::default().cost(Kind::Texture, (1024, 1024)), None);
        // a photo costs what a texture of its size does
        assert_eq!(prices.cost(Kind::Snapshot, (1024, 1024)), Some(10));
        assert_eq!(prices.cost(Kind::Snapshot, (2048, 1024)), Some(40));
    }
}

#[cfg(test)]
#[path = "upload_tests.rs"]
mod http_tests;
