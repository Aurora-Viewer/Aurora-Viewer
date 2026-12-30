//! What a texture takes on the card with its mip chain, which is more than
//! its texels: the driver gives each level whole tiles, and each texture of a
//! page whole blocks of memory. That adds 1 % to a BC7 texture of 512 pixels,
//! half to one of 64, and one of 16 takes seven times its texels.
//!
//! A card with little memory holds most of the textures of a crowd at such
//! sizes. Counted by their texels, 8,400 of them took 202 MB in 234 MB of
//! pages; the card had given 326 MB, and what the textures were not counted
//! for was taken for the rest of the viewer.
//!
//! The driver is asked once, when the textures' table is made, for the sizes
//! that nearly every texture has. The texels count alone for the others, and
//! where the pages are not made by this viewer (`dedicated.rs`).

use crate::upload::TexelFormat;
use std::sync::{LazyLock, OnceLock};

/// The sides it knows: the powers of two up to 2,048.
const SIDES: usize = 12;

type Table<T> = [[[T; SIDES]; SIDES]; 2];

/// Bytes of the textures of each size on a card.
#[derive(Debug, PartialEq)]
pub struct TextureCosts {
    /// Of a whole chain, by the powers of two of its sides, in RGBA then BC7.
    chains: Table<u32>,
    /// What [`Self::weight`] gives for them.
    weights: Table<f32>,
}

/// The texels alone.
pub static TEXELS: LazyLock<TextureCosts> = LazyLock::new(|| TextureCosts::new(&|_, _, _| None));

static CARD: OnceLock<TextureCosts> = OnceLock::new();

/// What the textures take on the first card that told it, even once another has
/// taken its place; their texels alone until then.
pub fn of_card() -> &'static TextureCosts {
    CARD.get().unwrap_or(&TEXELS)
}

/// Asks the driver what the textures of pages of this usage take.
pub(crate) fn learn(device: &wgpu::Device, usage: wgpu::TextureUsages) -> &'static TextureCosts {
    match crate::dedicated::costs(device, usage) {
        Some(costs) => CARD.get_or_init(|| costs),
        None => &TEXELS,
    }
}

/// Where the table has this size.
fn place(width: u32, height: u32) -> Option<(usize, usize)> {
    let known = |side: u32| side.is_power_of_two() && side < 1 << SIDES;
    (known(width) && known(height)).then(|| (width.trailing_zeros() as usize, height.trailing_zeros() as usize))
}

fn half(side: u32) -> u32 {
    (side / 2).max(1)
}

/// The format that a texture of this size has when `format` is wanted: BC7
/// holds whole blocks only.
fn held(format: TexelFormat, width: u32, height: u32) -> TexelFormat {
    if format.fits(width, height) { format } else { TexelFormat::Rgba8 }
}

fn texels(format: TexelFormat, mut width: u32, mut height: u32) -> u64 {
    let format = held(format, width, height);
    let mut all = format.level_bytes(width, height);
    while width.max(height) > 1 {
        (width, height) = (half(width), half(height));
        all += format.level_bytes(width, height);
    }
    all
}

impl TextureCosts {
    /// `ask`: bytes of a texture of this format and size with its whole chain,
    /// when the driver tells them.
    pub fn new(ask: &dyn Fn(TexelFormat, u32, u32) -> Option<u64>) -> Self {
        let mut costs = Self {
            chains: [[[0; SIDES]; SIDES]; 2],
            weights: [[[0.0; SIDES]; SIDES]; 2],
        };
        // (RGBA first, and the small ones: the others lean on them)
        for format in [TexelFormat::Rgba8, TexelFormat::Bc7] {
            for w in 0..SIDES {
                for h in 0..SIDES {
                    let (width, height) = (1 << w, 1 << h);
                    let (at, of) = (format as usize, held(format, width, height));
                    let bytes = ask(of, width, height).unwrap_or_else(|| texels(of, width, height));
                    costs.chains[at][w][h] = u32::try_from(bytes).unwrap_or(u32::MAX);
                    costs.weights[at][w][h] = costs.weigh(format, width, height);
                }
            }
        }
        costs
    }

    /// Bytes of a texture of this size with its whole chain: in RGBA when BC7
    /// is wanted and cannot hold it.
    pub fn chain(&self, format: TexelFormat, width: u32, height: u32) -> u64 {
        match place(width, height) {
            Some((w, h)) => u64::from(self.chains[format as usize][w][h]),
            None => texels(format, width, height),
        }
    }

    /// What one more level costs, on the scale of a size on screen: `log2` of
    /// the side of the square of bytes that this level adds to those under
    /// it. Never less than a coarser one: 8 pixels cost what 16 do, and are
    /// not worth a level of their own.
    pub fn weight(&self, format: TexelFormat, width: u32, height: u32) -> f32 {
        match place(width, height) {
            Some((w, h)) => self.weights[format as usize][w][h],
            None => (held(format, width, height).level_bytes(width, height).max(1) as f32).log2() / 2.0,
        }
    }

    fn weigh(&self, format: TexelFormat, width: u32, height: u32) -> f32 {
        let all = self.chain(format, width, height);
        if width.max(height) <= 1 {
            return (all as f32).log2() / 2.0;
        }
        let under = (half(width), half(height));
        let own = all.saturating_sub(self.chain(format, under.0, under.1)).max(1);
        ((own as f32).log2() / 2.0).max(self.weight(format, under.0, under.1))
    }
}

/// What NVIDIA's driver asks (the same bytes on a GTX 660 and an RTX 3090):
/// each level in tiles of 64 bytes by 8 rows, each texture in 1 to 16 of them,
/// as tall as its first level. For the tests, the viewer's too.
#[doc(hidden)]
pub static NVIDIA: LazyLock<TextureCosts> = LazyLock::new(|| {
    TextureCosts::new(&|format, width, height| {
        let tiles = |side: u32| u64::from(format.rows(side)).div_ceil(8);
        let (mut w, mut h, mut all) = (width, height, 0);
        loop {
            all += u64::from(format.row_bytes(w)).div_ceil(64) * tiles(h) * 512;
            if w.max(h) <= 1 {
                break;
            }
            (w, h) = (half(w), half(h));
        }
        Some(all.next_multiple_of(512 * tiles(height).next_power_of_two().min(16)))
    })
});

#[cfg(test)]
mod tests {
    use super::*;
    use TexelFormat::{Bc7, Rgba8};

    #[test]
    fn the_texels_count_alone_until_the_card_has_told_more() {
        // the levels of 64 and 32 pixels, then 16 blocks and so on
        let bc7 = (256 + 64 + 16 + 4 + 1 + 1 + 1) * 16;
        assert_eq!(TEXELS.chain(Bc7, 64, 64), bc7);
        assert_eq!(TEXELS.chain(Rgba8, 4, 2), (8 + 2 + 1) * 4);
        assert_eq!(TEXELS.chain(Rgba8, 1, 1), 4);
        // sizes that the table does not have
        assert_eq!(TEXELS.chain(Rgba8, 3, 3), (9 + 1) * 4);
        assert_eq!(
            TEXELS.chain(Bc7, 4096, 4),
            (1024 + 512 + 256 + 128 + 64 + 32 + 16 + 8 + 4 + 2 + 1 + 1 + 1) * 16
        );
        // a level of 64 pixels in BC7 is a square of 64 bytes
        assert_eq!(TEXELS.weight(Bc7, 64, 64), 6.0);
        assert_eq!(TEXELS.weight(Rgba8, 64, 64), 7.0);
        assert_eq!(TEXELS.weight(Bc7, 100, 100), 10000f32.log2() / 2.0);
    }

    #[test]
    fn bc7_gives_way_to_rgba_where_it_holds_no_whole_block() {
        for costs in [&*TEXELS, &*NVIDIA] {
            assert_eq!(costs.chain(Bc7, 2, 2), costs.chain(Rgba8, 2, 2));
            assert_eq!(costs.chain(Bc7, 256, 2), costs.chain(Rgba8, 256, 2));
            assert_eq!(costs.chain(Bc7, 150, 150), costs.chain(Rgba8, 150, 150));
            assert!(costs.chain(Bc7, 4, 4) < costs.chain(Rgba8, 256, 4));
        }
    }

    #[test]
    fn small_textures_take_much_more_than_their_texels() {
        // (measured: `VkMemoryRequirements` of pages of eight textures)
        let bc7 = [
            (4, 1536),
            (8, 2048),
            (16, 2560),
            (32, 3584),
            (64, 8192),
            (128, 24576),
            (512, 352_256),
            (2048, 5_595_136),
        ];
        for (side, bytes) in bc7 {
            assert_eq!(NVIDIA.chain(Bc7, side, side), bytes, "{side}");
        }
        for (side, bytes) in [(4, 1536), (16, 3072), (32, 8192), (128, 90112), (1024, 5_595_136)] {
            assert_eq!(NVIDIA.chain(Rgba8, side, side), bytes, "{side}");
        }
    }

    #[test]
    fn no_level_weighs_less_than_a_coarser_one() {
        for costs in [&*TEXELS, &*NVIDIA] {
            for format in [Rgba8, Bc7] {
                for (w, h) in (0..SIDES).flat_map(|w| (0..SIDES).map(move |h| (1u32 << w, 1u32 << h))) {
                    let weight = costs.weight(format, w, h);
                    assert!(weight >= costs.weight(format, half(w), half(h)), "{format:?} {w} × {h}");
                    assert!(weight.is_finite() && weight >= 0.0);
                    assert!(costs.chain(format, w, h) >= TEXELS.chain(format, w, h));
                }
            }
        }
        // 8 pixels take what 16 do, and a large level its own texels
        assert_eq!(NVIDIA.weight(Bc7, 16, 16), NVIDIA.weight(Bc7, 8, 8));
        assert_eq!(NVIDIA.weight(Bc7, 256, 256), 8.0);
    }

    /// The card of this PC, asked: what it says is what its pages take.
    /// `cargo test --workspace the_driver_gives_a_page -- --ignored`.
    #[test]
    #[cfg(not(target_vendor = "apple"))]
    #[ignore]
    fn the_driver_gives_a_page_what_it_told() {
        let _lock = crate::test_gpu::lock();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        };
        let adapter = pollster::block_on(wgpu::Instance::new(desc).request_adapter(&options)).expect("Vulkan adapter");
        let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: wgpu::Features::TEXTURE_COMPRESSION_BC,
            ..Default::default()
        }))
        .expect("GPU device");
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC;
        let costs = learn(&device, usage);
        println!("{}: {costs:?}", adapter.get_info().name);
        if adapter.get_info().vendor == 0x10de {
            assert_eq!(costs, &*NVIDIA);
        }
        for (format, side, layers) in [(Bc7, 16, 100), (Bc7, 64, 31), (Rgba8, 32, 32), (Bc7, 512, 3)] {
            let before = crate::dedicated::bytes();
            let desc = wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: layers,
                },
                mip_level_count: 32 - side.leading_zeros(),
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: format.wgpu(),
                usage,
                view_formats: &[],
            };
            let made = crate::dedicated::texture(&device, &desc, false)
                .expect("its own memory")
                .expect("room");
            let took = crate::dedicated::bytes() - before;
            assert_eq!(made.1, took);
            // (in whole blocks of 64 KB)
            let told = costs.chain(format, side, side) * u64::from(layers);
            assert!(
                (told..told + (72 << 10)).contains(&took),
                "{format:?} {side} × {layers}: {took} for {told}"
            );
        }
    }
}
