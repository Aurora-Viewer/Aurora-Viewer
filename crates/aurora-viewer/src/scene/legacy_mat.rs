// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llappcorehttp.cpp, newview/llappcorehttp.h,
//   llprimitive/llmaterial.cpp, llprimitive/llmaterial.h,
//   newview/llmaterialmgr.cpp, newview/llmaterialmgr.h,
//   newview/llviewerregion.cpp, newview/llviewerregion.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Legacy (pre-PBR) materials: normal and specular maps, alpha mode and
//! mask cutoff of a texture entry (`TextureFace::material_id`), fetched
//! from the region's `RenderMaterials` capability like LLMaterialMgr:
//! a GET of the cap answers every material of the region, then POST
//! `{"Zipped": zlib(binary LLSD [material id binaries])}` asks for the ones
//! still missing; both answer
//! `{"Zipped": zlib(binary LLSD [{"ID": binary, "Material": map}])}`.
//! Requests are throttled per region like LLMaterialMgr::processGetQueue
//! (the SimulatorFeatures rate, 1 per second by default), else the
//! simulator answers 503.
//!
//! Field names and scaling ported from Firestorm's llmaterial.cpp and
//! llmaterialmgr.cpp (Copyright (C) Linden Research, Inc., GNU originally LGPL 2.1).

use aurora_llsd::Llsd;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// LLMaterial::DIFFUSE_ALPHA_MODE_*.
pub mod alpha_mode {
    pub const NONE: u8 = 0;
    pub const BLEND: u8 = 1;
    pub const MASK: u8 = 2;
    pub const EMISSIVE: u8 = 3;
}

/// Fixed-point scale of offsets, repeats and rotations.
const MATERIALS_MULTIPLIER: f32 = 10000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct LegacyMaterial {
    pub normal_map: Uuid,
    /// scale s, t, offset s, t; rotation (radians)
    pub normal_st: [f32; 4],
    pub normal_rot: f32,
    pub specular_map: Uuid,
    pub specular_st: [f32; 4],
    pub specular_rot: f32,
    /// Specular light color (sRGB 0..255) and exponent (0..255, glossiness).
    pub specular_color: [u8; 4],
    pub specular_exp: u8,
    pub env_intensity: u8,
    pub diffuse_alpha_mode: u8,
    /// Alpha mask cutoff (0..255).
    pub alpha_cutoff: u8,
}

impl LegacyMaterial {
    pub fn from_llsd(m: &Llsd) -> LegacyMaterial {
        let f = |k: &str| m.get(k).as_i32() as f32 / MATERIALS_MULTIPLIER;
        let byte = |k: &str| m.get(k).as_i32().clamp(0, 255) as u8;
        let color = m.get("SpecColor").as_array();
        let c = |i: usize| color.get(i).map(|v| v.as_i32().clamp(0, 255) as u8).unwrap_or(255);
        LegacyMaterial {
            normal_map: m.get("NormMap").as_uuid(),
            normal_st: [f("NormRepeatX"), f("NormRepeatY"), f("NormOffsetX"), f("NormOffsetY")],
            normal_rot: f("NormRotation"),
            specular_map: m.get("SpecMap").as_uuid(),
            specular_st: [f("SpecRepeatX"), f("SpecRepeatY"), f("SpecOffsetX"), f("SpecOffsetY")],
            specular_rot: f("SpecRotation"),
            specular_color: [c(0), c(1), c(2), c(3)],
            specular_exp: byte("SpecExp"),
            env_intensity: byte("EnvIntensity"),
            diffuse_alpha_mode: byte("DiffuseAlphaMode"),
            alpha_cutoff: byte("AlphaMaskCutoff"),
        }
    }
}

impl Default for LegacyMaterial {
    /// LLMaterial::LLMaterial (llmaterial.cpp).
    fn default() -> Self {
        LegacyMaterial {
            normal_map: Uuid::nil(),
            normal_st: [1.0, 1.0, 0.0, 0.0],
            normal_rot: 0.0,
            specular_map: Uuid::nil(),
            specular_st: [1.0, 1.0, 0.0, 0.0],
            specular_rot: 0.0,
            specular_color: [255; 4],
            specular_exp: 51,
            env_intensity: 0,
            diffuse_alpha_mode: alpha_mode::BLEND,
            alpha_cutoff: 0,
        }
    }
}

impl LegacyMaterial {
    /// LLMaterial::asLLSD: offsets, repeats and rotations as integers ×10000.
    pub fn to_llsd(&self) -> Llsd {
        let mut m = Llsd::new_map();
        let f = |v: f32| (v * MATERIALS_MULTIPLIER).round() as i32;
        m.insert("NormMap", self.normal_map);
        m.insert("NormRepeatX", f(self.normal_st[0]));
        m.insert("NormRepeatY", f(self.normal_st[1]));
        m.insert("NormOffsetX", f(self.normal_st[2]));
        m.insert("NormOffsetY", f(self.normal_st[3]));
        m.insert("NormRotation", f(self.normal_rot));
        m.insert("SpecMap", self.specular_map);
        m.insert("SpecRepeatX", f(self.specular_st[0]));
        m.insert("SpecRepeatY", f(self.specular_st[1]));
        m.insert("SpecOffsetX", f(self.specular_st[2]));
        m.insert("SpecOffsetY", f(self.specular_st[3]));
        m.insert("SpecRotation", f(self.specular_rot));
        m.insert(
            "SpecColor",
            Llsd::Array(self.specular_color.iter().map(|c| Llsd::from(*c as i32)).collect()),
        );
        m.insert("SpecExp", self.specular_exp as i32);
        m.insert("EnvIntensity", self.env_intensity as i32);
        m.insert("DiffuseAlphaMode", self.diffuse_alpha_mode as i32);
        m.insert("AlphaMaskCutoff", self.alpha_cutoff as i32);
        m
    }
}

/// RenderMaterials PUT body (LLMaterialMgr::processPutQueue): per face
/// {"Face", "ID" (object local id), "Material"}; no "Material" removes the
/// face's material.
pub fn put_body(faces: &[(u8, u32, Option<LegacyMaterial>)]) -> Llsd {
    let list: Vec<Llsd> = faces
        .iter()
        .map(|(face, local_id, mat)| {
            let mut e = Llsd::new_map();
            e.insert("Face", *face as i32);
            e.insert("ID", *local_id as i32);
            if let Some(m) = mat {
                e.insert("Material", m.to_llsd());
            }
            e
        })
        .collect();
    let mut inner = Llsd::new_map();
    inner.insert("FullMaterialsPerFace", Llsd::Array(list));
    let mut m = aurora_llsd::Map::new();
    m.insert("Zipped".into(), Llsd::Binary(zip_llsd(&inner)));
    Llsd::Map(m)
}

/// Zip an LLSD value like LL's `zip_llsd` (binary LLSD, zlib).
pub fn zip_llsd(v: &Llsd) -> Vec<u8> {
    let raw = aurora_llsd::to_binary(v);
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = enc.write_all(&raw);
    enc.finish().unwrap_or_default()
}

/// LL's `unzip_llsd`: zlib, optional "<? LLSD/Binary ?>" header, binary LLSD.
pub fn unzip_llsd(data: &[u8]) -> Option<Llsd> {
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take(64 * 1024 * 1024)
        .read_to_end(&mut raw)
        .ok()?;
    let mut body: &[u8] = &raw;
    if body.starts_with(b"<?") {
        let end = body.iter().position(|&b| b == b'\n')?;
        body = &body[end + 1..];
    }
    aurora_llsd::from_binary(body).ok().map(|(v, _)| v)
}

/// Why an answer does not tell which materials the region does not know.
enum Unread {
    /// There is no answer, or it cannot be read.
    Answer(String),
    /// Some of its entries cannot be read. The others are here: one bad entry
    /// must not hold them back at each new request.
    Entries(Vec<(Uuid, LegacyMaterial)>),
}

impl From<String> for Unread {
    fn from(why: String) -> Self {
        Unread::Answer(why)
    }
}

impl From<&str> for Unread {
    fn from(why: &str) -> Self {
        Unread::Answer(why.into())
    }
}

/// The (id, material) pairs of a `RenderMaterials` answer. One that cannot be
/// read is an error, not an empty list: it does not say that the region does
/// not know the materials it was asked for (LLMaterialMgr::onGetResponse leaves
/// them pending too). A list the region put nothing in counts as empty, also
/// when it is undefined, as an LLSD list is before its first entry.
fn read_answer(xml: &[u8]) -> Result<Vec<(Uuid, LegacyMaterial)>, Unread> {
    let resp = aurora_llsd::from_xml(xml).map_err(|e| e.to_string())?;
    match unzip_llsd(resp.get("Zipped").as_binary()) {
        Some(list) if list.is_array() || list.is_undef() => {
            let read = materials_of(&list);
            if read.len() == list.as_array().len() {
                Ok(read)
            } else {
                Err(Unread::Entries(read))
            }
        }
        Some(_) => Err("the answer is not a list of materials".into()),
        None => Err("the answer cannot be unzipped".into()),
    }
}

#[cfg(test)]
pub fn parse_response(resp: &Llsd) -> Vec<(Uuid, LegacyMaterial)> {
    read_answer(&aurora_llsd::to_xml(resp)).unwrap_or_default()
}

fn materials_of(list: &Llsd) -> Vec<(Uuid, LegacyMaterial)> {
    list.as_array()
        .iter()
        .filter_map(|e| {
            let id = Uuid::from_slice(e.get("ID").as_binary()).ok()?;
            let m = e.get("Material");
            m.as_map()?;
            Some((id, LegacyMaterial::from_llsd(m)))
        })
        .collect()
}

/// The answer to a PUT (`put_body`): the new material id of each (local id,
/// face), nil without a material (LLMaterialMgr::onPutResponse, which only
/// checks it). A face the answer does not name is left out.
pub fn stored_ids(resp: &Llsd) -> HashMap<(u32, u8), Uuid> {
    let list = unzip_llsd(resp.get("Zipped").as_binary()).unwrap_or(Llsd::Undef);
    list.as_array()
        .iter()
        .filter(|e| e.has("MaterialID") && e.has("ID"))
        .filter_map(|e| {
            let face = u8::try_from(e.get("Face").as_i32()).ok()?;
            Some(((e.get("ID").as_i32() as u32, face), e.get("MaterialID").as_uuid()))
        })
        .collect()
}

pub fn request_body(ids: &[Uuid]) -> Llsd {
    let list = Llsd::Array(ids.iter().map(|id| Llsd::Binary(id.as_bytes().to_vec())).collect());
    let mut m = aurora_llsd::Map::new();
    m.insert("Zipped".into(), Llsd::Binary(zip_llsd(&list)));
    Llsd::Map(m)
}

/// LLAppCoreHttp AP_MATERIALS: 2 connections shared by all regions.
const MAX_IN_FLIGHT: usize = 2;
/// LLMaterialMgr MATERIALS_POST_TIMEOUT: an id the region did not answer is
/// asked again after 5 minutes.
const UNKNOWN_RETRY: Duration = Duration::from_secs(300);
/// After an HTTP error (503 when the simulator is busy) the region gets no
/// request for ERROR_BACKOFF and the ids are asked again after FAILED_RETRY.
/// Deviation: LLMaterialMgr keeps failed ids pending 5 minutes and a failed
/// GET-all blocks the region's batches for 20 minutes (MATERIALS_GET_TIMEOUT);
/// here a failed GET-all falls back to the batches.
const ERROR_BACKOFF: Duration = Duration::from_secs(10);
const FAILED_RETRY: Duration = Duration::from_secs(30);

/// RenderMaterials limits of a region, from its SimulatorFeatures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionLimits {
    /// Requests per second ("RenderMaterialsCapability",
    /// LLViewerRegion::resetMaterialsCapThrottle).
    pub rate: f32,
    /// Material ids per request ("MaxMaterialsPerTransaction",
    /// LLViewerRegion::getMaxMaterialsPerTransaction).
    pub max_per_request: usize,
}

impl Default for RegionLimits {
    /// LL's hard-coded defaults: 1 request per second, 50 ids.
    fn default() -> Self {
        RegionLimits {
            rate: 1.0,
            max_per_request: 50,
        }
    }
}

impl RegionLimits {
    /// Limits from the SimulatorFeatures values (`None` = not given). A zero
    /// rate falls back to 1 per second like resetMaterialsCapThrottle.
    pub fn from_features(rate: Option<f32>, max: Option<u32>) -> Self {
        let d = RegionLimits::default();
        RegionLimits {
            rate: rate.filter(|r| r.is_finite() && *r > 0.0).unwrap_or(d.rate),
            max_per_request: max.filter(|m| *m > 0).map_or(d.max_per_request, |m| m as usize),
        }
    }

    fn interval(&self) -> Duration {
        Duration::from_secs_f32(1.0 / self.rate)
    }
}

/// The region a material is asked from.
#[derive(Debug, Clone, Copy)]
pub struct RegionCap<'a> {
    /// `RenderMaterials` capability URL.
    pub url: &'a str,
    pub limits: RegionLimits,
}

enum State {
    /// Queued on its region.
    Wanted,
    Fetching,
    Ready(Arc<LegacyMaterial>),
    /// Forgotten at `retry_at` (the next `get` asks again).
    Failed {
        retry_at: Instant,
        /// The region answered without it: it does not know the material.
        unknown: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum GetAll {
    NotAsked,
    Pending,
    Done,
}

/// Queue and throttle of one region (keyed by its cap URL), like
/// LLMaterialMgr::mGetQueue / mGetAllRequested and the region's
/// mMaterialsCapThrottleTimer.
struct RegionQueue {
    limits: RegionLimits,
    get_all: GetAll,
    /// No request to the region before this.
    next_request: Instant,
    queue: Vec<Uuid>,
}

/// One HTTP request: `ids: None` is the region's GET-all.
#[derive(Debug, Clone, PartialEq)]
struct Request {
    cap: String,
    ids: Option<Vec<Uuid>>,
}

type Answer = (Request, Result<Vec<(Uuid, LegacyMaterial)>, Unread>);

pub struct LegacyMaterials {
    entries: HashMap<Uuid, State>,
    regions: HashMap<String, RegionQueue>,
    tx: crossbeam_channel::Sender<Answer>,
    rx: crossbeam_channel::Receiver<Answer>,
    in_flight: usize,
    /// Request errors written to the log (the first ones).
    errors_logged: u32,
    /// When the first failed entry expires (None: no failed entry). `plan`
    /// runs at every frame and only looks at the entries then: a region
    /// leaves thousands of materials behind, all ready.
    next_expiry: Option<Instant>,
    /// Materials that arrived since the scene last took them
    /// (mat_changes.rs).
    changed: Vec<Uuid>,
}

impl Default for LegacyMaterials {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        LegacyMaterials {
            entries: HashMap::new(),
            regions: HashMap::new(),
            tx,
            rx,
            in_flight: 0,
            errors_logged: 0,
            next_expiry: None,
            changed: Vec::new(),
        }
    }
}

impl LegacyMaterials {
    /// (ready, waiting or fetching, unknown to the region) materials.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut c = (0, 0, 0);
        for s in self.entries.values() {
            match s {
                State::Ready(_) => c.0 += 1,
                State::Wanted | State::Fetching => c.1 += 1,
                State::Failed { .. } => c.2 += 1,
            }
        }
        c
    }

    /// A material known locally (offline demo).
    pub fn insert(&mut self, id: Uuid, m: LegacyMaterial) {
        self.entries.insert(id, State::Ready(Arc::new(m)));
        self.changed.push(id);
    }

    /// The region was asked for the material and does not know it.
    pub fn is_unknown(&self, id: &Uuid) -> bool {
        matches!(self.entries.get(id), Some(State::Failed { unknown: true, .. }))
    }

    #[cfg(test)]
    pub fn unknown_to_the_region(&mut self, id: Uuid) {
        Self::fail(&mut self.entries, &mut self.next_expiry, id, Instant::now() + UNKNOWN_RETRY, true);
    }

    /// The materials that arrived since the last call (mat_changes.rs).
    pub fn take_changed(&mut self, into: &mut Vec<Uuid>) {
        into.append(&mut self.changed);
    }

    /// The material if already known (no request).
    pub fn peek(&self, id: &Uuid) -> Option<Arc<LegacyMaterial>> {
        match self.entries.get(id) {
            Some(State::Ready(m)) => Some(m.clone()),
            _ => None,
        }
    }

    /// The material if known; otherwise queue it on the region's cap.
    pub fn get(&mut self, id: &Uuid, region: Option<RegionCap>) -> Option<Arc<LegacyMaterial>> {
        match self.entries.get(id) {
            Some(State::Ready(m)) => return Some(m.clone()),
            Some(_) => return None,
            None => {}
        }
        if let Some(region) = region {
            self.entries.insert(*id, State::Wanted);
            if !self.regions.contains_key(region.url) {
                self.regions.insert(
                    region.url.to_owned(),
                    RegionQueue {
                        limits: region.limits,
                        get_all: GetAll::NotAsked,
                        next_request: Instant::now(),
                        queue: Vec::new(),
                    },
                );
            }
            if let Some(q) = self.regions.get_mut(region.url) {
                // the SimulatorFeatures may arrive after the first materials
                q.limits = region.limits;
                q.queue.push(*id);
            }
        }
        None
    }

    /// Send the requests whose region throttle expired and collect answers.
    /// Returns true when materials arrived.
    pub fn update(&mut self, rt: &tokio::runtime::Handle, http: &reqwest::Client) -> bool {
        let mut arrived = false;
        while let Ok(answer) = self.rx.try_recv() {
            arrived |= self.receive(answer, Instant::now());
        }
        for req in self.plan(Instant::now()) {
            let (tx, http) = (self.tx.clone(), http.clone());
            rt.spawn(async move {
                let result = fetch(&http, &req).await;
                let _ = tx.send((req, result));
            });
        }
        arrived
    }

    /// Apply one answer. Returns true when materials arrived.
    fn receive(&mut self, (req, result): Answer, now: Instant) -> bool {
        self.in_flight = self.in_flight.saturating_sub(1);
        let mut arrived = false;
        let get_all = req.ids.is_none();
        let asked = req.ids.unwrap_or_default();
        let q = self.regions.get_mut(&req.cap);
        let whole = result.is_ok();
        match result {
            Ok(list) | Err(Unread::Entries(list)) => {
                if get_all {
                    log::info!("RenderMaterials: {} materials from the region (GET all)", list.len());
                }
                for (id, m) in list {
                    self.entries.insert(id, State::Ready(Arc::new(m)));
                    self.changed.push(id);
                    arrived = true;
                }
                if !whole {
                    self.errors_logged += 1;
                    if self.errors_logged <= 10 {
                        log::warn!("RenderMaterials: an answer with entries that cannot be read");
                    }
                }
                // asked but not in the answer: unknown to this region, unless
                // it can be in an entry that was not read
                let retry_at = now + if whole { UNKNOWN_RETRY } else { FAILED_RETRY };
                for id in asked {
                    if matches!(self.entries.get(&id), Some(State::Fetching)) {
                        Self::fail(&mut self.entries, &mut self.next_expiry, id, retry_at, whole);
                    }
                }
                if let Some(q) = q
                    && get_all
                {
                    // onGetAllResponse: batches only after the GET-all,
                    // and the throttle restarts once it is answered
                    q.get_all = GetAll::Done;
                    q.next_request = now + q.limits.interval();
                }
            }
            Err(Unread::Answer(e)) => {
                self.errors_logged += 1;
                if self.errors_logged <= 10 {
                    log::warn!(
                        "RenderMaterials {} failed: {e} (region paused {} s)",
                        if get_all { "GET all" } else { "request" },
                        ERROR_BACKOFF.as_secs()
                    );
                }
                for id in asked {
                    if matches!(self.entries.get(&id), Some(State::Fetching)) {
                        Self::fail(&mut self.entries, &mut self.next_expiry, id, now + FAILED_RETRY, false);
                    }
                }
                if let Some(q) = q {
                    if get_all {
                        q.get_all = GetAll::Done;
                    }
                    q.next_request = q.next_request.max(now + ERROR_BACKOFF);
                }
            }
        }
        arrived
    }

    /// A material the region did not give: asked again once `retry_at` has
    /// come.
    fn fail(entries: &mut HashMap<Uuid, State>, next_expiry: &mut Option<Instant>, id: Uuid, retry_at: Instant, unknown: bool) {
        entries.insert(id, State::Failed { retry_at, unknown });
        *next_expiry = Some(next_expiry.map_or(retry_at, |t| t.min(retry_at)));
    }

    /// LLMaterialMgr::processGetQueue: at most one request per region whose
    /// throttle expired, the GET-all first, then batches of the queued ids;
    /// MAX_IN_FLIGHT requests at once for all regions.
    fn plan(&mut self, now: Instant) -> Vec<Request> {
        // failed entries expire: the next `get` queues them again
        if self.next_expiry.is_some_and(|t| now >= t) {
            let mut next = None;
            self.entries.retain(|_, s| match s {
                State::Failed { retry_at, .. } if now >= *retry_at => false,
                State::Failed { retry_at, .. } => {
                    next = Some(next.map_or(*retry_at, |t: Instant| t.min(*retry_at)));
                    true
                }
                _ => true,
            });
            self.next_expiry = next;
        }
        let mut out = Vec::new();
        for (cap, q) in self.regions.iter_mut() {
            if self.in_flight >= MAX_IN_FLIGHT {
                break;
            }
            if now < q.next_request || q.get_all == GetAll::Pending {
                continue;
            }
            // drop the ids answered by the GET-all
            q.queue.retain(|id| matches!(self.entries.get(id), Some(State::Wanted)));
            if q.queue.is_empty() {
                continue;
            }
            let ids = if q.get_all == GetAll::NotAsked {
                q.get_all = GetAll::Pending;
                None
            } else {
                let n = q.queue.len().min(q.limits.max_per_request);
                let ids: Vec<Uuid> = q.queue.drain(..n).collect();
                for id in &ids {
                    self.entries.insert(*id, State::Fetching);
                }
                q.next_request = now + q.limits.interval();
                Some(ids)
            };
            self.in_flight += 1;
            out.push(Request { cap: cap.clone(), ids });
        }
        out
    }
}

/// GET-all (`ids: None`) or POST of a batch of ids.
async fn fetch(http: &reqwest::Client, req: &Request) -> Result<Vec<(Uuid, LegacyMaterial)>, Unread> {
    let builder = match &req.ids {
        None => http.get(&req.cap),
        Some(ids) => http
            .post(&req.cap)
            .header("Content-Type", "application/llsd+xml")
            .body(aurora_llsd::to_xml(&request_body(ids))),
    };
    let resp = builder
        .header("Accept", "application/llsd+xml")
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()).into());
    }
    let bytes = aurora_net::http_body::read(resp, aurora_net::http_body::CAPABILITY_REPLY)
        .await
        .map_err(|e| e.to_string())?;
    read_answer(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_round_trips_and_put_body_unzips() {
        let m = LegacyMaterial {
            normal_map: Uuid::from_u128(5),
            normal_st: [2.0, 0.5, 0.25, -0.125],
            normal_rot: 1.25,
            specular_color: [10, 20, 30, 40],
            specular_exp: 80,
            ..Default::default()
        };
        assert_eq!(LegacyMaterial::from_llsd(&m.to_llsd()), m);
        let body = put_body(&[(2, 77, Some(m.clone())), (3, 77, None)]);
        let inner = unzip_llsd(body.get("Zipped").as_binary()).expect("zipped");
        let faces = inner.get("FullMaterialsPerFace").as_array();
        assert_eq!(faces.len(), 2);
        assert_eq!(faces[0].get("ID").as_i32(), 77);
        assert_eq!(LegacyMaterial::from_llsd(faces[0].get("Material")), m);
        assert!(!faces[1].has("Material"));
    }

    #[test]
    fn zip_round_trip_and_parse() {
        let id = Uuid::from_u128(0x1234);
        let mut mat = aurora_llsd::Map::new();
        mat.insert("NormMap".into(), Llsd::Uuid(Uuid::from_u128(5)));
        mat.insert("NormRepeatX".into(), Llsd::Integer(20000));
        mat.insert("NormRotation".into(), Llsd::Integer(15708));
        mat.insert(
            "SpecColor".into(),
            Llsd::Array(vec![Llsd::Integer(255), Llsd::Integer(128), Llsd::Integer(0), Llsd::Integer(255)]),
        );
        mat.insert("SpecExp".into(), Llsd::Integer(51));
        mat.insert("DiffuseAlphaMode".into(), Llsd::Integer(2));
        mat.insert("AlphaMaskCutoff".into(), Llsd::Integer(128));
        let mut entry = aurora_llsd::Map::new();
        entry.insert("ID".into(), Llsd::Binary(id.as_bytes().to_vec()));
        entry.insert("Material".into(), Llsd::Map(mat));
        let mut resp = aurora_llsd::Map::new();
        resp.insert("Zipped".into(), Llsd::Binary(zip_llsd(&Llsd::Array(vec![Llsd::Map(entry)]))));
        let list = parse_response(&Llsd::Map(resp));
        assert_eq!(list.len(), 1);
        let (got, m) = &list[0];
        assert_eq!(*got, id);
        assert_eq!(m.normal_map, Uuid::from_u128(5));
        assert!((m.normal_st[0] - 2.0).abs() < 1e-6 && (m.normal_rot - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        assert_eq!((m.diffuse_alpha_mode, m.alpha_cutoff, m.specular_exp), (alpha_mode::MASK, 128, 51));
        assert_eq!(m.specular_color, [255, 128, 0, 255]);
        // request: a zipped array of 16-byte ids
        let body = request_body(&[id]);
        let ids = unzip_llsd(body.get("Zipped").as_binary()).expect("unzip");
        assert_eq!(ids.as_array()[0].as_binary(), id.as_bytes());
    }

    /// Only an answer that was read says that the region does not know a
    /// material; one that cannot be read is asked for again, like a request
    /// that failed.
    #[test]
    fn an_answer_that_cannot_be_read_does_not_make_a_material_unknown() {
        let id = Uuid::from_u128(0x1234);
        let answer = |zipped: Option<Llsd>| {
            let mut resp = Llsd::new_map();
            if let Some(zipped) = zipped {
                resp.insert("Zipped", zipped);
            }
            aurora_llsd::to_xml(&resp)
        };
        let zip = |v: &Llsd| Some(Llsd::Binary(zip_llsd(v)));
        let empty = Llsd::new_array();
        let mut cut = zip_llsd(&request_body(&[id]));
        cut.truncate(cut.len() / 2);
        // what an OpenSim region answers when it has none of them
        let none = [91, 0, 0, 0, 0, 93];
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        enc.write_all(&none).unwrap();
        let cases = [
            ("no list at all", answer(None), false),
            ("not binary", answer(Some(Llsd::String("none".into()))), false),
            ("nothing zipped", answer(Some(Llsd::Binary(Vec::new()))), false),
            ("not zipped", answer(Some(Llsd::Binary(vec![1, 2, 3]))), false),
            ("cut off", answer(Some(Llsd::Binary(cut))), false),
            ("not a list", answer(zip(&Llsd::new_map())), false),
            ("an empty list", answer(zip(&empty)), true),
            ("an empty list of OpenSim", answer(Some(Llsd::Binary(enc.finish().unwrap()))), true),
            ("a list nothing was put in", answer(zip(&Llsd::Undef)), true),
        ];
        for (case, xml, unknown) in cases {
            let mut mats = LegacyMaterials::default();
            mats.get(&id, Some(region("a")));
            let t0 = Instant::now();
            let all = mats.plan(t0);
            mats.receive((all[0].clone(), Ok(Vec::new())), t0);
            let t1 = t0 + Duration::from_secs(1);
            let batch = mats.plan(t1);
            assert_eq!(batch[0].ids, Some(vec![id]), "{case}");
            assert!(!mats.receive((batch[0].clone(), read_answer(&xml)), t1), "{case}");
            assert_eq!(mats.is_unknown(&id), unknown, "{case}");
            let retry = if unknown { UNKNOWN_RETRY } else { FAILED_RETRY };
            assert_eq!(mats.next_expiry, Some(t1 + retry), "{case}");
        }
    }

    /// An entry that cannot be read can be any of the materials asked for:
    /// those missing are asked for again, not taken as unknown. The others of
    /// the answer are used.
    #[test]
    fn an_entry_that_cannot_be_read_does_not_make_the_missing_materials_unknown() {
        let (good, missing) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let binary = |id: Uuid| Llsd::Binary(id.as_bytes().to_vec());
        let entry = |id: Option<Llsd>, material: Option<Llsd>| {
            let mut e = Llsd::new_map();
            if let Some(id) = id {
                e.insert("ID", id);
            }
            if let Some(material) = material {
                e.insert("Material", material);
            }
            e
        };
        let material = || Some(LegacyMaterial::default().to_llsd());
        let cases = [
            ("no id", Some(entry(None, material()))),
            ("a short id", Some(entry(Some(Llsd::Binary(vec![2; 5])), material()))),
            ("no material", Some(entry(Some(binary(missing)), None))),
            (
                "a material that is not a map",
                Some(entry(Some(binary(missing)), Some(Llsd::String("none".into())))),
            ),
            ("not a map", Some(Llsd::Integer(3))),
            ("only good entries", None),
        ];
        for (case, bad) in cases {
            let unknown = bad.is_none();
            // the bad entry before and after the good one
            for bad_first in [true, false] {
                let mut list: Vec<Llsd> = bad.iter().cloned().collect();
                list.insert(if bad_first { list.len() } else { 0 }, entry(Some(binary(good)), material()));
                let mut resp = Llsd::new_map();
                resp.insert("Zipped", Llsd::Binary(zip_llsd(&Llsd::Array(list))));
                let xml = aurora_llsd::to_xml(&resp);

                let mut mats = LegacyMaterials::default();
                mats.get(&good, Some(region("a")));
                mats.get(&missing, Some(region("a")));
                let t0 = Instant::now();
                let all = mats.plan(t0);
                mats.receive((all[0].clone(), Ok(Vec::new())), t0);
                let t1 = t0 + Duration::from_secs(1);
                let batch = mats.plan(t1);
                assert_eq!(batch[0].ids, Some(vec![good, missing]), "{case}");
                assert!(mats.receive((batch[0].clone(), read_answer(&xml)), t1), "{case}");
                assert_eq!(mats.peek(&good).as_deref(), Some(&LegacyMaterial::default()), "{case}");
                assert_eq!(mats.is_unknown(&missing), unknown, "{case}");
                let retry = if unknown { UNKNOWN_RETRY } else { FAILED_RETRY };
                assert_eq!(mats.next_expiry, Some(t1 + retry), "{case}");
                assert!(mats.plan(t1 + retry).is_empty(), "{case}");
                mats.get(&missing, Some(region("a")));
                assert_eq!(mats.plan(t1 + retry)[0].ids, Some(vec![missing]), "{case}: asked again");

                // the answer with every material of the region: what is
                // missing goes in the first batch, without a pause
                let mut mats = LegacyMaterials::default();
                mats.get(&good, Some(region("a")));
                mats.get(&missing, Some(region("a")));
                let t0 = Instant::now();
                let all = mats.plan(t0);
                assert_eq!(all[0].ids, None, "{case}");
                assert!(mats.receive((all[0].clone(), read_answer(&xml)), t0), "{case}");
                assert!(mats.peek(&good).is_some() && !mats.is_unknown(&missing), "{case}");
                let batch = mats.plan(t0 + Duration::from_secs(1));
                assert_eq!(batch[0].ids, Some(vec![missing]), "{case}");
            }
        }
    }

    #[test]
    fn region_limits_from_features() {
        assert_eq!(RegionLimits::from_features(None, None), RegionLimits::default());
        let l = RegionLimits::from_features(Some(0.0), Some(0));
        assert_eq!((l.rate, l.max_per_request), (1.0, 50));
        let l = RegionLimits::from_features(Some(4.0), Some(20));
        assert_eq!((l.rate, l.max_per_request), (4.0, 20));
        assert_eq!(l.interval(), Duration::from_millis(250));
    }

    fn region(url: &str) -> RegionCap<'_> {
        RegionCap {
            url,
            limits: RegionLimits::default(),
        }
    }

    #[test]
    fn get_all_first_then_throttled_batches() {
        let mut mats = LegacyMaterials::default();
        let ids: Vec<Uuid> = (1..=120u128).map(Uuid::from_u128).collect();
        for id in &ids {
            assert!(mats.get(id, Some(region("a"))).is_none());
        }
        let t0 = Instant::now();
        // the GET-all goes alone, nothing else to the region while it runs
        let reqs = mats.plan(t0);
        assert_eq!(
            reqs,
            vec![Request {
                cap: "a".into(),
                ids: None
            }]
        );
        assert!(mats.plan(t0 + Duration::from_secs(5)).is_empty());
        // it answers 10 materials; the other 110 go in batches of 50, 1 per second
        let known = ids[..10].iter().map(|id| (*id, LegacyMaterial::from_llsd(&Llsd::Undef))).collect();
        assert!(mats.receive((reqs[0].clone(), Ok(known)), t0));
        assert!(mats.plan(t0).is_empty());
        let mut t = t0;
        let mut sizes = Vec::new();
        for _ in 0..3 {
            t += Duration::from_secs(1);
            let reqs = mats.plan(t);
            assert_eq!(reqs.len(), 1);
            assert!(mats.plan(t).is_empty(), "throttled");
            let asked = reqs[0].ids.clone().expect("batch");
            sizes.push(asked.len());
            mats.receive((reqs[0].clone(), Ok(Vec::new())), t);
        }
        assert_eq!(sizes, vec![50, 50, 10]);
        assert_eq!(mats.counts(), (10, 0, 110));
    }

    #[test]
    fn in_flight_limit_and_error_backoff() {
        let mut mats = LegacyMaterials::default();
        let id_of = |cap: &str| Uuid::from_u128(cap.as_bytes()[0] as u128);
        for cap in ["a", "b", "c"] {
            mats.get(&id_of(cap), Some(region(cap)));
        }
        let t0 = Instant::now();
        let reqs = mats.plan(t0);
        assert_eq!(reqs.len(), MAX_IN_FLIGHT);
        // a 503 pauses its region and frees a slot for the third one
        mats.receive((reqs[0].clone(), Err("HTTP 503 Service Unavailable".into())), t0);
        let third = mats.plan(t0);
        assert_eq!(third.len(), 1);
        assert!(third[0].cap != reqs[0].cap && third[0].cap != reqs[1].cap);
        for r in [&reqs[1], &third[0]] {
            let found = vec![(id_of(&r.cap), LegacyMaterial::from_llsd(&Llsd::Undef))];
            mats.receive((r.clone(), Ok(found)), t0);
        }
        // the failed GET-all falls back to a batch after the pause
        assert!(mats.plan(t0 + Duration::from_secs(5)).is_empty());
        let failed = &reqs[0].cap;
        let later = mats.plan(t0 + ERROR_BACKOFF);
        assert_eq!(
            later,
            vec![Request {
                cap: failed.clone(),
                ids: Some(vec![id_of(failed)])
            }]
        );
    }

    #[test]
    fn unknown_materials_are_forgotten_at_their_retry_time_only() {
        let mut mats = LegacyMaterials::default();
        let (known, unknown) = (Uuid::from_u128(1), Uuid::from_u128(2));
        mats.get(&known, Some(region("a")));
        mats.get(&unknown, Some(region("a")));
        let t0 = Instant::now();
        // the GET-all, then the batch of what it did not hold
        let all = mats.plan(t0);
        assert_eq!(all.len(), 1);
        mats.receive((all[0].clone(), Ok(Vec::new())), t0);
        assert!(mats.next_expiry.is_none());
        let t1 = t0 + Duration::from_secs(60);
        let batch = mats.plan(t1);
        assert_eq!(batch.len(), 1);
        // the region only knows one of the two
        let found = vec![(known, LegacyMaterial::from_llsd(&Llsd::Undef))];
        mats.receive((batch[0].clone(), Ok(found)), t1);
        assert_eq!(mats.counts(), (1, 0, 1));
        assert_eq!(mats.next_expiry, Some(t1 + UNKNOWN_RETRY));
        // nothing is looked at before the first expiry
        assert!(mats.plan(t1 + UNKNOWN_RETRY - Duration::from_secs(1)).is_empty());
        assert_eq!(mats.counts(), (1, 0, 1));
        // then the unknown one is forgotten (the next `get` asks again),
        // and the ready one stays
        assert!(mats.plan(t1 + UNKNOWN_RETRY).is_empty());
        assert_eq!(mats.counts(), (1, 0, 0));
        assert!(mats.next_expiry.is_none());
    }
}
