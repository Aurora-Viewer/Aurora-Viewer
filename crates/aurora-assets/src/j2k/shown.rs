//! A picture ready to show, made at once: by the thread that asks for it,
//! and by the viewer's background workers that have nothing to do
//! ([`share_with`]). A texture of 2048 x 2048 takes 50 ms or more on one
//! thread, and 10 with twenty.

use std::ops::Range;
use std::sync::{Arc, PoisonError, RwLock};

use aurora_j2k::picture::Error;
use aurora_j2k::workshop::{Bytes, Made, Nobody, Order, Want, Workshop};

use super::{DecodedImage, channels, codestream_in, refused, texture_info};
use crate::AssetError;

/// Those who may help with a picture.
pub trait Workers: Send + Sync {
    /// Makes it on this thread, with the ones that are free. None: they are
    /// all gone.
    fn make(&self, order: &Order) -> Option<Result<Made, Error>>;
}

static WORKERS: RwLock<Option<Arc<dyn Workers>>> = RwLock::new(None);

/// These help with the pictures from now on, and no others.
pub fn share_with(workers: Arc<dyn Workers>) {
    *WORKERS.write().unwrap_or_else(PoisonError::into_inner) = Some(workers);
}

fn make(order: &Order) -> Result<Made, Error> {
    let workers = WORKERS.read().unwrap_or_else(PoisonError::into_inner).clone();
    let made = workers.and_then(|workers| workers.make(order));
    made.unwrap_or_else(|| Workshop::new().one(order.clone(), &Nobody))
}

/// A picture ready to show. Its memory serves for others once it is dropped.
pub struct Shown {
    pub width: u32,
    pub height: u32,
    /// The channels of the file: grey, grey and alpha, colours, or colours
    /// and alpha.
    pub components: u8,
    /// Resolution reduction actually applied (each level halves both dimensions).
    pub discard: u8,
    made: Made,
}

impl Shown {
    /// RGBA8, rows from top to bottom. Alpha is 255 in a file without any.
    pub fn rgba(&self) -> &[u8] {
        // (its mips come after it)
        &self.made.picture().pixels[..self.width as usize * self.height as usize * 4]
    }

    pub(super) fn image(&self) -> DecodedImage {
        DecodedImage {
            width: self.width,
            height: self.height,
            components: self.components,
            data: channels(self.rgba(), usize::from(self.components)),
            discard: self.discard,
        }
    }
}

/// The part of a file that is its codestream.
struct Codestream {
    file: Arc<Vec<u8>>,
    at: Range<usize>,
}

impl AsRef<[u8]> for Codestream {
    fn as_ref(&self) -> &[u8] {
        &self.file[self.at.clone()]
    }
}

/// [`super::decode_j2k`] of a picture to be shown.
pub fn decode_shown(file: &Arc<Vec<u8>>, discard: u8) -> Result<Shown, AssetError> {
    let at = codestream_in::<false>(file).ok_or(AssetError::J2k("not a JPEG2000 codestream"))?;
    let codestream = Codestream { file: file.clone(), at };
    let info = texture_info(codestream.as_ref())?;
    shown(Arc::new(codestream), info.components, discard)
}

/// The same from the record of a file ([`Made::record`]): several times
/// faster, and the same picture to the bit.
pub fn decode_kept(record: Bytes, discard: u8) -> Result<Shown, AssetError> {
    let head = aurora_j2k::record::head((*record).as_ref()).ok_or(AssetError::J2k("not the record of a texture"))?;
    shown(record, head.components as u8, discard)
}

fn shown(bytes: Bytes, components: u8, discard: u8) -> Result<Shown, AssetError> {
    let want = Want {
        bc7: false,
        cutoff: None,
        soon: true,
        ..Want::default()
    };
    let made = make(&Order {
        want,
        ..Order::new(bytes, discard.into())
    })
    .map_err(refused)?;
    let picture = made.picture();
    let level = picture.levels.first().ok_or(AssetError::J2k("not one pixel"))?;
    Ok(Shown {
        width: level.width as u32,
        height: level.height as u32,
        components: components.min(4),
        discard: picture.discard as u8,
        made,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::{TEXTURE, decode_alone, decode_j2k, encode_texture_j2k};
    use super::*;

    fn texture(side: u32, components: u8) -> Vec<u8> {
        let samples = side * side * u32::from(components);
        let pixels: Vec<u8> = (0..samples)
            .map(|i| (i / 5 % 180) as u8 + (i.wrapping_mul(2_654_435_761) >> 26) as u8)
            .collect();
        encode_texture_j2k(side, side, components, &pixels, false).expect("a texture")
    }

    #[test]
    fn a_picture_is_the_same_however_it_is_made() {
        for components in [3, 4] {
            let file = Arc::new(texture(256, components));
            for (discard, len) in [(0, file.len()), (1, file.len()), (5, 600), (9, 600), (0, file.len() / 3)] {
                let part = Arc::new(file[..len].to_vec());
                let (alone, _) = decode_alone(&part, discard, &TEXTURE).expect("a picture");
                let shown = decode_shown(&part, discard).expect("a picture");
                assert_eq!(shown.image(), alone, "{components} components, {discard}, {len} bytes");
                assert_eq!(decode_j2k(&part, discard).expect("a picture"), alone);
                let side = shown.width as usize * shown.height as usize;
                assert_eq!(shown.rgba().len(), side * 4);
                assert!(components == 4 || shown.rgba().as_chunks::<4>().0.iter().all(|p| p[3] == 255));
            }
        }
        assert!(decode_shown(&Arc::new(Vec::new()), 0).is_err());
        assert!(decode_shown(&Arc::new(vec![0xFF; 700]), 0).is_err());
    }

    /// Workers that leave after two pictures.
    struct Two(Mutex<Vec<u32>>);

    impl Workers for Two {
        fn make(&self, order: &Order) -> Option<Result<Made, Error>> {
            let mut asked = self.0.lock().expect("no panic");
            asked.push(order.discard);
            (asked.len() <= 2).then(|| Workshop::new().one(order.clone(), &Nobody))
        }
    }

    #[test]
    fn the_viewers_workers_are_asked_first() {
        let file = Arc::new(texture(64, 3));
        let expected: Vec<_> = (0..3).map(|d| decode_alone(&file, d, &TEXTURE).expect("a picture").0).collect();
        let workers = Arc::new(Two(Mutex::default()));
        share_with(workers.clone());
        for (discard, expected) in expected.iter().enumerate() {
            assert_eq!(decode_shown(&file, discard as u8).expect("a picture").image(), *expected);
        }
        // (the other tests decode too meanwhile)
        let asked = workers.0.lock().expect("no panic");
        assert!([0, 1, 2].iter().all(|d| asked.contains(d)), "{asked:?}");
    }
}
