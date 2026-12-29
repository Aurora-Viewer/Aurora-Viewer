//! The settings that make room in the video memory for ray tracing, named in
//! the notice that it is paused (`RenderStats::ray_tracing_aside`, #7166).
//!
//! Ray tracing's targets, and the world's, have the size the world is drawn
//! at; the textures hold what is left. Turning a traced effect off frees less
//! and takes away what the user wants to keep.

use crate::settings::Settings;
use aurora_i18n::tr;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomSetting {
    /// 3D render scale.
    RenderScale,
    /// The mode of FSR's setting, under the name Preferences gives it.
    DlssMode,
    FsrMode,
    TextureMemory,
}

/// The least the textures' slider goes down to, in MB.
pub const TEXTURES_LEAST_MB: u32 = 256;

impl RoomSetting {
    /// Its row in Preferences › Graphics.
    pub fn name(self) -> &'static str {
        match self {
            RoomSetting::RenderScale => tr!("ui-options-render-scale"),
            RoomSetting::DlssMode => tr!("ui-options-dlss-quality"),
            RoomSetting::FsrMode => tr!("ui-options-fsr-quality"),
            RoomSetting::TextureMemory => tr!("ui-options-texture-memory"),
        }
    }

    /// This one as Preferences names it now: the upscaler may have changed
    /// since the notice named its mode, and no row has the other name.
    pub fn shown(self, dlss: bool) -> Self {
        match self {
            RoomSetting::DlssMode | RoomSetting::FsrMode if dlss => RoomSetting::DlssMode,
            RoomSetting::DlssMode | RoomSetting::FsrMode => RoomSetting::FsrMode,
            RoomSetting::RenderScale | RoomSetting::TextureMemory => self,
        }
    }

    /// The one that sizes the world, if the user can move it now and it can
    /// go lower. `dlss`: Preferences names FSR's mode as DLSS's.
    fn world_size(s: &Settings, dlss: bool) -> Option<Self> {
        if s.antialiasing == 7 {
            (s.fsr_quality < 4).then_some(if dlss { RoomSetting::DlssMode } else { RoomSetting::FsrMode })
        } else {
            (!s.render_scale_auto && s.render_scale_percent > 50).then_some(RoomSetting::RenderScale)
        }
    }

    /// Whether lowering the textures' memory frees any: its slider shows,
    /// can go lower, and they hold more than its least (`held`, in bytes).
    fn textures(s: &Settings, held: u64) -> bool {
        !s.texture_budget_auto && s.texture_budget_mb > TEXTURES_LEAST_MB && held > u64::from(TEXTURES_LEAST_MB) << 20
    }

    /// What the notice says makes room: other programs closed first (a game
    /// beside the viewer is often what fills the card), then what can be
    /// lowered. With the first setting it names, which its button opens; none
    /// when there is nothing to lower.
    pub fn hint(s: &Settings, dlss: bool, held: u64) -> (String, Option<Self>) {
        let textures = RoomSetting::TextureMemory;
        let other = Self::textures(s, held).then(|| textures.name());
        let Some(first) = Self::world_size(s, dlss) else {
            return match other {
                Some(name) => (tr!("ray-tracing-aside-lower", setting = name), Some(textures)),
                None => (tr!("ray-tracing-aside-close").to_owned(), None),
            };
        };
        let name = first.name();
        let text = match (first, other) {
            (RoomSetting::RenderScale | RoomSetting::TextureMemory, None) => tr!("ray-tracing-aside-lower", setting = name),
            (RoomSetting::RenderScale | RoomSetting::TextureMemory, Some(other)) => {
                tr!("ray-tracing-aside-lower-either", setting = name, other = other)
            }
            (RoomSetting::DlssMode | RoomSetting::FsrMode, None) => tr!("ray-tracing-aside-mode", mode = name),
            (RoomSetting::DlssMode | RoomSetting::FsrMode, Some(other)) => {
                tr!("ray-tracing-aside-mode-or", mode = name, other = other)
            }
        };
        (text, Some(first))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD: u64 = 2 << 30;

    fn hint(s: &Settings, dlss: bool, held: u64) -> (String, Option<RoomSetting>) {
        RoomSetting::hint(s, dlss, held)
    }

    fn settings(antialiasing: u8, textures: bool) -> Settings {
        Settings {
            antialiasing,
            render_scale_auto: false,
            render_scale_percent: 100,
            fsr_quality: 1,
            texture_budget_auto: !textures,
            texture_budget_mb: 4096,
            ..Default::default()
        }
    }

    #[test]
    fn the_notice_names_only_what_can_be_lowered_now() {
        use RoomSetting::*;
        let first = |s: &Settings, dlss| hint(s, dlss, HELD).1;
        for textures in [false, true] {
            let rest = textures.then_some(TextureMemory);
            let mut s = settings(1, textures);
            assert_eq!(first(&s, false), Some(RenderScale));
            s.render_scale_percent = 50;
            assert_eq!(first(&s, false), rest, "at its lowest");
            s.render_scale_percent = 100;
            s.render_scale_auto = true;
            assert_eq!(first(&s, false), rest, "greyed by Match the display");
            let mut s = settings(7, textures);
            // (the scale is greyed then, whatever it says)
            s.render_scale_percent = 100;
            assert_eq!((first(&s, true), first(&s, false)), (Some(DlssMode), Some(FsrMode)));
            s.fsr_quality = 4;
            assert_eq!((first(&s, true), first(&s, false)), (rest, rest), "Ultra performance");
        }
    }

    #[test]
    fn the_textures_are_named_only_where_their_slider_frees_some() {
        let named = |s: &Settings, held| hint(s, false, held).0.contains(RoomSetting::TextureMemory.name());
        let mut s = settings(1, true);
        assert!(named(&s, HELD));
        assert!(!named(&s, 200 << 20), "they hold less than its least");
        s.texture_budget_mb = TEXTURES_LEAST_MB;
        assert!(!named(&s, HELD), "at its lowest");
        assert!(!named(&settings(1, false), HELD), "automatic: no slider");
    }

    #[test]
    fn other_programs_are_named_also_when_nothing_can_be_lowered() {
        let mut s = settings(1, false);
        s.render_scale_auto = true;
        assert_eq!(hint(&s, false, HELD), (tr!("ray-tracing-aside-close").to_owned(), None));
    }

    #[test]
    fn every_hint_names_its_settings_in_every_complete_language() {
        // (each message with what it names, the notice's own around it)
        for language in ["en", "fr", "ja"] {
            use aurora_i18n::tr_in;
            let lower = tr_in!(language, "ray-tracing-aside-lower", setting = "AAA");
            let either = tr_in!(language, "ray-tracing-aside-lower-either", setting = "AAA", other = "BBB");
            let mode = tr_in!(language, "ray-tracing-aside-mode", mode = "AAA");
            let or = tr_in!(language, "ray-tracing-aside-mode-or", mode = "AAA", other = "BBB");
            let close = tr_in!(language, "ray-tracing-aside-close").to_owned();
            // (each says to close other programs first, in the same words)
            let programs: String = close.chars().take(close.chars().count() * 3 / 4).collect();
            for text in [&lower, &either, &mode, &or] {
                assert!(text.contains("AAA") && text.starts_with(&programs), "{language}: {text}");
            }
            for text in [&close, &lower, &either, &mode, &or] {
                assert!(
                    tr_in!(language, "ray-tracing-aside-hint", hint = text.as_str()).contains(text.as_str()),
                    "{language}"
                );
            }
            assert!(either.contains("BBB") && or.contains("BBB"), "{language}");
        }
    }
}
