//! Where the map pictures come from: a small seam, so that the source can
//! change (the world map's own tiles, a shared tile service) without the
//! rest knowing.

use super::tree::Key;
use aurora_render::far_terrain::PICTURE;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// Pictures asked of the map server at once. The world map's own tiles
/// take six (ui/map_tiles.rs): these wait behind them.
const IN_FLIGHT: usize = 4;

/// A map picture, `PICTURE` px square, its first row the north edge.
#[derive(Debug, PartialEq)]
pub struct Pixels(Vec<u8>);

impl Pixels {
    pub fn new(rgba: Vec<u8>) -> Option<Pixels> {
        (rgba.len() == (PICTURE * PICTURE * 4) as usize).then_some(Pixels(rgba))
    }

    pub fn rgba(&self) -> &[u8] {
        &self.0
    }

    pub fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let k = (y * PICTURE as usize + x) * 4;
        match self.0.get(k..k + 3) {
            Some(&[r, g, b]) => [r, g, b],
            _ => [0; 3],
        }
    }
}

/// None: the map server has no such picture.
pub type Answer = (Key, Option<Arc<Pixels>>);

pub trait TileSource {
    /// The picture of a patch is wanted; the lowest rank comes first.
    fn want(&mut self, key: Key, rank: f32);
    /// Start what can start, and the pictures that have come.
    fn poll(&mut self) -> Vec<Answer>;
    /// Drop what is not started and `gone`; what was dropped.
    fn forget(&mut self, gone: &dyn Fn(Key) -> bool) -> Vec<Key>;
}

/// The grid's map server, through the world map's fetch and its disk cache.
pub struct MapServer {
    base_url: String,
    rt: tokio::runtime::Handle,
    http: reqwest::Client,
    disk: PathBuf,
    queue: HashMap<Key, f32>,
    in_flight: HashSet<Key>,
    tx: crossbeam_channel::Sender<Answer>,
    rx: crossbeam_channel::Receiver<Answer>,
}

impl MapServer {
    pub fn new(base_url: &str, rt: &tokio::runtime::Handle, http: reqwest::Client) -> MapServer {
        let (tx, rx) = crossbeam_channel::unbounded();
        MapServer {
            base_url: base_url.to_owned(),
            rt: rt.clone(),
            http,
            disk: crate::ui::map_tiles::disk_dir(),
            queue: HashMap::new(),
            in_flight: HashSet::new(),
            tx,
            rx,
        }
    }
}

impl TileSource for MapServer {
    fn want(&mut self, key: Key, rank: f32) {
        if !self.in_flight.contains(&key) {
            self.queue.insert(key, rank);
        }
    }

    fn poll(&mut self) -> Vec<Answer> {
        let mut out = Vec::new();
        while let Ok(answer) = self.rx.try_recv() {
            self.in_flight.remove(&answer.0);
            out.push(answer);
        }
        while self.in_flight.len() < IN_FLIGHT {
            let Some(key) = self.queue.iter().min_by(|a, b| a.1.total_cmp(b.1)).map(|(k, _)| *k) else {
                break;
            };
            self.queue.remove(&key);
            self.in_flight.insert(key);
            let (url, disk, http, tx) = (self.base_url.clone(), self.disk.clone(), self.http.clone(), self.tx.clone());
            self.rt.spawn(async move {
                let image = crate::ui::map_tiles::fetch(&http, &url, &disk, (key.level, key.x, key.y)).await;
                let pixels = image
                    .ok()
                    .filter(|i| i.dimensions() == (PICTURE, PICTURE))
                    .and_then(|i| Pixels::new(i.into_raw()))
                    .map(Arc::new);
                let _ = tx.send((key, pixels));
            });
        }
        out
    }

    fn forget(&mut self, gone: &dyn Fn(Key) -> bool) -> Vec<Key> {
        let dropped: Vec<Key> = self.queue.keys().copied().filter(|k| gone(*k)).collect();
        for key in &dropped {
            self.queue.remove(key);
        }
        dropped
    }
}
