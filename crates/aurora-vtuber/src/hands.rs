//! The hands: the palm detector finds them, the 21-point hand model follows
//! each in a crop turned so the fingers point up. Follows MediaPipe's
//! hand_landmarker graph: palm crop from the wrist (keypoint 0) to the
//! middle finger's base (keypoint 2), shifted half a palm toward the
//! fingers, × 2.6; the next crop from points 0, 1, 2, 3, 5, 6, 9, 10, 13,
//! 14, 17 and 18, turned by 0 → 9, shifted a tenth, × 2.0.

use crate::{
    anchors,
    frame::Frame,
    model::{Model, files},
    roi::{self, Roi},
};
use glam::{Vec2, Vec3};
use std::f32::consts::FRAC_PI_2;
use tract_onnx::{prelude::TractResult, tract_hir::internal::format_err};

const CROP_POINTS: [usize; 12] = [0, 1, 2, 3, 5, 6, 9, 10, 13, 14, 17, 18];

#[derive(Clone, Debug)]
pub struct Hand {
    /// 21 points, the picture's pixels.
    pub image: Vec<Vec3>,
    /// The same in metres around the hand, the picture's axes.
    pub world: Vec<Vec3>,
    pub presence: f32,
    /// The model's own guess, > 0.5 for a right hand in a mirrored picture
    /// (MediaPipe assumes a selfie): the tracker pairs hands with the body's
    /// wrists instead when it can.
    pub right_in_mirror: f32,
    next: Option<Roi>,
}

impl Hand {
    pub fn wrist(&self) -> Vec2 {
        self.image[0].truncate()
    }
}

pub struct Tracker {
    detector: Model,
    anchors: Vec<Vec2>,
    model: Model,
    rois: Vec<Roi>,
    /// The palm detector runs every few frames while a hand is missing.
    since_search: u32,
}

impl Tracker {
    pub fn load() -> TractResult<Self> {
        Ok(Self {
            detector: Model::load(files::HAND_DETECTOR, &[1, 192, 192, 3])?,
            anchors: anchors::centers(192, &[8, 16, 16, 16]),
            model: Model::load(files::HAND_LANDMARKS, &[1, 224, 224, 3])?,
            rois: Vec::new(),
            since_search: u32::MAX,
        })
    }

    /// Up to two hands. `arms`: the body's wrist and knuckles (the middle of
    /// its index and little finger points) for each side it sees, where a
    /// hand the palm detector misses is looked for (MediaPipe Holistic's
    /// recrop from the pose).
    pub fn process(&mut self, frame: &Frame, arms: &[(Vec2, Vec2)]) -> TractResult<Vec<Hand>> {
        self.since_search = self.since_search.saturating_add(1);
        for &(wrist, knuckles) in arms {
            if self.rois.len() >= 2 {
                break;
            }
            let reach = knuckles - wrist;
            let length = reach.length();
            if length < 4.0 {
                continue;
            }
            // a crop already on this hand: nothing to add
            if self.rois.iter().any(|r| r.center.distance(wrist) < r.size * 0.6) {
                continue;
            }
            self.rois.push(Roi {
                center: wrist + reach,
                size: length * 4.0,
                angle: roi::rotation(wrist, knuckles, FRAC_PI_2),
            });
        }
        let mut search = self.rois.len() < 2 && self.since_search >= 3;
        if search {
            self.since_search = 0;
        }
        if search && self.rois.is_empty() {
            search = false;
            let found = self.search(frame)?;
            self.add(found);
        }
        // each hand on a thread of its own, and beside a hand already
        // followed the search for the other, which joins at the next picture
        let rois = std::mem::take(&mut self.rois);
        let (read, found) = std::thread::scope(|s| {
            let this = &*self;
            let second = rois.get(1).map(|&roi| s.spawn(move || this.landmarks(frame, roi)));
            let search = search.then(|| s.spawn(move || this.search(frame)));
            let first = rois.first().map(|&roi| this.landmarks(frame, roi));
            let second = second.map(|t| t.join().unwrap_or_else(|_| Err(format_err!("the hand thread stopped"))));
            let found = search.map(|t| t.join().unwrap_or_else(|_| Err(format_err!("the search thread stopped"))));
            ([first, second], found)
        });
        let mut hands: Vec<Hand> = Vec::new();
        for (roi, hand) in rois.into_iter().zip(read.into_iter().flatten()) {
            if let Some(hand) = hand? {
                // two crops that drifted onto the same hand keep one
                let twin = hands.iter().any(|h| h.wrist().distance(hand.wrist()) < roi.size * 0.15);
                if !twin {
                    hands.push(hand);
                }
            }
        }
        self.rois = hands.iter().filter_map(|h| h.next).collect();
        if let Some(found) = found {
            self.add(found?);
        }
        Ok(hands)
    }

    /// Crops of hands not followed yet, up to two in all.
    fn add(&mut self, found: Vec<Roi>) {
        for roi in found {
            let known = self.rois.iter().any(|r| r.center.distance(roi.center) < r.size.max(roi.size) * 0.3);
            if !known && self.rois.len() < 2 {
                self.rois.push(roi);
            }
        }
    }

    fn search(&self, frame: &Frame) -> TractResult<Vec<Roi>> {
        let whole = Roi::whole(frame);
        let out = self.detector.run(whole.crop(frame, 192, 0.0, 1.0))?;
        let found = anchors::decode(&out[0], &out[1], &self.anchors, 7, 192.0, 0.5);
        Ok(found
            .iter()
            .take(2)
            .filter_map(|d| {
                let at = |p: Vec2| whole.to_image(p.x, p.y);
                let angle = roi::rotation(at(d.keypoints[0]), at(d.keypoints[2]), FRAC_PI_2);
                Roi::from_box(at(d.center), d.extent * whole.size, angle, 2.6, Vec2::new(0.0, -0.5))
            })
            .collect())
    }

    fn landmarks(&self, frame: &Frame, roi: Roi) -> TractResult<Option<Hand>> {
        let out = self.model.run(roi.crop(frame, 224, 0.0, 1.0))?;
        let presence = out[1].first().copied().unwrap_or(0.0);
        if presence < 0.5 || out[0].len() < 63 || out[3].len() < 63 {
            return Ok(None);
        }
        let image: Vec<Vec3> = out[0]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| roi.landmark(Vec3::new(p[0], p[1], p[2]), 224.0))
            .collect();
        let world = out[3]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| roi.unrotate(Vec3::new(p[0], p[1], p[2])))
            .collect();
        let angle = roi::rotation(image[0].truncate(), image[9].truncate(), FRAC_PI_2);
        let next = Roi::around(CROP_POINTS.iter().map(|&i| image[i].truncate()), angle, 2.0, Vec2::new(0.0, -0.1));
        Ok(Some(Hand {
            image,
            world,
            presence,
            right_in_mirror: out[2].first().copied().unwrap_or(0.5),
            next,
        }))
    }

    /// The palm detector waits its turn again (tests).
    pub fn skip_search(&mut self) {
        self.since_search = 0;
    }

    pub fn reset(&mut self) {
        self.rois.clear();
        self.since_search = u32::MAX;
    }
}
