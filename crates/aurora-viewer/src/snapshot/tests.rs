// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llimage/llimage.cpp, newview/llwebprofile.cpp, newview/llwebprofile.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/panel_snapshot_inventory.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

use super::*;
use std::sync::atomic::AtomicU32;

#[test]
fn the_viewfinder_scale_is_the_photos_height_over_the_viewfinders() {
    // an 8K photo of the window's proportions: 4 times its height
    assert_eq!(viewfinder_scale((7680, 4320), (1920, 1080), 100), 4.0);
    // a square photo in a wide window: the window's height of view
    assert_eq!(viewfinder_scale((7680, 7680), (1920, 1080), 100), 7680.0 / 1080.0);
    // a wide photo in a tall window: shown 1600 / (16 / 9) = 900 high
    assert_eq!(viewfinder_scale((3840, 2160), (1600, 2000), 100), 2.4);
    // the 3D drawn at half the window: the viewfinder's pixels are half
    assert_eq!(viewfinder_scale((3840, 2160), (1920, 1080), 50), 4.0);
    // a photo smaller than the viewfinder (the preview) keeps the window's
    assert_eq!(viewfinder_scale((720, 405), (1920, 1080), 100), 1.0);
    assert_eq!(viewfinder_scale((0, 0), (0, 0), 100), 1.0);
    // a render scale out of the setting's range counts as its nearest end
    assert_eq!(viewfinder_scale((3840, 2160), (1920, 1080), 0), 4.0);
    assert_eq!(viewfinder_scale((3840, 2160), (1920, 1080), 200), 2.0);
}

#[test]
fn presets_give_their_long_side_with_the_proportions() {
    let win = (2560, 1369);
    assert_eq!(photo_size(Aspect::R16x9, Resolution::Uhd, [0, 0], win), (3840, 2160));
    assert_eq!(photo_size(Aspect::R4x5, Resolution::Uhd, [0, 0], win), (3072, 3840));
    assert_eq!(photo_size(Aspect::R9x16, Resolution::Hd, [0, 0], win), (1080, 1920));
    assert_eq!(photo_size(Aspect::R1x1, Resolution::K8, [0, 0], win), (7680, 7680));
    assert_eq!(photo_size(Aspect::R3x2, Resolution::K5, [0, 0], win), (5120, 3412));
    // the window's own size, its proportions
    assert_eq!(photo_size(Aspect::Window, Resolution::Window, [0, 0], (1600, 900)), (1600, 900));
    assert_eq!(photo_size(Aspect::Window, Resolution::Uhd, [0, 0], (1600, 900)), (3840, 2160));
    // the window's long side with other proportions
    assert_eq!(photo_size(Aspect::R1x1, Resolution::Window, [0, 0], (1600, 900)), (1600, 1600));
}

#[test]
fn sizes_stay_even_and_within_their_limits() {
    let (w, h) = photo_size(Aspect::R16x9, Resolution::Custom, [99_999, 7], (800, 600));
    assert_eq!((w, h), (CUSTOM_MAX_SIDE, MIN_SIDE));
    let (w, h) = photo_size(Aspect::Window, Resolution::Window, [0, 0], (1001, 667));
    assert_eq!((w % 2, h % 2), (0, 0));
    assert_eq!((w, h), (1000, 666));
}

#[test]
fn the_presets_and_the_window_stop_at_8k_whatever_a_typed_size_reaches() {
    assert_eq!(Resolution::K8.long_side(), Some(7680));
    assert_eq!(photo_size(Aspect::R16x9, Resolution::K8, [0, 0], (1600, 900)), (7680, 4320));
    assert_eq!(
        photo_size(Aspect::Window, Resolution::Window, [0, 0], (10_000, 5_000)),
        (7680, 5_000)
    );
}

#[test]
fn a_typed_size_goes_up_to_16k_widescreen_in_all() {
    let win = (1600, 900);
    let mut s = Settings {
        resolution: Resolution::Custom,
        keep_ratio: false,
        ..Settings::default()
    };
    // either way round, exactly 16K widescreen
    for size in [[15_360, 8_640], [8_640, 15_360]] {
        s.set_custom(Some(size[0]), None, win);
        s.set_custom(None, Some(size[1]), win);
        assert_eq!(s.custom, size);
        assert_eq!(s.size(win), (size[0], size[1]));
    }
    // over the total, the side not typed gives way, whichever it is
    s.custom = [1_000, 12_000];
    s.set_custom(Some(15_360), None, win);
    assert_eq!(s.custom, [15_360, 8_640]);
    s.set_custom(None, Some(12_000), win);
    assert_eq!(s.custom, [11_058, 12_000]);
    // the fields show the size the photo gets
    assert_eq!(s.size(win), (11_058, 12_000));
    // under it, both stay as typed
    s.custom = [1_000, 9_000];
    s.set_custom(Some(9_001), None, win);
    assert_eq!(s.custom, [9_001, 9_000]);
}

#[test]
fn a_typed_size_kept_in_proportion_stays_so_at_the_limits() {
    let win = (1600, 900);
    let mut s = Settings {
        aspect: Aspect::R16x9,
        resolution: Resolution::Custom,
        ..Settings::default()
    };
    s.set_custom(Some(15_360), None, win);
    assert_eq!(s.custom, [15_360, 8_640]);
    s.set_custom(None, Some(8_640), win);
    assert_eq!(s.custom, [15_360, 8_640]);
    // a square stops at 11520, whichever side is typed
    s.aspect = Aspect::R1x1;
    s.set_custom(Some(15_360), None, win);
    assert_eq!(s.custom, [11_520, 11_520]);
    s.set_custom(None, Some(12_000), win);
    assert_eq!(s.custom, [11_520, 11_520]);
    // the other side would pass 15360: both are reduced, not that one alone
    s.aspect = Aspect::R9x16;
    s.set_custom(Some(15_360), None, win);
    assert_eq!(s.custom, [8_640, 15_360]);
    // new proportions for a size already at the limit
    s.set_aspect(Aspect::R1x1, win);
    assert_eq!(s.custom, [11_520, 11_520]);
    for aspect in Aspect::ALL {
        for typed in [32, 7_681, 11_521, 13_333, 15_360] {
            let mut s = Settings { aspect, ..s.clone() };
            s.set_custom(Some(typed), None, win);
            let [w, h] = s.custom;
            assert!(u64::from(w) * u64::from(h) <= CUSTOM_MAX_PIXELS, "{aspect:?} {typed}: {w} x {h}");
            assert!(w.max(h) <= CUSTOM_MAX_SIDE, "{aspect:?} {typed}: {w} x {h}");
            if typed > MIN_SIDE {
                let ratio = aspect.ratio(win);
                assert!((w as f32 / h as f32 - ratio).abs() < 0.001 * ratio, "{aspect:?} {typed}: {w} x {h}");
            }
        }
    }
}

#[test]
fn the_fields_show_the_size_of_the_photo_whatever_is_typed() {
    for win in [(1367, 911), (3440, 1440), (1080, 1920), (5000, 100)] {
        for keep_ratio in [true, false] {
            let mut s = Settings {
                aspect: Aspect::Window,
                resolution: Resolution::Custom,
                keep_ratio,
                ..Settings::default()
            };
            for typed in (32..=15_360).step_by(7) {
                for (w, h) in [(Some(typed), None), (None, Some(typed))] {
                    s.set_custom(w, h, win);
                    let [w, h] = s.custom;
                    // (an odd side loses its last pixel, as it always did)
                    assert_eq!(s.size(win), (w / 2 * 2, h / 2 * 2), "{win:?} {typed} {keep_ratio}");
                    assert!(u64::from(w) * u64::from(h) <= CUSTOM_MAX_PIXELS, "{win:?} {typed}: {w} x {h}");
                }
            }
        }
    }
}

#[test]
fn the_photos_order_is_kept_and_exact_where_none_was_saved() {
    use crate::graphics_presets::BlendMethod;
    let read = |json: &str| serde_json::from_str::<Settings>(json).expect("read").blend_order;
    assert_eq!(read("{}"), BlendMethod::Exact);
    for blend_order in [BlendMethod::Standard, BlendMethod::Exact, BlendMethod::Stochastic] {
        let saved = Settings {
            blend_order,
            ..Default::default()
        };
        assert_eq!(read(&serde_json::to_string(&saved).expect("written")), blend_order);
    }
}

#[test]
fn a_16k_photo_keeps_the_exact_order_of_its_transparent_surfaces() {
    let drawn = |tiles: &[TilePass]| tiles.iter().map(|t| u64::from(t.draw.width) * u64::from(t.draw.height)).max();
    // a card with the memory and the time for any photo in one pass, and the
    // lists of a desktop one, about 54 Mpx at once
    let all = |size, ordered, overlaid| plan_ordered(size, 32_768, u64::MAX, ordered, overlaid, TILE_GUARD);
    let most = ordered_pixels(53_687_088, 2560 * 1440);
    let tiles = all((15_360, 8_640), most, false);
    assert!(tiles.len() > 1);
    assert!(drawn(&tiles) <= Some(most));
    // 8K stays in one pass
    assert_eq!(all((7680, 4320), most, false).len(), 1);
    // small bindings (128 MB), a window of 1920 x 1080 drawn at half its
    // size: it has its lists, and no part goes past them for the window's
    // own size
    let most = ordered_pixels(1_677_720, 960 * 540);
    for size in [(15_360, 8_640), (15_360, 128)] {
        assert!(drawn(&all(size, most, false)) <= Some(1_677_720), "{size:?}");
    }
    // drawn at its full size it has none: the photo is not cut for them
    assert_eq!(ordered_pixels(1_677_720, 1920 * 1080), u64::MAX);
    assert_eq!(ordered_pixels(0, 1920 * 1080), u64::MAX);
}

#[test]
fn a_photo_with_the_interface_is_not_cut_for_the_exact_order() {
    let (size, ordered) = ((15_360, 8_640), 53_687_088);
    // one pass draws it: whole, or its interface and HUDs would be left out
    assert_eq!(plan_ordered(size, 32_768, u64::MAX, ordered, true, TILE_GUARD).len(), 1);
    // in parts anyway, it has neither: its parts keep the order
    let tiles = plan_ordered(size, 32_768, 100_000_000, ordered, true, TILE_GUARD);
    assert!(tiles.len() > 1);
    assert!(tiles.iter().all(|t| u64::from(t.draw.width) * u64::from(t.draw.height) <= ordered));
}

#[test]
fn the_largest_typed_photo_is_read_back_by_the_photo_roll() {
    // (what `reel::load` decodes its copies within: RGBA, the alpha of a
    // cut-out photo kept)
    let most = image::Limits::default().max_alloc.expect("a limit by default");
    assert!(CUSTOM_MAX_PIXELS * 4 <= most);
}

#[test]
fn a_new_format_reshapes_a_typed_size_kept_in_proportion() {
    let mut s = Settings {
        resolution: Resolution::Custom,
        custom: [3200, 1800],
        keep_ratio: true,
        ..Settings::default()
    };
    s.set_aspect(Aspect::R1x1, (1600, 900));
    assert_eq!(s.custom, [3200, 3200]);
    s.set_aspect(Aspect::R4x5, (1600, 900));
    assert_eq!(s.custom, [2560, 3200]);
    assert_eq!(photo_size(s.aspect, s.resolution, s.custom, (1600, 900)), (2560, 3200));
    // the size typed freely stays as it is
    s.keep_ratio = false;
    s.set_aspect(Aspect::R16x9, (1600, 900));
    assert_eq!(s.custom, [2560, 3200]);
}

#[test]
fn typed_sizes_keep_the_proportions_when_asked() {
    let mut s = Settings {
        aspect: Aspect::R16x9,
        resolution: Resolution::Custom,
        ..Default::default()
    };
    s.set_custom(Some(3200), None, (800, 600));
    assert_eq!(s.custom, [3200, 1800]);
    s.set_custom(None, Some(900), (800, 600));
    assert_eq!(s.custom, [1600, 900]);
    s.keep_ratio = false;
    s.set_custom(Some(1000), None, (800, 600));
    assert_eq!(s.custom, [1000, 900]);
    // the window's proportions for "Window"
    s.aspect = Aspect::Window;
    s.keep_ratio = true;
    s.set_custom(Some(1200), None, (800, 600));
    assert_eq!(s.custom, [1200, 900]);
}

#[test]
fn a_typed_size_flips_to_a_portrait_and_back() {
    let win = (1600, 900);
    let typed = |aspect, custom| Settings {
        aspect,
        custom,
        resolution: Resolution::Custom,
        ..Default::default()
    };
    // 16:9 and 9:16 take each other's place, and the next value typed
    // follows the one now chosen
    let mut s = typed(Aspect::R16x9, [3840, 2160]);
    s.flip_custom(win);
    assert_eq!((s.custom, s.aspect), ([2160, 3840], Aspect::R9x16));
    assert_eq!(s.size(win), (2160, 3840));
    s.set_custom(Some(1080), None, win);
    assert_eq!(s.custom, [1080, 1920]);
    s.flip_custom(win);
    assert_eq!((s.custom, s.aspect), ([1920, 1080], Aspect::R16x9));
    // an aspect with no opposite in the list is kept turned, also through
    // the first digits of a value, which make both sides the smallest
    for (aspect, size, turned) in [
        (Aspect::R3x2, [3000, 2000], [2400, 3600]),
        (Aspect::R4x3, [4000, 3000], [2400, 3200]),
        (Aspect::R4x5, [2000, 2500], [2400, 1920]),
        (Aspect::Window, [3200, 1800], [1800, 3200]),
    ] {
        let mut s = typed(aspect, size);
        s.flip_custom(win);
        assert_eq!((s.custom, s.aspect), ([size[1], size[0]], aspect));
        for width in [2, 24, turned[0]] {
            s.set_custom(Some(width), None, win);
        }
        assert_eq!(s.custom, turned, "{aspect:?}");
        // and comes back as it was
        s.flip_custom(win);
        assert_eq!(s.custom, [turned[1], turned[0]], "{aspect:?}");
        s.set_custom(Some(size[0]), None, win);
        assert_eq!(s.custom, size, "{aspect:?}");
    }
    // an aspect chosen afterwards is taken as it is written
    let mut s = typed(Aspect::R3x2, [3000, 2000]);
    s.flip_custom(win);
    s.set_aspect(Aspect::R4x3, win);
    assert_eq!(s.custom, [3000, 2250]);
}

#[test]
fn a_size_typed_freely_flips_without_its_aspect() {
    let win = (1600, 900);
    let mut s = Settings {
        aspect: Aspect::R16x9,
        resolution: Resolution::Custom,
        custom: [1000, 3000],
        keep_ratio: false,
        ..Default::default()
    };
    s.flip_custom(win);
    assert_eq!((s.custom, s.aspect), ([3000, 1000], Aspect::R16x9));
    s.flip_custom(win);
    assert_eq!((s.custom, s.aspect), ([1000, 3000], Aspect::R16x9));
    // locked after the flip, the photo stays a portrait
    s.set_keep_ratio(true, win);
    s.set_custom(Some(1080), None, win);
    assert_eq!(s.custom, [1080, 1920]);
    // (typed down to the smallest square and unlocked meanwhile: the same)
    s.aspect = Aspect::R3x2;
    s.custom = [3000, 2000];
    s.flip_custom(win);
    s.set_custom(Some(2), None, win);
    s.set_custom(None, Some(2), win);
    assert_eq!(s.custom, [32, 32]);
    for keep in [false, true] {
        s.set_keep_ratio(keep, win);
    }
    s.set_custom(Some(2000), None, win);
    assert_eq!(s.custom, [2000, 3000]);
    // typed back to a landscape meanwhile, it is one
    s.set_keep_ratio(false, win);
    s.set_custom(Some(4000), None, win);
    s.set_keep_ratio(true, win);
    s.set_custom(Some(1920), None, win);
    assert_eq!(s.custom, [1920, 1280]);
    // the largest sizes hold both ways
    for size in [[15_360, 8_640], [8_640, 15_360]] {
        s.custom = size;
        s.flip_custom(win);
        assert_eq!(s.custom, [size[1], size[0]]);
        assert_eq!(s.size(win), (size[1], size[0]));
    }
}

#[test]
fn the_interface_needs_the_windows_proportions() {
    let win = (1920, 1080);
    let mut s = Settings::default();
    assert!(same_proportions(s.size(win), win));
    s.resolution = Resolution::K8;
    assert!(same_proportions(s.size(win), win));
    s.aspect = Aspect::R16x9;
    assert!(same_proportions(s.size(win), win));
    s.aspect = Aspect::R4x5;
    assert!(!same_proportions(s.size(win), win));
}

#[test]
fn one_pass_while_the_card_holds_it_tiles_otherwise() {
    let whole = Tile {
        x: 0,
        y: 0,
        width: 7680,
        height: 4320,
    };
    assert_eq!(
        plan((7680, 4320), 16384, 64_000_000, TILE_GUARD),
        vec![TilePass { keep: whole, draw: whole }]
    );
    // just within the limits: still one pass, no guard band
    assert_eq!(
        plan((7680, 4320), 7680, 7680 * 4320, TILE_GUARD),
        vec![TilePass { keep: whole, draw: whole }]
    );
    // a side over the card's limit
    // (2 x 2 tiles of 3840 keep room for their one band each: 3968 drawn)
    let tiles = plan((7680, 4320), 4096, u64::MAX, TILE_GUARD);
    assert_eq!(tiles.len(), 4);
    assert!(tiles.iter().all(|t| t.draw.width <= 4096 && t.draw.height <= 4096));
    // too many pixels for the memory
    let tiles = plan((7680, 4320), 16384, 10_000_000, TILE_GUARD);
    assert!(tiles.len() >= 4);
    assert!(
        tiles
            .iter()
            .all(|t| u64::from(t.draw.width) * u64::from(t.draw.height) <= 10_000_000)
    );
    // the tiles kept cover the photo exactly once
    let mut covered = vec![0u8; 7680 * 4320];
    for t in &tiles {
        let t = t.keep;
        for y in t.y..t.y + t.height {
            for x in t.x..t.x + t.width {
                covered[(y * 7680 + x) as usize] += 1;
            }
        }
    }
    assert!(covered.iter().all(|&c| c == 1));
    // down to the smallest limits, every pass fits
    for (max_side, max_pixels) in [(32, 0), (100, 5_000), (1024, 1_000_000), (16384, 2_000)] {
        let tiles = plan((3200, 1800), max_side, max_pixels, TILE_GUARD);
        let max_pixels = max_pixels.max(32 * 32);
        assert!(
            tiles.iter().all(|t| t.draw.width <= max_side.max(32)
                && t.draw.height <= max_side.max(32)
                && u64::from(t.draw.width) * u64::from(t.draw.height) <= max_pixels),
            "{max_side} {max_pixels}"
        );
    }
}

#[test]
fn a_card_over_its_budget_still_draws_passes_of_the_windows_size() {
    // half of the free memory at 88 bytes a pixel (MSAA 4x)
    assert_eq!(pass_pixels(880_000_000, 88, (1318, 745)), 10_000_000);
    // nothing free (1,818 MB used of a 1,248 MB budget): the window's frame
    assert_eq!(pass_pixels(0, 88, (1318, 745)), 1318 * 745);
    assert_eq!(pass_pixels(0, 0, (1920, 1080)), 1920 * 1080);
    // a photo of the window at twice its size (the photo quality) takes a
    // handful of passes, not the thousands of 32-pixel tiles drawn before
    let tiles = plan((2636, 1490), 16384, pass_pixels(0, 88, (1318, 745)), TILE_GUARD);
    assert!(tiles.len() <= 16, "{}", tiles.len());
    let tiles = plan((3840, 2160), 16384, pass_pixels(0, 88, (1920, 1080)), TILE_GUARD);
    assert!(tiles.len() <= 16, "{}", tiles.len());
    assert!(plan((2636, 1490), 16384, 0, TILE_GUARD).len() > 1000);
}

#[test]
fn a_pass_counts_the_targets_the_renderer_measured_and_its_output() {
    // measured: whatever the MSAA, the targets' own bytes (rounded up)
    assert_eq!(pass_bytes_per_pixel(Some(112.3), 1), 113 + PASS_OUTPUT_BYTES);
    assert_eq!(pass_bytes_per_pixel(Some(195.0), 8), 195 + PASS_OUTPUT_BYTES);
    // not measured yet, or nonsense: the fallback grows with the samples
    let one = pass_bytes_per_pixel(None, 1);
    let eight = pass_bytes_per_pixel(None, 8);
    assert!(one >= 120 && eight > one, "{one} {eight}");
    assert_eq!(pass_bytes_per_pixel(Some(0.0), 1), one);
    assert_eq!(pass_bytes_per_pixel(Some(f32::NAN), 1), one);
}

#[test]
fn an_8k_photo_no_longer_fits_one_pass_on_a_card_with_2_gb_free() {
    // Agni, 2026-11-02, RTX 5070: 9,959 MB budget, 7,504 MB used, no MSAA;
    // the targets took 87 bytes a pixel (measured there), counted 34 before
    let free = (9_959u64 - 7_504) * 1_000_000 / 2;
    let photo = (7680, 4108);
    let before = plan(photo, 16384, pass_pixels(free, 34, (3840, 2054)), TILE_GUARD);
    assert_eq!(before.len(), 1, "the plan that lost the GPU");
    let per_pixel = pass_bytes_per_pixel(Some(87.0), 1);
    let tiles = plan(photo, 16384, pass_pixels(free, per_pixel, (3840, 2054)), TILE_GUARD);
    assert!(tiles.len() > 1, "{}", tiles.len());
    for t in &tiles {
        let bytes = u64::from(t.draw.width) * u64::from(t.draw.height) * per_pixel;
        assert!(bytes <= free, "a pass of {} x {} takes {bytes} bytes", t.draw.width, t.draw.height);
    }
}

#[test]
fn a_tile_is_drawn_with_a_guard_band_on_the_sides_it_shares() {
    // 3200 x 1800 with sides of 1024 at most: 5 x 3 tiles of 640 x 600,
    // drawn with up to 128 pixels more on each inner side
    let tiles = plan((3200, 1800), 1024, u64::MAX, TILE_GUARD);
    assert_eq!(tiles.len(), 15);
    let corner = tiles[0];
    assert_eq!(
        corner.keep,
        Tile {
            x: 0,
            y: 0,
            width: 640,
            height: 600
        }
    );
    // the photo's own edges get no band
    assert_eq!(
        corner.draw,
        Tile {
            x: 0,
            y: 0,
            width: 640 + 128,
            // 728, rounded to the alignment
            height: 768
        }
    );
    let middle = tiles[5 + 1];
    assert_eq!((middle.keep.x, middle.keep.y), (640, 600));
    assert_eq!(
        middle.draw,
        Tile {
            x: 512,
            // 472 and 1328, on the alignment
            y: 448,
            width: 128 + 640 + 128,
            height: 1344 - 448
        }
    );
    let last = tiles[14];
    assert_eq!((last.draw.x + last.draw.width, last.draw.y + last.draw.height), (3200, 1800));
    for t in &tiles {
        // what is kept lies in what is drawn, from a multiple of 64
        assert!(t.draw.x <= t.keep.x && t.keep.x + t.keep.width <= t.draw.x + t.draw.width);
        assert!(t.draw.y <= t.keep.y && t.keep.y + t.keep.height <= t.draw.y + t.draw.height);
        assert!(t.draw.x % 64 == 0 && t.draw.y % 64 == 0);
    }
    // an odd tile origin moves the drawn one to the multiple of 64 before,
    // its end to the one after
    let odd = plan((3003, 1800), 1024, u64::MAX, TILE_GUARD)[1];
    assert_eq!((odd.keep.x, odd.draw.x, odd.draw.width), (601, 448, 1344 - 448));
}

#[test]
fn the_bloom_widens_the_guard_band_and_the_tiles_fall_on_its_levels() {
    // an 8K photo with sides of 4096 at most and the bloom's band
    let guard = 384;
    let tiles = plan((7680, 4320), 4096, u64::MAX, guard);
    assert_eq!(tiles.len(), 6);
    for t in &tiles {
        let (k, d) = (t.keep, t.draw);
        assert!(d.width <= 4096 && d.height <= 4096);
        // the whole band on every side shared with another tile
        assert!(k.x == 0 || k.x - d.x >= guard);
        assert!(k.y == 0 || k.y - d.y >= guard);
        assert!(k.x + k.width == 7680 || d.x + d.width - (k.x + k.width) >= guard);
        assert!(k.y + k.height == 4320 || d.y + d.height - (k.y + k.height) >= guard);
        // the edges on the bloom's last level, but the photo's own
        assert!(d.x % 64 == 0 && d.y % 64 == 0);
        assert!(d.x + d.width == 7680 || d.width % 64 == 0);
        assert!(d.y + d.height == 4320 || d.height % 64 == 0);
    }
    // a band wider than a quarter of what a pass draws is narrowed
    let tiles = plan((3200, 1800), 1024, u64::MAX, 384);
    assert!(tiles.iter().all(|t| t.draw.width <= 1024 && t.draw.height <= 1024));
    let middle = tiles.iter().find(|t| t.keep.x > 0 && t.keep.y > 0).expect("an inner tile");
    assert!(middle.keep.x - middle.draw.x >= 256 && middle.keep.x - middle.draw.x < 256 + 64);
}

#[test]
fn a_tile_projection_maps_its_part_of_the_photo_to_the_whole_target() {
    let size = (1000, 500);
    let whole = Tile {
        x: 0,
        y: 0,
        width: 1000,
        height: 500,
    };
    assert!(tile_matrix(size, whole).abs_diff_eq(Mat4::IDENTITY, 1e-6));
    // the right half, bottom half: the photo's pixel (750, 375) is the
    // tile's centre
    let tile = Tile {
        x: 500,
        y: 250,
        width: 500,
        height: 250,
    };
    let m = tile_matrix(size, tile);
    let ndc = |px: f32, py: f32| Vec4::new(2.0 * px / 1000.0 - 1.0, 1.0 - 2.0 * py / 500.0, 0.5, 1.0);
    let c = m * ndc(750.0, 375.0);
    assert!(c.x.abs() < 1e-5 && c.y.abs() < 1e-5);
    let corner = m * ndc(500.0, 250.0);
    assert!((corner.x + 1.0).abs() < 1e-5 && (corner.y - 1.0).abs() < 1e-5);
    // depth and w untouched (reverse-Z stays)
    assert!((c.z - 0.5).abs() < 1e-6 && (c.w - 1.0).abs() < 1e-6);
}

#[test]
fn tiles_stitch_into_the_photo_without_their_guard_band() {
    let mut photo = vec![0u8; 4 * 3 * 4];
    let pass = TilePass {
        keep: Tile {
            x: 2,
            y: 1,
            width: 2,
            height: 2,
        },
        draw: Tile {
            x: 1,
            y: 0,
            width: 3,
            height: 3,
        },
    };
    // the drawn pixels hold their column + 10 * their row in the photo
    let drawn: Vec<u8> = (0..3).flat_map(|y| (1..4).flat_map(move |x| [x + 10 * y; 4])).collect();
    stitch(&mut photo, 4, pass, &drawn);
    for y in 0..3u8 {
        for x in 0..4u8 {
            let v = photo[usize::from(y * 4 + x) * 4];
            let expect = if x >= 2 && y >= 1 { x + 10 * y } else { 0 };
            assert_eq!(v, expect, "({x}, {y})");
        }
    }
}

#[test]
fn every_tile_of_a_photo_shows_the_instant_of_its_first() {
    let t0 = std::time::Instant::now();
    let at = |ms: u64, clock: f32| Hold {
        at: t0 + std::time::Duration::from_millis(ms),
        clock,
        later: false,
    };
    let mut kept = None;
    assert_eq!(Hold::for_part(1, 0, &mut kept, at(0, 1.0)), None, "one pass: the live world");
    assert_eq!(kept, None);
    // the first part is drawn from the live world, its instant kept
    let first = Hold::for_part(4, 0, &mut kept, at(16, 2.0));
    assert_eq!(first, Some(at(16, 2.0)));
    // the later parts show it, still
    for (next, ms) in [(1, 33), (2, 50), (3, 66)] {
        let hold = Hold::for_part(4, next, &mut kept, at(ms, 9.0));
        assert_eq!(
            hold,
            Some(Hold {
                later: true,
                ..at(16, 2.0)
            }),
            "part {next}"
        );
    }
    // a first part drawn again (its frame lost) takes its own instant
    assert_eq!(Hold::for_part(4, 0, &mut kept, at(80, 3.0)), Some(at(80, 3.0)));
}

#[test]
fn only_a_tiled_photo_with_occlusion_draws_its_context_first() {
    // a quarter of each side, rounded up
    assert_eq!(ContextPass::plan((7680, 4320), 6, true), ContextPass::Pending((1920, 1080)));
    assert_eq!(ContextPass::plan((3003, 1801), 4, true), ContextPass::Pending((751, 451)));
    assert_eq!(ContextPass::plan((7680, 4320), 1, true), ContextPass::None, "one pass");
    assert_eq!(ContextPass::plan((7680, 4320), 6, false), ContextPass::None, "no occlusion");
    // never a target smaller than a few texels
    assert_eq!(ContextPass::plan((40, 20), 2, true), ContextPass::Pending((16, 16)));
}

/// A photo of many small tiles has a context larger than any of them: the
/// video memory it needs counts it, until it is drawn.
#[test]
fn a_context_to_draw_counts_among_the_photos_parts() {
    let size = (5120, 3840);
    let tiles = plan(size, 1024, u64::MAX, 64);
    let largest = tiles.iter().map(|t| u64::from(t.draw.width) * u64::from(t.draw.height)).max();
    let context = ContextPass::plan(size, tiles.len(), true);
    assert_eq!(context.pixels(), 1280 * 960);
    assert!(largest.is_some_and(|tile| tile < context.pixels()));
    assert_eq!(ContextPass::Drawn.pixels(), 0);
    assert_eq!(ContextPass::plan(size, tiles.len(), false).pixels(), 0);
}

#[test]
fn the_context_is_the_first_part_and_its_tiles_keep_its_instant() {
    let t0 = std::time::Instant::now();
    let at = |ms: u64| Hold {
        at: t0 + std::time::Duration::from_millis(ms),
        clock: ms as f32,
        later: false,
    };
    let tiles = 3;
    let mut kept = None;
    let (part, parts) = ContextPass::Pending((960, 540)).part(0, tiles);
    assert_eq!((part, parts), (0, 4));
    assert_eq!(Hold::for_part(parts, part, &mut kept, at(16)), Some(at(16)));
    // the first tile is a later part: it shows the context's instant
    for next in 0..tiles {
        let (part, parts) = ContextPass::Drawn.part(next, tiles);
        assert_eq!((part, parts), (next + 1, 4));
        let hold = Hold::for_part(parts, part, &mut kept, at(33 + next as u64 * 16));
        assert_eq!(hold, Some(Hold { later: true, ..at(16) }), "tile {next}");
    }
    assert_eq!(ContextPass::None.part(2, tiles), (2, 3));
}

#[test]
fn focal_length_and_field_of_view_agree() {
    // 50 mm on full frame: 27 degrees vertically
    assert!((fov_of_focal(50.0).to_degrees() - 26.99).abs() < 0.05);
    for mm in [14.0, 24.0, 35.0, 85.0, 135.0] {
        assert!((focal_of_fov(fov_of_focal(mm)) - mm).abs() < 1e-3);
    }
    // the viewer's default (60 degrees) is about 21 mm
    assert!((focal_of_fov(std::f32::consts::FRAC_PI_3) - 20.78).abs() < 0.05);
}

#[test]
fn file_names_follow_firestorm() {
    assert_eq!(file_name("Snapshot", None, 1, FileFormat::Png), "Snapshot_001.png");
    assert_eq!(
        file_name("Snapshot", Some("2026-10-14_093005"), 12, FileFormat::Jpeg),
        "Snapshot_2026-10-14_093005_012.jpg"
    );
    assert_eq!(file_name("a/b:c", None, 3, FileFormat::Bmp), "a_b_c_003.bmp");
    assert_eq!(FileFormat::of_path(Path::new("x/Photo.JPEG")), Some(FileFormat::Jpeg));
    assert_eq!(FileFormat::of_path(Path::new("x/Photo.tga")), None);
    let stamp = local_stamp();
    assert_eq!(stamp.len(), "2026-10-14_093005".len());
    assert_eq!(&stamp[4..5], "-");
    assert_eq!(&stamp[10..11], "_");
}

#[test]
fn local_fields_are_the_zone_s_own() {
    use chrono::{FixedOffset, TimeZone};
    // the Unix epoch seen from Tokyo, then from New York (the day before)
    let tokyo = FixedOffset::east_opt(9 * 3600).unwrap().timestamp_opt(0, 0).unwrap();
    assert_eq!(civil(&tokyo), (1970, 1, 1, 9, 0, 0));
    let new_york = FixedOffset::west_opt(5 * 3600).unwrap().timestamp_opt(0, 0).unwrap();
    assert_eq!(civil(&new_york), (1969, 12, 31, 19, 0, 0));
    let leap = FixedOffset::east_opt(5 * 3600 + 45 * 60)
        .unwrap()
        .with_ymd_and_hms(2028, 2, 29, 23, 59, 58);
    assert_eq!(civil(&leap.unwrap()), (2028, 2, 29, 23, 59, 58));
}

#[test]
fn free_names_skip_the_taken_ones() {
    let dir = std::env::temp_dir().join(format!("aurora-photo-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let first = free_path(&dir, "Snapshot", None, FileFormat::Png);
    assert!(first.ends_with("Snapshot_001.png"));
    std::fs::write(&first, b"x").unwrap();
    assert!(free_path(&dir, "Snapshot", None, FileFormat::Png).ends_with("Snapshot_002.png"));
    // another format does not take the number
    assert!(free_path(&dir, "Snapshot", None, FileFormat::Jpeg).ends_with("Snapshot_001.jpg"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_as_never_replaces_a_file_the_system_did_not_ask_about() {
    use FileFormat::{Bmp, Jpeg, Png};
    let dir = std::env::temp_dir().join(format!("aurora-photo-save-as-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let chosen = |name: &str, format, only| {
        let (format, path) = chosen_path(dir.join(name), format, only);
        assert_eq!(path.parent(), Some(dir.as_path()));
        (format, path.file_name().unwrap().to_str().unwrap().to_owned())
    };
    let is = |format, name: &str| (format, name.to_owned());
    // nothing there yet: a cut-out photo is a PNG whatever was typed
    for typed in ["picture.bmp", "picture.jpeg", "picture.tga", "picture"] {
        assert_eq!(chosen(typed, Png, true), is(Png, "picture.png"), "{typed}");
    }
    std::fs::write(dir.join("picture.png"), b"x").unwrap();
    std::fs::write(dir.join("picture.jpg"), b"x").unwrap();
    // the file asked about: the user's yes replaces it
    assert_eq!(chosen("picture.png", Png, true), is(Png, "picture.png"));
    assert_eq!(chosen("picture.PNG", Png, true), is(Png, "picture.PNG"));
    // another name was asked about: the photo there stays
    for typed in ["picture.bmp", "picture.jpg", "picture.tga", "picture"] {
        assert_eq!(chosen(typed, Png, true), is(Png, "picture_001.png"), "{typed}");
    }
    std::fs::write(dir.join("picture_001.png"), b"x").unwrap();
    assert_eq!(chosen("picture.bmp", Png, true), is(Png, "picture_002.png"));
    // a 360° capture is a JPEG alone: the same rule
    assert_eq!(chosen("picture.jpeg", Jpeg, true), is(Jpeg, "picture.jpeg"));
    assert_eq!(chosen("picture.png", Jpeg, true), is(Jpeg, "picture_001.jpg"));
    // a photo with its background keeps the format typed, and takes the
    // settings' when the name says none
    assert_eq!(chosen("picture.bmp", Jpeg, false), is(Bmp, "picture.bmp"));
    assert_eq!(chosen("picture.jpg", Png, false), is(Jpeg, "picture.jpg"));
    assert_eq!(chosen("picture", Bmp, false), is(Bmp, "picture.bmp"));
    assert_eq!(chosen("picture", Jpeg, false), is(Jpeg, "picture_001.jpg"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_as_offers_what_the_photo_can_be() {
    for format in FileFormat::ALL {
        let s = Settings {
            format,
            ..Settings::default()
        };
        // a cut-out photo: the name proposed and the filter are PNG alone
        assert_eq!(s.format_for(true), FileFormat::Png);
        assert_eq!(s.format_for(false), format);
        assert!(FileFormat::save_as_extensions(false).contains(&format.extension()));
    }
    assert_eq!(FileFormat::save_as_extensions(true), ["png"]);
}

#[test]
fn saved_photos_read_back_in_every_format() {
    let dir = std::env::temp_dir().join(format!("aurora-photo-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (w, h) = (300u32, 170u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128, 255]);
        }
    }
    for format in FileFormat::ALL {
        let progress = AtomicU32::new(0);
        let path = dir.join(format!("p.{}", format.extension()));
        let saved = save::save(
            save::Job {
                width: w,
                height: h,
                rgba: rgba.clone(),
                format,
                jpeg_quality: 95,
                path: path.clone(),
                alpha: false,
            },
            &progress,
        )
        .unwrap();
        assert_eq!(saved.path, path);
        assert_eq!(progress.load(std::sync::atomic::Ordering::Relaxed), 10_000);
        assert!(!dir.join(format!("p.{}.part", format.extension())).exists());
        let back = image::open(&path).unwrap().to_rgb8();
        assert_eq!((back.width(), back.height()), (w, h));
        let px = back.get_pixel(200, 100);
        let tolerance = if format == FileFormat::Jpeg { 6 } else { 0 };
        assert!(
            px[0].abs_diff(200) <= tolerance && px[1].abs_diff(100) <= tolerance,
            "{format:?} {px:?}"
        );
        assert!(saved.thumb.0 <= save::THUMB_SIDE && saved.thumb.1 <= save::THUMB_SIDE);
        assert_eq!(saved.thumb.2.len(), (saved.thumb.0 * saved.thumb.1 * 4) as usize);
    }
    let recent = gallery::recent(&dir, 10);
    assert_eq!(recent.len(), 3);
    assert!(gallery::load_thumbnail(&recent[0]).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wrong_buffer_is_refused_without_a_file() {
    let dir = std::env::temp_dir().join(format!("aurora-photo-bad-{}", std::process::id()));
    let path = dir.join("bad.png");
    let r = save::save(
        save::Job {
            width: 10,
            height: 10,
            rgba: vec![0; 12],
            format: FileFormat::Png,
            jpeg_quality: 75,
            path: path.clone(),
            alpha: false,
        },
        &AtomicU32::new(0),
    );
    assert!(r.is_err());
    assert!(!path.exists());
}

#[test]
fn a_cut_out_photo_keeps_its_alpha_in_the_png_and_its_colour_when_reduced() {
    let dir = std::env::temp_dir().join(format!("aurora-photo-cutout-{}", std::process::id()));
    let path = dir.join("cutout.png");
    // left half a red subject, a half covered column, the rest empty
    let (w, h) = (4u32, 2u32);
    let mut rgba = Vec::new();
    for _ in 0..h {
        rgba.extend_from_slice(&[255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 128, 0, 0, 0, 0]);
    }
    save::save(
        save::Job {
            width: w,
            height: h,
            rgba: rgba.clone(),
            format: FileFormat::Png,
            jpeg_quality: 75,
            path: path.clone(),
            alpha: true,
        },
        &AtomicU32::new(0),
    )
    .unwrap();
    let back = image::open(&path).unwrap().to_rgba8();
    assert_eq!(back.get_pixel(2, 1).0, [255, 0, 0, 128]);
    assert_eq!(back.get_pixel(3, 0).0, [0, 0, 0, 0]);
    // halved: the empty pixels take nothing from the subject's colour
    let (_, _, half) = save::downscale(w, h, &rgba, 2);
    assert_eq!(&half[..4], &[255, 0, 0, 255]);
    assert_eq!(&half[4..8], &[255, 0, 0, 64]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn guides_draw_inside_the_frame() {
    for g in Guide::ALL {
        let lines = g.lines();
        assert!(!lines.is_empty());
        assert!(lines.iter().flatten().flatten().all(|v| (0.0..=1.0).contains(v)));
    }
    assert!(Guide::None.lines().is_empty());
}

#[test]
fn loaded_settings_are_brought_back_into_range() {
    let mut s = Settings {
        custom: [5, 100_000],
        jpeg_quality: 250,
        base_name: "  ".into(),
        ..Default::default()
    };
    s.sanitize();
    assert_eq!(s.custom, [MIN_SIDE, CUSTOM_MAX_SIDE]);
    // (both sides over: the total holds too)
    s.custom = [100_000, 100_000];
    s.sanitize();
    assert_eq!(s.custom, [11_520, 11_520]);
    assert_eq!(s.jpeg_quality, 100);
    assert_eq!(s.base_name, "Snapshot");
}

#[test]
fn inventory_photos_become_power_of_two_textures_like_firestorm() {
    use inventory::{TextureSize, capture_size, texture_size};
    let win = (1600, 900);
    // the square presets of panel_snapshot_inventory.xml
    assert_eq!(capture_size(Aspect::R1x1, TextureSize::S512, win), (512, 512));
    assert_eq!(texture_size((512, 512)), (512, 512));
    assert_eq!(texture_size(capture_size(Aspect::R1x1, TextureSize::S2048, win)), (2048, 2048));
    // other proportions: each side biased down unless over 1.75 times the
    // lower power of two (LLImageRaw::biasedDimToPowerOfTwo)
    assert_eq!(capture_size(Aspect::R16x9, TextureSize::S1024, win), (1024, 576));
    assert_eq!(texture_size((1024, 576)), (1024, 512));
    assert_eq!(texture_size((1600, 900)), (1024, 1024));
    // "Current Window": its size, never over 2048
    assert_eq!(capture_size(Aspect::Window, TextureSize::Window, win), (1600, 900));
    assert_eq!(capture_size(Aspect::Window, TextureSize::Window, (3840, 2160)), (2048, 1152));
    assert_eq!(texture_size((2048, 1152)), (2048, 1024));
}

#[test]
fn reel_photos_reach_the_inventory_at_their_own_size() {
    use inventory::{reel_side, texture_size};
    let texture = |photo: (u32, u32)| {
        let (w, h, _) = save::downscale(photo.0, photo.1, &vec![0; (photo.0 * photo.1 * 4) as usize], reel_side(photo));
        texture_size((w, h))
    };
    assert_eq!(texture((1920, 1080)), (2048, 1024));
    assert_eq!(texture((3840, 2160)), (2048, 1024));
    assert_eq!(texture((1080, 1920)), (1024, 2048));
    // a small photo is not made larger than its power of two
    assert_eq!(texture((512, 288)), (512, 256));
}

#[test]
fn inventory_photos_are_named_after_the_place() {
    use inventory::{item_description, item_name, location};
    let place = location("Place", "Region", glam::Vec3::new(128.4, 64.6, 25.0), "General");
    assert_eq!(place, "Place, Region (128, 65, 25) - General");
    assert_eq!(location(" ", "Region", glam::Vec3::ZERO, ""), "Region (0, 0, 0)");
    assert_eq!(item_name(&place), "Snapshot : Place, Region (128, 65, 25) - General");
    assert_eq!(
        item_description("Resident", &place),
        "Taken by Resident at Place, Region (128, 65, 25) - General"
    );
    // the server's limits, cut on a character
    let long = location(&"é".repeat(80), "Region", glam::Vec3::ZERO, "");
    assert!(item_name(&long).len() <= 63);
    assert!(item_description("Resident", &long).len() <= 127);
    assert!(item_name(&long).is_char_boundary(item_name(&long).len()));
}

#[test]
fn inventory_photos_encode_to_a_texture_of_their_size() {
    let (w, h) = (300u32, 170u32);
    let rgba: Vec<u8> = (0..w * h)
        .flat_map(|i| [if i / w < h / 2 { 220 } else { 30 }, if i % w < w / 2 { 40 } else { 200 }, 90, 255])
        .collect();
    let texture = inventory::texture_size((w, h));
    assert_eq!(texture, (256, 128));
    let data = inventory::encode(w, h, &rgba, texture).expect("encode");
    let info = aurora_assets::j2k_info(&data).expect("J2K");
    assert_eq!((info.width, info.height), texture);
    let decoded = aurora_assets::decode_j2k(&data, 0).expect("decoded photo");
    for (x, y, expected) in [
        (16, 16, [220, 40, 90]),
        (240, 16, [220, 200, 90]),
        (16, 112, [30, 40, 90]),
        (240, 112, [30, 200, 90]),
    ] {
        let offset = (y * texture.0 as usize + x) * 3;
        for (actual, expected) in decoded.data[offset..offset + 3].iter().zip(expected) {
            assert!(actual.abs_diff(expected) <= 15, "photo orientation at ({x}, {y})");
        }
    }
    assert!(inventory::encode(w, h, &rgba[..10], texture).is_err());
}

#[test]
fn profile_posts_escape_their_caption_like_lluri() {
    assert_eq!(profile::escape("Coucher de soleil é&=?"), "Coucher%20de%20soleil%20%C3%A9%26%3D%3F");
    assert_eq!(profile::escape("a-b_c.d~e"), "a-b_c.d~e");
    // getProfileURL(""): lowercase, ends with a slash
    assert_eq!(
        profile::profile_url("https://My.SecondLife.com").as_deref(),
        Some("https://my.secondlife.com/")
    );
    assert_eq!(profile::profile_url("  "), None);
    assert_eq!(
        profile::grid_web_profile(&crate::settings::GridChoice::SecondLife, "").as_deref(),
        Some("https://my.secondlife.com/")
    );
    assert_eq!(profile::grid_web_profile(&crate::settings::GridChoice::Custom, ""), None);
    let custom = |url| profile::grid_web_profile(&crate::settings::GridChoice::Custom, url);
    assert_eq!(
        custom("https://grid.example/profiles/").as_deref(),
        Some("https://grid.example/profiles/")
    );
    assert_eq!(custom("file://computer/folder/"), None);
    assert_eq!(custom("//computer/folder/"), None);
}

#[test]
fn profile_photos_take_firestorms_sizes() {
    use profile::{ProfileSize, capture_size};
    assert_eq!(capture_size(Aspect::R4x3, ProfileSize::S640, (1600, 900)), (640, 480));
    assert_eq!(capture_size(Aspect::R4x3, ProfileSize::S1024, (1600, 900)), (1024, 768));
    assert_eq!(capture_size(Aspect::Window, ProfileSize::S800, (1600, 900)), (800, 450));
    assert_eq!(capture_size(Aspect::Window, ProfileSize::Window, (1600, 900)), (1600, 900));
}

#[test]
fn the_profile_form_keeps_firestorms_fields_and_order() {
    let data = serde_json::json!({"key": "k", "AWSAccessKeyId": "id", "acl": "public-read", "Content-Type": "image/png",
        "policy": "p", "signature": "s", "success_action_redirect": "https://x/done"});
    let body = profile::form(&data, b"PNGDATA");
    let text = String::from_utf8_lossy(&body);
    let names: Vec<&str> = text.split("; name=\"").skip(1).filter_map(|s| s.split('"').next()).collect();
    assert_eq!(names, profile::demo::FIELDS);
    // buildPostData's boundary
    let delimiter = format!("--{}", "----------------------------0123abcdefab");
    assert!(text.starts_with(&format!("{delimiter}\r\n")));
    assert!(text.contains("filename=\"snapshot.png\"\r\nContent-Type: image/png\r\n\r\nPNGDATA\r\n"));
    assert!(text.ends_with(&format!("\r\n{delimiter}--\r\n")));
}

/// The whole post against the demo's web profile: the session cookie for
/// the OpenID cookie, the configuration with the caption, the form and its
/// 303, as LLWebProfile::uploadImageCoro.
#[test]
fn a_photo_is_posted_to_the_web_profile() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    let server = profile::demo::start(false).expect("demo profile");
    let web = profile::Web {
        profile: server.url.clone(),
        openid: profile::demo::OPENID.into(),
        openid_host: profile::demo::SIGN_IN_HOST.into(),
        user_agent: "test".into(),
    };
    let rgba: Vec<u8> = (0..64 * 48).flat_map(|i| [(i % 256) as u8, 40, 90, 255]).collect();
    let png = profile::encode_png(64, 48, &rgba).expect("PNG");
    assert!(profile::encode_png(64, 48, &rgba[..8]).is_err());
    rt.block_on(async {
        let auth = profile::auth_cookie(&web).await.expect("auth cookie");
        assert_eq!(auth, "_my_session=demo-auth");
        profile::post(&web, &auth, png.clone(), "Sunset & sea", true).await.expect("posted");
        // without the OpenID cookie the profile gives no session
        let stranger = profile::Web {
            openid: "other=1".into(),
            ..web.clone()
        };
        assert_eq!(profile::auth_cookie(&stranger).await, Err(profile::Error::NoCookie));
        // the OpenID cookie kept from the sign-in's host: no session either
        // (what failed on the grid, #5142)
        let profile_only = profile::Web {
            openid_host: "sign-in.invalid".into(),
            ..web.clone()
        };
        assert_eq!(profile::auth_cookie(&profile_only).await, Err(profile::Error::NoCookie));
    });
    let posts = server.posts.lock();
    let post = posts.last().expect("a post");
    assert_eq!(post.caption, "Sunset & sea");
    assert!(post.add_location && post.finished);
    assert_eq!(post.fields, profile::demo::FIELDS);
    assert_eq!(post.png, png);
    // both cookies, like buildDefaultHeaders + the auth cookie
    assert!(post.cookies.iter().any(|c| c.contains(profile::demo::OPENID)));
    assert!(post.cookies.iter().any(|c| c.contains("_my_session=demo-auth")));
}

/// The OpenID cookie and the Referer go to the profile's host and the
/// sign-in's (the Second Life viewer's libcurl keeps them across hosts),
/// never to a third host, and never over plain HTTP but on this computer.
#[test]
fn the_openid_cookie_stays_on_the_grids_sites() {
    let web = profile::Web {
        profile: "https://my.secondlife.com/".into(),
        openid: "session=1".into(),
        openid_host: "id.secondlife.com".into(),
        user_agent: "test".into(),
    };
    let trusted = |web: &profile::Web, url: &str| web.trusted_step(&reqwest::Url::parse(url).expect("url"));
    assert!(trusted(&web, "https://my.secondlife.com/"));
    assert!(trusted(&web, "https://ID.secondlife.com/openid/checklogin"));
    assert!(!trusted(&web, "https://example.com/"));
    assert!(!trusted(&web, "https://secondlife.com.example.com/"));
    assert!(!trusted(&web, "http://id.secondlife.com/openid/checklogin"));
    assert!(!trusted(&web, "http://my.secondlife.com/"));
    // a custom grid over plain HTTP: the cookie stays home
    let custom = profile::Web {
        profile: "http://profile.grid.example/".into(),
        openid_host: "id.grid.example".into(),
        ..web.clone()
    };
    assert!(!trusted(&custom, "http://profile.grid.example/"));
    assert!(!trusted(&custom, "http://id.grid.example/openid"));
    assert!(trusted(&custom, "https://id.grid.example/openid"));
    // the demo's web profile, on this computer, is plain HTTP
    let demo = profile::Web {
        profile: "http://127.0.0.1:1/".into(),
        openid_host: "localhost".into(),
        ..web.clone()
    };
    assert!(trusted(&demo, "http://localhost:1/openid/check"));
    assert!(trusted(&demo, "http://127.0.0.1:1/"));
    assert!(!trusted(&demo, "http://example.com/"));
    let ipv6 = profile::Web {
        profile: "http://[::1]:1/".into(),
        ..demo.clone()
    };
    assert!(trusted(&ipv6, "http://[::1]:1/"));
}

#[test]
fn a_refused_configuration_stops_the_post() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    let server = profile::demo::start(true).expect("demo profile");
    let web = profile::Web {
        profile: server.url.clone(),
        openid: profile::demo::OPENID.into(),
        openid_host: profile::demo::SIGN_IN_HOST.into(),
        user_agent: "test".into(),
    };
    let result = rt.block_on(profile::post(&web, "_my_session=demo-auth", vec![1, 2, 3], "", false));
    assert_eq!(result, Err(profile::Error::Config(500)));
}

#[test]
fn a_photo_pass_stays_within_the_gpus_time() {
    let window = (1226, 2055);
    // no measure: 4K at most, never less than the window
    let mut cost = GpuCost::default();
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), UNTIMED_PASS_PIXELS);
    // 50 ms for 2.5 Mpx (20 ns a pixel): 25 Mpx in the 500 ms of a pass
    cost.note(Some(50.0), 2_500_000);
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), 25_000_000);
    // an 8K photo is split, a 4K one is not
    let max = cost.pass_pixels(window, PASS_GPU_MS);
    assert!(plan((7680, 4320), 16384, max, TILE_GUARD).len() > 1);
    assert_eq!(plan((3840, 2160), 16384, max, TILE_GUARD).len(), 1);
    // a fast GPU (1 ns a pixel) draws 8K in one pass
    let mut fast = GpuCost::default();
    fast.note(Some(8.0), 8_000_000);
    assert_eq!(
        plan((7680, 4320), 16384, fast.pass_pixels(window, PASS_GPU_MS), TILE_GUARD).len(),
        1
    );
    // never fewer pixels than the window's frame, however slow
    let mut slow = GpuCost::default();
    slow.note(Some(10_000.0), 2_500_000);
    assert_eq!(slow.pass_pixels(window, PASS_GPU_MS), 1226 * 2055);
}

#[test]
fn the_cost_of_a_pixel_keeps_the_slowest_recent_frame() {
    let mut cost = GpuCost::default();
    cost.note(Some(40.0), 2_000_000);
    // a faster frame lowers it a little only
    cost.note(Some(10.0), 2_000_000);
    assert_eq!(
        cost.pass_pixels((1, 1), PASS_GPU_MS),
        (500e6 / f64::from(20.0f32 * COST_DECAY)) as u64
    );
    // a slower one raises it at once
    cost.note(Some(80.0), 2_000_000);
    assert_eq!(cost.pass_pixels((1, 1), PASS_GPU_MS), 12_500_000);
    // no time, no time, or a frame too small to tell (the preview's):
    // nothing changes
    let before = cost;
    cost.note(None, 2_000_000);
    cost.note(Some(0.0), 2_000_000);
    cost.note(Some(f32::NAN), 2_000_000);
    cost.note(Some(500.0), 720 * 405);
    assert_eq!(cost, before);
    // it falls back after a hitch: half in about 70 frames
    for _ in 0..70 {
        cost.note(Some(1.0), 2_000_000);
    }
    assert!(cost.pass_pixels((1, 1), PASS_GPU_MS) > 24_000_000);
}

#[test]
fn a_blank_pass_splits_the_next_ones() {
    let window = (1226, 2055);
    let mut cost = GpuCost::default();
    cost.note(Some(1.0), 8_000_000);
    // 7040 x 3960 came back blank: a quarter of it at most from now on
    assert!(cost.failed(7040 * 3960, window));
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), 7040 * 3960 / 4);
    // a larger failure does not raise it again
    assert!(cost.failed(7680 * 4320, window));
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), 7040 * 3960 / 4);
    assert!(plan((7040, 3960), 16384, cost.pass_pixels(window, PASS_GPU_MS), TILE_GUARD).len() >= 4);
    // down to the window's frame, then it cannot be split any more
    assert!(cost.failed(4_000_000, window));
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), 1226 * 2055);
    assert!(!cost.failed(1226 * 2055, window));
    // the next photo starts from the measure alone
    cost.new_photo();
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), 4_000_000_000);
}

#[test]
fn a_photo_with_the_interface_takes_longer_passes() {
    let window = (1920, 1080);
    let mut cost = GpuCost::default();
    // 20 ns a pixel: 25 Mpx a pass, 75 Mpx with the interface or the HUDs
    cost.note(Some(50.0), 2_500_000);
    assert_eq!(cost.pass_pixels(window, OVERLAY_PASS_GPU_MS), 75_000_000);
    assert_eq!(
        plan((7680, 4320), 16384, cost.pass_pixels(window, OVERLAY_PASS_GPU_MS), TILE_GUARD).len(),
        1
    );
    // unmeasured: the slowest GPU's 4K either way
    let untimed = GpuCost::default();
    assert_eq!(untimed.pass_pixels(window, OVERLAY_PASS_GPU_MS), UNTIMED_PASS_PIXELS);
}

#[test]
fn a_pass_the_driver_ended_reads_back_blank() {
    // black, opaque (the render target's clear) or not
    assert!(blank(&[0, 0, 0, 255, 0, 0, 0, 255]));
    assert!(blank(&[0; 16]));
    // one pixel of light is a photo
    assert!(!blank(&[0, 0, 0, 255, 0, 0, 1, 255]));
}

#[test]
fn a_photo_waits_while_the_drawing_is_paused_then_starts_over_once_the_textures_are_back() {
    let t0 = std::time::Instant::now();
    let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
    let mut w = PausedWait::default();
    // drawn as usual while the scene is
    assert_eq!(w.next(at(0), false, 40, 1), PausedPart::Draw);
    // paused: the parts drawn are given up once, then nothing is asked
    assert_eq!(w.next(at(16), true, 0, 1), PausedPart::StartOver);
    assert_eq!(w.next(at(33), true, 0, 2), PausedPart::Wait);
    // back in front: the count of the last pass is stale (no texture
    // wanted finer yet), the next one is waited for
    assert_eq!(w.next(at(50), false, 0, 2), PausedPart::Wait);
    assert_eq!(w.next(at(66), false, 120, 3), PausedPart::Wait);
    // paused again before they loaded: no new start over, the wait goes on
    assert_eq!(w.next(at(80), true, 120, 3), PausedPart::Wait);
    assert_eq!(w.next(at(100), false, 120, 3), PausedPart::Wait);
    assert_eq!(w.next(at(500), false, 0, 4), PausedPart::Draw, "loaded");
    assert_eq!(w.next(at(516), false, 0, 4), PausedPart::Draw);
    // paused again: given up again
    assert_eq!(w.next(at(600), true, 0, 4), PausedPart::StartOver);
    // textures that never finish loading: drawn after the photo quality's wait
    assert_eq!(w.next(at(700), false, 5, 5), PausedPart::Wait);
    assert_eq!(
        w.next(at(700) + quality::DETAIL_WAIT - std::time::Duration::from_millis(1), false, 5, 9),
        PausedPart::Wait
    );
    assert_eq!(w.next(at(700) + quality::DETAIL_WAIT, false, 5, 9), PausedPart::Draw);
}

#[test]
fn a_refused_pass_splits_below_the_window() {
    // a 4K window
    let window = (3840, 2126);
    let mut cost = GpuCost::default();
    let before = cost.pass_pixels(window, PASS_GPU_MS);
    assert!(before >= 3840 * 2126);
    // a 2688 x 2304 part refused: a quarter of it, under the window's frame
    assert!(cost.refused(2688 * 2304));
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), 2688 * 2304 / 4);
    // down to the floor, then given up
    assert!(cost.refused(2688 * 2304 / 4));
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), MIN_REFUSED_PIXELS);
    assert!(!cost.refused(MIN_REFUSED_PIXELS));
    // a new photo is planned without it
    cost.new_photo();
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), before);
}

#[test]
fn a_blank_pass_still_stops_at_the_window() {
    let window = (1920, 1080);
    let mut cost = GpuCost::default();
    assert!(!cost.failed(1920 * 1080, window));
    assert!(cost.failed(3840 * 2160, window));
    assert_eq!(cost.pass_pixels(window, PASS_GPU_MS), 1920 * 1080);
}

#[test]
fn a_pass_without_a_frame_is_drawn_again_unless_it_holds_overlays() {
    let black = [0, 0, 0, 255, 0, 0, 0, 255];
    let drawn = [0, 0, 0, 255, 9, 0, 0, 255];
    assert!(draw_again(None, false, false));
    assert!(draw_again(None, true, false));
    assert!(!draw_again(None, false, true));
    assert!(draw_again(Some(&black), false, false));
    assert!(!draw_again(Some(&black), true, false));
    assert!(!draw_again(Some(&drawn), false, false));
}
