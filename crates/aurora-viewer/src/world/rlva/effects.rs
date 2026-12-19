// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llrender/llimagegl.cpp, llrender/llimagegl.h, newview/llvoavatar.cpp,
//   newview/llvoavatar.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/app_settings/shaders/class1/deferred/rlvF.glsl
//     Copyright (c) 2018-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/llvisualeffect.cpp, newview/rlveffects.cpp
//     Copyright (c) 2021, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhelper.cpp
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Session-local visual modifiers, port of RlvOverlayEffect/RlvSphereEffect
//! (indra/newview/rlveffects.cpp, originally LGPL 2.1, Kitty Barnett).
use super::{Command, Param};
use std::collections::BTreeMap;
use std::time::Instant;
use uuid::Uuid;

#[derive(Clone)]
struct Tween<const N: usize> {
    from: [f32; N],
    to: [f32; N],
    start: Instant,
    duration: f32,
}

impl<const N: usize> Tween<N> {
    fn new(value: [f32; N]) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
            duration: 0.0,
        }
    }
    fn get(&self, now: Instant) -> [f32; N] {
        let t = if self.duration > 0.0 {
            (now.saturating_duration_since(self.start).as_secs_f32() / self.duration).min(1.0)
        } else {
            1.0
        };
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * t)
    }
    fn set(&mut self, value: [f32; N], duration: f32, now: Instant) {
        self.from = self.get(now);
        self.to = value;
        self.start = now;
        self.duration = duration.max(0.0);
    }
}

pub struct Overlay {
    pub texture: Uuid,
    alpha: Tween<1>,
    tint: Tween<3>,
}

pub struct OverlayFrame {
    pub texture: Uuid,
    pub color: [f32; 4],
    pub blocks_touch: bool,
}

/// Same two-pixel alpha mask and >32 threshold as LLImageGL::updatePickMask.
pub struct AlphaMask {
    width: usize,
    height: usize,
    bits: Vec<u8>,
}

impl AlphaMask {
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || rgba.len() != w.checked_mul(h)?.checked_mul(4)? {
            return None;
        }
        let (width, height) = (w.div_ceil(2), h.div_ceil(2));
        let mut bits = vec![0; (width * height).div_ceil(8)];
        for y in 0..height {
            for x in 0..width {
                if rgba[(y * 2 * w + x * 2) * 4 + 3] > 32 {
                    let i = y * width + x;
                    bits[i / 8] |= 1 << (i % 8);
                }
            }
        }
        Some(Self { width, height, bits })
    }

    pub fn hit(&self, u: f32, v: f32) -> bool {
        if !u.is_finite() || !v.is_finite() {
            return true;
        }
        let x = (u.clamp(0.0, 0.999999) * self.width as f32) as usize;
        let y = (v.clamp(0.0, 0.999999) * self.height as f32) as usize;
        let i = y * self.width + x;
        self.bits[i / 8] & (1 << (i % 8)) != 0
    }
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            texture: Uuid::nil(),
            alpha: Tween::new([1.0]),
            tint: Tween::new([1.0; 3]),
        }
    }
}

impl Overlay {
    pub fn color(&self, now: Instant) -> [f32; 4] {
        let [r, g, b] = self.tint.get(now);
        [r, g, b, self.alpha.get(now)[0].clamp(0.0, 1.0)]
    }
}

pub struct Sphere {
    pub mode: u32,
    pub origin: u32,
    pub extend: u32,
    params: Tween<4>,
    distance: [Tween<1>; 2],
    value: [Tween<1>; 2],
    duration: f32,
}

impl Default for Sphere {
    fn default() -> Self {
        Self {
            mode: 0,
            origin: 0,
            extend: 1,
            params: Tween::new([0.0; 4]),
            distance: [Tween::new([0.0]), Tween::new([0.0])],
            value: [Tween::new([1.0]), Tween::new([1.0])],
            duration: 0.0,
        }
    }
}

impl Sphere {
    pub fn sample(&self, now: Instant) -> ([f32; 4], [f32; 4]) {
        let min = self.distance[0].get(now)[0];
        let max = self.distance[1].get(now)[0].max(min);
        (
            self.params.get(now),
            [self.value[0].get(now)[0], min, self.value[1].get(now)[0], max],
        )
    }
}

#[derive(Default)]
pub struct Visuals {
    pub overlays: BTreeMap<Uuid, Overlay>,
    pub spheres: BTreeMap<Uuid, Sphere>,
    /// Order of activation is independent of UUID sort order.
    pub overlay_order: Vec<Uuid>,
    pub sphere_order: Vec<Uuid>,
}

/// RlvBehaviourModifier::convertOptionValue (rlvhelper.cpp) for a float
/// modifier: `std::stof`. A value that is not finite is refused: the Legacy
/// Viewer passes it to its shader.
fn scalar(text: &str) -> Option<f32> {
    super::numeric::finite(super::numeric::stof(text))
}

/// The same for LLVector3 and LLVector4 modifiers: `sscanf("%f/%f/...")`.
fn vector<const N: usize>(text: &str) -> Option<[f32; N]> {
    super::numeric::scan_floats::<N>(text).filter(|v| v.iter().all(|v| v.is_finite()))
}

/// RlvBehaviourInfo::processModifier (rlvhelper.cpp): a modifier given no
/// option calls its handler with none, which puts the default back.
fn or_default<const N: usize>(option: &str, default: [f32; N], parse: impl Fn(&str) -> Option<[f32; N]>) -> Option<[f32; N]> {
    if option.is_empty() { Some(default) } else { parse(option) }
}

fn format_values(values: &[f32]) -> String {
    values.iter().map(|v| format!("{v:.6}")).collect::<Vec<_>>().join("/")
}

#[derive(Clone, Copy)]
pub(super) enum Alpha {
    Reset,
    Value(f32),
}

impl Alpha {
    pub(super) fn parse(option: &str) -> Option<Self> {
        if option.is_empty() {
            Some(Self::Reset)
        } else {
            scalar(option).map(Self::Value)
        }
    }
}

impl Overlay {
    fn set_alpha(&mut self, value: Alpha, now: Instant) {
        let alpha = match value {
            Alpha::Reset => 1.0,
            Alpha::Value(x) => x,
        };
        self.alpha.set([alpha], 0.0, now);
    }
}

impl Visuals {
    pub(super) fn tween(&mut self, source: Uuid, option: &str, now: Instant) -> Result<(), &'static str> {
        let overlay = self.overlays.get_mut(&source).ok_or("base behaviour not held")?;
        let mut parts = option.split(';');
        let (Some(alpha), Some(tint), Some(duration), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            return Err("invalid option");
        };
        let duration = scalar(duration).ok_or("invalid option")?;
        let alpha = scalar(alpha);
        let tint = vector(tint);
        if alpha.is_none() && tint.is_none() {
            return Err("invalid option");
        }
        if let Some(value) = alpha {
            overlay.alpha.set([value], duration, now);
        }
        if let Some(value) = tint {
            overlay.tint.set(value, duration, now);
        }
        Ok(())
    }

    pub(super) fn set_alpha(&mut self, source: Uuid, value: Alpha, now: Instant) {
        if let Some(overlay) = self.overlays.get_mut(&source) {
            overlay.set_alpha(value, now);
        }
    }

    pub fn forget(&mut self, source: Uuid) {
        self.overlays.remove(&source);
        self.spheres.remove(&source);
        self.overlay_order.retain(|id| *id != source);
        self.sphere_order.retain(|id| *id != source);
    }

    pub fn activate(&mut self, source: Uuid, name: &str, active: bool) {
        let order = match name {
            "setoverlay" => &mut self.overlay_order,
            "setsphere" => &mut self.sphere_order,
            _ => return,
        };
        if !active {
            order.retain(|id| *id != source);
            if name == "setoverlay" {
                self.overlays.remove(&source);
            } else {
                self.spheres.remove(&source);
            }
        } else if !order.contains(&source) {
            order.push(source);
            if name == "setoverlay" {
                self.overlays.entry(source).or_default();
            } else {
                self.spheres.entry(source).or_default();
            }
        }
    }

    /// Local modifiers require an existing issuing object. Values and tween
    /// targets are per issuer; no script can mutate a different object's effect.
    pub fn command(&mut self, source: Uuid, c: &Command, now: Instant) -> Option<String> {
        let query = matches!(c.param, Param::Reply(_));
        if !query && c.param != Param::Force {
            return None;
        }
        if c.behaviour == "setoverlay_tween" {
            if query || !self.overlay_order.contains(&source) {
                return None;
            }
            let _ = self.tween(source, &c.option, now);
            return None;
        }
        // RlvBehaviourInfo::processModifier (rlvhelper.cpp): there is
        // something to modify only while the object holds @setoverlay /
        // @setsphere, which is while its effect exists (`activate`).
        if let Some(modifier) = c.behaviour.strip_prefix("setoverlay_") {
            let effect = self.overlays.get_mut(&source)?;
            match modifier {
                // no option: the handler's default (onTextureChanged clears
                // the image, c_DefaultAlpha, c_DefaultColor; rlveffects.cpp)
                "texture" => {
                    if query {
                        return Some(effect.texture.to_string());
                    }
                    // A key modifier: LLUUID::parseUUID; an empty option is the default.
                    if c.option.is_empty() {
                        effect.texture = Uuid::nil();
                    } else if let Some(texture) = super::numeric::parse_uuid(&c.option) {
                        effect.texture = texture;
                    }
                }
                "alpha" => {
                    if query {
                        return Some(format_values(&effect.alpha.to));
                    }
                    if let Some(value) = Alpha::parse(&c.option) {
                        effect.set_alpha(value, now);
                    }
                }
                "tint" => {
                    if query {
                        return Some(format_values(&effect.tint.to));
                    }
                    if let Some(value) = or_default(&c.option, [1.0; 3], vector) {
                        effect.tint.set(value, 0.0, now);
                    }
                }
                _ => {}
            }
            return None;
        }
        let modifier = c.behaviour.strip_prefix("setsphere_")?;
        let effect = self.spheres.get_mut(&source)?;
        // no option: the handler's default (c_SphereDefault*, rlveffects.cpp)
        match modifier {
            "mode" | "origin" | "distextend" => {
                let (value, max, default) = match modifier {
                    "mode" => (&mut effect.mode, 4, 0),
                    "origin" => (&mut effect.origin, 1, 0),
                    _ => (&mut effect.extend, 3, 1),
                };
                if query {
                    return Some(value.to_string());
                }
                // An int modifier: `std::stoi`. The Legacy Viewer casts any
                // value to its mode enum; one outside the modes is refused.
                // An empty option is the default.
                if c.option.is_empty() {
                    *value = default;
                } else if let Some(new) = super::numeric::stoi(&c.option).and_then(|v| u32::try_from(v).ok())
                    && new <= max
                {
                    *value = new;
                }
            }
            "color" | "param" => {
                if query {
                    return Some(format_values(&effect.params.to[..if modifier == "color" { 3 } else { 4 }]));
                }
                // onColorChanged: LLVector4(color, 1.0f); the default
                // (c_SphereDefaultColor) is all zero
                let value = if modifier == "color" {
                    or_default(&c.option, [0.0; 4], |o| vector::<3>(o).map(|[r, g, b]| [r, g, b, 1.0]))
                } else {
                    or_default(&c.option, [0.0; 4], vector)
                };
                if let Some(value) = value {
                    effect.params.set(value, effect.duration, now);
                }
            }
            "distmin" | "distmax" | "valuemin" | "valuemax" => {
                let i = usize::from(modifier.ends_with("max"));
                let (value, default) = if modifier.starts_with("dist") {
                    (&mut effect.distance[i], 0.0)
                } else {
                    (&mut effect.value[i], 1.0)
                };
                if query {
                    return Some(format_values(&value.to));
                }
                if let Some(new) = or_default(&c.option, [default], |o| scalar(o).map(|v| [v])) {
                    value.set(new, effect.duration, now);
                }
            }
            "tween" => {
                if query {
                    return Some(format_values(&[effect.duration]));
                }
                if let Some([value]) = or_default(&c.option, [0.0], |o| scalar(o).map(|v| [v])) {
                    effect.duration = value.max(0.0);
                }
            }
            _ => {}
        }
        None
    }
}

/// The priority is 256 minus the link number, the highest drawn first
/// (RlvBehaviourHandler<RLV_BHVR_SETOVERLAY>, rlvhandler.cpp; LLVfxManager's
/// cmpEffect, llvisualeffect.cpp): the root first, the higher links over it.
fn overlay_draw_order<T>(mut overlays: Vec<(usize, T)>) -> Vec<T> {
    overlays.sort_by_key(|(link, _)| *link);
    overlays.into_iter().map(|(_, frame)| frame).collect()
}

impl super::super::World {
    fn rlva_overlay_root(&self, source: Uuid) -> Option<(Uuid, usize)> {
        let index = self.objects.index_of_uuid(&source)?;
        let mut root = index;
        for _ in 0..64 {
            let object = self.objects.get(root)?;
            let Some(parent) = self.objects.parent_of(object) else {
                break;
            };
            if self.objects.get(parent)?.is_avatar() {
                break;
            }
            root = parent;
        }
        let object = self.objects.get(root)?;
        let link = if index == root {
            1
        } else {
            self.objects
                .children_of(&object.key)
                .iter()
                .position(|i| *i == index)
                .map_or(256, |i| i + 2)
        };
        Some((object.full_id, link))
    }

    pub fn rlva_overlay_frames(&self, now: Instant) -> Vec<OverlayFrame> {
        if !self.rlva.enabled() {
            return Vec::new();
        }
        let Some(first) = self.rlva.visuals.overlay_order.first() else {
            return Vec::new();
        };
        let active_root = self.rlva_overlay_root(*first).map(|(root, _)| root);
        let overlays: Vec<_> = self
            .rlva
            .visuals
            .overlay_order
            .iter()
            .filter_map(|id| {
                let root = self.rlva_overlay_root(*id);
                if root.map(|(root, _)| root) != active_root || (active_root.is_none() && id != first) {
                    return None;
                }
                let overlay = self.rlva.visuals.overlays.get(id)?;
                (!overlay.texture.is_nil()).then(|| {
                    (
                        root.map_or(1, |(_, link)| link),
                        OverlayFrame {
                            texture: overlay.texture,
                            color: overlay.color(now),
                            blocks_touch: self
                                .rlva
                                .rules_for("setoverlay_touch", Uuid::nil())
                                .any(|(source, _)| source == *id),
                        },
                    )
                })
            })
            .collect();
        overlay_draw_order(overlays)
    }

    pub fn rlva_sphere_frames(&self, camera: glam::Vec3, now: Instant) -> Vec<aurora_render::SphereEffect> {
        if !self.rlva.enabled() {
            return Vec::new();
        }
        // RlvSphereEffect::setShaderUniforms: the avatar's render position
        // (LLVOAvatar::getRenderPosition), where it is drawn, seated or not
        let avatar = self
            .objects
            .index_of_uuid(&self.agent_id)
            .and_then(|i| crate::scene::Scene::object_transform_unshifted(self, i, now))
            .map(|(position, _, _)| position)
            .filter(|p| p.is_finite())
            .unwrap_or(self.agent.position);
        self.rlva
            .visuals
            .sphere_order
            .iter()
            .filter_map(|id| {
                let sphere = self.rlva.visuals.spheres.get(id)?;
                let (params, range) = sphere.sample(now);
                Some(aurora_render::SphereEffect {
                    origin: if sphere.origin == 1 { camera } else { avatar },
                    mode: sphere.mode,
                    extend: sphere.extend,
                    params,
                    range,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rlva_visual_modifiers_are_isolated_finite_and_tween_from_the_current_value() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut visuals = Visuals::default();
        let now = Instant::now();
        visuals.activate(a, "setoverlay", true);
        visuals.activate(b, "setoverlay", true);
        visuals.command(a, &Command::parse("setoverlay_tween:0;0/0/0;10=force").unwrap(), now);
        assert_eq!(visuals.overlays[&a].color(now + Duration::from_secs(5)), [0.5; 4]);
        assert_eq!(visuals.overlays[&b].color(now), [1.0; 4]);
        visuals.command(a, &Command::parse("setoverlay_alpha:NaN=force").unwrap(), now);
        assert_eq!(visuals.overlays[&a].color(now + Duration::from_secs(10)), [0.0; 4]);
        visuals.command(a, &Command::parse("setsphere_tween:10=force").unwrap(), now);
        assert!(visuals.spheres.is_empty(), "no sphere to modify before @setsphere");
        let c = Uuid::from_u128(3);
        visuals.command(c, &Command::parse("setoverlay_alpha:0.5=force").unwrap(), now);
        assert!(!visuals.overlays.contains_key(&c), "nor an overlay before @setoverlay");
        visuals.activate(a, "setsphere", true);
        visuals.command(a, &Command::parse("setsphere_tween:10=force").unwrap(), now);
        visuals.command(a, &Command::parse("setsphere_distmin:8=force").unwrap(), now);
        visuals.command(a, &Command::parse("setsphere_distmax:4=force").unwrap(), now);
        assert_eq!(visuals.spheres[&a].sample(now + Duration::from_secs(10)).1, [1.0, 8.0, 1.0, 8.0]);
        visuals.forget(a);
        assert!(visuals.overlays.contains_key(&b));
        assert!(!visuals.spheres.contains_key(&a));
    }

    /// RlvBehaviourInfo::processModifier: no option puts each modifier's
    /// default back (rlveffects.cpp), and a colour is opaque (w = 1).
    #[test]
    fn rlva_visual_modifiers_without_an_option_reset_and_colours_are_opaque() {
        let a = Uuid::from_u128(1);
        let now = Instant::now();
        let mut visuals = Visuals::default();
        visuals.activate(a, "setoverlay", true);
        visuals.activate(a, "setsphere", true);
        let run = |visuals: &mut Visuals, text: &str| {
            visuals.command(a, &Command::parse(text).unwrap(), now);
        };
        for text in [
            "setoverlay_texture:00000000-0000-0000-0000-000000000003=force",
            "setoverlay_alpha:0.25=force",
            "setoverlay_tint:0.5/0.5/0.5=force",
            "setsphere_mode:2=force",
            "setsphere_origin:1=force",
            "setsphere_distextend:3=force",
            "setsphere_distmin:2=force",
            "setsphere_valuemax:0.5=force",
        ] {
            run(&mut visuals, text);
        }
        run(&mut visuals, "setsphere_color:0.1/0.2/0.3=force");
        assert_eq!(visuals.spheres[&a].params.to, [0.1, 0.2, 0.3, 1.0]);
        for text in [
            "setoverlay_texture=force",
            "setoverlay_alpha=force",
            "setoverlay_tint=force",
            "setsphere_mode=force",
            "setsphere_origin=force",
            "setsphere_distextend=force",
            "setsphere_distmin=force",
            "setsphere_valuemax=force",
            "setsphere_color=force",
        ] {
            run(&mut visuals, text);
        }
        let overlay = &visuals.overlays[&a];
        assert!(overlay.texture.is_nil());
        assert_eq!(overlay.color(now), [1.0; 4]);
        let sphere = &visuals.spheres[&a];
        assert_eq!((sphere.mode, sphere.origin, sphere.extend), (0, 0, 1));
        assert_eq!(sphere.sample(now), ([0.0; 4], [1.0, 0.0, 1.0, 0.0]));
    }

    #[test]
    fn rlva_overlays_of_a_linkset_draw_the_higher_links_over_the_root() {
        assert_eq!(
            overlay_draw_order(vec![(3, "link 3"), (1, "root"), (2, "link 2")]),
            ["root", "link 2", "link 3"]
        );
    }
}
