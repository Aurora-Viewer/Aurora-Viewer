//! The pictures of a game file: the textures of the walls, made of patches
//! (R_GenerateComposite, r_data.c), the flats of the floors and the sprites
//! of the things (R_InitSpriteDefs, r_things.c), numbered as the engine
//! numbers them.

use crate::wad::{Reader, Wad};
use std::collections::HashMap;

/// No picture of the game is near this wide or high.
const MAX_SIDE: usize = 2048;
const FLAT: usize = 64;
/// The texels and the posts a picture may draw, far more than any of the
/// game does: a damaged one names the same ones again and again.
const MAX_WORK: usize = 1 << 25;

/// A picture in RGBA, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Bitmap {
    fn empty(width: usize, height: usize) -> Option<Self> {
        ((1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height)).then(|| Self {
            width,
            height,
            rgba: vec![0; width * height * 4],
        })
    }

    fn put(&mut self, x: i32, y: i32, color: [u8; 3]) {
        if let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y))
            && x < self.width
            && y < self.height
        {
            let at = (y * self.width + x) * 4;
            self.rgba[at..at + 4].copy_from_slice(&[color[0], color[1], color[2], 255]);
        }
    }

    /// Nothing can be seen through it.
    pub fn is_solid(&self) -> bool {
        self.rgba.as_chunks::<4>().0.iter().all(|t| t[3] == 255)
    }

    /// Its empty texels take the colour of the drawing next to them, still
    /// empty: a filtered edge does not turn black.
    fn bleed(&mut self) {
        let from = self.rgba.clone();
        let (width, height) = (self.width, self.height);
        let opaque = |x: usize, y: usize| {
            let at = (y * width + x) * 4;
            (from[at + 3] != 0).then(|| [from[at], from[at + 1], from[at + 2]])
        };
        for y in 0..height {
            for x in 0..width {
                if opaque(x, y).is_some() {
                    continue;
                }
                let near = [
                    (x > 0).then(|| (x - 1, y)),
                    (x + 1 < width).then(|| (x + 1, y)),
                    (y > 0).then(|| (x, y - 1)),
                    (y + 1 < height).then(|| (x, y + 1)),
                ];
                if let Some(color) = near.into_iter().flatten().find_map(|(x, y)| opaque(x, y)) {
                    let at = (y * width + x) * 4;
                    self.rgba[at..at + 3].copy_from_slice(&color);
                }
            }
        }
    }

    /// Each texel as a square of `scale` by `scale`, in a picture of at
    /// least `room` texels: the rest, on the right and below, is empty.
    pub fn enlarged(&self, scale: usize, room: (usize, usize)) -> Self {
        let (width, height) = ((self.width * scale).max(room.0), (self.height * scale).max(room.1));
        let mut rgba = vec![0; width * height * 4];
        for y in 0..self.height * scale {
            let row = &self.rgba[y / scale * self.width * 4..][..self.width * 4];
            let to = &mut rgba[y * width * 4..][..self.width * scale * 4];
            for (texels, texel) in to.chunks_exact_mut(scale * 4).zip(row.as_chunks::<4>().0) {
                for out in texels.as_chunks_mut::<4>().0 {
                    *out = *texel;
                }
            }
        }
        Self { width, height, rgba }
    }
}

struct Patch {
    x: i32,
    y: i32,
    lump: Option<usize>,
}

struct Texture {
    width: usize,
    height: usize,
    patches: Vec<Patch>,
}

/// The picture of a thing seen from one of eight sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facing {
    /// Names the picture: `Art::sprite`.
    pub lump: usize,
    pub mirrored: bool,
}

/// A sprite: its picture, and how far its origin is from its left and its
/// top.
pub struct Sprite {
    pub picture: Bitmap,
    pub left: f32,
    pub top: f32,
}

pub struct Art {
    palette: Vec<[u8; 3]>,
    textures: Vec<Texture>,
    flats: std::ops::Range<usize>,
    sprites: HashMap<([u8; 4], u8), [Option<Facing>; 8]>,
}

fn textures(wad: &Wad) -> Option<Vec<Texture>> {
    let mut names = Reader(wad.lump(wad.find(b"PNAMES")?));
    let count = names.i32()?;
    let mut patches = Vec::new();
    for _ in 0..count {
        patches.push(wad.find(names.bytes(8)?));
    }
    let mut textures = Vec::new();
    for name in [b"TEXTURE1", b"TEXTURE2"] {
        // (the second one is not in every game)
        let Some(lump) = wad.find(name).map(|i| wad.lump(i)) else {
            continue;
        };
        let mut head = Reader(lump);
        // (each patch has bytes of its own in a whole file, and a texture's
        // number is 16 bits)
        let mut room = lump.len() / 10;
        let count = head.i32()?;
        if count > 65_536 {
            return None;
        }
        for _ in 0..count {
            let at = usize::try_from(head.i32()?).ok()?;
            let mut from = Reader(lump.get(at..)?);
            from.bytes(12)?;
            let width = usize::try_from(from.i16()?).ok()?;
            let height = usize::try_from(from.i16()?).ok()?;
            from.bytes(4)?;
            let mut parts = Vec::new();
            for _ in 0..from.i16()? {
                room = room.checked_sub(1)?;
                let (x, y, number) = (from.i16()?, from.i16()?, from.i16()?);
                from.bytes(4)?;
                parts.push(Patch {
                    x: x.into(),
                    y: y.into(),
                    lump: usize::try_from(number).ok().and_then(|n| *patches.get(n)?),
                });
            }
            textures.push(Texture {
                width,
                height,
                patches: parts,
            });
        }
    }
    Some(textures)
}

/// The sprites' names say it all: TROOA2A8 is the picture of TROO in its
/// frame A, seen from side 2 and, mirrored, from side 8; side 0 is all of
/// them.
fn sprites(wad: &Wad) -> HashMap<([u8; 4], u8), [Option<Facing>; 8]> {
    let mut sprites: HashMap<_, [Option<Facing>; 8]> = HashMap::new();
    let (Some(first), Some(end)) = (wad.find(b"S_START"), wad.find(b"S_END")) else {
        return sprites;
    };
    for lump in first + 1..end {
        let name = wad.name(lump);
        let sprite = [name[0], name[1], name[2], name[3]];
        for (frame, side, mirrored) in [(name[4], name[5], false), (name[6], name[7], true)] {
            let (Some(frame), Some(side)) = (frame.checked_sub(b'A'), side.checked_sub(b'0')) else {
                continue;
            };
            let sides = sprites.entry((sprite, frame)).or_default();
            let facing = Some(Facing { lump, mirrored });
            match usize::from(side) {
                0 => *sides = [facing; 8],
                side @ 1..=8 => sides[side - 1] = facing,
                _ => {}
            }
        }
    }
    sprites
}

impl Art {
    pub fn read(wad: &Wad) -> Option<Self> {
        let palette = wad.lump(wad.find(b"PLAYPAL")?).get(..256 * 3)?;
        Some(Self {
            palette: palette.as_chunks::<3>().0.to_vec(),
            textures: textures(wad)?,
            flats: wad.find(b"F_START")? + 1..wad.find(b"F_END")?,
            sprites: sprites(wad),
        })
    }

    /// Draws a patch (patch_t: columns of posts) into `to`; `None` once it
    /// does not hold together, or no `work` is left.
    fn draw(&self, patch: &[u8], to: &mut Bitmap, x: i32, y: i32, work: &mut usize) -> Option<()> {
        let mut head = Reader(patch);
        let width = head.i16()?;
        head.bytes(6)?;
        for column in 0..i32::from(width) {
            let at = usize::try_from(head.i32()?).ok()?;
            if !usize::try_from(x + column).is_ok_and(|x| x < to.width) {
                continue;
            }
            let mut posts = Reader(patch.get(at..)?);
            loop {
                let top = posts.bytes(1)?[0];
                if top == 0xff {
                    break;
                }
                let length = usize::from(posts.bytes(1)?[0]);
                posts.bytes(1)?;
                let texels = posts.bytes(length)?;
                *work = work.checked_sub(length + 1)?;
                posts.bytes(1)?;
                for (row, texel) in (0i32..).zip(texels) {
                    to.put(x + column, y + i32::from(top) + row, self.palette[usize::from(*texel)]);
                }
            }
        }
        Some(())
    }

    /// The width and the height of a wall's texture.
    pub fn texture_size(&self, number: u16) -> Option<(f32, f32)> {
        let texture = self.textures.get(usize::from(number))?;
        (texture.width > 0 && texture.height > 0).then_some((texture.width as f32, texture.height as f32))
    }

    pub fn texture(&self, wad: &Wad, number: u16) -> Option<Bitmap> {
        let texture = self.textures.get(usize::from(number))?;
        let mut picture = Bitmap::empty(texture.width, texture.height)?;
        let mut work = MAX_WORK;
        for patch in &texture.patches {
            if let Some(lump) = patch.lump {
                // (a broken patch leaves what it drew)
                let _ = self.draw(wad.lump(lump), &mut picture, patch.x, patch.y, &mut work);
            }
        }
        picture.bleed();
        Some(picture)
    }

    pub fn flat(&self, wad: &Wad, number: u16) -> Option<Bitmap> {
        let lump = self.flats.start + usize::from(number);
        if !self.flats.contains(&lump) {
            return None;
        }
        let texels = wad.lump(lump).get(..FLAT * FLAT)?;
        let mut picture = Bitmap::empty(FLAT, FLAT)?;
        for (to, texel) in picture.rgba.as_chunks_mut::<4>().0.iter_mut().zip(texels) {
            let [r, g, b] = self.palette[usize::from(*texel)];
            *to = [r, g, b, 255];
        }
        Some(picture)
    }

    /// The picture of a thing seen from `side`, 0 to 7: its front, then
    /// around it counter-clockwise.
    pub fn facing(&self, sprite: [u8; 4], frame: u8, side: u8) -> Option<Facing> {
        self.sprites.get(&(sprite, frame))?[usize::from(side % 8)]
    }

    pub fn sprite(&self, wad: &Wad, lump: usize) -> Option<Sprite> {
        let patch = wad.lump(lump);
        let mut head = Reader(patch);
        let mut side = || usize::try_from(head.i16()?).ok();
        let mut picture = Bitmap::empty(side()?, side()?)?;
        let (left, top) = (head.i16()?, head.i16()?);
        // (as above)
        let mut work = MAX_WORK;
        let _ = self.draw(patch, &mut picture, 0, 0, &mut work);
        picture.bleed();
        Some(Sprite {
            picture,
            left: left.into(),
            top: top.into(),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::wad::tests::wad;

    /// A patch of `width` by 2 whose first row is empty.
    fn patch(width: i16, color: u8) -> Vec<u8> {
        let mut out: Vec<u8> = [width, 2, 1, 2].iter().flat_map(|n| n.to_le_bytes()).collect();
        let first = 8 + i32::from(width) * 4;
        for column in 0..i32::from(width) {
            out.extend((first + column * 6).to_le_bytes());
        }
        for _ in 0..width {
            out.extend([1, 1, 0, color, 0, 0xff]);
        }
        out
    }

    pub(crate) fn lumps() -> Vec<(&'static str, Vec<u8>)> {
        let mut names = 1i32.to_le_bytes().to_vec();
        names.extend(b"WALL\0\0\0\0");
        // two textures of 4 by 4: the patch at (1, 1), and nothing at all
        let mut texture = 2i32.to_le_bytes().to_vec();
        texture.extend(12i32.to_le_bytes());
        texture.extend(44i32.to_le_bytes());
        for parts in [1i16, 0] {
            texture.extend([0; 12]);
            for n in [4i16, 4, 0, 0, parts, 1, 1, 0, 0, 0] {
                texture.extend(n.to_le_bytes());
            }
        }
        vec![
            ("PLAYPAL", (0..=255u8).flat_map(|i| [i, 0, 255 - i]).collect()),
            ("PNAMES", names),
            ("TEXTURE1", texture),
            ("WALL", patch(2, 9)),
            ("S_START", vec![]),
            ("TROOA1", patch(3, 5)),
            ("TROOA2A8", patch(3, 6)),
            ("LAMPA0", patch(1, 7)),
            ("S_END", vec![]),
            ("F_START", vec![]),
            ("FLOOR", vec![200; 4096]),
            ("F_END", vec![]),
        ]
    }

    #[test]
    fn a_texture_is_put_together_from_its_patches() {
        let wad = wad(&lumps());
        let art = Art::read(&wad).expect("the pictures");
        let picture = art.texture(&wad, 0).expect("the first texture");
        let texel = |x: usize, y: usize| &picture.rgba[(y * 4 + x) * 4..][..4];
        assert_eq!(texel(1, 2), [9, 0, 246, 255]);
        assert_eq!(texel(1, 1), [9, 0, 246, 0], "empty, in the colour next to it");
        assert_eq!(texel(3, 0)[3], 0);
        assert!(!picture.is_solid());
        assert_eq!(art.texture_size(0), Some((4.0, 4.0)));
        assert_eq!(art.texture(&wad, 2), None);
        let flat = art.flat(&wad, 0).expect("the floor");
        assert!(flat.is_solid() && flat.rgba[..4] == [200, 0, 55, 255]);
        assert_eq!(art.flat(&wad, 1), None, "the end marker");
    }

    #[test]
    fn a_thing_is_seen_from_its_eight_sides() {
        let wad = wad(&lumps());
        let art = Art::read(&wad).expect("the pictures");
        let front = art.facing(*b"TROO", 0, 0).expect("its front");
        let (left, right) = (art.facing(*b"TROO", 0, 1), art.facing(*b"TROO", 0, 7));
        assert_eq!(left.map(|f| (f.lump, f.mirrored)), Some((front.lump + 1, false)));
        assert_eq!(right.map(|f| (f.lump, f.mirrored)), Some((front.lump + 1, true)));
        assert_eq!(art.facing(*b"TROO", 0, 4), None, "no picture of its back here");
        assert_eq!(art.facing(*b"LAMP", 0, 5), art.facing(*b"LAMP", 0, 0), "the same from everywhere");
        let sprite = art.sprite(&wad, front.lump).expect("its picture");
        assert_eq!((sprite.picture.width, sprite.left, sprite.top), (3, 1.0, 2.0));
    }

    #[test]
    fn enlarging_keeps_the_texels_square_and_leaves_room() {
        let picture = Bitmap {
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 255, 4, 5, 6, 255],
        };
        let large = picture.enlarged(2, (8, 4));
        assert_eq!((large.width, large.height), (8, 4));
        let texel = |x: usize, y: usize| &large.rgba[(y * 8 + x) * 4..][..4];
        assert_eq!(texel(1, 1), [1, 2, 3, 255]);
        assert_eq!(texel(2, 0), [4, 5, 6, 255]);
        assert_eq!((texel(4, 0)[3], texel(0, 2)[3]), (0, 0));
    }

    #[test]
    fn textures_that_share_one_list_of_patches_are_refused() {
        let mut lumps = lumps();
        // 3000 textures that are all the same one, of 3000 patches
        let mut texture = 3000i32.to_le_bytes().to_vec();
        for _ in 0..3000 {
            texture.extend((4 + 3000 * 4i32).to_le_bytes());
        }
        texture.extend([0; 12]);
        for n in [4i16, 4, 0, 0, 3000] {
            texture.extend(n.to_le_bytes());
        }
        texture.resize(texture.len() + 3000 * 10, 0);
        lumps[2].1 = texture;
        assert!(Art::read(&wad(&lumps)).is_none());
    }

    #[test]
    fn broken_pictures_are_left_out() {
        for (name, length) in [("PLAYPAL", 10), ("PNAMES", 6), ("TEXTURE1", 30)] {
            let mut lumps = lumps();
            for (lump, bytes) in &mut lumps {
                if *lump == name {
                    bytes.truncate(length);
                }
            }
            assert!(Art::read(&wad(&lumps)).is_none(), "{name}");
        }
        let mut lumps = lumps();
        lumps[5].1.truncate(9);
        let wad = wad(&lumps);
        let art = Art::read(&wad).expect("the rest is whole");
        assert!(art.sprite(&wad, 5).is_some_and(|s| !s.picture.is_solid()));
    }
}
