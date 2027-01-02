// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llmessage/llpartdata.cpp, llmessage/llpartdata.h,
//   llprimitive/lltextureentry.cpp, llprimitive/lltextureentry.h,
//   llui/llurlentry.cpp, newview/llagent.cpp, newview/llagent.h,
//   newview/llimprocessing.cpp, newview/llviewermenu.cpp,
//   newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010-2018, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/skins/default/xui/en/teleport_strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Offline demo scene (`AURORA_DEMO=1`): a synthetic region fed through the
//! same event path as the network, used to test rendering without a grid.

use aurora_llsd::Llsd;
use aurora_net::objects::ObjectUpdate;
use aurora_net::terrain::TerrainPatch;
use aurora_net::{LoginResponse, NetEvent, RegionInfo, SunInfo};
use aurora_prim::params::*;
use aurora_prim::te::{BLANK_TEXTURE, TextureEntry};
use aurora_prim::{ExtraParams, LightParams, RawShape};
use glam::{Quat, Vec2, Vec3};
use std::sync::Arc;
use uuid::Uuid;

#[path = "demo_anti_spam.rs"]
pub mod anti_spam;
#[path = "demo_beacons.rs"]
pub mod beacons;
#[path = "demo_beams.rs"]
pub mod beams;
#[path = "demo_parcel_env.rs"]
pub mod parcel_env;
#[path = "demo_parcel_visibility.rs"]
pub mod parcel_visibility;
#[path = "demo_pointing.rs"]
pub mod pointing;
#[path = "demo_pose_stand.rs"]
pub mod pose_stand;
#[path = "demo_poser.rs"]
pub mod poser;
/// Trees full of small lights, for a true lens (AURORA_DEMO_TREE_LIGHTS).
#[path = "demo_tree_lights.rs"]
pub mod tree_lights;
#[path = "demo_vehicle.rs"]
pub mod vehicle;

#[path = "demo_texture_library.rs"]
pub mod texture_library;

/// A studio spot's textures (AURORA_DEMO_PLACED_LIGHTS=texture).
#[path = "demo_light_texture.rs"]
pub mod light_texture;

#[path = "demo_water.rs"]
pub mod water;

/// Planet curvature over the void sea (AURORA_DEMO_HORIZON).
#[path = "demo_horizon.rs"]
pub mod horizon;

/// Objects at the edge of the draw distance (AURORA_DEMO_EDGE_FADE).
#[path = "demo_edge_fade.rs"]
pub mod edge_fade;
/// Land past the draw distance (AURORA_DEMO_FAR_TERRAIN).
#[path = "demo_far_terrain.rs"]
pub mod far_terrain;
/// A closed hall around the crowd (AURORA_DEMO_HALL).
#[path = "demo_hall.rs"]
pub mod hall;

pub(crate) const HANDLE: u64 = (256000u64 << 32) | 256000;

/// AURORA_DEMO_AA_SWITCH: the anti-aliasing changed at given frames.
#[path = "demo_aa_switch.rs"]
pub mod aa_switch;
/// Help › About Aurora Viewer on one of its tabs (AURORA_DEMO_ABOUT).
#[path = "demo_about.rs"]
pub mod about;
#[path = "demo_alpha_mask_ab.rs"]
pub mod alpha_mask_ab;
#[path = "demo_alpha_sort.rs"]
pub mod alpha_sort;
/// Two inventory animations at once (AURORA_DEMO_INVENTORY=animation-play-two).
#[path = "demo_animation_layers.rs"]
pub mod animation_layers;
/// AURORA_DEMO_ARRIVAL: an arrival in a busy region, every asset downloaded.
#[path = "demo_arrival.rs"]
pub mod arrival;
/// The local asset server of its `net=` option.
#[path = "demo_asset_server.rs"]
pub mod asset_server;
/// Taskbar flashes and system notifications in the background
/// (AURORA_DEMO_ATTENTION).
#[path = "demo_attention.rs"]
pub mod attention;
/// The PC's audio system not answering, or without a microphone or an output
/// (AURORA_DEMO_AUDIO_SYSTEM).
#[path = "demo_audio_system.rs"]
pub mod audio_system;
#[path = "demo_auto_hover.rs"]
pub mod auto_hover;
/// Face nearest avatar and the Compass (AURORA_DEMO_AVATAR_ALIGN).
#[path = "demo_avatar_align.rs"]
pub mod avatar_align;
/// AURORA_DEMO_AVATAR_CACHE: worn objects drawn from the cache while the
/// region sends them.
#[path = "demo_avatar_cache.rs"]
pub mod avatar_cache;
/// AURORA_DEMO_BLEND_ORDER_SWITCH: the order of transparent surfaces changed
/// at given frames.
#[path = "demo_blend_order_switch.rs"]
pub mod blend_order_switch;
/// Blended panes standing in the sun, for their shadows
/// (AURORA_DEMO_BLEND_SHADOWS).
#[path = "demo_blend_shadows.rs"]
pub mod blend_shadows;
/// A box of bake-on-mesh placeholders on the ground (AURORA_DEMO_BOM_REZZED).
#[path = "demo_bom_rezzed.rs"]
pub mod bom_rezzed;
/// Voice calls with a simulated voice server (AURORA_DEMO_CALL).
#[path = "demo_calls.rs"]
pub mod calls;
/// Nearby chat from near and from beyond the say range, the far lines
/// dimmed (AURORA_DEMO_CHAT_RANGE).
#[path = "demo_chat_range.rs"]
pub mod chat_range;
/// EEP environment answers (AURORA_DEMO_EEP_PARCEL).
#[path = "demo_chatlog.rs"]
pub mod chatlog;
/// The classifieds of the profile scenarios, ours kept for the run.
#[path = "demo_classifieds.rs"]
pub mod classifieds;
/// AURORA_DEMO_CLOUDS: volumetric clouds under a fixed sky.
#[path = "demo_clouds.rs"]
pub mod clouds;
/// Bumps, pushes and hits, and their window (AURORA_DEMO_COLLISIONS).
#[path = "demo_collisions.rs"]
pub mod collisions;
/// Long nearby chat lines to see how the Compact style wraps them (#3137,
/// AURORA_DEMO_COMPACT_WRAP).
#[path = "demo_compact_wrap.rs"]
pub mod compact_wrap;
/// Conference invitations from a stranger and a friend in turn
/// (AURORA_DEMO_CONFERENCE).
#[path = "demo_conference.rs"]
pub mod conference;
/// Place details of place links (AURORA_DEMO_PLACE).
#[path = "demo_contact_markers.rs"]
pub mod contact_markers;
/// Paws, thin things and a belted ball on a plate, close up, for the
/// contact shadows (AURORA_DEMO_CONTACT_SHADOWS).
#[path = "demo_contact_shadows.rs"]
pub mod contact_shadows;
/// The Conversations button flashing (AURORA_DEMO_CONV_BUTTON).
#[path = "demo_conv_button.rs"]
pub mod conv_button;
/// The Legacy Viewer's conversation options (AURORA_DEMO_CONV_OPTIONS).
#[path = "demo_conv_options.rs"]
pub mod conv_options;
#[path = "demo_conversation_log.rs"]
pub mod conversation_log;
/// A blended face lying exactly on an opaque face of the same mesh
/// (AURORA_DEMO_COPLANAR_DECAL).
#[path = "demo_coplanar_decal.rs"]
pub mod coplanar_decal;
/// A worn layer lying exactly on the skin, in strips
/// (AURORA_DEMO_COPLANAR_LAYERS).
#[path = "demo_coplanar_layers.rs"]
pub mod coplanar_layers;
/// Two residents drawn away from their seats (AURORA_DEMO_COUPLE_DANCE).
#[path = "demo_couple_dance.rs"]
pub mod couple_dance;
#[path = "demo_crowd_skin.rs"]
pub(crate) mod crowd_skin;
/// AURORA_DEMO_DECK: a wide pale deck over a white floor.
#[path = "demo_deck.rs"]
pub mod deck;
/// A deformed avatar to reset (AURORA_DEMO_DEFORM).
#[path = "demo_deform.rs"]
pub mod deform;
/// A Marketplace delivery's notification (AURORA_DEMO_DELIVERY).
#[path = "demo_delivery.rs"]
pub mod delivery;
/// The Destination Guide made up offline (AURORA_DEMO_DESTINATIONS).
#[path = "demo_destinations.rs"]
pub mod destinations;
/// An inside-out dome around the plaza (AURORA_DEMO_DOME).
#[path = "demo_dome.rs"]
pub mod dome;
#[path = "demo_eep.rs"]
pub mod eep;
/// A facial expression and a hand pose (AURORA_DEMO_EMOTE).
#[path = "demo_emote.rs"]
pub mod emote;
/// Environment selector library and script (AURORA_DEMO_ENV_SELECT).
#[path = "demo_env.rs"]
pub mod env;
/// An experience's teleport door and its permission question
/// (AURORA_DEMO_EXPERIENCE).
#[path = "demo_experience.rs"]
pub mod experience;
#[path = "demo_floating_text.rs"]
pub mod floating_text;
/// AURORA_DEMO_FOG: Aurora Weather's fog under a fixed sky, with props.
#[path = "demo_fog.rs"]
pub mod fog;
/// A trail of footprints in the snow, then Footprints turned off
/// (AURORA_DEMO_FOOTPRINTS_OFF, #4019).
#[path = "demo_footprints.rs"]
pub mod footprints;
/// A prop derezzed and particles started while the photo mode holds the
/// world still (AURORA_DEMO_FREEZE_WORLD).
#[path = "demo_freeze_world.rs"]
pub mod freeze_world;
/// Friendship offers in the middle of the screen (AURORA_DEMO_FRIEND_PROMPT).
#[path = "demo_friend_prompt.rs"]
pub mod friend_prompt;
/// Meshes filling the geometry arena until it outgrows its buffers
/// (AURORA_DEMO_GEOMETRY).
#[path = "demo_geometry.rs"]
pub mod geometry;
/// A gift in the middle of the view (AURORA_DEMO_GIFT).
#[path = "demo_gift.rs"]
pub mod gift;
/// Names and chat in the characters residents use (AURORA_DEMO_GLYPHS).
#[path = "demo_glyphs.rs"]
pub mod glyphs;
/// The grid status feed and its button (AURORA_DEMO_GRID_STATUS).
#[path = "demo_grid_status.rs"]
pub mod grid_status;
/// Custom ground sits that float or sink (AURORA_DEMO_GROUND_SIT).
#[path = "demo_ground_sit.rs"]
pub mod ground_sit;
#[path = "demo_grounding.rs"]
pub mod grounding;
/// The demo group server (AURORA_DEMO_GROUP_PROFILE).
#[path = "demo_group.rs"]
pub mod group;
/// The group chat service failing on our messages (AURORA_DEMO_GROUP_ERROR).
#[path = "demo_group_error.rs"]
pub mod group_error;
/// The Group titles window and the title worn by region
/// (AURORA_DEMO_GROUP_REGION).
#[path = "demo_group_region.rs"]
pub mod group_region;
/// Set Home to Here and Privacy's account settings (AURORA_DEMO_HOME,
/// AURORA_DEMO_USERINFO).
#[path = "demo_home.rs"]
pub mod home;
/// The world's hover tips in one of their forms (AURORA_DEMO_HOVER_TIPS).
#[path = "demo_hover_tips.rs"]
pub mod hover_tips;
#[path = "demo_hud.rs"]
pub mod hud;
/// IMs announced as their sender starts typing, and the unread count in
/// the window title (AURORA_DEMO_IM_ANNOUNCE).
#[path = "demo_im_announce.rs"]
pub mod im_announce;
/// Violet Wolf's outfit for Inspect (AURORA_DEMO_INSPECT).
#[path = "demo_inspect.rs"]
pub mod inspect;
/// Sixteen ceiling projectors over what stands still and what moves
/// (AURORA_DEMO_KEPT_LAMPS).
#[path = "demo_kept_lamps.rs"]
pub mod kept_lamps;
/// Keyword alerts on lines of every kind (AURORA_DEMO_KEYWORDS).
#[path = "demo_keywords.rs"]
pub mod keywords;
/// A lamp switched off and on every few frames (AURORA_DEMO_LAMP_BLINK).
#[path = "demo_lamp.rs"]
pub mod lamp;
/// Many lamps over a floor low walls mostly hide from them
/// (AURORA_DEMO_LAMP_ROWS).
#[path = "demo_lamp_rows.rs"]
pub mod lamp_rows;
#[path = "demo_lamp_walk.rs"]
pub mod lamp_walk;
/// About Land answers (AURORA_DEMO_LAND).
#[path = "demo_land.rs"]
pub mod land;
/// Legacy texture-entry bump presets and normal-map precedence
/// (AURORA_DEMO_LEGACY_BUMP).
#[path = "demo_legacy_bump.rs"]
pub mod legacy_bump;
/// A Legacy Viewer's lists to import (AURORA_DEMO_LEGACY_LISTS).
#[path = "demo_legacy_lists.rs"]
pub mod legacy_lists;
/// AURORA_DEMO_LIGHT_PILLARS: Aurora Weather's light pillars over a street
/// under a fixed sky.
#[path = "demo_light_pillars.rs"]
pub mod light_pillars;
#[path = "demo_link.rs"]
pub mod link;
/// Shapes that change their level of detail as our avatar walks back and
/// forth between them (AURORA_DEMO_LOD_FADE).
#[path = "demo_lod_fade.rs"]
pub mod lod_fade;
/// Meshes with poorly made levels of detail, as uploaded and repaired
/// (AURORA_DEMO_LOD_REPAIR).
#[path = "demo_lod_repair.rs"]
pub mod lod_repair;
/// Meshes for the maps, which draw them as the ground they cover (`prims`
/// of AURORA_DEMO_MAP).
#[path = "demo_map_meshes.rs"]
pub mod map_meshes;
/// A market for Area Search and Inspect (`market` of AURORA_DEMO_AREA_SEARCH
/// and AURORA_DEMO_INSPECT).
#[path = "demo_market.rs"]
pub mod market;
/// A Mask of cutoff 255 over an alpha just under opaque (AURORA_DEMO_MASK_255).
#[path = "demo_mask_255.rs"]
pub mod mask_255;
/// Our avatar wears a rigged mesh body with stockings (AURORA_DEMO_MESH_BODY).
#[path = "demo_mesh_body.rs"]
pub mod mesh_body;
/// The plaza's mirror, and blended faces in front of it
/// (AURORA_DEMO_MIRROR).
#[path = "demo_mirror.rs"]
pub mod mirror;
#[path = "demo_missing_texture.rs"]
pub mod missing_texture;
#[path = "demo_muted_chat.rs"]
pub mod muted_chat;
/// A blocked resident talks in nearby chat, the history hiding, folding or
/// greying the lines (AURORA_DEMO_MUTED_CHAT).
/// A room lit by the sun through a doorway and by emissive strips, for the
/// traced global illumination (AURORA_DEMO_NEON_ROOM).
#[path = "demo_neon_room.rs"]
pub mod neon_room;
/// The real or the Legacy Viewer's night sky, the camera on the stars
/// (AURORA_DEMO_NIGHT_SKY).
#[path = "demo_night_sky.rs"]
pub mod night_sky;
/// The notification center's mockup scenario, in either style
/// (AURORA_DEMO_NOTIFS).
#[path = "demo_notifs.rs"]
pub mod notifs;
/// What objects say in the nearby chat among residents, as compact rows or
/// not (AURORA_DEMO_OBJECT_CHAT).
#[path = "demo_object_chat.rs"]
pub mod object_chat;
/// The garden lamp of the object export scenario (AURORA_DEMO_OBJECT_EXPORT).
#[path = "demo_object_export.rs"]
pub mod object_export;
/// Objects' messages from near and far, filtered (AURORA_DEMO_OBJECT_IM).
#[path = "demo_object_im.rs"]
pub mod object_im;
/// The object menu scenario's objects (AURORA_DEMO_OBJECT_MENU).
#[path = "demo_object_menu.rs"]
pub mod object_menu;
/// Boxes for the build tools' snap to objects (AURORA_DEMO_OBJECT_SNAP).
#[path = "demo_object_snap.rs"]
pub mod object_snap;
/// AURORA_DEMO_OIT_COLUMN: a tall translucent textured column of nested tubes.
#[path = "demo_oit_column.rs"]
pub mod oit_column;
/// The Omnifilter's own rules and messages it filters
/// (AURORA_DEMO_OMNIFILTER).
#[path = "demo_omnifilter.rs"]
pub mod omnifilter;
/// AURORA_DEMO_OUTFIT_RESTORE: the login restore of the outfit against a
/// region that puts part of it back by itself.
#[path = "demo_outfit_restore.rs"]
pub mod outfit_restore;
/// A wide body low over a floor, for the light under it
/// (AURORA_DEMO_PARKED).
#[path = "demo_parked.rs"]
pub mod parked;
#[path = "demo_people.rs"]
pub mod people;
/// Avatar body physics: a physics layer and balls on the body (AURORA_DEMO_PHYSICS).
#[path = "demo_physics.rs"]
pub mod physics;
#[path = "demo_place.rs"]
pub mod place;
/// Linden trees and grass, near, far or as a forest (AURORA_DEMO_PLANTS).
#[path = "demo_plants.rs"]
pub mod plants;
/// The friends' online / offline toasts at one of their places
/// (AURORA_DEMO_PRESENCE).
#[path = "demo_presence.rs"]
pub mod presence;
/// A matte pillar and a cube before a mirror laid on the ground, for the
/// reflections of what the view shows in part (AURORA_DEMO_REFLECT_EDGE).
#[path = "demo_reflect_edge.rs"]
pub mod reflect_edge;
/// Region / Estate answers (AURORA_DEMO_REGION).
#[path = "demo_region.rs"]
pub mod region;
/// Messages to the whole region in the middle of the screen
/// (AURORA_DEMO_REGION_MESSAGE).
#[path = "demo_region_message.rs"]
pub mod region_message;
/// The rez effect of objects and avatars appearing (AURORA_DEMO_REZ_EFFECT).
#[path = "demo_rez.rs"]
pub mod rez;
/// A rigged mesh rezzed on a cube and the same one worn
/// (AURORA_DEMO_RIGGED_PROP).
#[path = "demo_rigged_prop.rs"]
pub mod rigged_prop;
/// AURORA_DEMO_RT_SWITCH: ray tracing turned on at given frames.
#[path = "demo_rt_switch.rs"]
pub mod rt_switch;
#[path = "demo_sculpt.rs"]
pub mod sculpt;
/// Directory answers of the search window (AURORA_DEMO_SEARCH).
#[path = "demo_search.rs"]
pub mod search;
/// A seat deleted under the resident sitting on it (AURORA_DEMO_SEAT_KILL).
#[path = "demo_seat_kill.rs"]
pub mod seat_kill;
/// A contact set's own online notices and automatic responses
/// (AURORA_DEMO_SET_NOTICES).
#[path = "demo_set_notices.rs"]
pub mod set_notices;
/// The Wolf and the crowd changing shape every few seconds, for the
/// progressive shape changes (AURORA_DEMO_SHAPE_MORPH).
#[path = "demo_shape_morph.rs"]
pub mod shape_morph;
/// Many Orion-like friends for multi-share (#3074; AURORA_DEMO_SHARE=multi).
#[path = "demo_share.rs"]
pub mod share;
/// Freeze, region console and voice moderation (AURORA_DEMO_FREEZE,
/// AURORA_DEMO_SIM_CONSOLE, AURORA_DEMO_VOICE_MODERATION).
#[path = "demo_sim_extras.rs"]
pub mod sim_extras;
/// The region's simulator version changing during the run
/// (AURORA_DEMO_SIM_VERSION).
#[path = "demo_sim_version.rs"]
pub mod sim_version;
/// A soft-edged blended layer over a sphere in an occluded corner, the
/// layers worn over mesh bodies (AURORA_DEMO_BLEND_AO=layer).
#[path = "demo_skin_layer.rs"]
pub mod skin_layer;
/// Two long skirts with fringed hems on a pale floor, for the light under
/// a hem (AURORA_DEMO_SKIRT).
#[path = "demo_skirt.rs"]
pub mod skirt;
/// A rainbow or a 22° halo in the region's sky (AURORA_DEMO_SKY_OPTICS).
#[path = "demo_sky.rs"]
pub mod sky;
/// A panel whose texture a script changes every few seconds
/// (AURORA_DEMO_SLIDESHOW).
#[path = "demo_slideshow.rs"]
pub mod slideshow;
/// AURORA_DEMO_SNOW_DRIFTS: a pitched roof and a wall in a west wind, where
/// the snow piles up.
#[path = "demo_snow_drifts.rs"]
pub mod snow_drifts;
/// AURORA_DEMO_SNOW_ROOF: canopies in the snow, one open at its top.
#[path = "demo_snow_roof.rs"]
pub mod snow_roof;
/// AURORA_DEMO_SNOW_SPIN: turning boxes in lying snow (#3642).
#[path = "demo_snow_spin.rs"]
pub mod snow_spin;
/// The lying snow on what the traced rays hit: a mirror, a shed and a wall
/// in the snow (AURORA_DEMO_SNOW_TRACED).
#[path = "demo_snow_traced.rs"]
pub mod snow_traced;
/// A resident's "Invite to group", "Add to contact set" and "Block
/// particles" (AURORA_DEMO_SOCIAL_MENU).
#[path = "demo_social_menu.rs"]
pub mod social_menu;
/// Glass whose opacity crosses one half within a face, under things that
/// occlude it (AURORA_DEMO_SOFT_BLEND).
#[path = "demo_soft_blend.rs"]
pub mod soft_blend;
/// Things standing in the sun, for the penumbra of the soft shadows
/// (AURORA_DEMO_SOFT_SHADOWS).
#[path = "demo_soft_shadows.rs"]
pub mod soft_shadows;
/// A sound passing in front of the listener, back and forth, for the
/// Doppler shift (AURORA_DEMO_SOUND_DOPPLER).
#[path = "demo_sound_doppler.rs"]
pub mod sound_doppler;
/// Sounds circling the listener and rising above it, for the 3D sound for
/// headphones (AURORA_DEMO_SOUND_HRTF).
#[path = "demo_sound_hrtf.rs"]
pub mod sound_hrtf;
/// Sounds behind a wall and in a box (AURORA_DEMO_SOUND_OCCLUSION).
#[path = "demo_sound_occlusion.rs"]
pub mod sound_occlusion;
#[path = "demo_sound_parcels.rs"]
pub mod sound_parcels;
/// A clapper above our avatar, a small room and a large hall, for the
/// reverb of the surroundings (AURORA_DEMO_SOUND_REVERB).
#[path = "demo_sound_reverb.rs"]
pub mod sound_reverb;
/// The files the scenarios take from a folder, and which ones a build reads.
#[path = "demo_source.rs"]
pub mod source;
/// A script moving its texture over an animation left on at rate 0
/// (AURORA_DEMO_TEXANIM).
#[path = "demo_sprite.rs"]
pub mod sprite;
/// The Aurora team's marks on demo residents (AURORA_DEMO_STAFF).
#[path = "demo_staff.rs"]
pub mod staff;
/// The camera held at a place (AURORA_DEMO_VIEW).
#[path = "demo_still_view.rs"]
pub mod still_view;
/// Streaming hitch test: objects and textures arriving in waves
/// (AURORA_DEMO_STREAM).
#[path = "demo_stream.rs"]
pub mod stream;
/// The parcel radio's titles and the stream title window
/// (AURORA_DEMO_STREAM_TITLE).
#[path = "demo_stream_title.rs"]
pub mod stream_title;
/// Name plates in every state and at each distance (AURORA_DEMO_TAGS).
#[path = "demo_tags.rs"]
pub mod tags;
/// A low-poly ball with a baked normal map (AURORA_DEMO_BUMP=sphere).
#[path = "demo_tangents.rs"]
pub mod tangents;
/// A teleport offer in the middle of the view (AURORA_DEMO_TELEPORT_OFFER).
#[path = "demo_teleport_offer.rs"]
pub mod teleport_offer;
/// "Refresh textures" on a panel whose disk cache file is stale
/// (AURORA_DEMO_TEXREFRESH).
#[path = "demo_tex_refresh.rs"]
pub mod tex_refresh;
/// Boards with 2048 px streamed textures, tinted by the level shown, for
/// the maximum texture resolution (AURORA_DEMO_TEXTURE_RES).
#[path = "demo_texture_res.rs"]
pub mod texture_res;
/// Thin rods and wire loops over a slab, for the shadows of parts thinner
/// than a pixel (AURORA_DEMO_THIN_SHADOWS).
#[path = "demo_thin_shadows.rs"]
pub mod thin_shadows;
/// Toasts of friends and messages, and the list under the bell
/// (AURORA_DEMO_TOASTS).
#[path = "demo_toasts.rs"]
pub mod toasts;
#[path = "demo_tortured_prims.rs"]
pub mod tortured_prims;
/// Fast camera turns (AURORA_DEMO_TURN).
#[path = "demo_turn.rs"]
pub mod turn;
/// A hall hung with lace curtains crossing one another, and glowing
/// strings among them (AURORA_DEMO_VEILS).
#[path = "demo_veils.rs"]
pub mod veils;
/// The Voice controls window with residents in the nearby channel
/// (AURORA_DEMO_VOICE_CONTROLS).
#[path = "demo_voice_controls.rs"]
pub mod voice_controls;
/// Rigged meshes of a folder worn by our avatar (AURORA_DEMO_WEAR).
#[path = "demo_wear.rs"]
pub mod wear;
/// Transparent shells with a shiny blended legacy material, the wet layers
/// of mesh bodies (AURORA_DEMO_WET_LAYER).
#[path = "demo_wet_layer.rs"]
pub mod wet_layer;
/// AURORA_DEMO_WINDOW_SIZE_SWITCH: the window resized at given frames.
#[path = "demo_window_size.rs"]
pub mod window_size;
/// A worn object of ours (AURORA_DEMO_WORN).
#[path = "demo_worn.rs"]
pub mod worn;

/// The demo's base floor at `(x, y)`: the plaza top inside its disc
/// (140,130, radius 12 m, boundary included), else the terrain. The
/// one calculation both `floor_at` and the foot trace platform top
/// build on, so the two cannot disagree at the boundary.
fn base_floor(x: f32, y: f32) -> f32 {
    let (cx, cy) = (140.0, 130.0);
    let terrain = height(x, y);
    if (x - cx).hypot(y - cy) <= 12.0 {
        terrain.max(height(cx, cy) + 0.35)
    } else {
        terrain
    }
}

/// Walkable floor of the demo (plaza top, else the terrain), for the
/// offline movement stand-in.
pub fn floor_at(x: f32, y: f32) -> f32 {
    // AURORA_DEMO_NEON_ROOM: the room's floor, over the ground
    if let Some(floor) = neon_room::floor_under(x, y) {
        return floor;
    }
    let base = base_floor(x, y);
    // AURORA_DEMO_FOOT_TRACES: the sphere platform under the start,
    // where it stands over the base floor (in a gap of the upper
    // layer the lower spheres sit under the plaza top, and the plaza
    // floor is the walkable one there, not the sphere under it)
    match foot_traces_floor(x, y) {
        Some(floor) => base.max(floor),
        None => base,
    }
}

#[cfg(test)]
mod foot_traces_floor_tests {
    use super::*;

    /// (128,130) is exactly 12 m from the plaza centre (140,130): the
    /// boundary belongs to the plaza in both calculations, or the
    /// spawn centre (platform top + a standing half height) lands
    /// under the floor there.
    #[test]
    fn the_platform_top_takes_the_plaza_at_its_boundary() {
        let floor = base_floor(128.0, 130.0);
        assert_eq!(floor, height(140.0, 130.0) + 0.35);
        assert!((foot_traces_top(128.0, 130.0) - (floor.max(20.0) + 0.9)).abs() < 1e-4);
        assert!(foot_traces_top(128.0, 130.0) + 0.84 >= floor);
    }
}

/// AURORA_DEMO_ALTITUDE=<m>: the whole demo place (terrain, objects,
/// avatars) raised by that much, to see what single precision does to the
/// picture high above the ground (0.24 mm steps between 2048 and 4096 m).
fn altitude() -> f32 {
    static ALTITUDE: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *ALTITUDE.get_or_init(|| {
        std::env::var("AURORA_DEMO_ALTITUDE")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map_or(0.0, |v| v.clamp(0.0, 4000.0))
    })
}

/// AURORA_DEMO_AGENT_JITTER=<mm>: our avatar receives small position
/// corrections a few times per second, as a simulator sends for an avatar
/// standing high above the ground. The value is their largest size.
pub fn agent_jitter() -> Option<f32> {
    static JITTER: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *JITTER.get_or_init(|| {
        std::env::var("AURORA_DEMO_AGENT_JITTER")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.min(100.0))
    })
}

/// The correction of AURORA_DEMO_AGENT_JITTER at a frame: a new one every
/// 12 frames (5 per second at 60 images/s), the same for a given frame.
pub fn agent_jitter_offset(frame: u64, mm: f32) -> Vec3 {
    let step = frame / 12;
    // (a fixed integer hash: the scenario replays the same corrections)
    let unit = |salt: u64| {
        let mut h = step
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(salt.wrapping_mul(0xD1B5_4A32_D192_ED03));
        h ^= h >> 29;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 32;
        (h % 2001) as f32 / 1000.0 - 1.0
    };
    Vec3::new(unit(1), unit(2), unit(3)) * (mm * 0.001)
}

fn height(x: f32, y: f32) -> f32 {
    let hill = 14.0 * (-((x - 190.0).powi(2) + (y - 170.0).powi(2)) / 2500.0).exp();
    let dune = 2.5 * (x / 23.0).sin() * (y / 31.0).cos();
    // a beach and a lagoon to the west (water at 20 m)
    let shore = ((x - 75.0) / 9.0).clamp(-6.0, 9.0);
    static TERRAIN_SLOPES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let slopes = *TERRAIN_SLOPES.get_or_init(|| std::env::var("AURORA_DEMO_REGION").is_ok_and(|v| v.split(':').any(|p| p == "pbr-slopes")));
    let relief = if slopes {
        7.0 * (-((x - 123.0).powi(2) / 9.0 + (y - 49.0).powi(2) / 25.0)).exp()
            - 2.0 * (-((x - 128.0).powi(2) + (y - 46.0).powi(2)) / 8.0).exp()
    } else {
        0.0
    };
    21.5 + shore + hill + dune + relief + sea_island(x, y) + steep_hill(x, y) + altitude()
}

/// AURORA_DEMO_STEEP_HILL=1: a 10 m mound north-east of the plaza, its
/// sides past 45° (the snow on a steep hill: deep snow's rings, the flat
/// snow's strips), none otherwise.
fn steep_hill(x: f32, y: f32) -> f32 {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("AURORA_DEMO_STEEP_HILL").is_ok_and(|v| v.trim() == "1")) {
        return 0.0;
    }
    10.0 * (-((x - 160.0).powi(2) + (y - 152.0).powi(2)) / 50.0).exp()
}

/// The demo region's land not sent yet (`late_land`).
static LATE_LAND: std::sync::Mutex<Vec<TerrainPatch>> = std::sync::Mutex::new(Vec::new());

/// `AURORA_DEMO_LATE_LAND=<s>`: the region's land comes that long after the
/// first frames in it, over a second or so, as after a teleport.
fn late_land_wait() -> Option<f32> {
    static WAIT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *WAIT.get_or_init(|| {
        let wait = std::env::var("AURORA_DEMO_LATE_LAND").ok()?.trim().parse::<f32>().ok()?;
        wait.is_finite().then(|| wait.clamp(0.0, 60.0))
    })
}

/// The patches of the late land due now.
pub fn late_land() -> Option<NetEvent> {
    let wait = late_land_wait()?;
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    if START.get_or_init(std::time::Instant::now).elapsed().as_secs_f32() < wait {
        return None;
    }
    let mut left = LATE_LAND.lock().unwrap_or_else(|e| e.into_inner());
    let n = left.len().min(4);
    let patches: Vec<TerrainPatch> = left.drain(..n).collect();
    if left.is_empty() && n > 0 {
        log::info!("demo: the last of the late land sent");
    }
    (n > 0).then_some(NetEvent::Terrain { handle: HANDLE, patches })
}

/// The water demo's sea modes (`AURORA_DEMO_WATER=…sea…`): a small island
/// in the lagoon, its top 2 m above the water on a sloping shelf, for the
/// swell refracting round it and its shadow.
fn sea_island(x: f32, y: f32) -> f32 {
    static SEA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*SEA.get_or_init(|| water::mode().is_some_and(|m| m.contains("sea"))) {
        return 0.0;
    }
    let r2 = (x - 26.0).powi(2) + (y - 152.0).powi(2);
    // and an inland lake, about 90 m across, in a hollow of the dunes
    let lake2 = (x - 150.0).powi(2) / 1.6 + (y - 80.0).powi(2);
    // (tall enough to stand well over the waves in their reflection)
    static TALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let top = if *TALL.get_or_init(|| water::mode().is_some_and(|m| m.contains("sea-mirror"))) {
        22.0
    } else {
        7.5
    };
    top * (-r2 / 220.0).exp() - 14.0 * (-lake2 / 1400.0).exp()
}

/// `AURORA_DEMO_ALPHA_PLANES=<n>[,<alpha>[,<spacing>]]`: the panes (from
/// one to 64, eight when the value is not a number), their opacity (0.3 by
/// default, from 0.02 to full) and the distance between two (metres, 0.25 by
/// default; 0 puts them all in the same place, exactly coplanar, for the
/// order-independent transparency's tie-break), or `None` without the
/// variable.
fn alpha_planes_spec(value: Option<&str>) -> Option<(u32, f32, f32)> {
    let value = value?;
    let mut parts = value.split(',').map(str::trim);
    let n = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(8).clamp(1, 64);
    let alpha = parts.next().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.3).clamp(0.02, 1.0);
    let spacing = parts.next().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.25).clamp(0.0, 2.0);
    Some((n, alpha, spacing))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneMaterial {
    Plain,
    Legacy,
    Pbr,
}

/// Materials of the first two panes, repeated from near to far.
fn pane_materials(mode: Option<&str>) -> [PaneMaterial; 2] {
    use PaneMaterial::{Legacy, Pbr, Plain};
    match mode.map(str::trim) {
        Some("legacy") => [Legacy; 2],
        Some("pbr") => [Pbr; 2],
        Some("mixed") => [Legacy, Pbr],
        _ => [Plain; 2],
    }
}

fn alpha_planes() -> Option<(u32, f32, f32, [PaneMaterial; 2])> {
    let (n, alpha, spacing) = alpha_planes_spec(std::env::var("AURORA_DEMO_ALPHA_PLANES").ok().as_deref())?;
    let materials = pane_materials(std::env::var("AURORA_DEMO_ALPHA_MATERIAL").ok().as_deref());
    Some((n, alpha, spacing, materials))
}

fn alpha_pane(materials: [PaneMaterial; 2], i: u32, color: [f32; 4]) -> (Arc<TextureEntry>, ExtraParams) {
    let mut entry = te(color, 0, false, 0.0);
    let mut extra = ExtraParams::default();
    match materials[(i % 2) as usize] {
        PaneMaterial::Plain => {}
        PaneMaterial::Legacy => {
            for face in Arc::make_mut(&mut entry).faces.iter_mut() {
                face.material_id = MAT_ALPHA_LEGACY;
            }
        }
        PaneMaterial::Pbr => extra.render_materials = (0..6).map(|face| (face, MAT_ALPHA_PBR)).collect(),
    }
    (entry, extra)
}

/// `AURORA_DEMO_GLASS_PATCH=<percent>[,<alpha>]`: the part of the view one
/// translucent pane covers (10 % by default, from 1 to 100) and its opacity
/// (0.5 by default, from 0.02 to 1), or `None` without the variable: the
/// transparency a stochastic resolve has to run over only in part.
fn glass_patch_spec(value: Option<&str>) -> Option<(f32, f32)> {
    let value = value?;
    let mut parts = value.split(',').map(str::trim);
    // (`nan` and `inf` parse as numbers: only finite values count)
    let number = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
    let percent = parts.next().and_then(number).unwrap_or(10.0).clamp(1.0, 100.0);
    let alpha = parts.next().and_then(number).unwrap_or(0.5).clamp(0.02, 1.0);
    Some((percent, alpha))
}

/// `AURORA_DEMO_POND=<percent>[,metal]`: the pond's opacity (30 % by
/// default, from 1 to 100) and whether it is grey blended metal (a glTF
/// material, metallic 1, roughness 1), or `None` without the variable.
fn pond_spec(value: Option<&str>) -> Option<(f32, bool)> {
    let mut parts = value?.split(',');
    let percent = parts
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('%')
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .unwrap_or(30.0);
    let metal = parts.any(|p| p.trim().eq_ignore_ascii_case("metal"));
    Some((percent.clamp(1.0, 100.0) / 100.0, metal))
}

/// The demo pond's material when it is metal (`pond_spec`).
const MAT_PBR_POND: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0080);

fn te(color: [f32; 4], shiny: u8, fullbright: bool, glow: f32) -> Arc<TextureEntry> {
    let mut t = TextureEntry::default();
    for f in t.faces.iter_mut() {
        f.texture = BLANK_TEXTURE;
        f.color = color;
        f.bump_shiny_fullbright = (shiny << 6) | if fullbright { 0x20 } else { 0 };
        f.glow = glow;
    }
    Arc::new(t)
}

fn shape(path: u8, profile: u8, sy: u8, hollow: u16, cut_end: u16) -> aurora_prim::VolumeParams {
    RawShape {
        path_curve: path,
        profile_curve: profile,
        path_scale_x: 100,
        path_scale_y: sy,
        profile_hollow: hollow,
        profile_end: cut_end,
        ..Default::default()
    }
    .to_params()
}

/// Violet Wolf (local id 9001) wears a hat (skull) and holds a glowing orb
/// (right hand): non-rigged attachments that must follow the animated
/// bones. `kept`: as AURORA_DEMO_AVATAR_CACHE's cache kept them, before the
/// hat went from pink to violet.
pub fn wolf_attachments(kept: bool) -> Vec<ObjectUpdate> {
    let cyl = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0);
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let hat = if kept {
        [0.957, 0.447, 0.714, 1.0]
    } else {
        [0.545, 0.361, 0.965, 1.0]
    };
    let teal = [0.369, 0.918, 0.831, 1.0];
    // (AURORA_DEMO_AVATAR_CACHE gives the wolf the classic look, whose big
    // hair hides the hat: a taller one, and a larger orb, for that scenario)
    let (hat_at, hat_size, orb) = if avatar_cache::enabled() {
        (Vec3::new(0.0, 0.0, 0.3), Vec3::new(0.36, 0.36, 0.34), 0.2)
    } else {
        (Vec3::new(0.0, 0.0, 0.1), Vec3::new(0.26, 0.26, 0.2), 0.12)
    };
    [
        (9100u32, 2u8, hat_at, hat_size, cyl, hat),
        (9101, 6, Vec3::new(0.0, 0.0, -0.06), Vec3::splat(orb), sphere, teal),
    ]
    .into_iter()
    .map(|(id, point, pos, scale, volume, color)| {
        let mut o = prim(
            id,
            pos,
            Quat::IDENTITY,
            scale,
            volume,
            te(color, 0, point == 6, if point == 6 { 0.4 } else { 0.0 }),
            ExtraParams::default(),
            "",
        );
        o.parent_id = 9001;
        // not ours: a simulator reports no ownership or modify right on
        // another avatar's attachment (the viewer locks it on its own too)
        o.update_flags &= !(crate::ui::context::flags::OBJECT_YOU_OWNER
            | crate::ui::context::flags::OBJECT_MODIFY
            | crate::ui::context::flags::OBJECT_MOVE);
        o.state = ((point & 0x0F) << 4) | ((point & 0xF0) >> 4);
        o
    })
    .collect()
}

/// The hat Violet Wolf wears (AURORA_DEMO_DERENDER=hat): `prim`'s id of
/// local id 9100.
pub fn wolf_hat() -> Uuid {
    Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | 9100)
}

/// AURORA_DEMO_FOOT_TRACES=1: the start position the sphere platform
/// is built under (`AURORA_DEMO_POS`, else the default 132,126).
fn foot_traces_start() -> (f32, f32) {
    static START: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();
    *START.get_or_init(|| {
        std::env::var("AURORA_DEMO_POS")
            .ok()
            .and_then(|v| {
                let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                (p.len() >= 2).then(|| (p[0], p[1]))
            })
            .unwrap_or((132.0, 126.0))
    })
}

/// The walkable surface of the foot trace platform at `(x, y)`: the
/// highest sphere surface over the point, where the fixture is on.
fn foot_traces_floor(x: f32, y: f32) -> Option<f32> {
    std::env::var_os("AURORA_DEMO_FOOT_TRACES")?;
    let (sx, sy) = foot_traces_start();
    let top = foot_traces_top(sx, sy);
    let mut floor: Option<f32> = None;
    for layer in 0..2i32 {
        let shift = if layer == 1 { 0.57 } else { 0.0 };
        let cz = top - 0.65 - layer as f32 * 1.25;
        for iy in -3..=3 {
            for ix in -3..=3 {
                let d2 = (x - (sx + ix as f32 * 1.15 + shift)).powi(2) + (y - (sy + iy as f32 * 1.15 + shift)).powi(2);
                if d2 < 0.65 * 0.65 {
                    let surface = cz + (0.65 * 0.65 - d2).sqrt();
                    floor = Some(floor.map_or(surface, |f| f.max(surface)));
                }
            }
        }
    }
    floor
}

#[allow(clippy::too_many_arguments)]
/// The top of the foot trace platform at `(sx, sy)`: a standing
/// platform over the base floor there, so the spheres stand clear of
/// the plaza slab where it covers the point.
fn foot_traces_top(sx: f32, sy: f32) -> f32 {
    base_floor(sx, sy).max(20.0) + 0.9
}

fn prim(
    id: u32,
    pos: Vec3,
    rot: Quat,
    scale: Vec3,
    volume: aurora_prim::VolumeParams,
    t: Arc<TextureEntry>,
    extra: ExtraParams,
    text: &str,
) -> ObjectUpdate {
    ObjectUpdate {
        local_id: id,
        full_id: Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | id as u128),
        parent_id: 0,
        pcode: LL_PCODE_VOLUME,
        state: 0,
        crc: 0,
        material: 3,
        click_action: 0,
        scale,
        position: pos,
        rotation: rot,
        velocity: Vec3::ZERO,
        acceleration: Vec3::ZERO,
        angular_velocity: Vec3::ZERO,
        // Ordinary demo prims have the same editable ownership advertised by
        // DemoSim's properties. Special interaction fixtures override these.
        update_flags: crate::ui::context::flags::OBJECT_YOU_OWNER
            | crate::ui::context::flags::OBJECT_ANY_OWNER
            | crate::ui::context::flags::OBJECT_MODIFY
            | crate::ui::context::flags::OBJECT_MOVE
            | crate::ui::context::flags::OBJECT_COPY,
        owner_id: Uuid::nil(),
        volume,
        texture_entry: Some(t),
        extra,
        name_values: String::new(),
        text: text.to_owned(),
        text_color: [232, 237, 251, 255],
        media_url: String::new(),
        tree_species: None,
        texture_anim: None,
        foot_plane: None,
        particles: Default::default(),
        sound: Default::default(),
    }
}

/// Dynamic objects share one sequence above the demo fixtures' local IDs.
/// A UUID suffix can coincide with that of an object already in the region.
pub(crate) fn next_rez_local_id() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0x4000_0000);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Synthetic inventory rez stand-in: a cube, never a grid asset download.
pub fn inventory_rez(rez: &aurora_net::inventory::rez::RezInventory) -> ObjectUpdate {
    let id = Uuid::new_v4();
    let mut o = prim(
        next_rez_local_id(),
        rez.ray_end + Vec3::Z * 0.5,
        Quat::IDENTITY,
        Vec3::ONE,
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.35, 0.85, 0.75, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        &rez.item.name,
    );
    o.full_id = id;
    o.owner_id = DEMO_AGENT;
    o.update_flags = crate::ui::context::flags::OBJECT_MODIFY
        | crate::ui::context::flags::OBJECT_COPY
        | crate::ui::context::flags::OBJECT_YOU_OWNER
        | if rez.selected { 1 << 1 } else { 0 };
    o
}

/// A basic prim created in the offline builder, with the same missing OwnerID
/// as ordinary simulator updates. Selection and permissions use update flags.
pub fn build_rez(p: &aurora_net::build::NewPrim) -> ObjectUpdate {
    let id = Uuid::new_v4();
    let mut object = prim(
        next_rez_local_id(),
        p.ray_end + Vec3::Z * (p.scale.z * 0.5),
        p.rotation,
        p.scale,
        p.shape.to_params(),
        te([1.0; 4], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    object.full_id = id;
    object.pcode = p.pcode;
    object.state = p.state;
    object.material = p.material;
    object.update_flags = crate::ui::context::flags::OBJECT_YOU_OWNER
        | crate::ui::context::flags::OBJECT_ANY_OWNER
        | crate::ui::context::flags::OBJECT_MODIFY
        | crate::ui::context::flags::OBJECT_COPY
        | crate::ui::context::flags::OBJECT_MOVE
        // a prim we create is ours with every right, transfer included
        | crate::ui::context::flags::OBJECT_TRANSFER
        | p.add_flags;
    object
}

/// Legacy particle system block (LLPartSysData::packLegacy + LLPartData):
/// a teal fountain fading to violet.
fn fountain_particles() -> Vec<u8> {
    use aurora_prim::particles::*;
    let ufix8 = |v: f32, frac: u32| (v * (1u32 << frac) as f32) as u8;
    let ufix16 = |v: f32, frac: u32| ((v * (1u32 << frac) as f32) as u16).to_le_bytes();
    let sfix16 = |v: f32| (((v + 256.0) * 128.0) as u16).to_le_bytes();
    let mut out = Vec::with_capacity(PS_LEGACY_DATA_BLOCK_SIZE);
    out.extend_from_slice(&0xA0E0_0001u32.to_le_bytes()); // crc
    out.extend_from_slice(&LL_PART_USE_NEW_ANGLE.to_le_bytes());
    out.push(LL_PART_SRC_PATTERN_ANGLE_CONE);
    out.extend_from_slice(&ufix16(0.0, 8)); // max age (forever)
    out.extend_from_slice(&ufix16(0.0, 8)); // start age
    out.push(ufix8(0.0, 5)); // inner angle
    out.push(ufix8(0.25, 5)); // outer angle
    out.extend_from_slice(&ufix16(0.05, 8)); // burst rate
    out.extend_from_slice(&ufix16(0.05, 8)); // burst radius
    out.extend_from_slice(&ufix16(4.0, 8)); // speed min
    out.extend_from_slice(&ufix16(5.0, 8)); // speed max
    out.push(4); // particles per burst
    for v in [0.0, 0.0, 0.0] {
        out.extend_from_slice(&sfix16(v)); // angular velocity
    }
    for v in [0.0, 0.0, -7.0] {
        out.extend_from_slice(&sfix16(v)); // acceleration
    }
    out.extend_from_slice(Uuid::nil().as_bytes()); // texture
    out.extend_from_slice(Uuid::nil().as_bytes()); // target
    // particle data
    let flags = LL_PART_INTERP_COLOR_MASK | LL_PART_INTERP_SCALE_MASK | LL_PART_EMISSIVE_MASK;
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&ufix16(1.6, 8)); // particle max age
    out.extend_from_slice(&[94, 234, 212, 230]); // start color (teal)
    out.extend_from_slice(&[139, 92, 246, 0]); // end color (violet, transparent)
    out.push(ufix8(0.18, 5));
    out.push(ufix8(0.18, 5));
    out.push(ufix8(0.45, 5));
    out.push(ufix8(0.45, 5));
    out
}

/// Leash script (legacy block): a ribbon chain dropped at the collar that
/// steers towards `target` and sags under gravity, two links per burst. Its
/// y scale is long because ribbons ignore it (#1049); its texture runs
/// along the chain, like leash textures do (#1924).
fn leash_particles(target: Uuid) -> Vec<u8> {
    use aurora_prim::particles::*;
    let mut out = fountain_particles();
    out[0..4].copy_from_slice(&0xA0E0_0002u32.to_le_bytes()); // crc
    out[4..8].copy_from_slice(&0u32.to_le_bytes()); // source flags
    out[8] = LL_PART_SRC_PATTERN_DROP;
    out[15..17].copy_from_slice(&0u16.to_le_bytes()); // burst rate (clamped)
    out[23] = 2; // particles per burst
    out[34..36].copy_from_slice(&(((-1.0f32 + 256.0) * 128.0) as u16).to_le_bytes()); // gravity
    out[36..52].copy_from_slice(TEX_LEASH_CHAIN.as_bytes());
    out[52..68].copy_from_slice(target.as_bytes());
    let part = PS_SYS_DATA_BLOCK_SIZE;
    let flags = LL_PART_RIBBON_MASK | LL_PART_FOLLOW_SRC_MASK | LL_PART_TARGET_POS_MASK | LL_PART_EMISSIVE_MASK;
    out[part..part + 4].copy_from_slice(&flags.to_le_bytes());
    out[part + 4..part + 6].copy_from_slice(&(((3.5 * 256.0) as u16).to_le_bytes())); // max age
    out[part + 6..part + 14].copy_from_slice(&[226, 232, 240, 255, 226, 232, 240, 255]);
    out[part + 14..part + 18].copy_from_slice(&[(0.07 * 32.0) as u8, (2.5 * 32.0) as u8, (0.07 * 32.0) as u8, (2.5 * 32.0) as u8]);
    out
}

/// Track script (legacy block): a ribbon dropped link by link at the emitter
/// and carried away from it by `accel`, as a vehicle driving away from its
/// skid marks lays them. A ribbon is as wide as its x scale along the
/// emitter's Z axis: with that axis across the ground, the track is flat on
/// it (#4995). It fades from teal to nothing along its length.
fn track_particles(accel: Vec3) -> Vec<u8> {
    use aurora_prim::particles::*;
    let sfix16 = |v: f32| (((v + 256.0) * 128.0) as u16).to_le_bytes();
    let mut out = fountain_particles();
    out[0..4].copy_from_slice(&0xA0E0_0003u32.to_le_bytes()); // crc
    out[4..8].copy_from_slice(&0u32.to_le_bytes()); // source flags
    out[8] = LL_PART_SRC_PATTERN_DROP;
    out[23] = 1; // particles per burst
    for (i, v) in accel.to_array().into_iter().enumerate() {
        out[30 + i * 2..32 + i * 2].copy_from_slice(&sfix16(v));
    }
    out[36..52].copy_from_slice(TEX_LEASH_CHAIN.as_bytes());
    let part = PS_SYS_DATA_BLOCK_SIZE;
    let flags = LL_PART_RIBBON_MASK | LL_PART_INTERP_COLOR_MASK | LL_PART_EMISSIVE_MASK;
    out[part..part + 4].copy_from_slice(&flags.to_le_bytes());
    out[part + 4..part + 6].copy_from_slice(&(((3.5 * 256.0) as u16).to_le_bytes())); // max age
    out[part + 6..part + 14].copy_from_slice(&[94, 234, 212, 255, 94, 234, 212, 0]);
    out[part + 14..part + 18].copy_from_slice(&[(0.4 * 32.0) as u8, (2.5 * 32.0) as u8, (0.4 * 32.0) as u8, (2.5 * 32.0) as u8]);
    out
}

/// Skid mark script (legacy block): `track_particles` with the settings of a
/// car's tire marks, dark, 20 cm wide and fading, in long links (four a
/// second), and the picture `texture`: "Blank" is an unbroken line, no
/// picture at all a soft dot per link, the transparent one nothing.
fn skid_particles(texture: Uuid) -> Vec<u8> {
    use aurora_prim::particles::*;
    let mut out = track_particles(Vec3::new(0.0, -1.5, 0.0));
    out[0..4].copy_from_slice(&(0xA0E0_0005u32 ^ texture.as_u128() as u32).to_le_bytes()); // crc
    out[15..17].copy_from_slice(&64u16.to_le_bytes()); // burst rate: 0.25 s
    out[36..52].copy_from_slice(texture.as_bytes());
    let part = PS_SYS_DATA_BLOCK_SIZE;
    let flags = LL_PART_RIBBON_MASK | LL_PART_INTERP_COLOR_MASK;
    out[part..part + 4].copy_from_slice(&flags.to_le_bytes());
    out[part + 6..part + 14].copy_from_slice(&[5, 5, 5, 178, 5, 5, 5, 0]);
    let width = (0.2 * 32.0) as u8;
    out[part + 14..part + 18].copy_from_slice(&[width, 32, width, 32]);
    out
}

/// Aura script (legacy block), worn on the avatar: translucent particles
/// burst all around the body, red fading to white, as wide as the torso,
/// like a dash or an aura effect. They sit within centimetres of the body,
/// where the soft fade Aurora had (and the Legacy Viewer has not) erased
/// them.
fn aura_particles() -> Vec<u8> {
    use aurora_prim::particles::*;
    let ufix16 = |v: f32| ((v * 256.0) as u16).to_le_bytes();
    let mut out = fountain_particles();
    out[0..4].copy_from_slice(&0xA0E0_0004u32.to_le_bytes()); // crc
    out[4..8].copy_from_slice(&0u32.to_le_bytes()); // source flags
    out[8] = LL_PART_SRC_PATTERN_EXPLODE;
    out[15..17].copy_from_slice(&ufix16(0.05)); // burst rate
    out[17..19].copy_from_slice(&ufix16(0.25)); // burst radius
    out[19..21].copy_from_slice(&ufix16(0.05)); // speed min
    out[21..23].copy_from_slice(&ufix16(0.2)); // speed max
    out[23] = 3; // particles per burst
    out[30..36].copy_from_slice(&[0, 128, 0, 128, 0, 128]); // no acceleration
    let part = PS_SYS_DATA_BLOCK_SIZE;
    let flags = LL_PART_INTERP_COLOR_MASK | LL_PART_INTERP_SCALE_MASK | LL_PART_EMISSIVE_MASK;
    out[part..part + 4].copy_from_slice(&flags.to_le_bytes());
    out[part + 4..part + 6].copy_from_slice(&ufix16(1.2)); // max age
    out[part + 6..part + 14].copy_from_slice(&[230, 40, 60, 200, 255, 255, 255, 0]);
    out[part + 14..part + 18].copy_from_slice(&[(0.5 * 32.0) as u8, (0.5 * 32.0) as u8, 32, 32]);
    out
}

/// Two otherwise identical smoke emitters, with only LL_PART_WIND_MASK
/// differing. Keep the ordinary compressed-update path and default texture.
fn region_wind_particles(affected: bool) -> Vec<u8> {
    use aurora_prim::particles::*;
    let mut out = scripted_particles(false, true);
    let flags = LL_PART_EMISSIVE_MASK | LL_PART_INTERP_COLOR_MASK | LL_PART_INTERP_SCALE_MASK;
    let part = PS_SYS_DATA_BLOCK_SIZE;
    out[part..part + 4].copy_from_slice(&(flags | if affected { LL_PART_WIND_MASK } else { 0 }).to_le_bytes());
    out[part + 4..part + 6].copy_from_slice(&(6u16 * 256).to_le_bytes());
    out
}

/// Motorcycle wind / smoke script, using a default soft dot offline. The
/// simulator clamps the wind's requested 5 m height to MAX_PART_SCALE (4 m).
/// Layout follows LLPartSysData::unpack / LLPartData::unpack (llpartdata.cpp).
fn scripted_particles(wind: bool, legacy: bool) -> Vec<u8> {
    use aurora_prim::particles::*;
    let ufix16 = |v: f32| ((v * 256.0) as u16).to_le_bytes();
    let sfix16 = |v: f32| (((v + 256.0) * 128.0) as u16).to_le_bytes();
    let mut out = Vec::new();
    if !legacy {
        out.extend_from_slice(&(PS_SYS_DATA_BLOCK_SIZE as u32).to_le_bytes());
    }
    out.extend_from_slice(&123u32.to_le_bytes());
    out.extend_from_slice(&LL_PART_USE_NEW_ANGLE.to_le_bytes());
    out.push(LL_PART_SRC_PATTERN_ANGLE);
    out.extend_from_slice(&[0; 4]); // source max / start age
    out.extend_from_slice(&[0, (std::f32::consts::PI * 32.0) as u8]); // quantized angle 3.14
    for v in [0.1, 0.9, 0.0, 0.0] {
        // rate, radius, min / max speed
        out.extend_from_slice(&ufix16(v));
    }
    out.push(3);
    for v in [0.0, 0.0, 0.0, 0.0, if wind { -80.0 } else { 0.0 }, if wind { 0.0 } else { 0.2 }] {
        out.extend_from_slice(&sfix16(v));
    }
    out.extend_from_slice(Uuid::nil().as_bytes()); // default dot, no asset fetch
    out.extend_from_slice(Uuid::nil().as_bytes()); // target unused by these flags
    if !legacy {
        out.extend_from_slice(&20u32.to_le_bytes()); // 18 legacy bytes + glow
    }
    let flags = LL_PART_EMISSIVE_MASK | LL_PART_FOLLOW_VELOCITY_MASK | LL_PART_INTERP_COLOR_MASK | LL_PART_INTERP_SCALE_MASK;
    out.extend_from_slice(&(flags | if legacy { 0 } else { LL_PART_DATA_GLOW }).to_le_bytes());
    out.extend_from_slice(&ufix16(2.0));
    out.extend_from_slice(if wind { &[255, 255, 255, 51] } else { &[141, 15, 142, 77] });
    out.extend_from_slice(if wind { &[255, 255, 255, 0] } else { &[200, 106, 134, 0] });
    let scales = if wind {
        [0.125, MAX_PART_SCALE, 0.05, 2.5]
    } else {
        [0.5, 0.5, 0.125, 0.125]
    };
    for v in scales {
        out.push((v * 32.0) as u8);
    }
    if !legacy {
        out.extend_from_slice(&[3, 0]); // start glow 0.01, end glow 0
    }
    out
}

/// Feed the extended block through the compressed-object decoder, including
/// its position after texture data, as LLVOVolume::processUpdateMessage does.
fn compressed_scripted_particles(wind: bool, legacy: bool) -> Option<aurora_net::objects::ParticleUpdate> {
    compressed_particle_block(&scripted_particles(wind, legacy), legacy)
}

fn compressed_particle_block(block: &[u8], legacy: bool) -> Option<aurora_net::objects::ParticleUpdate> {
    let mut data = vec![0; 84];
    data[20] = LL_PCODE_VOLUME;
    data[64..68].copy_from_slice(&(if legacy { 0x8u32 } else { 0x400u32 }).to_le_bytes());
    if legacy {
        data.extend_from_slice(block);
    }
    data.push(0); // extra params
    data.extend_from_slice(&[0; 23]); // shape (demo object supplies its geometry)
    data.extend_from_slice(&0u32.to_le_bytes()); // texture entry
    if !legacy {
        data.extend_from_slice(block);
    }
    aurora_net::objects::parse_compressed(&data, 0).map(|o| o.particles)
}

/// First friend of the demo buddy list (AURORA_DEMO_PROFILE=friend).
pub const DEMO_FRIEND: Uuid = Uuid::from_u128(0xD0D0_0000_0000_0000_0000_0000_0000_0000 | 100);

pub(crate) fn u(n: u128) -> Uuid {
    Uuid::from_u128(0xD0D0_0000_0000_0000_0000_0000_0000_0000 | n)
}

/// Tiny offline attachment used to exercise outfit changes without grid assets.
pub fn outfit_attachment(item: &aurora_net::AttachRequest) -> ObjectUpdate {
    let mut o = prim(
        next_rez_local_id(),
        Vec3::ZERO,
        Quat::IDENTITY,
        Vec3::splat(0.001),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.0, 0.0, 0.0, 0.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    o.full_id = item.item_id;
    o.parent_id = 9000;
    let point = if item.point == 0 {
        ((item.flags & 0xff) as u8).max(1)
    } else {
        item.point
    };
    o.state = point.rotate_right(4);
    o.name_values = format!("AttachItemID STRING RW SV {}", item.item_id);
    // AURORA_DEMO_AVATAR_CACHE: the hair, earrings and boots it keeps are
    // drawn, so that their copies and the region's objects can be seen
    if avatar_cache::enabled() {
        let round = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
        let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
        let look = match item.item_id.as_u128() {
            717 => Some((Vec3::new(0.24, 0.24, 0.14), round, [0.957, 0.447, 0.714, 1.0])),
            718 => Some((Vec3::splat(0.05), round, [0.98, 0.85, 0.35, 1.0])),
            720 => Some((Vec3::new(0.14, 0.14, 0.3), boxp, [0.30, 0.22, 0.18, 1.0])),
            _ => None,
        };
        if let Some((scale, volume, color)) = look {
            o.scale = scale;
            o.volume = volume;
            o.texture_entry = Some(te(color, 0, false, 0.0));
        }
    }
    o
}

/// Own chest and facial attachments, including a linked skull child, for
/// the first-person visibility scenarios. No grid assets are requested.
pub fn first_person_visibility_events() -> Vec<NetEvent> {
    let volume = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut objects = Vec::new();
    for (local, point, color) in [
        (29_001, 2u8, [0.9, 0.1, 0.1, 1.0]),
        (29_002, 47, [0.9, 0.2, 0.1, 1.0]),
        (29_003, 1, [0.9, 0.8, 0.1, 1.0]),
    ] {
        let mut object = prim(
            local,
            Vec3::ZERO,
            Quat::IDENTITY,
            Vec3::splat(0.22),
            volume,
            te(color, 0, true, 0.0),
            ExtraParams::default(),
            "",
        );
        object.parent_id = 9000;
        object.state = point.rotate_right(4);
        objects.push(object);
    }
    let mut child = objects[0].clone();
    child.local_id = 29_004;
    child.full_id = action_id(child.local_id);
    child.parent_id = 29_001;
    child.position = Vec3::new(0.3, 0.0, 0.0);
    child.state = 0;
    objects.push(child);
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// Head turn and nod for testing eye-position following without camera rotation.
pub fn first_person_eye_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, RotKey};
    let mut animation = idle_animation();
    animation.base_priority = 6;
    animation.joints.clear();
    animation.joints.push(JointMotion {
        joint_name: "mHead".into(),
        priority: -1,
        rot_keys: [(0.0, 0.0), (1.0, 0.9), (2.0, 0.0), (3.0, -0.9), (4.0, 0.0)]
            .into_iter()
            .map(|(time, angle)| RotKey {
                time,
                rotation: Quat::from_rotation_z(angle) * Quat::from_rotation_y(angle * 0.6),
            })
            .collect(),
        pos_keys: Vec::new(),
    });
    animation
}

/// AURORA_DEMO_CAMERA=sit-ml-periscope: a vehicle's sit animation that
/// raises only the left system eye (mEyeLeft) to its periscope, 1.5 m above
/// the head, the right eye and the Bento eyes left in it (#4606).
/// (an id no other demo asset uses)
pub const PERISCOPE_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_4606);

/// The animation of PERISCOPE_ANIM: a position key on mEyeLeft, from its
/// rest place in `rig`.
pub fn periscope_animation(rig: &crate::scene::anim::Rig) -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey};
    let mut animation = idle_animation();
    animation.base_priority = 6;
    animation.ease_in = 0.0;
    animation.joints.clear();
    if let Some(rest) = rig.names.get("mEyeLeft").and_then(|&i| rig.local_pos.get(i)) {
        animation.joints.push(JointMotion {
            joint_name: "mEyeLeft".into(),
            priority: 5,
            rot_keys: Vec::new(),
            pos_keys: vec![PosKey {
                time: 0.0,
                position: *rest + Vec3::Z * 1.5,
            }],
        });
    }
    animation
}

/// A looping joint translation for third-person bone-camera captures.
pub fn third_person_joint_animation(joint_name: &str, joint_rest: Vec3, axis: Vec3) -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey};
    let mut animation = idle_animation();
    animation.base_priority = 6;
    animation.duration = 2.0;
    animation.loop_in = 0.0;
    animation.loop_out = 2.0;
    animation.ease_in = 0.0;
    animation.ease_out = 0.0;
    animation.joints.clear();
    animation.joints.push(JointMotion {
        joint_name: joint_name.into(),
        priority: 5,
        rot_keys: Vec::new(),
        pos_keys: [(0.0, 0.0), (0.5, 0.22), (1.0, 0.0), (1.5, -0.12), (2.0, 0.0)]
            .into_iter()
            .map(|(time, z)| PosKey {
                time,
                position: joint_rest + axis * z,
            })
            .collect(),
    });
    animation
}

/// Ground-sit fixture: the demo asset fallback is an idle, so supply a
/// folded-leg pose with a lowered pelvis without requesting a grid asset.
pub fn first_person_ground_animation() -> aurora_assets::Animation {
    let mut animation = seat_animation();
    animation.ease_in = 0.0;
    if let Some(pelvis) = animation.joints.iter_mut().find(|joint| joint.joint_name == "mPelvis") {
        for key in &mut pelvis.pos_keys {
            key.position.z = -0.65;
        }
    }
    animation
}

/// The Photo Album (FT_SNAPSHOT_CATEGORY), empty until a photo is saved.
const PHOTO_ALBUM_FOLDER: u128 = 31;

fn demo_raw() -> Llsd {
    use aurora_llsd::llsd_map;
    let folder = |id: u128, parent: u128, name: &str, t: i32| {
        llsd_map! {"folder_id" => u(id), "parent_id" => u(parent), "name" => name, "type_default" => t, "version" => 1}
    };
    let mut skel = Vec::new();
    skel.push(folder(1, 0, aurora_i18n::tr!("common-my-inventory"), 8));
    for (i, (name, t)) in [
        (aurora_i18n::tr!("common-animations"), 20),
        (aurora_i18n::tr!("demo-clothes"), 5),
        (aurora_i18n::tr!("common-landmarks"), 3),
        (aurora_i18n::tr!("common-notes"), 7),
        (aurora_i18n::tr!("common-objects"), 6),
        (aurora_i18n::tr!("common-scripts"), 10),
        (aurora_i18n::tr!("common-textures"), 0),
        (aurora_i18n::tr!("common-trash"), 14),
        (aurora_i18n::tr!("common-my-outfits"), 48),
        ("Materials", 57),
        (
            if matches!(aurora_i18n::language(), "en-GB" | "en-AU") {
                aurora_i18n::text_in("en", "common-favorites")
            } else {
                aurora_i18n::tr!("common-favorites")
            },
            23,
        ),
    ]
    .iter()
    .enumerate()
    {
        // a new account: the grid made none of the folders
        // createCommonSystemCategories adds (#5057)
        if new_account() && matches!(t, 3 | 14 | 23 | 57) {
            continue;
        }
        skel.push(folder(10 + i as u128, 1, name, *t));
    }
    skel.push(folder(PHOTO_ALBUM_FOLDER, 1, aurora_i18n::tr!("demo-photo-album"), 15));
    if !new_account() {
        skel.push(folder(
            place::SHOPS_FOLDER,
            place::LANDMARKS_FOLDER,
            aurora_i18n::tr!("common-shopping"),
            -1,
        ));
    }
    if place::many_landmarks() && !new_account() {
        skel.push(folder(
            place::CLUBS_FOLDER,
            place::LANDMARKS_FOLDER,
            aurora_i18n::tr!("demo-map-clubs"),
            -1,
        ));
        skel.push(folder(
            place::BEACHES_FOLDER,
            place::LANDMARKS_FOLDER,
            aurora_i18n::tr!("demo-map-beaches"),
            -1,
        ));
        skel.push(folder(
            place::WALKS_FOLDER,
            place::LANDMARKS_FOLDER,
            aurora_i18n::tr!("demo-map-walks"),
            -1,
        ));
        skel.push(folder(
            place::MARKETS_FOLDER,
            place::LANDMARKS_FOLDER,
            aurora_i18n::tr!("demo-map-markets"),
            -1,
        ));
    }
    if env::enabled() {
        skel.push(env::settings_folder(u(1)));
    }
    // AURORA_DEMO_PEOPLE: its friends and their rights
    let people = people::friends();
    let mut buddies: Vec<Llsd> = (0..4)
        .map(|i| u(100 + i))
        .filter(|id| people.iter().all(|(f, _, _)| f != id) && !people::hides_buddy(id))
        .map(|id| {
            let i = (id.as_u128() & 0xFF) as usize - 100;
            llsd_map! {"buddy_id" => id, "buddy_rights_given" => [1, 3, 7, 0][i], "buddy_rights_has" => if i.is_multiple_of(2) { 3 } else { 1 }}
        })
        .collect();
    buddies.extend(
        people
            .into_iter()
            .map(|(id, given, has)| llsd_map! {"buddy_id" => id, "buddy_rights_given" => given, "buddy_rights_has" => has}),
    );
    // AURORA_DEMO_SHARE=multi: dozens of Orion-like friends for the Share picker
    buddies.extend(share::friends().into_iter().map(|(id, given, has)| {
        llsd_map! {"buddy_id" => id, "buddy_rights_given" => given, "buddy_rights_has" => has}
    }));
    let mut raw = llsd_map! {
        "inventory-root" => Llsd::Array(vec![llsd_map!{"folder_id" => u(1)}]),
        // an adult account that wants every rating (the search window's boxes);
        // AURORA_DEMO_LURE=exceeded: it wants General and Moderate only,
        // =blocked: it is not adult
        "agent_access_max" => demo_access().0,
        "agent_region_access" => demo_access().1,
        "inventory-skeleton" => Llsd::Array(skel),
        "buddy-list" => Llsd::Array(buddies),
        "classified_categories" => Llsd::Array(
            [(1, aurora_i18n::tr!("common-shopping-2")), (2, "Land Rental"), (3, "Property Rental"), (4, aurora_i18n::tr!("demo-special-attraction"))]
                .into_iter()
                .map(|(id, name)| llsd_map! {"category_id" => id, "category_name" => name})
                .collect(),
        ),
    };
    if env::enabled()
        && let Llsd::Map(m) = &mut raw
    {
        env::library_login(m);
    }
    // Exercise the login clock correction on the normal LoggedIn path.
    if std::env::var("AURORA_DEMO_EVENT_TIMES").as_deref() == Ok("grid-behind") {
        let seconds = crate::ui::bars::clock::now_unix().saturating_sub(3600);
        raw.insert("seconds_since_epoch", seconds.to_string());
    }
    // AURORA_DEMO_CHATLOG=service:skew: the computer behind the grid (#4233)
    if chatlog::service_skew() {
        let seconds = crate::ui::bars::clock::now_unix().saturating_add(chatlog::SKEW_SECS);
        raw.insert("seconds_since_epoch", seconds.to_string());
    }
    // AURORA_DEMO_PEOPLE's groups tab: "3 groups out of 42"
    if let Some(limit) = people::group_limit()
        && let Llsd::Map(m) = &mut raw
    {
        m.insert("max-agent-groups".to_owned(), Llsd::from(limit));
    }
    // service:refine: the slow login's provisional clock reading (#6215)
    if chatlog::service_refine() {
        let seconds = crate::ui::bars::clock::now_unix().saturating_sub(8);
        raw.insert("seconds_since_epoch", seconds.to_string());
    }
    // AURORA_DEMO_GROUP_CREATE: the membership's fee and group limit
    for (key, value) in group::login_benefits().unwrap_or_default() {
        raw.insert(key, value);
    }
    raw
}

/// Fake replies for name / inventory requests in demo mode.
/// Demo residents and groups (block list and group chat).
pub const DEMO_AGENT: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0001);
pub const DEMO_LOUP: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0002);
pub const DEMO_NOVA: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0003);
pub const DEMO_TESS: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0004);
pub const DEMO_GROUP1: Uuid = Uuid::from_u128(0x6E00_0000_0000_0000_0000_0000_0000_0001);
pub const DEMO_GROUP2: Uuid = Uuid::from_u128(0x6E00_0000_0000_0000_0000_0000_0000_0002);
/// Hidden from the profile (Contacts › Groups shows it in the other color).
pub const DEMO_GROUP3: Uuid = Uuid::from_u128(0x6E00_0000_0000_0000_0000_0000_0000_0003);
/// AURORA_DEMO_CONV=noms: residents and a conference whose names do not fit
/// in the lists (long display name and username, wide letters, long title).
pub const DEMO_LONG_NAME: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0010);
pub const DEMO_WIDE_NAME: Uuid = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0011);
pub const DEMO_LONG_SESSION: Uuid = Uuid::from_u128(0x6E00_0000_0000_0000_0000_0000_0000_0010);
const LONG_SESSION_NAME: &str = "The Honourable Society of Extremely Long Conference Names (Northern Chapter)";

/// (legacy first, legacy last, display name) of the long-named residents.
fn long_name(id: &Uuid) -> Option<(&'static str, &'static str, &'static str)> {
    match *id {
        DEMO_LONG_NAME => Some((
            "Maximilienne",
            "Wolfeschlegelsteinhausen",
            "Maximilienne ♪ the Wandering Northern Aurora Wolf",
        )),
        DEMO_WIDE_NAME => Some(("wwwmmmwwwmmmwwwmmm", "Resident", "ŴŴŴ ÆØÅ MMMMWWWWMMMM ŒŒŒŒ")),
        _ => None,
    }
}

/// AURORA_DEMO_CONV=names[:narrow|wide]: the long names scenario, and the
/// sizes of the Conversations and People windows it is shown in.
pub fn long_names_scenario() -> Option<(egui::Vec2, egui::Vec2)> {
    let v = std::env::var("AURORA_DEMO_CONV").ok()?;
    let (mode, width) = v.split_once(':').unwrap_or((v.as_str(), ""));
    if !matches!(mode, "names" | "noms") {
        return None;
    }
    let size = |w, h| egui::vec2(w, h);
    Some(match width {
        "narrow" | "etroit" => (size(400.0, 300.0), size(230.0, 420.0)),
        "wide" | "large" => (size(900.0, 360.0), size(520.0, 420.0)),
        _ => (size(600.0, 360.0), size(330.0, 420.0)),
    })
}

/// AURORA_DEMO_CONV=many: more conversations than the list of the
/// Conversations window shows at once.
pub const MANY_CONVERSATIONS: u32 = 24;

pub fn many_conversation(i: u32) -> Uuid {
    Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0001_0000_0000 | i as u128)
}

pub fn many_conversations_scenario() -> bool {
    std::env::var("AURORA_DEMO_CONV").is_ok_and(|v| v == "many")
}

/// One instant message from each of `MANY_CONVERSATIONS` residents.
pub fn many_conversation_events(agent: Uuid) -> Vec<NetEvent> {
    (0..MANY_CONVERSATIONS)
        .map(|i| {
            NetEvent::InstantMessage(aurora_net::InstantMessage {
                from_agent_id: many_conversation(i),
                from_name: format!("Resident{:02} Demo", i + 1),
                to_agent_id: agent,
                dialog: 0,
                session_id: Uuid::nil(),
                message: aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset").into(),
                offline: false,
                from_group: false,
                binary_bucket: Vec::new(),
                timestamp: 0,
            })
        })
        .collect()
}

/// AURORA_DEMO_FLASH=1: Tess writes to us every 8 seconds from the 10th
/// (`ui/chat/flash.rs`): with another conversation shown, her entry
/// flashes. The message due at `secs` seconds of the session, once.
pub fn flash_message(agent: Uuid, secs: f64) -> Option<NetEvent> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SENT: AtomicU64 = AtomicU64::new(0);
    if std::env::var("AURORA_DEMO_FLASH").is_err() || secs < 10.0 {
        return None;
    }
    let due = ((secs - 10.0) / 8.0) as u64 + 1;
    if SENT.swap(due, Ordering::Relaxed) == due {
        return None;
    }
    Some(NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: DEMO_TESS,
        from_name: "Tess Touch".into(),
        to_agent_id: agent,
        dialog: 0,
        session_id: Uuid::from_u128(agent.as_u128() ^ DEMO_TESS.as_u128()),
        message: aurora_i18n::tr!("demo-flash-message", n = due as i64),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    }))
}

/// AURORA_DEMO_SNOOZE=<seconds>[,auto][,ask]: a group chat's snooze
/// (`world/groups.rs`). Tess writes in the Aurora Builders chat every 6
/// seconds from the 10th in world; a snooze lasts `<seconds>` instead of
/// the setting's minutes, to watch it end; `auto` snoozes that chat by
/// itself at the 14th second; `ask` asks the duration first, as the setting
/// would, in minutes (`<seconds>` rounded up).
#[derive(Clone, Copy)]
struct SnoozeScene {
    seconds: u32,
    auto: bool,
    ask: bool,
}

fn snooze_scenario() -> Option<SnoozeScene> {
    static SCENE: std::sync::OnceLock<Option<SnoozeScene>> = std::sync::OnceLock::new();
    *SCENE.get_or_init(|| {
        let v = std::env::var("AURORA_DEMO_SNOOZE").ok()?;
        let mut parts = v.split(',').map(str::trim);
        let seconds = parts.next()?.parse().ok()?;
        let flags: Vec<&str> = parts.collect();
        Some(SnoozeScene {
            seconds,
            auto: flags.contains(&"auto"),
            ask: flags.contains(&"ask"),
        })
    })
}

/// The snooze's duration of `AURORA_DEMO_SNOOZE`.
pub fn snooze_seconds() -> Option<u32> {
    snooze_scenario().map(|s| s.seconds)
}

/// `AURORA_DEMO_SNOOZE=…,ask`: the duration is asked at each snooze.
pub fn snooze_ask() -> bool {
    snooze_scenario().is_some_and(|s| s.ask)
}

/// Seconds since the scenario's first look, made in world.
fn snooze_clock() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

/// `AURORA_DEMO_SNOOZE=…,auto`: true once, when the demo snoozes the group
/// chat itself. Asked every frame in world.
pub fn snooze_now() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    snooze_scenario().is_some_and(|s| s.auto) && snooze_clock() >= 14.0 && !DONE.swap(true, Ordering::Relaxed)
}

/// `AURORA_DEMO_SNOOZE`: Tess's message in the group chat now due, once.
/// Asked every frame in world.
pub fn snooze_message(agent: Uuid) -> Option<NetEvent> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SENT: AtomicU64 = AtomicU64::new(0);
    snooze_scenario()?;
    let secs = snooze_clock();
    if secs < 10.0 {
        return None;
    }
    let due = ((secs - 10.0) / 6.0) as u64 + 1;
    if SENT.swap(due, Ordering::Relaxed) == due {
        return None;
    }
    Some(NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: DEMO_TESS,
        from_name: "Tess Touch".into(),
        to_agent_id: agent,
        dialog: 17,
        session_id: DEMO_GROUP1,
        message: aurora_i18n::tr!("demo-snooze-message", n = due as i64),
        offline: false,
        from_group: false,
        binary_bucket: b"Aurora Builders\0".to_vec(),
        timestamp: 0,
    }))
}

/// AURORA_DEMO_CONV_PREVIEWS=net: the previews of the demo's links come from
/// the real sites; otherwise the demo makes them (`link_preview::demo`).
pub fn previews_offline() -> bool {
    static NET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !*NET.get_or_init(|| std::env::var("AURORA_DEMO_CONV_PREVIEWS").is_ok_and(|v| v == "net"))
}

/// AURORA_DEMO_CONV_PREVIEWS=services: the made-up Nextcloud of the demo's
/// links is one of the picture sites (#1063), without being added to the
/// user's settings.
pub fn picture_sites() -> &'static [&'static str] {
    let on =
        std::env::var_os("AURORA_DEMO").is_some() && std::env::var("AURORA_DEMO_CONV_PREVIEWS").is_ok_and(|v| v.starts_with("services"));
    if on { &["cloud.example.org"] } else { &[] }
}

/// AURORA_DEMO_GIFS: the GIF picker of the Conversations field (#932).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gifs {
    /// `1` / `open`: open on GIPHY's trending, made here.
    Open,
    /// `klipy`: open on KLIPY's tab, a category searched.
    Klipy,
    /// `sent`: the first GIF sent, its preview under the message.
    Sent,
    /// `recent`: open on the Recent tab, five GIFs sent before.
    Recent,
    /// `menu`: the GIF button's right-click menu open.
    Menu,
    /// `nokey`: the real settings, no key: no button.
    NoKey,
    /// `net`: open, the real services with the keys of Preferences.
    Net,
}

impl Gifs {
    /// The picker answers with the demo's GIFs, as if both services had a
    /// key (the button shows).
    pub fn made_here(self) -> bool {
        !matches!(self, Gifs::NoKey | Gifs::Net)
    }
}

pub fn gifs_scenario() -> Option<Gifs> {
    static MODE: std::sync::OnceLock<Option<Gifs>> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("AURORA_DEMO_GIFS").ok()?.trim() {
        "1" | "open" => Some(Gifs::Open),
        "klipy" => Some(Gifs::Klipy),
        "sent" => Some(Gifs::Sent),
        "recent" => Some(Gifs::Recent),
        "menu" => Some(Gifs::Menu),
        "nokey" => Some(Gifs::NoKey),
        "net" => Some(Gifs::Net),
        other => {
            log::warn!("AURORA_DEMO_GIFS={other}: unknown");
            None
        }
    })
}

/// Whether `AURORA_DEMO_RECENT_EMOJIS` is set: the row is shown then.
pub fn recent_emojis_on() -> bool {
    std::env::var_os("AURORA_DEMO_RECENT_EMOJIS").is_some()
}

/// AURORA_DEMO_EMOJI_TOGGLE=right-click|arrow|off: what turns the recent
/// emojis' row for the run, in place of Preferences › Chat's `chosen`;
/// nothing saved. Read once (asked every frame).
pub fn emoji_toggle_or(chosen: crate::settings::RecentEmojisToggle) -> crate::settings::RecentEmojisToggle {
    use crate::settings::RecentEmojisToggle;
    static MODE: std::sync::OnceLock<Option<RecentEmojisToggle>> = std::sync::OnceLock::new();
    let mode = *MODE.get_or_init(|| match std::env::var("AURORA_DEMO_EMOJI_TOGGLE").ok()?.trim() {
        "right-click" => Some(RecentEmojisToggle::RightClick),
        "arrow" => Some(RecentEmojisToggle::Arrow),
        "off" => Some(RecentEmojisToggle::Off),
        other => {
            log::warn!("AURORA_DEMO_EMOJI_TOGGLE={other}: unknown");
            None
        }
    });
    mode.unwrap_or(chosen)
}

/// AURORA_DEMO_RECENT_EMOJIS=1|<emojis>: the row by the chat fields, the
/// given emojis or a full row, shown even though Preferences › Chat keeps it
/// off by default; unset, it starts empty as a new account's.
pub fn recent_emojis() -> String {
    match std::env::var("AURORA_DEMO_RECENT_EMOJIS") {
        Ok(v) if v.trim() == "1" => "🌟🐱🍕🎶🌈☕🤔😎🥳😍👏😢🙏🎉😅🔥👍❤😭😂".to_owned(),
        Ok(v) => v,
        Err(_) => String::new(),
    }
}

/// AURORA_DEMO_CONV=bubbles[:busy|:group|:local|:legacy]: the
/// Conversations window as a messenger (ui/chat/bubbles.rs). Without a
/// suffix the conversation with an online friend, over two days; `busy` the
/// one with a resident nearby in do not disturb, after their automatic
/// response; `group` the demo group chat; `local` the nearby chat; `legacy`
/// the friend's conversation in the legacy lines (`ChatStyle::Legacy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bubbles {
    Friend,
    Busy,
    Group,
    Local,
    Legacy,
}

pub fn bubbles_scenario() -> Option<Bubbles> {
    if let Some(scene) = aurora_scenario() {
        return Some(scene.view);
    }
    let v = std::env::var("AURORA_DEMO_CONV").ok()?;
    Some(match v.strip_prefix("bubbles")? {
        "" => Bubbles::Friend,
        ":busy" => Bubbles::Busy,
        ":group" => Bubbles::Group,
        ":local" => Bubbles::Local,
        ":legacy" => Bubbles::Legacy,
        _ => return None,
    })
}

/// `AURORA_DEMO_CONV_POPOUT=1|option|nearby|nearby-out|nearby-closed` (with `AURORA_DEMO_CONV=aurora…` or
/// `bubbles…`): conversations in their own windows (#717).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popout {
    /// The friend's IM and the Aurora Builders group popped out by hand.
    Hand,
    /// The option on, and the group opened as from a notification.
    Option,
    /// Nearby chat alone, before any private or group conversation opens.
    Nearby,
    /// The same nearby chat detached into its own window.
    NearbyOut,
    /// That window closed at frame 760, then the Conversations button
    /// pressed at frame 900 (#6938).
    NearbyClosed,
}

pub fn popout_scenario() -> Option<Popout> {
    match std::env::var("AURORA_DEMO_CONV_POPOUT").ok()?.trim() {
        "option" => Some(Popout::Option),
        "nearby" => Some(Popout::Nearby),
        "nearby-out" => Some(Popout::NearbyOut),
        "nearby-closed" => Some(Popout::NearbyClosed),
        "" | "0" => None,
        _ => Some(Popout::Hand),
    }
}

/// The conversation of the scenario shown in the window.
pub fn bubbles_conversation(view: Bubbles) -> Option<Uuid> {
    match view {
        Bubbles::Friend | Bubbles::Legacy => Some(DEMO_FRIEND),
        Bubbles::Busy => Some(DEMO_NOVA),
        Bubbles::Group => Some(DEMO_GROUP1),
        Bubbles::Local => None,
    }
}

/// What the network says for the scenario: a resident in the region playing the
/// do not disturb animation; a few lines of
/// nearby chat from residents and an object.
pub fn bubbles_events() -> Vec<NetEvent> {
    let mut ev = vec![
        NetEvent::CoarseLocations {
            handle: HANDLE,
            positions: vec![
                (DEMO_TESS, Vec3::new(96.0, 150.0, 28.0)),
                (DEMO_NOVA, Vec3::new(150.0, 140.0, 24.0)),
            ],
        },
        NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: DEMO_NOVA,
            anims: vec![(crate::world::status::ANIM_DO_NOT_DISTURB, 1)],
        },
    ];
    let say = |from: Uuid, name: &str, text: &str, object: bool| {
        NetEvent::Chat(aurora_net::ChatMessage {
            from_name: name.into(),
            source_id: from,
            owner_id: Uuid::nil(),
            source_type: if object {
                aurora_net::ChatSourceType::Object
            } else {
                aurora_net::ChatSourceType::Agent
            },
            chat_type: aurora_net::ChatType::Normal,
            region: Some(HANDLE),
            position: Vec3::ZERO,
            message: text.into(),
        })
    };
    ev.push(say(
        DEMO_NOVA,
        aurora_i18n::tr!("demo-nova-example"),
        aurora_i18n::tr!("demo-bubbles-local-1"),
        false,
    ));
    ev.push(say(
        DEMO_NOVA,
        aurora_i18n::tr!("demo-nova-example"),
        aurora_i18n::tr!("demo-bubbles-local-2"),
        false,
    ));
    ev.push(say(
        u(200),
        aurora_i18n::tr!("common-demo-hud"),
        aurora_i18n::tr!("demo-bubbles-local-3"),
        true,
    ));
    ev
}

/// `AURORA_DEMO_CHAT_LINES=1|legacy|volumes|emoji`: nearby chat said at the
/// arrival, to see the lines above the chat bar (`ui/chat/console.rs`): two
/// lines of one resident, an emote, an object's line, a long line with a
/// link, a shout. `legacy` shows them as the Legacy Viewer's lines for the
/// session (nothing is saved). `emoji` shows a line and its sender's name
/// with colour emoji, the same in both styles. An optional `:0` through `:50`
/// overrides the maximum wrapped text lines for this demo. Some(true) for
/// `legacy`. `stagger` and `legacy:stagger` say them one at a time
/// (`chat_lines_due`).
pub fn chat_lines_scenario() -> Option<bool> {
    let mode = std::env::var("AURORA_DEMO_CHAT_LINES").ok()?;
    match mode.split(':').next()? {
        "legacy" => Some(true),
        "" | "0" => None,
        _ => Some(false),
    }
}

/// `AURORA_DEMO_CHAT_LINES=stagger|legacy:stagger`: the lines are said one
/// at a time instead of at the arrival.
fn chat_lines_stagger() -> bool {
    std::env::var("AURORA_DEMO_CHAT_LINES").is_ok_and(|mode| mode.ends_with("stagger"))
}

/// `AURORA_DEMO_CHAT_LINES=emoji|legacy:emoji`: the line of the scenario
/// holds colour emoji, in its text and in its sender's name (#5097).
fn chat_lines_emoji() -> bool {
    std::env::var("AURORA_DEMO_CHAT_LINES").is_ok_and(|mode| mode.split(':').any(|part| part == "emoji"))
}

/// `AURORA_DEMO_CHAT_LINES=stagger`: the scenario's next line now due, once:
/// one every 2 s from 3 s after the first look in world, so that each
/// leaves on its own at the end of its fade, as in a busy region (#2544:
/// the others moved for a frame). Asked every frame in world.
pub fn chat_lines_due() -> Option<NetEvent> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SAID: AtomicUsize = AtomicUsize::new(0);
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    if chat_lines_scenario().is_none() || !chat_lines_stagger() {
        return None;
    }
    let secs = START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64();
    if secs < 3.0 {
        return None;
    }
    let due = ((secs - 3.0) / 2.0) as usize + 1;
    let said = SAID.load(Ordering::Relaxed);
    if said >= due {
        return None;
    }
    let line = chat_lines_said().into_iter().nth(said)?;
    SAID.store(said + 1, Ordering::Relaxed);
    Some(line)
}

pub fn chat_lines_limit() -> Option<u32> {
    let mode = std::env::var("AURORA_DEMO_CHAT_LINES").ok()?;
    mode.split_once(':')?.1.parse::<u32>().ok().map(|lines| lines.min(50))
}

/// Show the same six messages in Conversations and above the bar (#1323).
pub fn chat_volume_comparison() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("AURORA_DEMO").is_some()
            && std::env::var("AURORA_DEMO_CHAT_LINES").is_ok_and(|mode| mode.split(':').next() == Some("volumes"))
    })
}

pub fn chat_lines_events() -> Vec<NetEvent> {
    if chat_lines_stagger() {
        return Vec::new();
    }
    chat_lines_said()
}

/// The lines of `AURORA_DEMO_CHAT_LINES`, in the order they are said.
fn chat_lines_said() -> Vec<NetEvent> {
    let object = Uuid::from_u128(0xC4A7_0000_0000_0000_0000_0000_0000_0001);
    let nova = aurora_i18n::tr!("demo-nova-example");
    let orion = aurora_i18n::tr!("demo-orion-example");
    let say = |from: Uuid, name: &str, text: &str, object: bool, chat_type| {
        NetEvent::Chat(aurora_net::ChatMessage {
            from_name: name.into(),
            source_id: from,
            owner_id: Uuid::nil(),
            source_type: if object {
                aurora_net::ChatSourceType::Object
            } else {
                aurora_net::ChatSourceType::Agent
            },
            chat_type,
            region: Some(HANDLE),
            position: Vec3::ZERO,
            message: text.into(),
        })
    };
    let normal = aurora_net::ChatType::Normal;
    if chat_volume_comparison() {
        return [
            (normal, aurora_i18n::tr!("demo-bubbles-local-1")),
            (aurora_net::ChatType::Whisper, aurora_i18n::tr!("demo-aurora-local-own-whisper")),
            (aurora_net::ChatType::Shout, aurora_i18n::tr!("demo-aurora-local-own-shout")),
        ]
        .into_iter()
        .flat_map(|(volume, text)| {
            [
                say(DEMO_AGENT, "Aurora Demo", text, false, volume),
                say(object, aurora_i18n::tr!("common-demo-hud"), text, true, volume),
            ]
        })
        .collect();
    }
    if chat_lines_emoji() {
        let name = format!("{nova} 🫶");
        return vec![say(DEMO_NOVA, &name, "Colour emoji: 🫶 ❤️ 😀 👍", false, normal)];
    }
    vec![
        say(DEMO_NOVA, nova, aurora_i18n::tr!("demo-bubbles-local-1"), false, normal),
        say(DEMO_NOVA, nova, aurora_i18n::tr!("demo-bubbles-local-2"), false, normal),
        say(DEMO_FRIEND, orion, aurora_i18n::tr!("demo-chat-lines-emote"), false, normal),
        say(
            object,
            aurora_i18n::tr!("common-demo-hud"),
            aurora_i18n::tr!("demo-bubbles-local-3"),
            true,
            normal,
        ),
        say(DEMO_FRIEND, orion, aurora_i18n::tr!("demo-chat-lines-long"), false, normal),
        say(
            DEMO_NOVA,
            nova,
            aurora_i18n::tr!("demo-chat-lines-shout"),
            false,
            aurora_net::ChatType::Shout,
        ),
    ]
}

/// `AURORA_DEMO_EMOTES=aurora|compact[:on]`: the nearby chat in the
/// Conversations window of that style, where a resident says a line, an
/// emote and another line, then another resident an emote and a line.
/// `on` groups the emotes with their sender's messages for the run
/// (Preferences > Chat), nothing saved; the option is the Aurora style's,
/// so `compact:on` shows Compact unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmotesScene {
    pub style: crate::settings::ChatStyle,
    pub on: bool,
}

pub fn emotes_scene() -> Option<EmotesScene> {
    parse_emotes(&std::env::var("AURORA_DEMO_EMOTES").ok()?)
}

fn parse_emotes(v: &str) -> Option<EmotesScene> {
    use crate::settings::ChatStyle;
    let mut flags = v.trim().split(':');
    let style = match flags.next()? {
        "aurora" | "1" => ChatStyle::Aurora,
        "compact" => ChatStyle::Compact,
        _ => return None,
    };
    Some(EmotesScene {
        style,
        on: flags.any(|f| f == "on"),
    })
}

/// The emotes are grouped by the scenario.
pub fn emotes_grouped() -> bool {
    emotes_scene().is_some_and(|s| s.on)
}

fn emotes_events() -> Vec<NetEvent> {
    use aurora_i18n::tr;
    let say = |from: Uuid, name: &str, text: &str| {
        NetEvent::Chat(aurora_net::ChatMessage {
            from_name: name.into(),
            source_id: from,
            owner_id: Uuid::nil(),
            source_type: aurora_net::ChatSourceType::Agent,
            chat_type: aurora_net::ChatType::Normal,
            position: Vec3::ZERO,
            message: text.into(),
            region: Some(HANDLE),
        })
    };
    let (nova, orion) = (tr!("demo-nova-example"), tr!("demo-orion-example"));
    vec![
        say(DEMO_NOVA, nova, tr!("demo-bubbles-local-1")),
        say(DEMO_NOVA, nova, tr!("demo-emotes-nova")),
        say(DEMO_NOVA, nova, tr!("demo-bubbles-local-2")),
        say(DEMO_FRIEND, orion, tr!("demo-chat-lines-emote")),
        say(DEMO_FRIEND, orion, tr!("demo-emotes-orion")),
    ]
}

/// The lines said before the scenario starts (yesterday's among them) and
/// ours: they are written in the conversations as they would have been.
pub fn bubbles_lines(world: &mut crate::world::World, view: Bubbles) {
    use crate::world::{ChatKind, ChatLine, Origin};
    let now = std::time::SystemTime::now();
    let ago = |minutes: u64| now - std::time::Duration::from_secs(minutes * 60);
    let me = world.own_name();
    let line = |time, from: &str, source: Uuid, kind, text: &str| ChatLine {
        time,
        from: from.to_owned(),
        text: text.to_owned(),
        kind,
        source,
        origin: Origin::Live,
        blocked: false,
        beyond_range: false,
        speaker: Default::default(),
        private_history: false,
    };
    match view {
        Bubbles::Friend | Bubbles::Legacy => {
            let friend = DEMO_FRIEND;
            let name = "Nova Example";
            // AURORA_DEMO_CONV_EMOJI=1: messages of emoji alone, drawn large
            // (#483), among the others
            let emoji_lines = std::env::var("AURORA_DEMO_CONV_EMOJI").is_ok().then(|| {
                [
                    line(ago(10), name, friend, ChatKind::Im, "🎉🎶🐺"),
                    line(ago(3), &me, Uuid::nil(), ChatKind::OWN, "👍"),
                ]
            });
            let mut lines = vec![
                line(
                    ago(26 * 60),
                    &me,
                    Uuid::nil(),
                    ChatKind::OWN,
                    aurora_i18n::tr!("demo-bubbles-concert"),
                ),
                line(ago(26 * 60 - 3), name, friend, ChatKind::Im, aurora_i18n::tr!("demo-bubbles-cant")),
                line(ago(12), name, friend, ChatKind::Im, aurora_i18n::tr!("demo-bubbles-sorry")),
                line(ago(11), name, friend, ChatKind::Im, aurora_i18n::tr!("demo-bubbles-join")),
                line(ago(2), &me, Uuid::nil(), ChatKind::OWN, aurora_i18n::tr!("demo-bubbles-coming")),
                line(ago(1), &me, Uuid::nil(), ChatKind::OWN, aurora_i18n::tr!("demo-bubbles-send-tp")),
            ];
            // AURORA_DEMO_CONV_QUOTE=1: Nova quotes the two messages of the
            // day before, and we quote her last one (`ui/chat/quote.rs`)
            if std::env::var("AURORA_DEMO_CONV_QUOTE").is_ok() {
                lines[2].text = format!("> {}\n> {}\n{}", lines[0].text, lines[1].text, lines[2].text);
                lines[4].text = format!("> {}\n{}", lines[3].text, lines[4].text);
            }
            if let Some(extra) = emoji_lines {
                lines.splice(4..4, extra);
            }
            // AURORA_DEMO_CONV_PREVIEWS=1|states|videos|clips: links with their
            // cards (#538, #739, #848), made here without network
            // (`link_preview::demo`)
            let preview_lines = std::env::var("AURORA_DEMO_CONV_PREVIEWS").ok().map(|mode| {
                let with = |key: &str, url: &str| format!("{key} {url}");
                if mode == "net" {
                    // real sites: a site to click on, a YouTube video
                    vec![
                        line(
                            ago(9),
                            name,
                            friend,
                            ChatKind::Im,
                            "https://upload.wikimedia.org/wikipedia/commons/2/2c/Rotating_earth_%28large%29.gif",
                        ),
                        line(
                            ago(8),
                            name,
                            friend,
                            ChatKind::Im,
                            "https://upload.wikimedia.org/wikipedia/commons/4/47/PNG_transparency_demonstration_1.png",
                        ),
                        line(
                            ago(7),
                            &me,
                            Uuid::nil(),
                            ChatKind::OWN,
                            "https://www.youtube.com/watch?v=jNQXAC9IVRw&t=5s",
                        ),
                    ]
                } else if let Some(only) = mode.strip_prefix("links") {
                    let only = only.trim_start_matches(':');
                    [
                        ("gif", "https://i.gyazo.com/demo-dance.gif"),
                        ("image", "https://i.imgur.com/demo-outfit.jpg"),
                        ("video", "https://youtu.be/jNQXAC9IVRw"),
                    ]
                    .into_iter()
                    .filter(|(kind, _)| only.is_empty() || only == *kind)
                    .enumerate()
                    .map(|(i, (kind, url))| {
                        let text = if kind == "image" {
                            with(aurora_i18n::tr!("demo-previews-outfit"), url)
                        } else {
                            url.to_owned()
                        };
                        line(ago(8 - i as u64), name, friend, ChatKind::Im, &text)
                    })
                    .collect()
                } else if mode == "videos" {
                    // a 4:3 clip and an upright short (#848)
                    vec![
                        line(
                            ago(8),
                            name,
                            friend,
                            ChatKind::Im,
                            &with(aurora_i18n::tr!("demo-previews-teaser"), "https://youtu.be/jNQXAC9IVRw"),
                        ),
                        line(ago(5), &me, Uuid::nil(), ChatKind::OWN, "https://youtube.com/shorts/DemoShort01"),
                    ]
                } else if mode == "clips" {
                    // video files and an animated WebP (#983): an unknown
                    // site's .mp4 stays a link, a GIPHY WebP, then the
                    // video cards in sight: a Gyazo video capture (its
                    // thumbnail from the saved answer), an Imgur .gifv
                    vec![
                        line(ago(9), name, friend, ChatKind::Im, "https://videos.example.net/clip.mp4"),
                        line(ago(8), name, friend, ChatKind::Im, "https://media.giphy.com/media/demo/giphy.webp"),
                        line(
                            ago(7),
                            name,
                            friend,
                            ChatKind::Im,
                            "https://gyazo.com/9f8e7d6c5b4a39281706f5e4d3c2b1a0",
                        ),
                        line(ago(6), &me, Uuid::nil(), ChatKind::OWN, "https://i.imgur.com/DemoClp.gifv"),
                    ]
                } else if let Some(only) = mode.strip_prefix("services") {
                    // the pages of image services (#923) and the posts of
                    // Bluesky and X (#1051), from saved answers: a removed
                    // screenshot and a text post first (no card), then a
                    // picture per service, the labelled Bluesky post's
                    // blurred, then the shares of a folder (no picture) and
                    // of a picture on a self-hosted Nextcloud (#1063);
                    // `services:gyazo,imgur` keeps those services only
                    let only: Vec<&str> = only.trim_start_matches(':').split(',').filter(|s| !s.is_empty()).collect();
                    [
                        ("none", "https://prnt.sc/removed1"),
                        ("none", "https://redd.it/demo02"),
                        ("gyazo", "https://gyazo.com/0a1b2c3d4e5f60718293a4b5c6d7e8f9"),
                        ("flickr", "https://flic.kr/p/2nDemoAb"),
                        ("imgur", "https://imgur.com/a/DemoAlb"),
                        ("lightshot", "https://prnt.sc/demo42"),
                        ("reddit", "https://www.reddit.com/r/AuroraDemo/comments/demo01/a_new_build/"),
                        ("bluesky", "https://bsky.app/profile/aurora-demo.bsky.social/post/3demopost2abc"),
                        ("x", "https://x.com/AuroraDemo/status/1850000000000000001"),
                        ("bluesky", "https://bsky.app/profile/aurora-demo.bsky.social/post/3demolabelled"),
                        ("nextcloud", "https://cloud.example.org/s/DemoFolder3Pq9"),
                        ("nextcloud", "https://cloud.example.org/s/DemoShare7xKq2"),
                    ]
                    .iter()
                    .filter(|(key, _)| only.is_empty() || only.contains(key))
                    .map(|(_, url)| url)
                    .enumerate()
                    .map(|(i, url)| {
                        let (who, id, kind) = if i % 2 == 1 {
                            (me.as_str(), Uuid::nil(), ChatKind::OWN)
                        } else {
                            (name, friend, ChatKind::Im)
                        };
                        // half a minute apart from 9 minutes ago: the twelve
                        // links stay before the last lines of the scenario
                        let at = now - std::time::Duration::from_secs(540u64.saturating_sub(30 * i as u64));
                        line(at, who, id, kind, url)
                    })
                    .collect()
                } else if mode == "states" {
                    vec![
                        line(ago(9), name, friend, ChatKind::Im, "https://i.imgur.com/loading-poster.png"),
                        line(ago(8), name, friend, ChatKind::Im, "https://i.imgur.com/missing-poster.png"),
                        line(ago(7), name, friend, ChatKind::Im, "https://i.imgur.com/large-poster.png"),
                    ]
                } else {
                    // the picture and the video last: in sight when the
                    // conversation opens at its end
                    vec![
                        line(
                            ago(9),
                            name,
                            friend,
                            ChatKind::Im,
                            &with(aurora_i18n::tr!("demo-previews-stage"), "http://pics.example.net/scene.png"),
                        ),
                        line(ago(8), name, friend, ChatKind::Im, "https://i.gyazo.com/demo-dance.gif"),
                        line(
                            ago(7),
                            name,
                            friend,
                            ChatKind::Im,
                            &with(aurora_i18n::tr!("demo-previews-outfit"), "https://i.imgur.com/demo-outfit.jpg"),
                        ),
                        line(
                            ago(6),
                            &me,
                            Uuid::nil(),
                            ChatKind::OWN,
                            &with(aurora_i18n::tr!("demo-previews-teaser"), "https://youtu.be/jNQXAC9IVRw"),
                        ),
                    ]
                }
            });
            if let Some(extra) = preview_lines {
                let at = lines.len() - 2;
                lines.splice(at..at, extra);
            }
            for l in lines {
                world.conversation_line(friend, l);
            }
        }
        Bubbles::Busy => {
            // ours, before her automatic response (which the events bring)
            world.conversation_line(
                DEMO_NOVA,
                line(ago(1), &me, Uuid::nil(), ChatKind::OWN, aurora_i18n::tr!("demo-bubbles-free")),
            );
            // her automatic response, as world/status.rs writes it
            let reply = aurora_i18n::tr!(
                "world-status-auto-response",
                value0 = aurora_i18n::tr!("demo-bubbles-busy-reply").to_string()
            );
            world.conversation_line(DEMO_NOVA, line(now, "Tess Touch", DEMO_NOVA, ChatKind::Im, &reply));
        }
        Bubbles::Group | Bubbles::Local => {}
    }
}

/// AURORA_DEMO_CONV_SCROLL=up|new: the friend's conversation (the one
/// `AURORA_DEMO_CONV=aurora`, `bubbles` or `bubbles:legacy` shows) a few
/// screens long, shown from its top (`ui/chat/latest.rs`); with `new`, the
/// friend writes three messages once it is there. True for `new`.
pub fn conv_scroll_scenario() -> Option<bool> {
    match std::env::var("AURORA_DEMO_CONV_SCROLL").ok()?.trim() {
        "new" => Some(true),
        _ => Some(false),
    }
}

/// The scroll scenario's earlier talk, a day before the bubbles' lines
/// (which come after it).
pub fn conv_scroll_lines(world: &mut crate::world::World) {
    use crate::world::{ChatKind, ChatLine, Origin};
    let start = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86_400);
    let me = world.own_name();
    for n in 1..=40u64 {
        let (from, source, kind) = if n % 3 == 0 {
            (me.clone(), Uuid::nil(), ChatKind::OWN)
        } else {
            ("Nova Example".to_owned(), DEMO_FRIEND, ChatKind::Im)
        };
        let line = ChatLine {
            time: start + std::time::Duration::from_secs(n * 90),
            from,
            text: aurora_i18n::tr!("demo-scroll-earlier", n = n as i64),
            kind,
            source,
            origin: Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        world.conversation_line(DEMO_FRIEND, line);
    }
}

/// The `new` scroll scenario: the friend's three messages, once the
/// conversation was scrolled to its top.
pub fn conv_scroll_new(world: &mut crate::world::World, scrolled: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SENT: AtomicBool = AtomicBool::new(false);
    if !scrolled || conv_scroll_scenario() != Some(true) || SENT.swap(true, Ordering::Relaxed) {
        return;
    }
    for n in 1..=3i64 {
        let line = crate::world::ChatLine {
            time: std::time::SystemTime::now(),
            from: "Nova Example".into(),
            text: aurora_i18n::tr!("demo-flash-message", n = n),
            kind: crate::world::ChatKind::Im,
            source: DEMO_FRIEND,
            origin: crate::world::Origin::Live,
            blocked: false,
            beyond_range: false,
            speaker: Default::default(),
            private_history: false,
        };
        world.conversation_line(DEMO_FRIEND, line);
    }
}

/// AURORA_DEMO_CONV=aurora[:flag…]: the Conversations window in Aurora's
/// workspace (ui/chat/workspace.rs), on the lines of the bubbles scenario
/// and a few more. Flags, joined by ":": `local`, `im` (the default),
/// `busy`, `group` (members' panel open) for the conversation shown;
/// `compact` for the Compact style; `narrow` (460 px: the rail),
/// `medium` (700 px) or a width in points; `call-incoming` (Tess calls),
/// `call` (in the group's call), `call-mini` (its stage reduced),
/// `call-ongoing` (Nova's group call, which we let ring), `call-away` (in
/// the group's call with the nearby chat shown: the column's call panel),
/// `call-incoming-group` (Nova's group call ringing), `call-p2p` (our call
/// to Tess), `conference` (a voice conference with Tess and Nova), `new`
/// (the menu of the column's "new conversation" button open), `volume`
/// (the menu of the nearby chat's volume open, with `local`), `channel`
/// (its channel selector shown, as the preferences can), `friend-away` or
/// `friend-offline` (the friend of `im` away in the region, or offline:
/// their crescent or ring on the selected entry, #744), `sets` (two
/// contact sets shown apart in the column, #1104).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuroraScene {
    pub view: Bubbles,
    pub width: f32,
    pub compact: bool,
    pub call: Option<AuroraCall>,
    /// `call-away`: the nearby chat shown once the call is connected.
    pub away: bool,
    /// `new`: the menu of the column's "new conversation" button open.
    pub new_menu: bool,
    /// The column collapsed at any width, or opened in a narrow window.
    pub collapsed: bool,
    pub opened: bool,
    /// `volume`: the menu of the nearby chat's volume open.
    pub volume_menu: bool,
    /// `channel`: the nearby chat's channel selector shown.
    pub channel: bool,
    /// `friend-away` / `friend-offline`: the friend's status, online
    /// otherwise.
    pub friend: Option<crate::ui::presence::Status>,
    /// `sets`: Family (the friend and Loup) and Clubbing (Loup and Tess)
    /// shown apart, Family first (Loup goes to it) with its heart symbol.
    pub sets: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuroraCall {
    Incoming,
    /// Nova starts a call in the group, which rings.
    IncomingGroup,
    InCall,
    Mini,
    Ongoing,
    /// We call Tess (a resident's call).
    P2p,
    /// A voice conference with Tess and Nova.
    Conference,
}

pub fn aurora_scenario() -> Option<AuroraScene> {
    if chat_volume_comparison() {
        return parse_aurora_scene("aurora:local");
    }
    parse_aurora_scene(&std::env::var("AURORA_DEMO_CONV").ok()?)
}

fn parse_aurora_scene(v: &str) -> Option<AuroraScene> {
    let mut flags = v.split(':');
    if flags.next()? != "aurora" {
        return None;
    }
    let mut scene = AuroraScene {
        view: Bubbles::Friend,
        width: 960.0,
        compact: false,
        call: None,
        away: false,
        new_menu: false,
        collapsed: false,
        opened: false,
        volume_menu: false,
        channel: false,
        friend: None,
        sets: false,
    };
    let mut away = false;
    for flag in flags {
        match flag {
            "local" => scene.view = Bubbles::Local,
            "im" => scene.view = Bubbles::Friend,
            "busy" => scene.view = Bubbles::Busy,
            "group" => scene.view = Bubbles::Group,
            "compact" => scene.compact = true,
            "narrow" => scene.width = 460.0,
            "medium" => scene.width = 700.0,
            "call-incoming" => scene.call = Some(AuroraCall::Incoming),
            "call" => scene.call = Some(AuroraCall::InCall),
            "call-mini" => scene.call = Some(AuroraCall::Mini),
            "call-ongoing" => scene.call = Some(AuroraCall::Ongoing),
            "call-incoming-group" => scene.call = Some(AuroraCall::IncomingGroup),
            "call-p2p" => scene.call = Some(AuroraCall::P2p),
            "conference" => scene.call = Some(AuroraCall::Conference),
            "new" => scene.new_menu = true,
            "collapsed" => scene.collapsed = true,
            "opened" => scene.opened = true,
            "volume" => scene.volume_menu = true,
            "channel" => scene.channel = true,
            "friend-away" => scene.friend = Some(crate::ui::presence::Status::Away),
            "friend-offline" => scene.friend = Some(crate::ui::presence::Status::Offline),
            "sets" => scene.sets = true,
            "call-away" => {
                scene.call = Some(AuroraCall::InCall);
                away = true;
            }
            w => {
                if let Ok(w) = w.parse::<f32>() {
                    scene.width = w.clamp(300.0, 1600.0);
                }
            }
        }
    }
    // a call shows in its conversation
    match scene.call {
        Some(AuroraCall::Incoming | AuroraCall::P2p) => scene.view = Bubbles::Busy,
        Some(_) if away => {
            scene.view = Bubbles::Local;
            scene.away = true;
        }
        Some(_) => scene.view = Bubbles::Group,
        None => {}
    }
    Some(scene)
}

/// The conversation of the scene shown in the window (Tess's for her call).
pub fn aurora_conversation(scene: AuroraScene) -> Option<Uuid> {
    match scene.call {
        // the caller of `incoming` (whom the demo's names call Tess)
        Some(AuroraCall::Incoming | AuroraCall::P2p) => Some(DEMO_NOVA),
        _ => bubbles_conversation(scene.view),
    }
}

/// The scene's lines beyond the bubbles scenario's: the group's afternoon
/// (an emote, a place, a mention of us), a few private conversations and a
/// second group's for the column; the last ones of the conversation shown are unread, for its
/// "New" line.
pub fn aurora_lines(world: &mut crate::world::World, scene: AuroraScene) {
    use crate::world::{ChatKind, ChatLine, Origin};
    let now = std::time::SystemTime::now();
    let ago = |minutes: u64| now - std::time::Duration::from_secs(minutes * 60);
    let me = world.own_name();
    let line = |time, from: &str, source: Uuid, kind, text: &str| ChatLine {
        time,
        from: from.to_owned(),
        text: text.to_owned(),
        kind,
        source,
        origin: Origin::Live,
        blocked: false,
        beyond_range: false,
        speaker: Default::default(),
        private_history: false,
    };
    let names = |id: Uuid| world_name(id);
    let group = [
        (34, DEMO_TESS, aurora_i18n::tr!("demo-aurora-group-1").to_owned()),
        (31, DEMO_NOVA, aurora_i18n::tr!("demo-aurora-group-2").to_owned()),
        (31, DEMO_NOVA, aurora_i18n::tr!("demo-aurora-group-3").to_owned()),
        (28, DEMO_LOUP, aurora_i18n::tr!("demo-aurora-group-4").to_owned()),
        (27, Uuid::nil(), aurora_i18n::tr!("demo-aurora-group-5").to_owned()),
        (3, DEMO_NOVA, aurora_i18n::tr!("demo-aurora-mention", name = me.as_str())),
    ];
    // AURORA_DEMO_CONV_PREVIEWS: a picture in the group, blurred until clicked
    let previews = std::env::var("AURORA_DEMO_CONV_PREVIEWS").is_ok().then(|| {
        (
            2,
            DEMO_LOUP,
            format!("{} https://i.imgur.com/demo-build.jpg", aurora_i18n::tr!("demo-previews-build")),
        )
    });
    for (minutes, from, text) in group.into_iter().chain(previews) {
        let l = if from.is_nil() {
            line(ago(minutes), &me, Uuid::nil(), ChatKind::OWN, &text)
        } else {
            line(ago(minutes), &names(from), from, ChatKind::Im, &text)
        };
        world.conversation_line(DEMO_GROUP1, l);
    }
    if scene.view != Bubbles::Busy {
        world.conversation_line(
            DEMO_NOVA,
            line(
                ago(50),
                &names(DEMO_NOVA),
                DEMO_NOVA,
                ChatKind::Im,
                aurora_i18n::tr!("demo-bubbles-busy-reply"),
            ),
        );
    }
    world.conversation_line(
        DEMO_LOUP,
        line(
            ago(70),
            &names(DEMO_LOUP),
            DEMO_LOUP,
            ChatKind::Im,
            aurora_i18n::tr!("demo-aurora-loup"),
        ),
    );
    world.conversation_line(
        DEMO_TESS,
        line(
            ago(40),
            &names(DEMO_TESS),
            DEMO_TESS,
            ChatKind::Im,
            aurora_i18n::tr!("demo-aurora-tess"),
        ),
    );
    // a second group, with its insignia (Aurora Builders has none)
    let wolves = world.groups.sessions.entry(DEMO_GROUP2).or_default();
    wolves.name = aurora_i18n::tr!("demo-northern-wolves").to_owned();
    wolves.group = true;
    wolves.active = true;
    world.conversation_line(
        DEMO_GROUP2,
        line(
            ago(95),
            &names(DEMO_LOUP),
            DEMO_LOUP,
            ChatKind::Im,
            aurora_i18n::tr!("demo-aurora-wolves"),
        ),
    );
    // unread: the group's last line, and the friend's last two
    let unread = |world: &mut crate::world::World, id: Uuid, n: usize| {
        if let Some(s) = world.social.ims.iter_mut().find(|s| s.other == id) {
            s.unread = n;
        }
    };
    unread(world, DEMO_GROUP1, 1);
    unread(world, DEMO_LOUP, 1);
    if matches!(scene.view, Bubbles::Friend) {
        unread(world, DEMO_FRIEND, 3);
    }
    if scene.sets {
        // in memory only: the demo account's file stays as it was
        let sets = &mut world.contact_sets;
        sets.keep_in_memory();
        let family = aurora_i18n::tr!("demo-family");
        for (name, color, members) in [
            (family, [0.957, 0.447, 0.714, 1.0], [DEMO_FRIEND, DEMO_LOUP]),
            ("Clubbing", [0.369, 0.918, 0.831, 1.0], [DEMO_LOUP, DEMO_TESS]),
        ] {
            sets.add_set(name);
            sets.set_color(name, color);
            sets.add_to_set(&members, name, |_| true);
            sets.set_separate_chats(name, true);
        }
        sets.move_priority(family, true);
        // Family's symbol heads its section; Clubbing, without one, its dot
        sets.set_visuals(
            family,
            crate::world::contact_sets::Visuals {
                icon: Some(0),
                ..Default::default()
            },
        );
    }
}

/// The demo's name of a resident of the scene.
fn world_name(id: Uuid) -> String {
    match id {
        DEMO_NOVA => aurora_i18n::tr!("demo-nova-example").to_owned(),
        DEMO_LOUP => aurora_i18n::tr!("demo-violet-wolf").to_owned(),
        _ => "Tess Touch".to_owned(),
    }
}

/// The nearby chat of the scene: a shout, a whisper, ours, our emote and
/// a mention of us, after the bubbles scenario's lines; then the friend's
/// status of `friend-away` / `friend-offline`.
pub fn aurora_events(scene: &AuroraScene) -> Vec<NetEvent> {
    if chat_volume_comparison() {
        return Vec::new();
    }
    let say = |from: Uuid, name: &str, text: String, chat_type| {
        NetEvent::Chat(aurora_net::ChatMessage {
            from_name: name.into(),
            source_id: from,
            owner_id: Uuid::nil(),
            source_type: aurora_net::ChatSourceType::Agent,
            chat_type,
            region: Some(HANDLE),
            position: Vec3::ZERO,
            message: text,
        })
    };
    use aurora_net::ChatType;
    let mut ev = vec![
        say(
            DEMO_TESS,
            "Tess Touch",
            aurora_i18n::tr!("demo-aurora-local-shout").to_owned(),
            ChatType::Shout,
        ),
        say(
            DEMO_LOUP,
            aurora_i18n::tr!("demo-violet-wolf"),
            aurora_i18n::tr!("demo-aurora-local-whisper").to_owned(),
            ChatType::Whisper,
        ),
        // ours, whispered then shouted, tagged like anyone's (#1323)
        say(
            DEMO_AGENT,
            "Aurora Demo",
            aurora_i18n::tr!("demo-aurora-local-own-whisper").to_owned(),
            ChatType::Whisper,
        ),
        say(
            DEMO_AGENT,
            "Aurora Demo",
            aurora_i18n::tr!("demo-aurora-local-own-shout").to_owned(),
            ChatType::Shout,
        ),
        say(
            DEMO_AGENT,
            "Aurora Demo",
            aurora_i18n::tr!("demo-aurora-local-emote").to_owned(),
            ChatType::Normal,
        ),
        say(
            DEMO_NOVA,
            aurora_i18n::tr!("demo-nova-example"),
            aurora_i18n::tr!("demo-aurora-mention", name = "Aurora Demo"),
            ChatType::Normal,
        ),
    ];
    match scene.friend {
        // in the region (with the bubbles scenario's residents), playing
        // the away animation
        Some(crate::ui::presence::Status::Away) => {
            ev.push(NetEvent::CoarseLocations {
                handle: HANDLE,
                positions: vec![
                    (DEMO_TESS, Vec3::new(96.0, 150.0, 28.0)),
                    (DEMO_NOVA, Vec3::new(150.0, 140.0, 24.0)),
                    (DEMO_FRIEND, Vec3::new(120.0, 110.0, 24.0)),
                ],
            });
            ev.push(NetEvent::AvatarAnimations {
                sources: Vec::new(),
                avatar: DEMO_FRIEND,
                anims: vec![(crate::world::status::ANIM_AWAY, 1)],
            });
        }
        Some(crate::ui::presence::Status::Offline) => ev.push(NetEvent::FriendsOnline {
            ids: vec![DEMO_FRIEND],
            online: false,
        }),
        _ => {}
    }
    ev
}

/// AURORA_DEMO_CONV=tp[:sent|reject]: a conversation with a resident
/// (DEMO_NOVA, whom the demo's names call "Tess Touch"), then (issue #280)
/// the invitation of a teleport offer to them (`tp`), the offer sent to
/// them and to DEMO_TESS, who has no conversation (`tp:sent`), or a
/// teleport request refused while we reject teleports (`tp:reject`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TeleportOfferScene {
    Invitation,
    Sent,
    Reject,
}

pub fn teleport_offer_scene() -> Option<TeleportOfferScene> {
    match std::env::var("AURORA_DEMO_CONV").ok()?.as_str() {
        "tp" => Some(TeleportOfferScene::Invitation),
        "tp:sent" => Some(TeleportOfferScene::Sent),
        "tp:reject" => Some(TeleportOfferScene::Reject),
        _ => None,
    }
}

fn teleport_offer_scenario() -> bool {
    teleport_offer_scene().is_some()
}

/// AURORA_DEMO_LURE=offer|request|god|answers|reject: teleports received
/// from Tess Touch (DEMO_NOVA in the demo's names), with the notification
/// list open: an offer to the plaza, a request (Yes / No), a god's lure
/// (accepted at once), the answers to our offers (declined in her open
/// conversation, accepted while none is open), or an offer and a request
/// while we reject teleports.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LureScene {
    Offer,
    Request,
    God,
    Answers,
    Reject,
    /// The offer's card, her conversation in sight (no toast).
    OfferCard,
    /// The request's card, her conversation in sight.
    RequestCard,
    /// The offer accepted from its card: "Accepted", the entry gone.
    CardAnswered,
    /// The offer declined from the notification centre: the card says so.
    NotificationAnswered,
    /// The offer's card in the legacy lines.
    Legacy,
    /// An offer to an Adult region while the account wants General and
    /// Moderate: "Change and Continue" (part C).
    Exceeded,
    /// The same, answered by "Change and Continue": the rating is asked
    /// for, then the teleport leaves.
    ExceededContinue,
    /// An offer to an Adult region for an account that is not adult: no
    /// teleport, the sender is told.
    Blocked,
}

impl LureScene {
    /// Her conversation is open on the card.
    pub fn shows_card(self) -> bool {
        !matches!(self, LureScene::Offer | LureScene::Request | LureScene::God | LureScene::Reject)
    }
}

/// The demo account's content ceiling and preference (login letters).
fn demo_access() -> (&'static str, &'static str) {
    match lure_scene() {
        Some(LureScene::Exceeded | LureScene::ExceededContinue) => ("A", "M"),
        Some(LureScene::Blocked) => ("M", "M"),
        _ => ("A", "A"),
    }
}

/// AURORA_DEMO_MATURITY=agree|disagree|fail: the Preferences open on the
/// content rating, which asks the server for "General" (the demo account is
/// adult and wants every rating). The demo server agrees, keeps "Adult"
/// (the request is sent three more times, then MaturityChangeError), or
/// fails (MaturityChangeError at once).
pub fn maturity_scene() -> Option<String> {
    std::env::var("AURORA_DEMO_MATURITY").ok()
}

/// The demo server's answer to a maturity preference request.
pub fn maturity_reply(asked: u8) -> Option<u8> {
    match maturity_scene().as_deref() {
        Some("disagree") => Some(aurora_net::search::SIM_ACCESS_ADULT),
        Some("fail") => None,
        _ => Some(asked),
    }
}

/// AURORA_DEMO_TELEPORT_ACCESS=entry|region|lure[:accept]: the demo's
/// neighbouring regions are adult, and refuse a teleport while the
/// preference excludes them (`world/teleport_access.rs`); `:accept` answers
/// the prompt by its first button. The scene, and whether to accept.
pub fn teleport_access_scene() -> Option<(String, bool)> {
    let value = std::env::var("AURORA_DEMO_TELEPORT_ACCESS").ok()?;
    Some(match value.split_once(':') {
        Some((scene, answer)) => (scene.to_owned(), answer == "accept"),
        None => (value, false),
    })
}

/// The demo server's refusal of a teleport away from our region, while the
/// preference is below adult: TeleportEntryAccessBlocked, or
/// RegionTPAccessBlocked for `region`.
pub fn teleport_access_refusal(preferred: u8) -> Option<aurora_net::teleport_access::AccessBlocked> {
    use aurora_net::teleport_access::{ENTRY_ACCESS_BLOCKED, REGION_TP_ACCESS_BLOCKED};
    let code = match teleport_access_scene()?.0.as_str() {
        "region" => REGION_TP_ACCESS_BLOCKED,
        _ => ENTRY_ACCESS_BLOCKED,
    };
    (preferred < aurora_net::search::SIM_ACCESS_ADULT).then(|| aurora_net::teleport_access::AccessBlocked {
        code: code.into(),
        region_access: aurora_net::search::SIM_ACCESS_ADULT,
    })
}

pub fn lure_scene() -> Option<LureScene> {
    match std::env::var("AURORA_DEMO_LURE").ok()?.as_str() {
        "offer" => Some(LureScene::Offer),
        "request" => Some(LureScene::Request),
        "god" => Some(LureScene::God),
        "answers" => Some(LureScene::Answers),
        "reject" => Some(LureScene::Reject),
        "offer-card" => Some(LureScene::OfferCard),
        "request-card" => Some(LureScene::RequestCard),
        "card-answered" => Some(LureScene::CardAnswered),
        "notification-answered" => Some(LureScene::NotificationAnswered),
        "legacy" => Some(LureScene::Legacy),
        "exceeded" => Some(LureScene::Exceeded),
        "exceeded-continue" => Some(LureScene::ExceededContinue),
        "blocked" => Some(LureScene::Blocked),
        _ => None,
    }
}

/// `AURORA_DEMO_TELEPORT_FAILED=<reason>[,hypergrid]`: every teleport is
/// refused with that reason (a code of teleport_strings.xml or a simulator's
/// text), as a region's TeleportFailed; `,hypergrid` puts the agent on
/// another OpenSim grid for the explanation line. `empty` sends an empty
/// reason, as OpenSim's EntityTransferModule does.
pub fn teleport_failure() -> Option<(String, bool)> {
    let value = std::env::var("AURORA_DEMO_TELEPORT_FAILED").ok()?;
    teleport_failure_value(&value)
}

fn teleport_failure_value(value: &str) -> Option<(String, bool)> {
    let value = value.trim();
    let (reason, hypergrid) = match value.rsplit_once(',') {
        Some((reason, "hypergrid")) => (reason.trim(), true),
        _ => (value, false),
    };
    match reason {
        "" => None,
        "empty" => Some((String::new(), hypergrid)),
        _ => Some((reason.to_owned(), hypergrid)),
    }
}

#[cfg(test)]
mod teleport_failure_tests {
    #[test]
    fn the_demo_teleport_failure_reads_its_reason_and_hypergrid() {
        use super::teleport_failure_value as read;
        assert_eq!(read("no_host"), Some(("no_host".into(), false)));
        assert_eq!(read("Unauthorized,hypergrid"), Some(("Unauthorized".into(), true)));
        assert_eq!(read("empty"), Some((String::new(), false)));
        assert_eq!(read("empty,hypergrid"), Some((String::new(), true)));
        assert_eq!(read("  "), None);
    }
}

/// AURORA_DEMO_SLURLS=1: place links in every form, in Tess Touch's
/// conversation, in the chat console and in a notification: the plaza
/// (General, connected), the lagoon (Moderate) and Nordheim (Adult) known
/// from the map, the pine grove unknown until the demo server answers its
/// lookup (`SLURLS_LOOKUP_DELAY` later), and a region that does not exist,
/// left without a badge.
pub fn slurls_scene() -> bool {
    std::env::var_os("AURORA_DEMO_SLURLS").is_some()
}

/// How late the demo server answers a region lookup in `slurls_scene`, so
/// the unknown region's badge is seen to arrive.
pub const SLURLS_LOOKUP_DELAY: std::time::Duration = std::time::Duration::from_secs(3);

/// How late the demo server answers a grant of rights to a friend with
/// ChangeUserRights, as the grid does after a round trip:
/// AURORA_DEMO_RIGHTS_DELAY_MS (800 by default), `lost` for no answer at
/// all (the viewer's timeout then lets the newest choice leave).
pub fn rights_answer_delay() -> Option<std::time::Duration> {
    match std::env::var("AURORA_DEMO_RIGHTS_DELAY_MS") {
        Ok(v) if v.trim() == "lost" => None,
        Ok(v) => Some(std::time::Duration::from_millis(v.trim().parse().unwrap_or(800))),
        Err(_) => Some(std::time::Duration::from_millis(800)),
    }
}

/// The text of `slurls_scene`, its links in each SLURL form.
pub fn slurls_text() -> String {
    let link = |prefix: &str, region: &str, pos: (f32, f32, f32)| {
        crate::slurl::make(region, glam::Vec3::new(pos.0, pos.1, pos.2)).replace("http://maps.secondlife.com/secondlife/", prefix)
    };
    [
        link(
            "http://maps.secondlife.com/secondlife/",
            aurora_i18n::tr!("common-aurora-demo"),
            (128.0, 130.0, 25.0),
        ),
        link(
            "secondlife:///app/teleport/",
            aurora_i18n::tr!("common-boreal-lagoon"),
            (60.0, 200.0, 21.0),
        ),
        link("secondlife://", "Nordheim", (100.0, 100.0, 30.0)),
        link(
            "secondlife:///app/region/",
            aurora_i18n::tr!("common-pine-grove"),
            (40.0, 80.0, 22.0),
        ),
        link("https://slurl.com/secondlife/", "Atlantide", (1.0, 2.0, 3.0)),
    ]
    .join(" · ")
}

/// AURORA_DEMO_APPLINKS: a message with a `secondlife:///app/...` link of
/// each kind (`slapp.rs`), in a conversation with Nova and in the bubbles.
pub fn applinks_scene() -> bool {
    std::env::var_os("AURORA_DEMO_APPLINKS").is_some()
}

pub fn applinks_actions_scene() -> bool {
    std::env::var("AURORA_DEMO_APPLINKS").is_ok_and(|mode| mode == "actions")
}

/// `AURORA_DEMO_APPLINKS=preview`: a short message with an avatar, a group
/// and a place link, whose previews (the Conversations column, the
/// message's card) must show the names, not the addresses (#947).
pub fn applinks_preview_scene() -> bool {
    std::env::var("AURORA_DEMO_APPLINKS").is_ok_and(|mode| mode == "preview")
}

/// The text of `applinks_scene`; `item` is an item of the demo inventory
/// (its id and name) for the inventory link.
pub fn applinks_text(item: Option<(Uuid, String)>) -> String {
    let app = "secondlife:///app";
    if applinks_preview_scene() {
        return aurora_i18n::tr!(
            "demo-applinks-preview",
            who = format!("{app}/agent/{DEMO_LOUP}/about"),
            group = format!("{app}/group/{DEMO_GROUP2}/about"),
            place = format!("{app}/teleport/Aurora%20Demo/128/128/25")
        );
    }
    if applinks_actions_scene() {
        // Identical labels make the action marker carry the distinction;
        // custom labels must never be able to disguise the actual command.
        let resident = "Orion Exemple";
        let mut links: Vec<_> = ["about", "im", "pay", "offerteleport", "requestfriend", "reportAbuse"]
            .iter()
            .map(|verb| format!("[{app}/agent/{DEMO_LOUP}/{verb} {resident}]"))
            .collect();
        links.extend([
            format!("[{app}/group/{DEMO_GROUP1}/about Aurora Builders]"),
            format!("[{app}/parcel/{}/about Aurora Demo]", land::PARCEL_UUID),
            format!("[{app}/worldmap/Aurora%20Demo/128/128/25 Aurora Demo]"),
            format!("[{app}/teleport/Aurora%20Demo/128/128/25 Aurora Demo]"),
            format!("[{app}/inventory/show inventory]"),
            format!("[{app}/search/people/Orion%20Exemple {resident}]"),
            format!("[{app}/frobnicate/1 {resident}]"),
        ]);
        let mut text = links.join(" · ");
        // Bare URLs exercise the same path as pasting into the chat input;
        // surrounding words expose any mismatch in the link's baseline.
        for url in [
            format!("{app}/agent/{DEMO_LOUP}/about"),
            format!("{app}/agent/{DEMO_LOUP}/im"),
            format!("{app}/agent/{DEMO_LOUP}/pay"),
            format!("{app}/group/{DEMO_GROUP1}/about"),
            format!("{app}/frobnicate/1"),
        ] {
            text.push('\n');
            text.push_str(&aurora_i18n::tr!("demo-applinks-pasted", link = url));
        }
        return text;
    }
    let classified = Uuid::from_u128(0x5EA2_C1A5_0000_0000_0000_0000_0000_0001);
    // the region's treasure hunt (its name only) and the experience of
    // AURORA_DEMO_EXPERIENCE (its profile)
    let experience = Uuid::from_u128(0xE7E0_0000_0000_0000_0000_0000_0000_0007);
    let profiled = experience::EXPERIENCE;
    let mut links = vec![
        format!("{app}/group/{DEMO_GROUP2}/about"),
        format!("[{app}/group/{DEMO_GROUP1}/about our group]"),
        format!("{app}/parcel/{}/about", land::PARCEL_UUID),
        format!(
            "{app}/objectim/{}?name=Welcome%20Sign&owner={DEMO_LOUP}&slurl=Aurora%20Demo/140/120/25",
            Uuid::from_u128(0x5106)
        ),
        format!("{app}/experience/{experience}/profile"),
        format!("{app}/experience/{profiled}/profile"),
        format!("{app}/classified/{classified}/about"),
        format!("{app}/event/5001/details"),
        format!("{app}/worldmap/Pine%20Grove/40/80/22"),
        format!("{app}/chat/42/Hello%20from%20a%20link"),
        format!("{app}/search/places/beach"),
        format!("{app}/agent/{DEMO_LOUP}/im"),
        // a verb glued to the sentence, as objects write it (LLUrlEntryAgent)
        format!("{app}/agent/{DEMO_LOUP}/about's hat"),
        format!("{app}/wear_folder/?folder_id={}", Uuid::from_u128(0xF01D)),
        format!("{app}/frobnicate/1"),
    ];
    // the demo inventory may not be loaded yet: a made-up item then
    let (id, name) = item.unwrap_or_else(|| (Uuid::from_u128(0x17E3), "Demo notecard".into()));
    let name: String = name
        .chars()
        .map(|c| if c == ' ' { "%20".to_owned() } else { c.to_string() })
        .collect();
    links.insert(4, format!("{app}/inventory/{id}/select?name={name}"));
    links.join(" · ")
}

/// `AURORA_DEMO_APPLINKS=<command>` (group, parcel, objectim, inventory,
/// experience, classified, event, worldmap, chat, search, agent,
/// wear_folder, frobnicate): the first link of that command in `text` is
/// clicked once the scene is set.
pub fn applinks_click(text: &str) -> Option<crate::slapp::AppLink> {
    let kind = std::env::var("AURORA_DEMO_APPLINKS").ok()?;
    let kind = kind.split(':').next()?;
    let needle = format!("secondlife:///app/{}/", kind.trim());
    let at = text.find(&needle)?;
    let url = text[at..].split([' ', ']']).next()?;
    crate::slapp::parse(url)
}

/// Additional URI destinations for the minimize/reopen scenario.
pub fn applinks_action(text: &str) -> Option<crate::ui::context::CtxAction> {
    use crate::slapp::{AgentVerb, AppLink};
    use crate::ui::context::CtxAction;
    let mode = std::env::var("AURORA_DEMO_APPLINKS").ok()?;
    Some(match mode.split(':').next()? {
        "profile" => CtxAction::Profile(DEMO_LOUP),
        "pay" => CtxAction::AppLink(AppLink::Agent {
            id: DEMO_LOUP,
            verb: AgentVerb::Pay,
        }),
        "report" => CtxAction::AppLink(AppLink::Agent {
            id: DEMO_LOUP,
            verb: AgentVerb::ReportAbuse,
        }),
        "inventory-show" => CtxAction::AppLink(AppLink::InventoryShow),
        // blocked first (`applinks_blocked`): the link asks before unblocking
        "unmute" => CtxAction::AppLink(AppLink::Agent {
            id: DEMO_LOUP,
            verb: AgentVerb::Unmute,
        }),
        "unblock" => CtxAction::AppLink(AppLink::Agent {
            id: APPLINKS_SIGN,
            verb: AgentVerb::Unblock(aurora_i18n::tr!("demo-places-sign").into()),
        }),
        _ => CtxAction::AppLink(applinks_click(text)?),
    })
}

/// The sign object that says the links of `AURORA_DEMO_APPLINKS` in the
/// chat console.
pub const APPLINKS_SIGN: Uuid = Uuid::from_u128(0x5106);

/// `AURORA_DEMO_APPLINKS=unmute|unblock`: the resident or the object the
/// scene blocks before the link is clicked, with its kind.
pub fn applinks_blocked() -> Option<(Uuid, String, crate::world::mutes::MuteType)> {
    use crate::world::mutes::MuteType;
    let mode = std::env::var("AURORA_DEMO_APPLINKS").ok()?;
    match mode.split(':').next()? {
        "unmute" => Some((DEMO_LOUP, aurora_i18n::tr!("demo-violet-wolf").into(), MuteType::Agent)),
        "unblock" => Some((APPLINKS_SIGN, aurora_i18n::tr!("demo-places-sign").into(), MuteType::Object)),
        _ => None,
    }
}

/// What the map would have taught before `slurls_scene`: the lagoon and
/// Nordheim, not the pine grove.
pub fn slurls_events() -> Vec<NetEvent> {
    let known = [aurora_i18n::tr!("common-boreal-lagoon"), "Nordheim"];
    vec![NetEvent::MapBlocks {
        blocks: demo_sims()
            .iter()
            .filter(|s| known.contains(&s.2))
            .map(|s| map_block(s.0, s.1, s.2, s.3))
            .collect(),
        null_sims: false,
    }]
}

/// The instant messages of `lure_scene`, from Tess Touch.
pub fn lure_events(scene: LureScene, agent: Uuid) -> Vec<NetEvent> {
    use crate::world::notifications::im as d;
    let im = |dialog: u8, message: &str, bucket: &[u8]| {
        NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: DEMO_NOVA,
            from_name: "Tess Touch".into(),
            to_agent_id: agent,
            dialog,
            session_id: Uuid::from_u128(0x1A3E_0000_0000_0000_0000_0000_0000_0001),
            message: message.into(),
            offline: false,
            from_group: false,
            binary_bucket: bucket.to_vec(),
            timestamp: 0,
        })
    };
    // the plaza, as a lure's bucket carries it (parse_lure_bucket)
    let plaza = b"256000|256000|128|130|25|0|1|0|PG";
    // as send_lures writes it: the text, then the sender's place
    let invitation = format!(
        "{}\r\n{}",
        aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset"),
        crate::slurl::make(aurora_i18n::tr!("common-aurora-demo"), glam::Vec3::new(130.0, 130.0, 24.0))
    );
    match scene {
        LureScene::Offer | LureScene::OfferCard | LureScene::CardAnswered | LureScene::NotificationAnswered | LureScene::Legacy => {
            vec![im(d::LURE_USER, &invitation, plaza)]
        }
        // the plaza, rated Adult
        LureScene::Exceeded | LureScene::ExceededContinue | LureScene::Blocked => {
            vec![im(d::LURE_USER, &invitation, b"256000|256000|128|130|25|0|1|0|A")]
        }
        LureScene::Request | LureScene::RequestCard => vec![im(d::TELEPORT_REQUEST, aurora_i18n::tr!("demo-can-i-join-you"), b"")],
        LureScene::God => vec![im(d::GODLIKE_LURE_USER, &invitation, plaza)],
        LureScene::Answers => vec![
            im(0, aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset"), b""),
            im(d::LURE_DECLINED, "", b""),
            NetEvent::InstantMessage(aurora_net::InstantMessage {
                from_agent_id: DEMO_TESS,
                from_name: "Nova Example".into(),
                to_agent_id: agent,
                dialog: d::LURE_ACCEPTED,
                session_id: Uuid::nil(),
                message: String::new(),
                offline: false,
                from_group: false,
                binary_bucket: Vec::new(),
                timestamp: 0,
            }),
        ],
        LureScene::Reject => vec![
            im(d::LURE_USER, &invitation, plaza),
            im(d::TELEPORT_REQUEST, aurora_i18n::tr!("demo-can-i-join-you"), b""),
        ],
    }
}

/// The message that opens the conversation of `teleport_offer_scenario`.
pub fn teleport_offer_events(agent: Uuid) -> Vec<NetEvent> {
    vec![NetEvent::InstantMessage(aurora_net::InstantMessage {
        from_agent_id: DEMO_NOVA,
        from_name: "Tess Touch".into(),
        to_agent_id: agent,
        dialog: 0,
        session_id: Uuid::nil(),
        message: aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset").into(),
        offline: false,
        from_group: false,
        binary_bucket: Vec::new(),
        timestamp: 0,
    })]
}

/// Instant messages, a conference invitation, a local chat line and two
/// nearby avatars, all with names longer than their lists.
fn long_name_events(agent: Uuid) -> Vec<NetEvent> {
    let im = |from: Uuid, message: &str| {
        let (first, last, _) = long_name(&from).unwrap_or_default();
        NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: from,
            from_name: format!("{first} {last}"),
            to_agent_id: agent,
            dialog: 0,
            session_id: Uuid::nil(),
            message: message.into(),
            offline: false,
            from_group: false,
            binary_bucket: Vec::new(),
            timestamp: 0,
        })
    };
    vec![
        im(DEMO_LONG_NAME, aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset")),
        im(DEMO_LONG_NAME, aurora_i18n::tr!("demo-yes-beautiful-at-sunset")),
        im(DEMO_WIDE_NAME, aurora_i18n::tr!("demo-arriving-with-textures")),
        NetEvent::SessionInvite(aurora_net::SessionInvite {
            session: DEMO_LONG_SESSION,
            from: DEMO_TESS,
            from_name: "Tess Touch".into(),
            message: aurora_i18n::tr!("demo-has-anyone-seen-the-new-eep-sky").into(),
            session_name: LONG_SESSION_NAME.into(),
            offline: false,
            timestamp: 0,
        }),
        NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Maximilienne Wolfeschlegelsteinhausen".into(),
            source_id: DEMO_LONG_NAME,
            owner_id: Uuid::nil(),
            source_type: aurora_net::ChatSourceType::Agent,
            chat_type: aurora_net::ChatType::Normal,
            region: Some(HANDLE),
            position: Vec3::ZERO,
            message: aurora_i18n::tr!("demo-hi-everyone-we-re-building-the-plaza-tonight").into(),
        }),
        NetEvent::CoarseLocations {
            handle: HANDLE,
            positions: vec![
                (DEMO_LONG_NAME, Vec3::new(146.0, 132.0, 25.0)),
                (DEMO_WIDE_NAME, Vec3::new(120.0, 150.0, 25.0)),
            ],
        },
    ]
}

/// AURORA_DEMO_RADAR=tp: the region we are supposed to have teleported
/// from, forty regions east, whose simulator still tells us who is there.
pub const RADAR_LEFT_REGION: u64 = ((256000u64 + 40 * 256) << 32) | 256000;

/// Local object ID, legacy first name and chosen display name in mini,names.
const MINIMAP_RESIDENTS: [(u32, &str, &str); 2] = [(0x327701, "Luna", "Luna ✦"), (0x327702, "Orion", "Orion ✦")];

fn minimap_name((local, first, display): (u32, &str, &str)) -> aurora_net::AvatarNameData {
    aurora_net::AvatarNameData {
        id: u(local.into()),
        username: format!("{}.example", first.to_lowercase()),
        display_name: display.into(),
        legacy_first: first.into(),
        legacy_last: "Example".into(),
        ..Default::default()
    }
}

/// Refreshes from either name service use the identity that populated the demo.
fn minimap_name_for(id: &Uuid) -> Option<aurora_net::AvatarNameData> {
    MINIMAP_RESIDENTS
        .iter()
        .copied()
        .find(|(local, _, _)| u((*local).into()) == *id)
        .map(minimap_name)
}

/// Two residents with cached display names. Only the western one has an avatar
/// object; the eastern one is known solely through its coarse map position.
pub fn minimap_name_events(center: Vec3) -> [NetEvent; 3] {
    let [visible, distant] = MINIMAP_RESIDENTS.map(minimap_name);
    let distant_id = distant.id;
    let mut avatar = action_avatar(false);
    avatar.local_id = MINIMAP_RESIDENTS[0].0;
    avatar.full_id = visible.id;
    avatar.position = center - Vec3::X * 32.0;
    avatar.name_values = format!(
        "FirstName STRING RW SV {}\nLastName STRING RW SV {}",
        visible.legacy_first, visible.legacy_last
    );
    [
        NetEvent::ObjectUpdates {
            handle: HANDLE,
            objects: vec![avatar],
        },
        NetEvent::DisplayNames {
            names: vec![visible, distant],
            bad_ids: Vec::new(),
            max_age: Some(3600),
        },
        NetEvent::CoarseLocations {
            handle: HANDLE,
            positions: vec![(distant_id, center + Vec3::X * 32.0)],
        },
    ]
}

/// AURORA_DEMO_MAP=mini,marks: a resident for each mark of the maps around
/// `center`, known by their coarse locations alone: three friends of the
/// demo's list (level with us, above and below), then three other residents
/// at the same heights.
pub fn minimap_mark_event(center: Vec3) -> NetEvent {
    let at = |east: f32, north: f32, up: f32| {
        let pos = center + Vec3::new(east, north, up);
        // a coarse location at height zero has no height
        pos.with_z(pos.z.max(1.0))
    };
    NetEvent::CoarseLocations {
        handle: HANDLE,
        positions: vec![
            (DEMO_FRIEND, at(9.0, 7.0, 0.0)),
            (u(101), at(-11.0, 12.0, MINIMAP_MARK_HEIGHT)),
            (u(102), at(14.0, -8.0, -MINIMAP_MARK_HEIGHT)),
            (u(0x327711), at(-13.0, -3.0, 0.0)),
            (u(0x327712), at(3.0, 16.0, MINIMAP_MARK_HEIGHT)),
            (u(0x327713), at(-5.0, -15.0, -MINIMAP_MARK_HEIGHT)),
        ],
    }
}

/// How far above and below us the residents of `mini,marks` stand: past the
/// maps' 7 m and the camera's own height over the avatar.
const MINIMAP_MARK_HEIGHT: f32 = 14.0;

/// AURORA_DEMO_MAP=mini,prims: a small estate around `center` for the prims
/// of the maps, every kind they tell apart. Someone's house north-west (a
/// floor, its walls with a door and a partition, a roof above our head), a
/// path, a round tower and two trees; two objects of ours and one of our
/// group to the south; a scripted box, a physical ball and a phantom shed;
/// a platform of 60 m in the sky over it all; and, west, a cabin of small
/// walls linked to its floor, none of them large alone.
pub fn minimap_prim_event(center: Vec3) -> NetEvent {
    use crate::build::edits::{FLAGS_PHANTOM, FLAGS_USE_PHYSICS};
    use crate::ui::context::flags::{OBJECT_GROUP_OWNED, OBJECT_YOU_OWNER, SCRIPTED};
    let cube = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let drum = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0);
    let ball = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let ground = center.z - 0.84;
    let mut objects = Vec::new();
    // (east, north) of the centre, the height of its base over the ground,
    // its turn around the vertical in degrees, its size
    let mut add = |volume: aurora_prim::VolumeParams, at: (f32, f32), base: f32, turn: f32, size: Vec3, owner: u32, color: [f32; 4]| {
        let pos = Vec3::new(center.x + at.0, center.y + at.1, ground + base + size.z * 0.5);
        let mut o = prim(
            MINIMAP_PRIM_IDS.start + objects.len() as u32,
            pos,
            Quat::from_rotation_z(turn.to_radians()),
            size,
            volume,
            te(color, 0, false, 0.0),
            ExtraParams::default(),
            "",
        );
        o.update_flags = (o.update_flags & !OBJECT_YOU_OWNER) | owner;
        objects.push(o);
    };
    let (stone, wood, leaf) = ([0.78, 0.76, 0.72, 1.0], [0.62, 0.48, 0.36, 1.0], [0.3, 0.55, 0.3, 1.0]);
    // the house, turned 18 degrees: its floor, then each wall from the
    // floor's own (along, across) place
    let (house, turn) = ((-15.0f32, 11.0f32), 18.0f32);
    let within = |along: f32, across: f32| {
        let (sin, cos) = turn.to_radians().sin_cos();
        (house.0 + along * cos - across * sin, house.1 + along * sin + across * cos)
    };
    add(cube, house, 0.0, turn, Vec3::new(12.0, 9.0, 0.2), 0, wood);
    // (someone's prim is on the maps past 7.5 m from corner to corner: the
    // east wall leaves its door at one end instead of two short pieces)
    for (along, across, length, quarter) in [
        (0.0, 4.4, 12.0, false),
        (0.0, -4.4, 12.0, false),
        (-5.9, 0.0, 9.0, true),
        (5.9, -1.0, 7.0, true),
        (-1.0, 0.0, 8.6, true),
    ] {
        let facing = if quarter { turn + 90.0 } else { turn };
        add(cube, within(along, across), 0.2, facing, Vec3::new(length, 0.2, 3.0), 0, stone);
    }
    add(cube, house, 3.5, turn, Vec3::new(12.6, 9.6, 0.25), 0, wood);
    // the path, the tower and the trees
    add(cube, (9.0, -7.0), 0.0, -24.0, Vec3::new(24.0, 2.0, 0.1), 0, stone);
    add(drum, (17.0, 13.0), 0.0, 0.0, Vec3::new(7.0, 7.0, 12.0), 0, stone);
    add(ball, (-27.0, 24.0), 2.0, 0.0, Vec3::splat(5.0), 0, leaf);
    add(ball, (-20.0, 27.0), 2.5, 0.0, Vec3::splat(5.5), 0, leaf);
    // ours, and our group's
    let (ours, group) = (OBJECT_YOU_OWNER, OBJECT_YOU_OWNER | OBJECT_GROUP_OWNED);
    add(cube, (-9.0, -11.0), 0.0, 12.0, Vec3::new(4.0, 2.4, 1.5), ours, [0.4, 0.8, 0.9, 1.0]);
    add(drum, (-3.0, -14.0), 0.0, 0.0, Vec3::new(2.0, 2.0, 1.0), ours, [0.4, 0.8, 0.9, 1.0]);
    add(
        cube,
        (19.0, -1.0),
        0.0,
        -30.0,
        Vec3::new(3.5, 3.5, 2.0),
        group,
        [0.9, 0.6, 0.95, 1.0],
    );
    // the kinds the map's options accent, and a phantom shed
    add(cube, (5.0, -16.0), 0.0, 0.0, Vec3::splat(1.0), SCRIPTED, [1.0, 0.6, 0.2, 1.0]);
    add(
        ball,
        (9.0, 16.0),
        0.0,
        0.0,
        Vec3::splat(1.5),
        FLAGS_USE_PHYSICS,
        [0.4, 0.9, 0.5, 1.0],
    );
    add(
        cube,
        (-24.0, -6.0),
        0.0,
        35.0,
        Vec3::new(9.0, 6.0, 4.0),
        FLAGS_PHANTOM,
        [0.8, 0.8, 0.9, 0.5],
    );
    // a sky platform: a ghost over everything
    add(cube, (22.0, 22.0), 30.0, 0.0, Vec3::new(60.0, 60.0, 0.5), 0, stone);
    // a cabin: a floor of 5 m and its four walls linked to it, the east
    // one short for the door. No part is large alone, the whole is: the
    // maps draw the parts of a large object (ObjectStore::map_part)
    add(cube, (-37.0, 5.0), 0.0, -12.0, Vec3::new(5.0, 5.0, 0.2), 0, wood);
    let floor = MINIMAP_PRIM_IDS.start + objects.len() as u32 - 1;
    for (along, across, length, quarter) in [
        (0.0, 2.4, 5.0, false),
        (0.0, -2.4, 5.0, false),
        (-2.4, 0.0, 5.0, true),
        (2.4, -1.0, 3.0, true),
    ] {
        let mut wall = prim(
            MINIMAP_PRIM_IDS.start + objects.len() as u32,
            Vec3::new(along, across, 1.35),
            Quat::from_rotation_z(if quarter { std::f32::consts::FRAC_PI_2 } else { 0.0 }),
            Vec3::new(length, 0.2, 2.5),
            cube,
            te(stone, 0, false, 0.0),
            ExtraParams::default(),
            "",
        );
        wall.parent_id = floor;
        wall.update_flags &= !OBJECT_YOU_OWNER;
        objects.push(wall);
    }
    NetEvent::ObjectUpdates { handle: HANDLE, objects }
}

/// AURORA_DEMO_MAP=mini,marks,voice: the friend level with us and the
/// resident beside them speak in turn, a few words then a pause, for the
/// ring the maps draw around the dot of who speaks.
pub fn minimap_voice(levels: &mut std::collections::HashMap<Uuid, (f32, bool)>, time: f64) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = ON.get_or_init(|| std::env::var("AURORA_DEMO_MAP").is_ok_and(|words| words.split(',').any(|word| word.trim() == "voice")));
    if !*on {
        return;
    }
    let time = time as f32;
    for (turn, id) in [DEMO_FRIEND, u(0x327711)].into_iter().enumerate() {
        let speaking = (time * 0.2 + turn as f32 * 0.5).fract() < 0.55;
        let level = if speaking {
            0.3 + 0.35 * (time * 7.0 + turn as f32).sin().abs()
        } else {
            0.0
        };
        levels.insert(id, (level, speaking));
    }
}

/// The local ids of `minimap_prim_event`'s objects.
const MINIMAP_PRIM_IDS: std::ops::Range<u32> = 9800..9840;

/// AURORA_DEMO_MAP=mini,prims,surround: a region surround of old around
/// `center`, as in #6337: three megaprims of 640 by 340 m, past what a prim
/// can be built with, overlapping over the estate, flat under the land and
/// the water (`lowest_ground`). The maps leave them out as scenery: drawn,
/// their see-through layers covered the whole map in grey.
pub fn minimap_surround_event(center: Vec3) -> NetEvent {
    use crate::ui::context::flags::OBJECT_YOU_OWNER;
    let cube = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let (east_west, north_south) = (Vec3::new(640.0, 340.0, 1.0), Vec3::new(340.0, 640.0, 1.0));
    // the plaza stands well over the lagoon: under the plaza is not under
    // the ground
    let top = lowest_ground() - 3.0;
    // (east, north) of the centre: each centre within the region
    let pieces = [((-100.0, 0.0), north_south), ((100.0, 0.0), north_south), ((0.0, 100.0), east_west)];
    let objects = pieces
        .into_iter()
        .zip(MINIMAP_SURROUND_IDS)
        .map(|((at, size), id)| {
            let pos = Vec3::new(center.x + at.0, center.y + at.1, top - size.z * 0.5);
            let mut o = prim(
                id,
                pos,
                Quat::IDENTITY,
                size,
                cube,
                te([0.55, 0.6, 0.5, 1.0], 0, false, 0.0),
                ExtraParams::default(),
                "",
            );
            o.update_flags &= !OBJECT_YOU_OWNER;
            o
        })
        .collect();
    NetEvent::ObjectUpdates { handle: HANDLE, objects }
}

/// The local ids of `minimap_surround_event`'s objects, after those of
/// `demo_map_meshes`.
const MINIMAP_SURROUND_IDS: std::ops::Range<u32> = 9860..9863;

/// The lowest ground of the demo region, the lagoon's bottom: the terrain
/// (`height`) every 4 m, finer than its dunes.
fn lowest_ground() -> f32 {
    (0..=64)
        .flat_map(|i| (0..=64).map(move |j| height(i as f32 * 4.0, j as f32 * 4.0)))
        .fold(f32::INFINITY, f32::min)
}

#[cfg(test)]
mod minimap_prim_tests {
    use super::*;

    /// Every kind the maps tell apart is there, near the centre, the roof
    /// over our head and the platform far above it.
    #[test]
    fn the_prims_scenario_holds_every_kind_of_prim_the_maps_tell_apart() {
        use crate::ui::context::flags::{OBJECT_GROUP_OWNED, OBJECT_YOU_OWNER, SCRIPTED};
        let center = Vec3::new(132.0, 126.0, 22.0);
        let NetEvent::ObjectUpdates { handle, objects } = minimap_prim_event(center) else {
            panic!("object updates expected");
        };
        assert_eq!(handle, HANDLE);
        assert!(
            objects
                .iter()
                .all(|o| MINIMAP_PRIM_IDS.contains(&o.local_id) && o.pcode == LL_PCODE_VOLUME)
        );
        let ids: std::collections::HashSet<u32> = objects.iter().map(|o| o.local_id).collect();
        assert_eq!(ids.len(), objects.len());
        let count = |keep: &dyn Fn(&ObjectUpdate) -> bool| objects.iter().filter(|o| keep(o)).count();
        let owner = |o: &ObjectUpdate| o.update_flags & (OBJECT_YOU_OWNER | OBJECT_GROUP_OWNED);
        assert_eq!(count(&|o| owner(o) == OBJECT_YOU_OWNER), 2);
        assert_eq!(count(&|o| owner(o) == (OBJECT_YOU_OWNER | OBJECT_GROUP_OWNED)), 1);
        assert_eq!(count(&|o| o.update_flags & SCRIPTED != 0), 1);
        assert_eq!(count(&|o| o.update_flags & crate::build::edits::FLAGS_USE_PHYSICS != 0), 1);
        assert_eq!(count(&|o| o.update_flags & crate::build::edits::FLAGS_PHANTOM != 0), 1);
        assert_eq!(count(&|o| o.volume.profile.curve_type == LL_PCODE_PROFILE_CIRCLE), 2);
        assert_eq!(count(&|o| o.volume.profile.curve_type == LL_PCODE_PROFILE_CIRCLE_HALF), 3);
        // the cabin: four walls linked to its floor, none large enough
        // alone for the maps, the five of them spanning more than that
        let walls: Vec<&ObjectUpdate> = objects.iter().filter(|o| o.parent_id != 0).collect();
        assert_eq!(walls.len(), 4);
        let floor = objects
            .iter()
            .find(|o| o.local_id == walls[0].parent_id)
            .expect("the cabin's floor");
        assert!(walls.iter().all(|o| o.parent_id == floor.local_id && owner(o) == 0));
        assert!(
            walls
                .iter()
                .chain([&floor])
                .all(|o| o.scale.length() <= 7.5 && o.scale.length() > 1.5)
        );
        let across = walls
            .iter()
            .map(|o| o.position.truncate().length() + o.scale.x * 0.5)
            .fold(0.0, f32::max);
        assert!(across * 2.0 > 7.5);
        // someone's other objects are all large enough for the maps
        let others = |o: &ObjectUpdate| {
            owner(o) == 0
                && o.update_flags & (SCRIPTED | crate::build::edits::FLAGS_USE_PHYSICS) == 0
                && o.parent_id == 0
                && o.local_id != floor.local_id
        };
        assert!(objects.iter().filter(|o| others(o)).all(|o| o.scale.length() > 7.5));
        // the roof starts over our head, the platform far above it
        let overhead = count(&|o| o.parent_id == 0 && o.position.z - o.scale.z * 0.5 > center.z + 2.0);
        assert_eq!(overhead, 2);
        let roots = || objects.iter().filter(|o| o.parent_id == 0);
        assert!(roots().all(|o| o.position.truncate().distance(center.truncate()) < 45.0));
    }

    /// The surround is scenery to the maps, over the estate and under its
    /// land and water, each piece rooted within the region.
    #[test]
    fn the_surround_scenario_is_scenery_over_the_estate() {
        let center = Vec3::new(132.0, 126.0, 22.0);
        let NetEvent::ObjectUpdates { handle, objects } = minimap_surround_event(center) else {
            panic!("object updates expected");
        };
        assert_eq!(handle, HANDLE);
        assert_eq!(objects.len(), 3);
        for o in &objects {
            assert!(MINIMAP_SURROUND_IDS.contains(&o.local_id) && o.parent_id == 0);
            assert!(o.scale.max_element() > crate::build::MAX_PRIM_SCALE);
            let off = (center.truncate() - o.position.truncate()).abs();
            assert!(off.cmple(o.scale.truncate() * 0.5).all(), "{:?}", o.position);
            // under the lagoon's bottom and its water (at 20 m)
            let top = o.position.z + o.scale.z * 0.5;
            assert!(top < lowest_ground() && top < 20.0, "{top}");
            assert!((0.0..256.0).contains(&o.position.x) && (0.0..256.0).contains(&o.position.y));
        }
    }
}

#[cfg(test)]
mod minimap_mark_tests {
    use super::*;

    /// Three friends of the demo's list and three others, each trio level
    /// with us, above and below, every height known.
    #[test]
    fn the_marks_scenario_places_a_friend_and_another_resident_at_each_height() {
        let center = Vec3::new(132.0, 126.0, 22.0);
        let NetEvent::CoarseLocations { handle, positions } = minimap_mark_event(center) else {
            panic!("coarse locations expected");
        };
        assert_eq!(handle, HANDLE);
        let side = |z: f32| ((z - center.z) / 7.0).clamp(-1.0, 1.0) as i32;
        let sides: Vec<(bool, i32)> = positions
            .iter()
            .map(|(id, pos)| ((100..104).any(|n| u(n) == *id), side(pos.z)))
            .collect();
        assert_eq!(sides, [(true, 0), (true, 1), (true, -1), (false, 0), (false, 1), (false, -1)]);
        assert!(positions.iter().all(|(_, pos)| pos.z > 0.0 && pos.z < 1020.0));
        assert!(positions.iter().all(|(_, pos)| pos.truncate().distance(center.truncate()) < 20.0));
    }
}

#[cfg(test)]
mod minimap_name_tests {
    use super::*;
    use aurora_net::NetCommand;

    #[test]
    fn mini_map_name_replies_preserve_both_seeded_residents_in_either_request_order() {
        let (west, east) = (u(0x327701), u(0x327702));
        let expected = [
            (west, "Luna", "Luna ✦", "luna.example"),
            (east, "Orion", "Orion ✦", "orion.example"),
        ];
        let check_names = |world: &crate::world::World| {
            for (id, first, display, username) in expected {
                let name = world.social.avatar_names.get(&id).expect("seeded resident");
                assert_eq!((name.legacy_first.as_str(), name.legacy_last.as_str()), (first, "Example"));
                assert_eq!((name.display_name.as_str(), name.username.as_str()), (display, username));
            }
        };
        for display_first in [false, true] {
            let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            for event in minimap_name_events(Vec3::ZERO) {
                world.apply(event);
            }
            check_names(&world);
            let mut commands = [
                NetCommand::RequestNames(vec![east, west]),
                NetCommand::RequestDisplayNames(vec![west, east]),
            ];
            if display_first {
                commands.reverse();
            }
            for command in commands {
                for reply in demo_reply(&command) {
                    world.apply(reply);
                }
                check_names(&world);
            }
            for (id, first, _, _) in expected {
                assert_eq!(world.social.names[&id], format!("{first} Example"));
            }
        }
    }
}

/// AURORA_DEMO_RADAR: residents around us for the radar of the People
/// window, at every kind of range (chat, shout, farther, unknown altitude);
/// with `left_behind`, three more in `RADAR_LEFT_REGION`.
pub fn radar_events(left_behind: bool) -> Vec<NetEvent> {
    let mut events = vec![NetEvent::CoarseLocations {
        handle: HANDLE,
        positions: radar_residents(),
    }];
    if left_behind {
        events.push(NetEvent::CoarseLocations {
            handle: RADAR_LEFT_REGION,
            positions: vec![
                (u(102), Vec3::new(120.0, 130.0, 24.0)),
                (u(103), Vec3::new(60.0, 200.0, 32.0)),
                (u(104), Vec3::new(210.0, 40.0, 24.0)),
            ],
        });
    }
    events
}

fn radar_residents() -> Vec<(Uuid, Vec3)> {
    vec![
        (DEMO_LOUP, Vec3::new(134.0, 132.0, 24.0)),
        (DEMO_NOVA, Vec3::new(150.0, 140.0, 24.0)),
        (DEMO_TESS, Vec3::new(96.0, 150.0, 28.0)),
        (DEMO_LONG_NAME, Vec3::new(146.0, 132.0, 24.0)),
        (DEMO_WIDE_NAME, Vec3::new(120.0, 150.0, 24.0)),
        (u(100), Vec3::new(20.0, 240.0, 60.0)),
        // no altitude: its range is unknown
        (u(101), Vec3::new(200.0, 60.0, 0.0)),
    ]
}

/// Seconds of one visit of the AURORA_DEMO_RADAR=walk resident.
const RADAR_WALK_CYCLE: f64 = 30.0;
/// The AURORA_DEMO_RADAR=walk resident (`u(105)`).
pub const RADAR_WALKER: Uuid = Uuid::from_u128(0xD0D0_0000_0000_0000_0000_0000_0000_0069);

/// AURORA_DEMO_RADAR=walk: the residents of `radar_events`, and one more who
/// arrives in the region every thirty seconds 60 m from `me`, walks up to
/// 6 m and back, then leaves: every alert of the radar in turn (region,
/// draw distance, chat range, in and out), with its sound and its messages
/// to scripts. `t` is in seconds.
pub fn radar_walk(me: Vec3, t: f64) -> NetEvent {
    let mut positions = radar_residents();
    let phase = t % RADAR_WALK_CYCLE;
    // away for the first third, then 60 m → 6 m → 60 m
    if phase >= RADAR_WALK_CYCLE / 3.0 {
        let half = RADAR_WALK_CYCLE / 3.0;
        let d = 6.0 + 54.0 * ((phase - 2.0 * half).abs() / half) as f32;
        positions.push((RADAR_WALKER, me + Vec3::new(d, 0.0, 0.0)));
    }
    NetEvent::CoarseLocations { handle: HANDLE, positions }
}

/// AgentProfile reply of the demo residents (AURORA_DEMO_PROFILE).
fn demo_profile(id: Uuid) -> aurora_net::AvatarProfile {
    use aurora_net::profile::{days_from_civil, flags};
    let date = |y, m, d| Some((days_from_civil(y, m, d) * 86_400) as f64);
    let groups = vec![
        aurora_net::ProfileGroup {
            id: DEMO_GROUP1,
            name: "Aurora Builders".into(),
            insignia: Uuid::nil(),
        },
        aurora_net::ProfileGroup {
            id: DEMO_GROUP2,
            name: aurora_i18n::tr!("demo-northern-wolves").into(),
            insignia: Uuid::nil(),
        },
    ];
    let mut p = aurora_net::AvatarProfile {
        id,
        sl_about: aurora_i18n::tr!("demo-resident-in-aurora-viewer-s-offline-demo").into(),
        born: date(2019, 4, 2),
        hide_age: Some(false),
        online: Some(true),
        flags: flags::IDENTIFIED,
        notes: Some(String::new()),
        sl_image: tags::profile_picture(id),
        ..Default::default()
    };
    if id == DEMO_AGENT {
        p.sl_about = aurora_i18n::tr!("demo-my-demo-profile-it-can-be-edited-here-saving").into();
        p.fl_about = aurora_i18n::tr!("demo-aurora-viewer-developer").into();
        p.born = date(2012, 3, 14);
        p.flags = flags::TRANSACTED | flags::ALLOW_PUBLISH;
        p.customer_type = aurora_i18n::tr!("demo-premium").into();
        p.groups = groups;
        p.picks = vec![
            (Uuid::from_u128(0x91C0_0001), aurora_i18n::tr!("demo-aurora-beach").into()),
            (Uuid::from_u128(0x91C0_0002), aurora_i18n::tr!("demo-my-workshop").into()),
        ];
    } else if id == DEMO_LOUP {
        p.sl_about = aurora_i18n::tr!(
            "demo-lone-wolf-weekend-builder-my-partner-secondlife-app-agent",
            DEMO_NOVA = format!("{}", DEMO_NOVA)
        );
        p.fl_about = aurora_i18n::tr!("demo-mountain-enthusiast").into();
        p.partner = DEMO_NOVA;
        p.born = date(2007, 5, 12);
        p.flags = flags::TRANSACTED;
        p.customer_type = "Lifetime".into();
        p.groups = groups;
        p.picks = vec![
            (Uuid::from_u128(0x91C0_0001), aurora_i18n::tr!("demo-aurora-beach").into()),
            (Uuid::from_u128(0x91C0_0002), aurora_i18n::tr!("demo-my-workshop").into()),
        ];
        p.notes = Some(aurora_i18n::tr!("demo-met-at-the-beach-very-friendly").into());
    } else if id == DEMO_TESS {
        // three days old, no payment info: the radar's age alert
        let today = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        p.born = Some(today - 3.5 * 86_400.0);
        p.flags = 0;
    } else if id == DEMO_NOVA {
        p.partner = DEMO_LOUP;
        p.hide_age = Some(true);
        p.online = None;
        p.groups = groups.into_iter().take(1).collect();
    } else if id == DEMO_FRIEND {
        // the friend of the profile mock-up: a place link and a web link in
        // About, a partner, a group we are not in, three picks
        let region = aurora_i18n::tr!("common-boreal-lagoon");
        let slurl = format!("http://maps.secondlife.com/secondlife/{}/128/64/22", url_path(region));
        p.sl_about = aurora_i18n::tr!("demo-nova-about", slurl = slurl);
        // the names of the demo call this one "Tess ✨"
        p.partner = DEMO_NOVA;
        p.customer_type = "Premium".into();
        p.groups = vec![
            groups[0].clone(),
            aurora_net::ProfileGroup {
                id: DEMO_FIREFLIES,
                name: aurora_i18n::tr!("demo-fireflies-club").into(),
                insignia: Uuid::nil(),
            },
        ];
        p.picks = DEMO_PICKS.iter().map(|(pick, _)| (*pick, demo_pick_name(*pick).into())).collect();
        p.notes = Some(aurora_i18n::tr!("demo-nova-notes").into());
        p.fl_image = DEMO_FIRST_LIFE;
        p.fl_about = aurora_i18n::tr!("demo-nova-first-life").into();
    }
    // AURORA_DEMO_PAY: the payee's card shows her picture (issue #1195)
    if p.sl_image.is_nil() && id == DEMO_NOVA && std::env::var_os("AURORA_DEMO_PAY").is_some() {
        p.sl_image = tags::picture_texture(2);
    }
    // AURORA_DEMO_PROFILE: the residents of the scenarios have a picture
    // (and so a banner in the Aurora window)
    if p.sl_image.is_nil() && std::env::var_os("AURORA_DEMO_PROFILE").is_some() {
        p.sl_image = tags::scenario_picture(id);
    }
    // AURORA_DEMO_CHATLOG: the conversation's resident and we have one, for
    // the pictures of the history lines
    if p.sl_image.is_nil() && chatlog::mode().is_some() {
        if id == chatlog::PEER {
            p.sl_image = tags::picture_texture(3);
        } else if id == DEMO_AGENT {
            p.sl_image = tags::picture_texture(0);
        } else if chatlog::has_sender_picture(&id) {
            p.sl_image = tags::picture_texture(2);
        }
    }
    // AURORA_DEMO_PEOPLE: what the rows and the sheet show of them
    people::profile(&mut p);
    p
}

/// A group of the demo friend's profile that we are not in.
const DEMO_FIREFLIES: Uuid = Uuid::from_u128(0x6E00_0000_0000_0000_0000_0000_0000_0010);

/// The picks of the demo profiles and their snapshots.
const DEMO_PICKS: [(Uuid, Uuid); 3] = [
    (Uuid::from_u128(0x91C0_0001), demo_snapshot(1)),
    (Uuid::from_u128(0x91C0_0003), demo_snapshot(3)),
    (Uuid::from_u128(0x91C0_0002), demo_snapshot(2)),
];

pub fn slow_pick_reply() -> bool {
    std::env::var("AURORA_DEMO_PROFILE").is_ok_and(|v| v.split(':').any(|part| part == "slow-pick"))
}

/// A profile opened again in the demo keeps its saved picks. As on a grid,
/// a read after Set Location returns the parcel at the saved coordinates.
pub fn saved_profile_picks(profiles: &crate::world::profiles::Profiles, owner: Uuid, event: &mut NetEvent) {
    match event {
        NetEvent::AvatarProfile(profile) if profile.id == owner => {
            if let Some(known) = profiles.get(&profile.id).filter(|p| !p.legacy) {
                profile.picks.clone_from(&known.picks);
            }
        }
        NetEvent::PickInfo(pick) if pick.creator == owner => {
            if let Some(saved) = profiles.picks.get(&pick.id).filter(|p| p.creator == pick.creator) {
                (**pick).clone_from(saved);
                if pick.parcel.is_nil() {
                    let (handle, _) = crate::world::place_details::remote_request_at(pick.pos_global);
                    if let Ok(parcel) = place::parcel_id(handle)
                        && let Some(NetEvent::ParcelInfo(info)) = place::parcel_info(parcel)
                    {
                        pick.parcel = parcel;
                        pick.sim_name = info.sim_name;
                    }
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod profile_pick_tests {
    use super::*;

    #[test]
    fn saved_demo_pick_uses_the_parcel_at_its_location_and_reopens_in_its_owners_list() {
        let owner = DEMO_AGENT;
        let mut profiles = crate::world::profiles::Profiles::default();
        profiles.insert(demo_profile(owner));
        let id = Uuid::from_u128(99);
        let saved = aurora_net::PickInfo {
            id,
            name: "New pick".into(),
            desc: "Typed before reopening".into(),
            pos_global: glam::DVec3::new(256_280.0, 256_040.0, 30.0),
            ..Default::default()
        };
        profiles.pick_saved(owner, saved.clone());
        let mut answer = demo_reply(&aurora_net::NetCommand::PickInfoRequest { creator: owner, pick: id })
            .pop()
            .unwrap();
        saved_profile_picks(&profiles, owner, &mut answer);
        let NetEvent::PickInfo(info) = answer else {
            panic!("expected the pick")
        };
        assert_eq!(
            info.parcel,
            place::parcel_id(aurora_net::origin_to_handle(256_256, 256_000)).unwrap()
        );
        assert_ne!(info.parcel, land::PARCEL_UUID);
        assert_eq!(
            (info.pos_global, info.name.as_str(), info.desc.as_str()),
            (saved.pos_global, "New pick", "Typed before reopening")
        );
        let mut profile = NetEvent::AvatarProfile(Box::new(demo_profile(owner)));
        saved_profile_picks(&profiles, owner, &mut profile);
        assert!(matches!(profile, NetEvent::AvatarProfile(p) if p.picks.iter().any(|(pick, name)| *pick == id && name == "New pick")));
    }
}

fn demo_pick_name(pick: Uuid) -> &'static str {
    match pick.as_u128() & 0xF {
        1 => aurora_i18n::tr!("demo-aurora-beach"),
        3 => aurora_i18n::tr!("demo-lagoon-stage"),
        _ => aurora_i18n::tr!("demo-my-workshop"),
    }
}

/// A region name in the path of a place link.
fn url_path(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A demo snapshot (picks, classifieds, the first life picture):
/// `0x5A90…n`.
pub const fn demo_snapshot(n: u128) -> Uuid {
    Uuid::from_u128(0x5A90_0000_0000_0000_0000_0000_0000_0000 | n)
}

/// The demo first life picture.
const DEMO_FIRST_LIFE: Uuid = demo_snapshot(6);

/// The snapshot of a demo pick, classified or first life: a sky
/// gradient over three colors (the mock-up's pictures), 128 x 80.
fn pick_snapshot(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    const SKIES: [[[f32; 3]; 3]; 6] = [
        [[255.0, 179.0, 107.0], [196.0, 93.0, 214.0], [42.0, 47.0, 107.0]],
        [[163.0, 230.0, 53.0], [63.0, 98.0, 18.0], [26.0, 46.0, 5.0]],
        [[125.0, 211.0, 252.0], [31.0, 95.0, 122.0], [11.0, 42.0, 58.0]],
        [[253.0, 230.0, 138.0], [180.0, 83.0, 9.0], [69.0, 26.0, 3.0]],
        [[196.0, 181.0, 253.0], [99.0, 102.0, 241.0], [30.0, 27.0, 75.0]],
        [[252.0, 211.0, 77.0], [249.0, 115.0, 22.0], [28.0, 25.0, 23.0]],
    ];
    let n = id.as_u128() ^ demo_snapshot(0).as_u128();
    let sky = *SKIES.get(usize::try_from(n).ok()?.checked_sub(1)?)?;
    let (w, h) = (128u32, 80u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            // 160°: mostly down the picture, a little across
            let t = ((y as f32 / (h - 1) as f32) * 0.85 + (x as f32 / (w - 1) as f32) * 0.15).clamp(0.0, 1.0);
            let (a, b, k) = if t < 0.55 {
                (sky[0], sky[1], t / 0.55)
            } else {
                (sky[1], sky[2], (t - 0.55) / 0.45)
            };
            for c in 0..3 {
                px.push((a[c] + (b[c] - a[c]) * k) as u8);
            }
            px.push(255);
        }
    }
    Some((px, w, h))
}

/// AURORA_DEMO_CONTACTS: two contact sets (one with a non-friend), an alias
/// and a removed display name, written to the demo account's file once.
pub fn seed_contact_sets(world: &mut crate::world::World) {
    if !world.contact_sets.set_names().is_empty() {
        return;
    }
    let friends: Vec<Uuid> = world.social.friends.iter().map(|f| f.id).collect();
    let is_friend = |id: &Uuid| friends.contains(id);
    let cs = &mut world.contact_sets;
    cs.add_set(aurora_i18n::tr!("demo-family"));
    cs.set_color(aurora_i18n::tr!("demo-family"), [0.72, 0.52, 1.0, 1.0]);
    cs.add_to_set(&[u(100), u(102), DEMO_LOUP], aurora_i18n::tr!("demo-family"), is_friend);
    cs.add_set(aurora_i18n::tr!("demo-work"));
    cs.set_color(aurora_i18n::tr!("demo-work"), [0.35, 0.85, 0.8, 1.0]);
    cs.add_to_set(&[u(101), u(102)], aurora_i18n::tr!("demo-work"), is_friend);
    cs.set_pseudonym(&[u(102)], aurora_i18n::tr!("demo-orion-the-great"), is_friend);
    cs.remove_display_name(&[u(103)], is_friend);
}

/// Item of the notification center's sample inventory offer.
pub const DEMO_OFFER: Uuid = Uuid::from_u128(0x0FFE_0000_0000_0000_0000_0000_0000_0001);

/// Who sends the notification center's samples, the giver of `DEMO_OFFER`
/// (Violet Wolf in the offers, Orion Example in the demo's names).
pub const DEMO_GIVER: Uuid = Uuid::from_u128(2);

/// AURORA_DEMO_INVENTORY=offer-card[-legacy][-keep|-reject|-show]: the
/// sample offer's card in Violet Wolf's conversation, opened in sight (no
/// toast), with the bubbles or the legacy lines; `-keep` keeps it from the
/// card at frame 700, `-reject` rejects it from its notification, `-show`
/// keeps it with "Show accepted items in the inventory" on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OfferCardScene {
    pub legacy: bool,
    pub keep: bool,
    pub reject: bool,
}

/// `AURORA_DEMO_INVENTORY=new-account` (#5057): the inventory of a new
/// account, without the Trash, Landmarks, Favorites and Materials folders
/// the grid leaves to the viewer; the viewer creates them after login
/// (`Inventory::take_common_folders`), with Calling Cards, Current Outfit,
/// Settings and Received Items, which the demo never lists.
pub fn new_account() -> bool {
    std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|mode| mode == "new-account")
}

pub fn offer_card_scene() -> Option<OfferCardScene> {
    let mode = std::env::var("AURORA_DEMO_INVENTORY").ok()?;
    let rest = mode.strip_prefix("offer-card")?;
    let (legacy, rest) = match rest.strip_prefix("-legacy") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    match rest {
        "" | "-keep" | "-reject" | "-show" => Some(OfferCardScene {
            legacy,
            keep: matches!(rest, "-keep" | "-show"),
            reject: rest == "-reject",
        }),
        _ => None,
    }
}

/// AURORA_DEMO_INVENTORY=offer-object-show: an object's offer (its
/// transaction) and what accepting it delivers.
pub const DEMO_TASK_OFFER: Uuid = Uuid::from_u128(0x0FFE_0000_0000_0000_0000_0000_0000_0002);
pub const DEMO_TASK_GIFT: Uuid = Uuid::from_u128(0x0FFE_0000_0000_0000_0000_0000_0000_0003);

/// "Show accepted items in the inventory" demos (`AURORA_DEMO_INVENTORY=
/// offer-show|offer-card-show|offer-object-show`): the inventory closed and
/// the option on, the offer kept at frame 700.
pub fn show_accepted_scene() -> bool {
    std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|mode| mode.starts_with("offer") && mode.ends_with("-show"))
}

/// Accept the synthetic resident/object offer on arrival, without a click.
pub fn auto_accept_inventory_scene() -> bool {
    std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|mode| {
        matches!(
            mode.as_str(),
            "offer-auto" | "offer-auto-show" | "offer-object-auto" | "offer-object-auto-show"
        )
    })
}

/// The simulator's answer to keeping `DEMO_TASK_OFFER`: the gift added to
/// the folder of the acceptance (BulkUpdateInventory).
pub fn task_offer_delivery(command: &aurora_net::NetCommand, owner: Uuid) -> Option<NetEvent> {
    let aurora_net::NetCommand::SendImDialog {
        dialog: crate::world::notifications::im::TASK_INVENTORY_ACCEPTED,
        id: DEMO_TASK_OFFER,
        bucket,
        ..
    } = command
    else {
        return None;
    };
    let parent = Uuid::from_slice(bucket).ok()?;
    Some(NetEvent::InventoryUpdated {
        bulk: false,
        folders: Vec::new(),
        items: vec![aurora_net::inventory::InvItem {
            id: DEMO_TASK_GIFT,
            parent,
            name: aurora_i18n::tr!("received-filing-demo-object").into(),
            asset_type: 6,
            inv_type: 6,
            owner,
            base_mask: 0x7fffffff,
            owner_mask: 0x7fffffff,
            ..Default::default()
        }],
    })
}

/// What fetching `DEMO_OFFER` by id returns: the offered object, filed by
/// the "server" in `parent`.
pub fn offered_item(parent: Uuid, owner: Uuid) -> aurora_net::inventory::InvItem {
    aurora_net::inventory::InvItem {
        id: DEMO_OFFER,
        parent,
        name: aurora_i18n::tr!("demo-aurora-lantern").into(),
        asset_type: 6,
        inv_type: 6,
        creator: Uuid::from_u128(2),
        owner,
        base_mask: 0x7fffffff,
        owner_mask: 0x7fffffff,
        ..Default::default()
    }
}

/// The demo's listing of one inventory folder: five demo objects, the
/// skeleton's folders under the root, or a scenario's own contents.
fn demo_folder(f: Uuid, owner: Uuid) -> aurora_net::inventory::FolderContents {
    use aurora_net::inventory::{FolderContents, InvItem};
    if let Some(c) = env::folder_contents(f, owner).or_else(|| place::folder_contents(f, owner)) {
        return c;
    }
    let items: Vec<InvItem> = (0..5u128)
        .map(|i| InvItem {
            id: Uuid::from_u128(f.as_u128() ^ (0xABC0 + i)),
            parent: f,
            name: aurora_i18n::tr!("demo-demo-object", value0 = format!("{}", i + 1)),
            desc: String::new(),
            asset_type: [6, 3, 7, 0, 10][i as usize],
            inv_type: [6, 3, 7, 0, 10][i as usize],
            asset_id: Uuid::nil(),
            flags: 0,
            favorite: false,
            favorite_known: false,
            creator: Uuid::nil(),
            created_at: 0,
            owner,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            thumbnail: Uuid::nil(),
            thumbnail_known: false,
            base_mask: 0x7fffffff,
            owner_mask: 0x7fffffff,
            last_owner: uuid::Uuid::nil(),
            group_id: uuid::Uuid::nil(),
            group_owned: false,
            sale_type: 0,
            sale_price: 0,
        })
        .collect();
    let subfolders = if f == u(1) {
        aurora_net::inventory::parse_skeleton(&demo_raw()["inventory-skeleton"])
            .into_iter()
            .filter(|x| x.parent == u(1))
            .collect()
    } else {
        Vec::new()
    };
    FolderContents {
        folder_id: f,
        owner_id: owner,
        version: 2,
        folders: subfolders,
        items: if f == u(1) || f == u(PHOTO_ALBUM_FOLDER) {
            Vec::new()
        } else {
            items
        },
    }
}

pub fn demo_reply(cmd: &aurora_net::NetCommand) -> Vec<NetEvent> {
    // AURORA_DEMO_CHATLOG=service:recvim: the service keeps what we send Nova
    chatlog::keep_sent(cmd);
    if let aurora_net::NetCommand::FetchInventoryOrphans { request } = cmd {
        let contents = if std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|mode| mode == "lost") {
            crate::world::inventory::demo::lost_reply(DEMO_AGENT)
        } else {
            Default::default()
        };
        return vec![NetEvent::InventoryOrphansFetched {
            request: *request,
            owner: DEMO_AGENT,
            result: Ok(contents),
        }];
    }
    // what scripts would hear of a click (AURORA_DEMO_WORLD_CLICKS)
    use aurora_net::control::{LBUTTON_DOWN, LBUTTON_UP, ML_LBUTTON_DOWN, ML_LBUTTON_UP};
    match cmd {
        aurora_net::NetCommand::OneShotControl(f) if f & (LBUTTON_DOWN | LBUTTON_UP | ML_LBUTTON_DOWN | ML_LBUTTON_UP) != 0 => {
            log::info!("demo server: click bits {f:#010x}");
        }
        aurora_net::NetCommand::ObjectGrab { local_id, .. } => log::info!("demo server: ObjectGrab {local_id}"),
        _ => {}
    }
    if let Some(events) = hud::reply(cmd) {
        return events;
    }
    if let Some(events) = group_region::reply(cmd) {
        return events;
    }
    if let Some(events) = group::reply(cmd) {
        return events;
    }
    if let Some(events) = search::reply(cmd) {
        return events;
    }
    if let Some(events) = social_menu::reply(cmd) {
        return events;
    }
    if let Some(events) = pose_stand::reply(cmd) {
        return events;
    }
    match cmd {
        // a lure accepted offline: the teleport starts, then has nowhere to go
        aurora_net::NetCommand::AcceptLure { .. } => vec![
            NetEvent::TeleportStarted { flags: 0 },
            NetEvent::viewer_teleport_failed(aurora_i18n::tr!("demo-no-teleport-offline")),
        ],
        aurora_net::NetCommand::AgentAnimation { anim, start: false }
            if *anim == SEAT_ANIM
                || (*anim == CROWD_DANCE_ANIM
                    && matches!(
                        std::env::var("AURORA_DEMO_WORN").as_deref(),
                        Ok("temporary-detach" | "temporary-drop")
                    )) =>
        {
            vec![NetEvent::AvatarAnimations {
                avatar: DEMO_AGENT,
                anims: vec![(IDLE_ANIM, 1)],
                sources: Vec::new(),
            }]
        }
        // the region environment is Region / Estate's simulator's
        aurora_net::NetCommand::Land(l) => region::environment_reply(l).unwrap_or_else(|| land::reply(l)),
        aurora_net::NetCommand::Estate(e) => region::reply(e),
        aurora_net::NetCommand::RequestNames(ids) => {
            let names = [
                aurora_i18n::tr!("demo-nova-example"),
                "Pixel Boutique",
                aurora_i18n::tr!("demo-orion-example"),
                "Tess Touch",
            ];
            vec![NetEvent::Names(
                ids.iter()
                    .map(|id| {
                        if let Some((first, last, _)) = share::name(id) {
                            return (*id, first, last);
                        }
                        if let Some(name) = minimap_name_for(id) {
                            return (*id, name.legacy_first, name.legacy_last);
                        }
                        if let Some((first, last, _)) = group::member_name(id).or_else(|| chatlog::sender_name(id)) {
                            return (*id, first.to_owned(), last.to_owned());
                        }
                        let n = (id.as_u128() & 0xFF) as usize % names.len();
                        let mut it = names[n].split(' ');
                        (*id, it.next().unwrap_or("").to_owned(), it.next().unwrap_or("").to_owned())
                    })
                    .collect(),
            )]
        }
        // People API names: half of them with a chosen display name
        aurora_net::NetCommand::RequestDisplayNames(ids) => {
            let names = [
                ("Nova", aurora_i18n::tr!("demo-example"), "Nova ♪"),
                ("pixelboutique", "Resident", ""),
                ("Orion", aurora_i18n::tr!("demo-example"), ""),
                ("tesstouch", "Resident", "Tess ✨"),
            ];
            vec![NetEvent::DisplayNames {
                names: ids
                    .iter()
                    .map(|id| {
                        if let Some(name) = minimap_name_for(id) {
                            return name;
                        }
                        let glyphs = glyphs::resident(id);
                        let (first, last, dn) = if *id == DEMO_AGENT {
                            ("Aurora", "Demo", "")
                        } else if let Some(long) = long_name(id) {
                            long
                        } else if let Some(resident) = people::name(id) {
                            resident
                        } else if let Some(resident) = tags::name(id) {
                            resident
                        } else if let Some(member) = group::member_name(id).or_else(|| chatlog::sender_name(id)) {
                            member
                        } else if let Some((first, sample)) = &glyphs {
                            (first.as_str(), "Resident", sample.display_name)
                        } else {
                            names[(id.as_u128() & 0xFF) as usize % names.len()]
                        };
                        // AURORA_DEMO_SHARE: Orion Example 001… override the cycle
                        let owned = share::name(id);
                        let (first, last, dn) = if let Some((ref f, ref l, ref d)) = owned {
                            (f.as_str(), l.as_str(), d.as_str())
                        } else {
                            (first, last, dn)
                        };
                        let username = if last == "Resident" {
                            first.to_lowercase()
                        } else {
                            format!("{first}.{last}").to_lowercase()
                        };
                        aurora_net::AvatarNameData {
                            id: *id,
                            display_name: if dn.is_empty() {
                                if last == "Resident" {
                                    first.into()
                                } else {
                                    format!("{first} {last}")
                                }
                            } else {
                                dn.into()
                            },
                            username,
                            legacy_first: first.into(),
                            legacy_last: last.into(),
                            is_default: dn.is_empty(),
                            next_update: 0.0,
                        }
                    })
                    .collect(),
                bad_ids: Vec::new(),
                max_age: None,
            }]
        }
        // display name change, never sent for real in demo mode: accepted
        // (locked for a week), or refused with AURORA_DEMO_DISPLAYNAME_ERROR
        // as error_tag
        aurora_net::NetCommand::SetDisplayName { old, new } => {
            if let Ok(tag) = std::env::var("AURORA_DEMO_DISPLAYNAME_ERROR") {
                let mut content = Llsd::new_map();
                content.insert("error_tag", tag);
                return vec![NetEvent::SetDisplayNameReply {
                    status: 400,
                    reason: "Bad Request".into(),
                    content,
                }];
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let reset = new.is_empty();
            let name = aurora_net::AvatarNameData {
                id: DEMO_AGENT,
                username: "aurora.demo".into(),
                display_name: if reset { "Aurora Demo".into() } else { new.clone() },
                legacy_first: "Aurora".into(),
                legacy_last: "Demo".into(),
                is_default: reset,
                next_update: now + 7.0 * 86400.0,
            };
            let mut content = Llsd::new_map();
            content.insert("display_name", name.display_name.clone());
            vec![
                NetEvent::SetDisplayNameReply {
                    status: 200,
                    reason: "OK".into(),
                    content,
                },
                NetEvent::DisplayNameUpdate {
                    name,
                    old_display_name: old.clone(),
                },
            ]
        }
        aurora_net::NetCommand::FetchInventory { folders, owner, .. } => {
            let out = folders.iter().map(|f| demo_folder(*f, *owner)).collect();
            vec![NetEvent::InventoryContents(out)]
        }
        // no depth limit to reach here: whole subtrees, parents first
        aurora_net::NetCommand::FetchInventoryTree {
            request,
            parent,
            children,
            depth,
            owner,
            ..
        } => {
            let mut todo: Vec<(Uuid, i32)> = if children.is_empty() {
                vec![(*parent, *depth)]
            } else {
                children.iter().rev().map(|c| (*c, depth - 1)).collect()
            };
            let mut out = Vec::new();
            while let Some((f, depth)) = todo.pop() {
                let c = demo_folder(f, *owner);
                if depth > 0 {
                    todo.extend(c.folders.iter().rev().filter(|x| x.parent == f).map(|x| (x.id, depth - 1)));
                }
                out.push(c);
            }
            vec![NetEvent::InventoryTreeFetched {
                request: *request,
                result: Ok(out),
                read_scope: None,
            }]
        }
        // block list: Violet Wolf, an object, a name and the chat of group 2
        aurora_net::NetCommand::RequestMuteList { .. } => {
            // AURORA_DEMO_PEOPLE's tabs: their own block list
            if people::server_empty_mute_list() {
                return vec![NetEvent::MuteList(aurora_net::MuteListSource::ServerEmpty)];
            }
            if let Some(text) = people::mute_list() {
                return vec![NetEvent::MuteList(aurora_net::MuteListSource::File(text))];
            }
            let text = aurora_i18n::tr!(
                "demo-1-violet-wolf-0-2-spam-box-0-0",
                value0 = format!("{}", DEMO_LOUP),
                value1 = format!("{}", Uuid::from_u128(0xB10C_0000_0000_0000_0000_0000_0000_0001)),
                value2 = format!("{}", Uuid::nil()),
                value3 = format!("{}", Uuid::nil()),
                value4 = format!("{}", DEMO_GROUP2)
            );
            // The animesh fixture needs its wearer visible in full, and
            // AURORA_DEMO_PEOPLE the wolf as a friend. The attachment-click,
            // derender, reload and seat-kill fixtures need the same
            // visible, unblocked wearer.
            let text = if std::env::var_os("AURORA_DEMO_ANIMESH").is_some()
                || std::env::var_os("AURORA_DEMO_DERENDER").is_some()
                || std::env::var_os("AURORA_DEMO_RELOAD_AVATAR").is_some()
                || std::env::var_os("AURORA_DEMO_FRIENDS_ONLY").is_some()
                || seat_kill::on()
                || std::env::var("AURORA_DEMO_WORLD_CLICKS").is_ok_and(|m| m.starts_with("worn-"))
                || people::mode().is_some()
                || social_menu::step().is_some()
            {
                text.lines().skip(1).collect::<Vec<_>>().join("\n")
            } else {
                text
            };
            // The restoration fixture needs both quiet groups open; the
            // ordinary demo deliberately blocks the second group's chat.
            let text = if chatlog::mode() == Some(chatlog::Mode::Restore) {
                let blocked = crate::world::mutes::group_chat_name(&DEMO_GROUP2);
                text.lines().filter(|line| !line.contains(&blocked)).collect::<Vec<_>>().join("\n")
            } else {
                text
            };
            let text = text + &tags::mute_line().unwrap_or_default();
            chatlog::mute_list_reply(text)
        }
        // two groups, and someone starts a chat in the first one
        aurora_net::NetCommand::RequestGroups => {
            // GP_SESSION_JOIN: the group chat can be opened from Contacts
            // AURORA_DEMO_LAND=…:officer adds the land powers of the parcel's group
            let g = |id: Uuid, name: &str, notices: bool| aurora_net::GroupMembership {
                id,
                name: name.into(),
                insignia: Uuid::nil(),
                powers: 1 << 16 | land::group_powers(id),
                accept_notices: notices,
                list_in_profile: true,
                contribution: 0,
            };
            // our abilities in the first one follow the group profile's
            // scenario; the groups joined or left since are in the list
            let mut groups = vec![
                aurora_net::GroupMembership {
                    // with the land powers of AURORA_DEMO_LAND's role
                    powers: group::my_powers() | land::group_powers(DEMO_GROUP1),
                    contribution: group::MY_CONTRIBUTION,
                    ..g(DEMO_GROUP1, "Aurora Builders", true)
                },
                // the one with an insignia (its search profile's): the
                // lists show it, the others the group glyph
                aurora_net::GroupMembership {
                    insignia: TEX_SNAPSHOT,
                    // AURORA_DEMO_CONV_MODERATE: a second group where we
                    // manage bans, for "Ban from all my groups"
                    powers: g(DEMO_GROUP2, "", false).powers
                        // AURORA_DEMO_GROUP_PROFILE=…:second: our abilities
                        // of the first group, to write a notice in both
                        | if group::second_group() == Some(DEMO_GROUP2) {
                            group::my_powers()
                        } else {
                            0
                        }
                        | if crate::ui::chat::moderation::demo_mode().is_some() {
                            aurora_net::groups::powers::GROUP_BAN_ACCESS
                        } else {
                            0
                        },
                    ..g(DEMO_GROUP2, aurora_i18n::tr!("demo-northern-wolves"), false)
                },
                aurora_net::GroupMembership {
                    list_in_profile: false,
                    ..g(DEMO_GROUP3, aurora_i18n::tr!("common-plaza-market"), true)
                },
            ];
            // AURORA_DEMO_GROUPS=many: exercise the Conversations group
            // picker with more entries than fit in its submenu.
            match std::env::var("AURORA_DEMO_GROUPS").as_deref() {
                Ok("many") => groups.extend((0..64).map(|i| {
                    let id = Uuid::from_u128(group::MANY_GROUPS + i);
                    g(id, &format!("Demo group {:02}", i + 1), true)
                })),
                // AURORA_DEMO_GROUPS=150: the grid's most, two in three
                // with our abilities of the first group, to copy a notice
                // to many groups
                Ok("150") => {
                    let room = group::MAX_GROUPS.saturating_sub(groups.len()) as u128;
                    groups.extend((0..room).map(|i| {
                        let id = Uuid::from_u128(group::MANY_GROUPS + i);
                        let mut m = g(id, &format!("Demo group {:03}", i + 1), true);
                        if group::many_group_sends(id) {
                            m.powers |= group::my_powers();
                        }
                        m
                    }));
                }
                _ => {}
            }
            if !group::adjust_groups(&mut groups) {
                return vec![NetEvent::Groups(groups)];
            }
            let active_group = if std::env::var("AURORA_DEMO_ACTIVE_GROUP").is_ok_and(|v| v == "none") {
                NetEvent::ActiveGroup {
                    id: Uuid::nil(),
                    name: String::new(),
                    title: String::new(),
                }
            } else {
                NetEvent::ActiveGroup {
                    id: DEMO_GROUP1,
                    name: "Aurora Builders".into(),
                    title: aurora_i18n::tr!("demo-builder").into(),
                }
            };
            vec![
                NetEvent::Groups(groups),
                active_group,
                NetEvent::SessionInvite(aurora_net::SessionInvite {
                    session: DEMO_GROUP1,
                    from: DEMO_NOVA,
                    from_name: aurora_i18n::tr!("demo-nova-example").into(),
                    message: aurora_i18n::tr!("demo-hi-everyone-we-re-building-the-plaza-tonight").into(),
                    session_name: "Aurora Builders".into(),
                    offline: false,
                    timestamp: 0,
                }),
            ]
        }
        aurora_net::NetCommand::ActivateGroup(id) => {
            let (name, title) = if *id == DEMO_GROUP1 {
                ("Aurora Builders".into(), aurora_i18n::tr!("demo-builder").into())
            } else if *id == DEMO_GROUP2 {
                (
                    aurora_i18n::tr!("demo-northern-wolves").into(),
                    aurora_i18n::tr!("demo-group-officer").into(),
                )
            } else if *id == DEMO_GROUP3 {
                (
                    aurora_i18n::tr!("common-plaza-market").into(),
                    aurora_i18n::tr!("demo-group-member").into(),
                )
            } else {
                (String::new(), String::new())
            };
            vec![NetEvent::ActiveGroup { id: *id, name, title }]
        }
        aurora_net::NetCommand::LeaveGroup(id) => vec![NetEvent::GroupDropped(*id)],
        // the change comes back as the member's update; with
        // AURORA_DEMO_CONV_MODERATE=error the server refuses it
        aurora_net::NetCommand::ModerateText { session, agent, allow } => {
            log::info!("demo: mute update of {agent} in {session} (text allowed: {allow})");
            if crate::ui::chat::moderation::demo_mode() == Some("error") {
                vec![NetEvent::SessionModerationFailed {
                    session: *session,
                    forbidden: true,
                }]
            } else {
                vec![NetEvent::SessionAgents {
                    session: *session,
                    agents: vec![aurora_net::SessionAgent {
                        agent: *agent,
                        present: None,
                        moderator: None,
                        text_muted: Some(!*allow),
                        entered: false,
                    }],
                }]
            }
        }
        aurora_net::NetCommand::ChatSession { method, session } => {
            let me = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0001);
            let agents = |ids: &[Uuid]| {
                ids.iter()
                    .map(|a| aurora_net::SessionAgent {
                        agent: *a,
                        present: Some(true),
                        // AURORA_DEMO_CONV_MODERATE: we moderate it too
                        moderator: Some(*a == DEMO_NOVA || (*a == me && crate::ui::chat::moderation::demo_mode().is_some())),
                        text_muted: None,
                        entered: false,
                    })
                    .collect::<Vec<_>>()
            };
            match method {
                aurora_net::SessionMethod::AcceptInvitation => {
                    let mut ev = vec![NetEvent::ChatSessionReply {
                        method: *method,
                        session: *session,
                        result: Some(aurora_llsd::Llsd::Undef),
                        not_found: false,
                    }];
                    ev.push(NetEvent::SessionAgents {
                        session: *session,
                        agents: agents(&[me, DEMO_NOVA, DEMO_TESS, DEMO_LOUP]),
                    });
                    // the blocked member's message must not show
                    ev.push(NetEvent::InstantMessage(aurora_net::InstantMessage {
                        from_agent_id: DEMO_LOUP,
                        from_name: aurora_i18n::tr!("demo-violet-wolf").into(),
                        to_agent_id: me,
                        dialog: 17,
                        session_id: *session,
                        message: aurora_i18n::tr!("demo-message-from-a-blocked-resident").into(),
                        offline: false,
                        from_group: false,
                        binary_bucket: b"Aurora Builders\0".to_vec(),
                        timestamp: 0,
                    }));
                    ev.push(NetEvent::InstantMessage(aurora_net::InstantMessage {
                        from_agent_id: DEMO_TESS,
                        from_name: "Tess Touch".into(),
                        to_agent_id: me,
                        dialog: 17,
                        session_id: *session,
                        message: aurora_i18n::tr!("demo-arriving-with-textures").into(),
                        offline: false,
                        from_group: false,
                        binary_bucket: b"Aurora Builders\0".to_vec(),
                        timestamp: 0,
                    }));
                    ev
                }
                aurora_net::SessionMethod::FetchHistory => {
                    let line = |from: Uuid, name: &str, text: &str, ago: u64| {
                        let t = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0)
                            .saturating_sub(ago);
                        aurora_llsd::llsd_map! { "from_id" => from, "from" => name, "message" => text, "time" => t as f64 }
                    };
                    let history = aurora_llsd::Llsd::Array(vec![
                        line(
                            DEMO_TESS,
                            "Tess Touch",
                            aurora_i18n::tr!("demo-has-anyone-seen-the-new-eep-sky"),
                            3600,
                        ),
                        line(
                            DEMO_LOUP,
                            aurora_i18n::tr!("demo-violet-wolf"),
                            aurora_i18n::tr!("demo-history-from-a-blocked-resident"),
                            3000,
                        ),
                        line(
                            DEMO_NOVA,
                            aurora_i18n::tr!("demo-nova-example"),
                            aurora_i18n::tr!("demo-yes-beautiful-at-sunset"),
                            2400,
                        ),
                    ]);
                    vec![NetEvent::ChatSessionReply {
                        method: *method,
                        session: *session,
                        result: Some(history),
                        not_found: false,
                    }]
                }
                aurora_net::SessionMethod::DeclineInvitation => Vec::new(),
            }
        }
        // voice calls: the simulated ChatSessionRequest (AURORA_DEMO_CALL)
        aurora_net::NetCommand::Call { method, session, .. } => calls::reply(method.clone(), *session),
        // the request made once after login: what the grid kept while we
        // were away (AURORA_DEMO_CHATLOG=offline), else nothing
        // AURORA_DEMO_CHATLOG=service: the Chat Service's list and pages
        aurora_net::NetCommand::ChatServiceRequest { id, url, body } => {
            vec![chatlog::service_reply(DEMO_AGENT, *id, url, body.as_ref())]
        }
        aurora_net::NetCommand::RequestOfflineMessages => match chatlog::mode() {
            Some(chatlog::Mode::Offline | chatlog::Mode::Service) => chatlog::offline_messages(DEMO_AGENT),
            // AURORA_DEMO_CONV_OPTIONS: Orion's and a group's
            _ if conv_options::scene().is_some() => conv_options::offline_messages(DEMO_AGENT),
            _ => Vec::new(),
        },
        // a conference started by message (AURORA_DEMO_CALL=conference-legacy)
        aurora_net::NetCommand::SendImDialog {
            dialog: 16, id, bucket, ..
        } => calls::legacy_conference(*id, bucket),
        // a line of ours in a group chat (AURORA_DEMO_GROUP_ERROR)
        aurora_net::NetCommand::SendImDialog {
            dialog: 17, id, message, ..
        } => group_error::reply(*id, message),
        // opening a group chat ourselves
        aurora_net::NetCommand::SendImDialog { dialog: 15, id, .. } => vec![NetEvent::SessionStarted {
            temp_session: *id,
            session: *id,
            success: true,
            error: String::new(),
            agents: vec![aurora_net::SessionAgent {
                agent: DEMO_TESS,
                present: Some(true),
                moderator: None,
                text_muted: None,
                entered: false,
            }],
        }],
        // the typing notices are no lines
        aurora_net::NetCommand::Chat {
            chat_type: aurora_net::ChatType::StartTyping | aurora_net::ChatType::StopTyping,
            ..
        } => Vec::new(),
        // the simulator plays our typing animation (and the stand again
        // once it stops), as for anyone in range
        aurora_net::NetCommand::AgentAnimation { anim, start } if *anim == crate::world::radar::ANIM_AGENT_TYPE => {
            let mut anims = vec![(IDLE_ANIM, 1)];
            if *start {
                anims.push((*anim, 2));
            }
            vec![NetEvent::AvatarAnimations {
                avatar: DEMO_AGENT,
                anims,
                sources: Vec::new(),
            }]
        }
        // A line on a script channel is heard by listening scripts only,
        // never echoed as local chat: the demo's worn listener answers it,
        // as a HUD driven by a gesture would (#952).
        aurora_net::NetCommand::Chat { message, channel, .. } if *channel != 0 => {
            log::info!("demo channel chat: channel={channel} message={message:?}");
            let channel = channel.to_string();
            vec![NetEvent::Chat(aurora_net::ChatMessage {
                from_name: aurora_i18n::tr!("demo-channel-listener-name").into(),
                source_id: Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0952),
                owner_id: DEMO_AGENT,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: Some(HANDLE),
                position: Vec3::ZERO,
                message: aurora_i18n::tr!(
                    "demo-channel-listener-heard",
                    channel = channel.as_str(),
                    message = message.as_str()
                ),
            })]
        }
        // local chat echoes back like the simulator does
        aurora_net::NetCommand::Chat { message, chat_type, .. } => vec![NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Aurora Demo".into(),
            source_id: Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0001),
            owner_id: Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0001),
            source_type: aurora_net::ChatSourceType::Agent,
            chat_type: *chat_type,
            region: Some(HANDLE),
            position: Vec3::new(132.0, 126.0, 30.0),
            message: message.clone(),
        })],
        aurora_net::NetCommand::RequestProfile(id) => vec![NetEvent::AvatarProfile(Box::new(demo_profile(*id)))],
        aurora_net::NetCommand::PickInfoRequest { creator, pick } => {
            // the beach (parcel 0), the workshop (1), the lagoon's stage (2)
            let n = match pick.as_u128() & 0xF {
                1 => 0,
                3 => 2,
                _ => 1,
            };
            let (desc, sim) = match n {
                0 => (
                    aurora_i18n::tr!("demo-a-quiet-spot-by-the-water-perfect-for-watching"),
                    aurora_i18n::tr!("common-aurora-demo"),
                ),
                1 => (aurora_i18n::tr!("demo-workshop-desc"), aurora_i18n::tr!("common-sandbox")),
                _ => (aurora_i18n::tr!("demo-lagoon-stage-desc"), aurora_i18n::tr!("common-boreal-lagoon")),
            };
            vec![NetEvent::PickInfo(Box::new(aurora_net::PickInfo {
                id: *pick,
                creator: *creator,
                parcel: Uuid::from_u128(0x9A2C_E100 + n as u128),
                name: demo_pick_name(*pick).into(),
                desc: desc.into(),
                snapshot: DEMO_PICKS.iter().find(|(p, _)| p == pick).map_or(Uuid::nil(), |(_, s)| *s),
                sim_name: sim.into(),
                pos_global: glam::DVec3::new(256_000.0 + 140.0, 256_000.0 + 120.0, 25.0),
                enabled: true,
                ..Default::default()
            }))]
        }
        aurora_net::NetCommand::RemoteParcelRequest { handle, position, .. } => place::remote_parcel(*handle, *position),
        aurora_net::NetCommand::RegionHandleRequest(id) => place::region_handle(*id),
        aurora_net::NetCommand::ParcelInfoRequest(id) => match place::parcel_info(*id) {
            Some(ev) => vec![ev],
            // the parcels of the profile picks: the plaza, the sandbox's
            // workshop, the club of the lagoon (moderate)
            None => {
                let (name, sim, flags) = match id.as_u128() {
                    0x9A2C_E101 => ("", aurora_i18n::tr!("common-sandbox"), 0),
                    0x9A2C_E102 => (aurora_i18n::tr!("demo-fireflies-club"), aurora_i18n::tr!("common-boreal-lagoon"), 1),
                    _ => (aurora_i18n::tr!("common-aurora-plaza"), aurora_i18n::tr!("common-aurora-demo"), 0),
                };
                vec![NetEvent::ParcelInfo(Box::new(aurora_net::ParcelSummary {
                    id: *id,
                    name: name.into(),
                    sim_name: sim.into(),
                    flags,
                    ..Default::default()
                }))]
            }
        },
        cmd @ (aurora_net::NetCommand::ClassifiedsRequest(_)
        | aurora_net::NetCommand::ClassifiedInfoRequest(_)
        | aurora_net::NetCommand::ClassifiedUpdate(_)
        | aurora_net::NetCommand::ClassifiedDelete(_)
        | aurora_net::NetCommand::ClassifiedStatsRequest(_)
        | aurora_net::NetCommand::ClassifiedClick { .. }) => classifieds::reply(cmd).unwrap_or_default(),
        aurora_net::NetCommand::MapBlockRequest {
            min_x,
            min_y,
            max_x,
            max_y,
            null_sims,
        } => {
            let mut blocks: Vec<aurora_net::MapBlock> = demo_sims()
                .iter()
                .filter(|s| (*min_x..=*max_x).contains(&s.0) && (*min_y..=*max_y).contains(&s.1))
                .map(|s| map_block(s.0, s.1, s.2, s.3))
                .collect();
            let known = blocks.len();
            for (x, y) in far_terrain::sims(*min_x..=*max_x, *min_y..=*max_y) {
                if !blocks[..known].iter().any(|b| (b.x, b.y) == (x, y)) {
                    blocks.push(map_block(x, y, &format!("Far {x} {y}"), 13));
                }
            }
            if *null_sims && blocks.is_empty() {
                blocks.push(map_block(*min_x, *min_y, "", 255));
            }
            vec![NetEvent::MapBlocks {
                blocks,
                null_sims: *null_sims,
            }]
        }
        aurora_net::NetCommand::MapNameRequest { name } => {
            let n = name.trim_end_matches('#').to_lowercase();
            let mut blocks: Vec<aurora_net::MapBlock> = demo_sims()
                .iter()
                .filter(|s| s.2.to_lowercase().starts_with(&n))
                .map(|s| map_block(s.0, s.1, s.2, s.3))
                .collect();
            blocks.push(map_block(0, 0, "", 0));
            vec![NetEvent::MapBlocks { blocks, null_sims: false }]
        }
        // the two online friends who let us map them: one in our region, one
        // in the Boreal Lagoon
        aurora_net::NetCommand::FindAgent(prey) if [u(100), u(102)].contains(prey) => {
            let remote = std::env::var_os("AURORA_DEMO_FRIEND_LOCATION").is_some();
            let (x, y) = if *prey == u(100) && !remote {
                (256_020.0, 256_240.0)
            } else {
                (256_316.0, 256_200.0)
            };
            vec![NetEvent::AgentFound { prey: *prey, x, y }]
        }
        aurora_net::NetCommand::MapItemRequest { item_type, handle } => {
            use aurora_net::map_item;
            let item = |x: u32, y: u32, extra: i32, extra2: i32, name: &str| aurora_net::MapItem {
                x: 256000 + x,
                y: 256000 + y,
                id: Uuid::from_u128(0xD0_0000 + (x as u128) * 1000 + y as u128),
                extra,
                extra2,
                name: name.into(),
            };
            let items = match *item_type {
                map_item::AGENT_LOCATIONS if *handle == HANDLE => vec![item(132, 126, 2, 0, ""), item(60, 200, 1, 0, "")],
                map_item::AGENT_LOCATIONS if *handle == (256256u64 << 32) | 256000 => vec![item(300, 80, 3, 0, "")],
                map_item::TELEHUB => vec![
                    item(128, 40, 0, 1, aurora_i18n::tr!("demo-plaza-infohub")),
                    item(400, 128, 0, 0, aurora_i18n::tr!("demo-lagoon-telehub")),
                ],
                map_item::LAND_FOR_SALE => vec![item(220, 30, 1024, 2500, aurora_i18n::tr!("demo-waterfront-parcel"))],
                map_item::PG_EVENT => vec![item(90, 300, 1_791_475_200, 25, aurora_i18n::tr!("demo-northern-lights-party"))],
                _ => Vec::new(),
            };
            vec![NetEvent::MapItems {
                item_type: *item_type,
                items,
            }]
        }
        // AGENT_CONTROL_SIT_ON_GROUND / STAND_UP: the simulator swaps our
        // animations (sit_ground_constrained while sitting)
        aurora_net::NetCommand::OneShotControl(f) if f & (aurora_net::control::SIT_ON_GROUND | aurora_net::control::STAND_UP) != 0 => {
            let anim = if f & aurora_net::control::STAND_UP != 0 {
                IDLE_ANIM
            } else {
                crate::world::body::ANIM_SIT_GROUND_CONSTRAINED
            };
            vec![NetEvent::AvatarAnimations {
                sources: Vec::new(),
                avatar: DEMO_AGENT,
                anims: vec![(anim, 1)],
            }]
        }
        // Advanced › Release Keys: the region releases what the scripts
        // took, every bit of both kinds (app/release_keys.rs)
        aurora_net::NetCommand::ForceScriptControlRelease => {
            vec![NetEvent::ScriptControlChange(vec![
                (false, u32::MAX, false),
                (false, u32::MAX, true),
            ])]
        }
        // "Stop animations": the simulator answers with the stand restarted
        // (LLAgent::stopCurrentAnimations sends it right after)
        aurora_net::NetCommand::AnimationStateReset => vec![NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: DEMO_AGENT,
            anims: vec![(IDLE_ANIM, 1)],
        }],
        aurora_net::NetCommand::RequestObjectProperties { object, .. } if (970..=982).any(|id| action_id(id) == *object) => {
            vec![NetEvent::ObjectProperties(vec![aurora_net::build::ObjectProps {
                object_id: *object,
                owner_id: DEMO_NOVA,
                sale_type: action_sale_type(*object),
                next_owner_mask: aurora_net::build::perm::TRANSFER,
                // Nova may sell copies (for_sale_selection, the hover tips)
                owner_mask: aurora_net::build::perm::TRANSFER | aurora_net::build::perm::COPY | aurora_net::build::perm::MODIFY,
                sale_price: 10,
                name: if *object == action_id(971) {
                    aurora_i18n::tr!("demo-cube-for-sale")
                } else {
                    aurora_i18n::tr!("common-demo-object")
                }
                .into(),
                description: aurora_i18n::tr!("demo-offline-demo-no-real-l-is-spent").into(),
                ..Default::default()
            }])]
        }
        // the other objects' names for the hover tips (AURORA_DEMO_HOVER_TIPS)
        aurora_net::NetCommand::RequestObjectProperties { object, .. } if hover_tips::scenario().is_some() => {
            vec![NetEvent::ObjectProperties(vec![hover_tips::object_props(*object)])]
        }
        // Report Abuse: the region's categories, the reported object (owned
        // by Nova) and a report the demo keeps to itself
        aurora_net::NetCommand::RequestAbuseCategories { .. } => {
            vec![NetEvent::AbuseCategories(crate::report_abuse::default_categories())]
        }
        aurora_net::NetCommand::RequestReportObjectProperties { object, .. } => {
            vec![NetEvent::ObjectProperties(vec![aurora_net::build::ObjectProps {
                object_id: *object,
                owner_id: DEMO_NOVA,
                name: aurora_i18n::tr!("common-demo-object").into(),
                ..Default::default()
            }])]
        }
        aurora_net::NetCommand::SendAbuseReport(_) => vec![NetEvent::AbuseReportSent(Ok(()))],
        aurora_net::NetCommand::RequestPayPrice { object, .. }
            if *object == action_id(972)
                || (*object == action_id(974) && std::env::var("AURORA_DEMO_ACTIONS").is_ok_and(|m| m.starts_with("pay-linked-menu"))) =>
        {
            let (default, buttons) = match std::env::var("AURORA_DEMO_ACTIONS").unwrap_or_default().as_str() {
                "pay-layout" => (1956, vec![1956, 3913, 5870, 7826]),
                "pay-hidden" => (-1, vec![1956, -1, 5870, -1]),
                "pay-large" => (i32::MAX, vec![i32::MAX, 3913, 5870, 7826]),
                // a CasperVend-like vendor: one price, no free amount (#1869)
                "pay-vendor" | "pay-vendor-short" => (-1, vec![180, -1, -1, -1]),
                _ => (10, vec![1, 5, 10, 20]),
            };
            vec![NetEvent::PayPrice {
                object: *object,
                default,
                buttons,
            }]
        }
        aurora_net::NetCommand::RequestTaskInventory { object, .. } if *object == action_id(971) => {
            use aurora_net::build::{TaskItem, perm};
            let empty = std::env::var("AURORA_DEMO_ACTIONS").is_ok_and(|m| m == "buy-empty");
            let items = [
                (7, aurora_i18n::tr!("demo-game-rules-french"), perm::COPY | perm::TRANSFER),
                (6, aurora_i18n::tr!("demo-card-game"), perm::TRANSFER),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (ty, name, next))| TaskItem {
                item_id: action_id(995 + index as u32),
                parent_id: *object,
                owner_id: DEMO_NOVA,
                asset_type: ty,
                inv_type: ty,
                name: name.into(),
                owner_mask: if empty { 0 } else { perm::COPY | perm::TRANSFER },
                next_owner_mask: next,
                ..Default::default()
            })
            .collect();
            vec![NetEvent::TaskInventory {
                object: *object,
                serial: None,
                result: Ok(items),
            }]
        }
        aurora_net::NetCommand::RequestTaskInventory { object, .. } if *object == action_id(976) => {
            let contents = [
                (7, aurora_i18n::tr!("demo-welcome-card")),
                (10, aurora_i18n::tr!("common-demo-script")),
                (6, aurora_i18n::tr!("demo-spare-cube")),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (ty, name))| {
                let owner_mask = 0x7fff_ffff_u32
                    & match i {
                        1 => !aurora_net::build::perm::MODIFY,
                        2 => !aurora_net::build::perm::COPY,
                        _ => u32::MAX,
                    };
                aurora_llsd::llsd_map!("item_id" => action_id(990+i as u32),"parent_id" => *object,
                    "permissions" => aurora_llsd::llsd_map!(
                        "owner_id" => DEMO_AGENT,
                        "base_mask" => 0x7fff_ffff_u32,
                        "owner_mask" => owner_mask,
                        "next_owner_mask" => aurora_net::build::perm::TRANSFER),
                    "type" => ty,"inv_type" => ty,"name" => name,"desc" => aurora_i18n::tr!("demo-contents-simulated-offline"))
            })
            .collect();
            let reply = aurora_llsd::llsd_map!("contents" => Llsd::Array(contents));
            vec![NetEvent::TaskInventory {
                object: *object,
                serial: None,
                result: aurora_net::task_inventory::parse_cap(&reply),
            }]
        }
        aurora_net::NetCommand::ObjectGrabUpdate { object, position, .. } if *object == action_id(982) => {
            let mut o = action_object(982, 0, 138.0, 126.0, [0.8, 0.6, 0.3, 1.0], aurora_i18n::tr!("demo-grab-move"));
            o.position = *position;
            vec![NetEvent::ObjectUpdates {
                handle: HANDLE,
                objects: vec![o],
            }]
        }
        aurora_net::NetCommand::RequestSit { target, .. } if *target == action_id(970) || *target == action_id(986) => {
            let mut avatar = action_avatar(true);
            avatar.parent_id = if *target == action_id(986) { 986 } else { 970 };
            vec![
                NetEvent::SitResponse {
                    object: *target,
                    camera_eye: Vec3::ZERO,
                    camera_at: Vec3::ZERO,
                    force_mouselook: false,
                    auto_pilot: false,
                    sit_rotation: Quat::IDENTITY,
                },
                NetEvent::ObjectUpdates {
                    handle: HANDLE,
                    objects: vec![avatar],
                },
            ]
        }
        // AURORA_DEMO_ACTIONS=tp-door: the touched object answers like a
        // club's teleport door scripted with llMapDestination (issue #283)
        aurora_net::NetCommand::ObjectGrab { local_id: 975, .. }
            if std::env::var("AURORA_DEMO_ACTIONS").is_ok_and(|m| m.starts_with("tp-door")) =>
        {
            vec![NetEvent::ScriptTeleportRequest {
                object_name: "Club door".into(),
                region: aurora_i18n::tr!("common-aurora-demo").into(),
                position: Vec3::new(168.4, 149.7, 118.2),
                flags: aurora_net::beacon::SHOW_MAP | aurora_net::beacon::FOCUS_MAP,
            }]
        }
        _ => Vec::new(),
    }
}

pub fn action_id(id: u32) -> Uuid {
    Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | id as u128)
}

pub fn action_avatar(seated: bool) -> ObjectUpdate {
    let mut o = prim(
        9000,
        if seated {
            Vec3::new(0.0, 0.0, 1.2)
        } else {
            Vec3::new(132.0, 126.0, floor_at(132.0, 126.0) + 0.84)
        },
        Quat::from_rotation_z(0.3),
        Vec3::new(0.45, 0.6, 1.9),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.91, 0.93, 0.98, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    o.full_id = DEMO_AGENT;
    o.pcode = LL_PCODE_LEGACY_AVATAR;
    o.parent_id = if seated { 970 } else { 0 };
    o.name_values = "FirstName STRING RW SV Aurora\nLastName STRING RW SV Demo".into();
    o
}

/// Our avatar's centre above the top of a prim it sits on (no sit target:
/// the demo's simulator puts it on top).
const SEAT_LIFT: f32 = 0.5;

/// The simulator's answer to a sit on any prim of the demo (a root, its
/// local id and size): the sit response, our avatar parented to it on its
/// top, the seat's animation.
pub fn sit_on_prim(local_id: u32, full_id: Uuid, size: Vec3) -> Vec<NetEvent> {
    let mut avatar = action_avatar(true);
    avatar.parent_id = local_id;
    avatar.position = Vec3::Z * (0.5 * size.z + SEAT_LIFT);
    avatar.rotation = Quat::IDENTITY;
    vec![
        NetEvent::SitResponse {
            object: full_id,
            camera_eye: Vec3::ZERO,
            camera_at: Vec3::ZERO,
            force_mouselook: false,
            auto_pilot: false,
            sit_rotation: Quat::IDENTITY,
        },
        NetEvent::ObjectUpdates {
            handle: HANDLE,
            objects: vec![avatar],
        },
        NetEvent::AvatarAnimations {
            avatar: DEMO_AGENT,
            anims: vec![(SEAT_ANIM, 1)],
            sources: Vec::new(),
        },
    ]
}

/// Standing up from a prim at `seat` (region coordinates) of `size`: our
/// avatar unparented beside it, on the land or at the height of the seat's
/// base, whichever is higher.
pub fn stand_from_prim(seat: Vec3, size: Vec3) -> Vec<NetEvent> {
    let (x, y) = (seat.x, seat.y - 0.5 * size.y - 0.6);
    let half_height = 0.5 * action_avatar(false).scale.z;
    let z = (floor_at(x, y) + half_height).max(seat.z - 0.5 * size.z + half_height);
    let mut avatar = action_avatar(false);
    avatar.position = Vec3::new(x, y, z);
    vec![NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![avatar],
    }]
}

/// The sale type of an AURORA_DEMO_ACTIONS cube (the for-sale cube only),
/// the same in the hover / purchase reply and in the selection's
/// properties (`build/demo_sim.rs`), which the right-click menu reads.
pub fn action_sale_type(object: Uuid) -> u8 {
    if object != action_id(971) {
        return 0;
    }
    match std::env::var("AURORA_DEMO_ACTIONS").unwrap_or_default().as_str() {
        "buy-original" => 1,
        "buy-contents" | "buy-empty" => 3,
        _ => 2,
    }
}

pub fn action_mode_id(mode: &str) -> u32 {
    if mode.starts_with("probe-") {
        return 975;
    }
    if mode.starts_with("pay-linked-menu") {
        return 974;
    }
    match mode {
        "linked-touch" => return 985,
        "linked-sit" => return 986,
        _ => {}
    }
    if mode.starts_with("transparent-") || mode.starts_with("invisible-") {
        return 976;
    }
    if mode.starts_with("blend-") || mode.starts_with("mask-") {
        return 976;
    }
    if mode.starts_with("open-media") {
        return 978;
    }
    match mode.split('-').next().unwrap_or("") {
        "sit" => 970,
        "buy" => 971,
        "pay" => 972,
        "none" | "touch" | "tp" => 975,
        "open" => 976,
        "play" | "pause" => 977,
        "zoom" => 979,
        "disabled" => 980,
        "ignore" => 981,
        "grab" => 982,
        _ => 0,
    }
}

fn action_object(id: u32, action: u8, x: f32, y: f32, color: [f32; 4], label: &str) -> ObjectUpdate {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut o = prim(
        id,
        Vec3::new(x, y, floor_at(x, y) + 0.6),
        Quat::IDENTITY,
        Vec3::splat(1.2),
        boxp,
        te(color, 0, false, 0.0),
        ExtraParams::default(),
        label,
    );
    o.click_action = action;
    o.owner_id = if id == 976 { DEMO_AGENT } else { DEMO_NOVA };
    o.update_flags = match id {
        972 => 1 << 9,
        975 | 980 | 981 => 1 << 7,
        976 => (1 << 5) | (1 << 2),
        982 => 1 | (1 << 8) | (1 << 5),
        _ => 0,
    };
    if id == 978
        && let Some(t) = o.texture_entry.as_mut()
    {
        for f in Arc::make_mut(t).faces.iter_mut() {
            f.texture = ACTION_MEDIA_TEX;
        }
    }
    o
}

/// A visible screen placed in front of Buy: Ignore passes through; Disabled
/// occludes and consumes the click. Geometry remains selectable in build mode.
pub fn action_overlay(id: u32, pos: Vec3, rotation: Quat) -> NetEvent {
    let mut o = action_object(
        id,
        if id == 981 { 9 } else { 8 },
        138.0,
        126.0,
        [0.75, 0.3, 0.35, 1.0],
        if id == 981 {
            aurora_i18n::tr!("demo-ignore-click-through")
        } else {
            aurora_i18n::tr!("demo-disabled-no-click")
        },
    );
    o.position = pos;
    o.rotation = rotation;
    o.scale = Vec3::new(0.12, 2.0, 2.0);
    NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![o],
    }
}

/// A non-actionable face placed before Buy. Blend texture pixels with
/// alpha <= 32/255 let left clicks through, following the Legacy Viewer.
pub fn alpha_click_overlay(mode: &str, pos: Vec3, rotation: Quat) -> NetEvent {
    let texture = match mode.trim_end_matches("-ready") {
        "blend-faint" => TEX_PICK_FAINT,
        "blend-half" => TEX_PICK_HALF,
        "blend-solid" => BLANK_TEXTURE,
        _ => TEX_PICK_ZERO,
    };
    let material = if mode.starts_with("mask-") { MAT_MASK } else { MAT_BLEND };
    let mut object = action_object(976, 0, 138.0, 126.0, [0.7, 0.55, 0.8, 1.0], "");
    object.position = pos;
    object.rotation = rotation;
    object.scale = Vec3::new(0.12, 2.0, 2.0);
    if let Some(te) = object.texture_entry.as_mut() {
        for face in &mut Arc::make_mut(te).faces {
            face.texture = texture;
            face.material_id = material;
        }
        if mode.starts_with("blend-backface") {
            // A transparent entry face followed by an opaque exit face.
            // The latter casts a shadow but is culled from this camera.
            object.scale.x = 0.5;
            let cube = aurora_prim::generate_volume(&object.volume, aurora_prim::volume::DETAIL_SCALES[3]);
            for (face, mesh) in cube.faces.iter().enumerate() {
                if mesh.normals.first().is_some_and(|normal| normal[0] < -0.9) {
                    Arc::make_mut(te).faces[face].texture = BLANK_TEXTURE;
                }
            }
        }
    }
    NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![object],
    }
}

/// Invisible probe enclosing the scripted Touch cube (#1401).
pub fn click_probe(mode: &str, pos: Vec3) -> NetEvent {
    let mut object = action_object(976, 0, 138.0, 126.0, [1.0, 1.0, 1.0, 0.0], "");
    object.position = pos;
    object.scale = Vec3::splat(4.0);
    object.extra.reflection_probe = Some(aurora_prim::extra::ReflectionProbeParams {
        flags: u8::from(mode.starts_with("probe-box")),
        ..crate::build::edits::PROBE_DEFAULT
    });
    NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![object],
    }
}

/// All click actions, plus an inherited Buy on a child. Named modes isolate
/// a target and App::demo_action_steps exercises the real picking / input.
pub fn action_events() -> Vec<NetEvent> {
    let mode = std::env::var("AURORA_DEMO_ACTIONS").unwrap_or_default();
    if mode.starts_with("blend-") || mode.starts_with("mask-") {
        let behind = action_object(971, 2, 138.0, 126.0, [0.35, 0.65, 0.8, 1.0], "");
        return vec![
            NetEvent::ObjectUpdates {
                handle: HANDLE,
                objects: vec![behind],
            },
            NetEvent::Balance(250),
        ];
    }
    if mode.starts_with("transparent-") || mode.starts_with("invisible-") {
        let alpha = if mode.starts_with("invisible-") { 0.0 } else { 0.4 };
        let o = action_object(976, 0, 138.0, 126.0, [0.7, 0.55, 0.8, alpha], "");
        return vec![NetEvent::ObjectUpdates {
            handle: HANDLE,
            objects: vec![o],
        }];
    }
    if mode.starts_with("linked-") {
        // The root's hollow geometry encloses a larger child's seat: its
        // smaller bounding box must not steal hits on the seat inside it.
        let mut table = action_object(985, 0, 138.0, 126.0, [0.7, 0.55, 0.8, 1.0], aurora_i18n::tr!("demo-root-touch"));
        table.scale = Vec3::new(2.4, 2.4, 1.4);
        table.position.z = floor_at(138.0, 126.0) + 0.7;
        table.volume = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 35000, 0);
        table.update_flags = 1 << 7;
        let mut chair = action_object(
            986,
            1,
            138.0,
            126.0,
            [0.3, 0.75, 0.55, 1.0],
            aurora_i18n::tr!("demo-linked-child-sit"),
        );
        chair.parent_id = table.local_id;
        chair.position = Vec3::ZERO;
        chair.scale = Vec3::new(3.0, 3.0, 1.2);
        return vec![NetEvent::ObjectUpdates {
            handle: HANDLE,
            objects: vec![table, chair],
        }];
    }
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut objects = Vec::new();
    for (id, action, x, y, color, label) in [
        (970, 1, 138.0, 122.0, [0.48, 0.3, 0.75, 1.0], aurora_i18n::tr!("demo-sit-sit-down")),
        (
            971,
            2,
            138.0,
            126.0,
            [0.35, 0.65, 0.8, 1.0],
            aurora_i18n::tr!("demo-buy-copy-for-l-10"),
        ),
        (
            972,
            3,
            135.0,
            130.0,
            [0.3, 0.75, 0.55, 1.0],
            aurora_i18n::tr!("demo-pay-pay-object"),
        ),
        (
            975,
            0,
            139.0,
            132.0,
            [0.7, 0.55, 0.8, 1.0],
            aurora_i18n::tr!("status-none-touch-touch"),
        ),
        (976, 4, 138.0, 134.0, [0.8, 0.7, 0.4, 1.0], aurora_i18n::tr!("demo-open-contents")),
        (
            977,
            5,
            142.0,
            122.0,
            [0.3, 0.65, 0.7, 1.0],
            aurora_i18n::tr!("extra-play-play-pause"),
        ),
        (
            978,
            6,
            142.0,
            126.0,
            [0.35, 0.65, 0.8, 1.0],
            aurora_i18n::tr!("demo-open-media-parcel-media"),
        ),
        (
            979,
            7,
            142.0,
            130.0,
            [0.6, 0.65, 0.85, 1.0],
            aurora_i18n::tr!("demo-zoom-frame-object"),
        ),
        (
            980,
            8,
            142.0,
            134.0,
            [0.75, 0.3, 0.35, 1.0],
            aurora_i18n::tr!("demo-disabled-no-click"),
        ),
        (
            981,
            9,
            136.5,
            125.8,
            [0.75, 0.3, 0.35, 1.0],
            aurora_i18n::tr!("demo-ignore-click-through"),
        ),
        (982, 0, 139.0, 138.0, [0.8, 0.6, 0.3, 1.0], aurora_i18n::tr!("demo-grab-move")),
    ] {
        objects.push(action_object(id, action, x, y, color, label));
    }
    let mut child = prim(
        974,
        Vec3::new(0.0, 0.0, 1.0),
        Quat::IDENTITY,
        Vec3::splat(0.4),
        boxp,
        te([0.7, 0.7, 0.9, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        aurora_i18n::tr!("demo-inherited-buy"),
    );
    child.parent_id = if mode.starts_with("pay-linked-menu") { 972 } else { 971 };
    objects.push(child);
    if (mode.starts_with("pay-menu") || mode.starts_with("pay-linked-menu"))
        && let Some(object) = objects.iter_mut().find(|o| o.local_id == 972)
    {
        object.click_action = crate::interaction::code::TOUCH;
        object.update_flags |= 1 << 7;
    }
    // a boxed product left on the default Touch, bought from the menu (#1869)
    if mode.starts_with("buy-touch-menu")
        && let Some(object) = objects.iter_mut().find(|o| o.local_id == 971)
    {
        object.click_action = crate::interaction::code::TOUCH;
    }
    let selected = action_mode_id(&mode);
    if selected != 0 {
        objects.retain(|o| {
            o.local_id == selected
                || (selected == 974 && o.local_id == 972)
                || ((selected == 971 || selected == 980 || selected == 981) && (o.local_id == 971 || o.local_id == 974))
        });
        if selected >= 975
            && selected != 980
            && selected != 981
            && let Some(o) = objects.iter_mut().find(|o| o.local_id == selected)
        {
            o.position = Vec3::new(138.0, 126.0, floor_at(138.0, 126.0) + 0.6);
        }
    }
    let balance = if matches!(mode.as_str(), "pay-layout" | "pay-hidden" | "pay-large") {
        i32::MAX
    } else if mode == "pay-vendor-short" {
        100
    } else {
        250
    };
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }, NetEvent::Balance(balance)]
}

/// Nested surfaces for cursor-depth selection: two linksets and one single
/// prim all share a center, so their surfaces overlap from every camera angle.
pub fn selection_cycle_events() -> Vec<NetEvent> {
    let mut objects = Vec::new();
    for (id, scale, parent, name) in [
        (99610, 3.0, 0, "A"),
        (99611, 2.4, 99610, "A2"),
        (99612, 1.8, 0, "B"),
        (99613, 1.2, 99612, "B2"),
        (99614, 0.6, 0, "C"),
    ] {
        let label = if parent == 0 {
            aurora_i18n::tr!("demo-cycle-object", name = name)
        } else {
            aurora_i18n::tr!("demo-cycle-part", name = name)
        };
        let mut o = action_object(id, 0, 138.0, 126.0, [0.3, scale / 4.0, 0.8, 1.0], &label);
        o.scale = Vec3::splat(scale);
        o.position.z = floor_at(138.0, 126.0) + 2.0;
        o.parent_id = parent;
        if parent != 0 {
            o.position = Vec3::ZERO;
        }
        objects.push(o);
    }
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// Three separate surfaces for selecting faces: a two-prim linkset and
/// another object, all modifiable. Optional invisible geometry tests overlays
/// whose original face has no material record until it is selected.
pub fn face_selection_events(invisible: bool) -> Vec<NetEvent> {
    let mut objects = Vec::new();
    for (id, y, parent, name) in [(99620, 102.0, 0, "A"), (99621, 105.0, 99620, "A2"), (99622, 99.0, 0, "B")] {
        let label = aurora_i18n::tr!("demo-cycle-object", name = name);
        let mut object = action_object(id, 0, 150.0, y, [0.65, 0.75, 0.85, if invisible { 0.0 } else { 1.0 }], &label);
        object.scale = Vec3::splat(2.0);
        object.position.z = floor_at(150.0, 102.0) + 1.5;
        object.parent_id = parent;
        if parent != 0 {
            object.position = Vec3::new(0.0, 3.0, 0.0);
        }
        object.owner_id = DEMO_AGENT;
        object.update_flags =
            crate::ui::context::flags::OBJECT_MOVE | crate::ui::context::flags::OBJECT_MODIFY | crate::ui::context::flags::OBJECT_COPY;
        objects.push(object);
    }
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

pub const FACE_SELECTION_MESH: Uuid = Uuid::from_u128(0xa0e0_fa00_0000_0000_0000_0000_0000_0001);
/// AURORA_DEMO_WORLD_CLICKS=worn-other-mesh: a worn cube mesh, no skin.
pub const WORN_UNRIGGED_MESH: Uuid = Uuid::from_u128(0xa0e0_fa00_0000_0000_0000_0000_0000_0002);

/// Closed curved face, three disconnected islands of one mesh TE, and a
/// hollow cut cylinder, all in the ordinary build selection event path.
pub fn complex_face_selection_events() -> Vec<NetEvent> {
    let mut events = face_selection_events(false);
    for event in &mut events {
        if let NetEvent::ObjectUpdates { objects, .. } = event {
            for object in objects {
                object.volume = match object.local_id {
                    99620 => crate::build::shapes::shapes()[10].params(),
                    99621 => aurora_prim::VolumeParams {
                        sculpt: Some(SculptParams {
                            texture: FACE_SELECTION_MESH,
                            sculpt_type: LL_SCULPT_TYPE_MESH,
                        }),
                        ..Default::default()
                    },
                    _ => shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 30000, 8000),
                };
                if object.local_id == 99620 {
                    object.volume.path.scale = [0.45, 0.20];
                }
                object.rotation = if object.local_id == 99621 {
                    object.position = Vec3::new(3.0, 0.0, 0.0);
                    Quat::IDENTITY
                } else {
                    Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
                };
            }
        }
    }
    events
}

/// Two independent mesh roots for the offline multi-object material editor test.
pub fn multi_mesh_materials_events() -> Vec<NetEvent> {
    let mut events = complex_face_selection_events();
    for event in &mut events {
        if let NetEvent::ObjectUpdates { objects, .. } = event {
            for object in objects.iter_mut().filter(|object| matches!(object.local_id, 99620 | 99622)) {
                object.update_flags |= crate::ui::context::flags::OBJECT_YOU_OWNER;
                object.volume = aurora_prim::VolumeParams {
                    sculpt: Some(SculptParams {
                        texture: FACE_SELECTION_MESH,
                        sculpt_type: LL_SCULPT_TYPE_MESH,
                    }),
                    ..Default::default()
                };
                object.rotation = Quat::IDENTITY;
            }
        }
    }
    events
}

/// `AURORA_DEMO_BUILD=faces-mapping`: the three surfaces of
/// `face_selection_events`, each textured with its own mapping, for the
/// face-select pattern (#2505): A with the tiles repeated 3 x 2, offset
/// (0.25, 0.1) and turned 30 degrees; A2 stretched, in planar mapping,
/// repeated 2 x 2 and turned 15 degrees; B a PBR material whose base color
/// is repeated 2 x 3, offset (0.2, 0.1) and turned 0.6 radian.
pub fn face_mapping_events() -> Vec<NetEvent> {
    let mut events = face_selection_events(false);
    for event in &mut events {
        if let NetEvent::ObjectUpdates { objects, .. } = event {
            for object in objects {
                let Some(te) = object.texture_entry.as_mut() else {
                    continue;
                };
                for f in Arc::make_mut(te).faces.iter_mut() {
                    f.color = [1.0, 1.0, 1.0, 1.0];
                    f.texture = TEX_TILES;
                    match object.local_id {
                        99620 => {
                            (f.scale_s, f.scale_t) = (3.0, 2.0);
                            (f.offset_s, f.offset_t) = (0.25, 0.1);
                            f.rotation = 30f32.to_radians();
                        }
                        99621 => {
                            // TEM_TEX_GEN_PLANAR (LLTextureEntry)
                            f.media_flags = 0x02;
                            (f.scale_s, f.scale_t) = (2.0, 2.0);
                            f.rotation = 15f32.to_radians();
                        }
                        _ => f.texture = BLANK_TEXTURE,
                    }
                }
                match object.local_id {
                    99621 => object.scale = Vec3::new(2.0, 3.0, 1.5),
                    99622 => object.extra.render_materials = (0..6).map(|f| (f, MAT_PBR_FACE_MAPPED)).collect(),
                    _ => {}
                }
            }
        }
    }
    events
}

/// AURORA_DEMO_BAN: the south-east lot (x >= 192 m, y < 64 m) refuses the
/// agent: banned from it, or `group` (not in its group), `list` (not on its
/// access list), `pass` (not on its list, and it sells passes).
pub fn ban_collision(mode: &str) -> NetEvent {
    let (kind, use_pass) = match mode.split(':').next().unwrap_or_default() {
        "group" => (2, false),
        "list" => (3, false),
        "pass" => (3, true),
        _ => (1, false),
    };
    let mut bitmap = vec![0u8; 64 * 64 / 8];
    for j in 0..16usize {
        for i in 48..64usize {
            let k = i + j * 64;
            bitmap[k / 8] |= 1 << (k % 8);
        }
    }
    NetEvent::ParcelCollision {
        handle: HANDLE,
        kind,
        use_pass,
        bitmap,
    }
}

/// AURORA_DEMO_BAN=<reason>:<metres>: how far above where it stands our
/// avatar is put in flight, along the wall.
pub fn ban_lift(mode: &str) -> Option<f32> {
    let metres = mode.split_once(':')?.1.trim().parse::<f32>().ok()?;
    (metres.is_finite() && metres > 0.0).then(|| metres.min(4000.0))
}

/// Offline world map: (grid x, grid y, name, access).
fn demo_sims() -> &'static Vec<(u16, u16, &'static str, u8)> {
    static TABLE: aurora_i18n::Localized<Vec<(u16, u16, &'static str, u8)>> = aurora_i18n::Localized::new();
    TABLE.get(|| {
        vec![
            (1000, 1000, aurora_i18n::tr!("common-aurora-demo"), 13),
            (1001, 1000, aurora_i18n::tr!("common-boreal-lagoon"), 21),
            (999, 1000, aurora_i18n::tr!("common-pine-grove"), 13),
            (1000, 1001, "Nordheim", 42),
            (1001, 1001, aurora_i18n::tr!("common-flaw"), 254),
            (999, 999, aurora_i18n::tr!("common-sandbox"), 13),
        ]
    })
}

fn map_block(x: u16, y: u16, name: &str, access: u8) -> aurora_net::MapBlock {
    aurora_net::MapBlock {
        x,
        y,
        name: name.into(),
        access,
        region_flags: 0,
        water_height: 20,
        agents: 0,
        map_image_id: Uuid::nil(),
        size_x: 256,
        size_y: 256,
    }
}

/// AURORA_DEMO_TP_NO_ARRIVAL=1: the region never confirms a demo teleport.
pub fn tp_no_arrival() -> bool {
    std::env::var_os("AURORA_DEMO_TP_NO_ARRIVAL").is_some()
}

/// AURORA_DEMO_NO_DIRECT_TELEPORT=1: the demo region forbids direct teleports
/// (the follow window's "Teleport if stuck" is then held unless the avatar
/// can manage the estate, AURORA_DEMO_REGION=manage:…).
pub fn no_direct_teleport() -> bool {
    std::env::var_os("AURORA_DEMO_NO_DIRECT_TELEPORT").is_some()
}

/// AURORA_DEMO_TP_CANCEL=locked: the demo teleport's TeleportStart carries
/// TELEPORT_FLAGS_DISABLE_CANCEL (no Cancel on the teleport screen).
pub fn tp_cancel_flags() -> u32 {
    if std::env::var("AURORA_DEMO_TP_CANCEL").is_ok_and(|v| v == "locked") {
        crate::world::teleport_cancel::TELEPORT_FLAGS_DISABLE_CANCEL
    } else {
        0
    }
}

/// AURORA_DEMO_TP_CANCEL=1: the teleport screen's Cancel is pressed 1.5 s
/// into the demo teleport.
pub fn tp_cancel_pressed() -> bool {
    std::env::var("AURORA_DEMO_TP_CANCEL").is_ok_and(|v| v == "1")
}

pub fn friend_join_scenario() -> bool {
    std::env::var("AURORA_DEMO_FRIEND_LOCATION").is_ok_and(|m| {
        matches!(
            m.as_str(),
            "join-map" | "join-contact" | "join-fly" | "join-fly-blocked" | "join-fly-late" | "join-fly-custom"
        )
    })
}

pub fn friend_join_flight_scenario() -> bool {
    std::env::var("AURORA_DEMO_FRIEND_LOCATION")
        .is_ok_and(|m| matches!(m.as_str(), "join-fly" | "join-fly-blocked" | "join-fly-late" | "join-fly-custom"))
}

pub fn friend_join_late_flight_scenario() -> bool {
    std::env::var("AURORA_DEMO_FRIEND_LOCATION").as_deref() == Ok("join-fly-late")
}

pub fn friend_join_custom_flight_scenario() -> bool {
    std::env::var("AURORA_DEMO_FRIEND_LOCATION").as_deref() == Ok("join-fly-custom")
}

pub fn friend_join_parcel(position: Vec3, allow_fly: bool) -> aurora_net::ParcelInfo {
    let mut bitmap = vec![0; 512];
    let cell = (position.y as usize / 4).min(63) * 64 + (position.x as usize / 4).min(63);
    bitmap[cell / 8] |= 1 << (cell % 8);
    aurora_net::ParcelInfo {
        bitmap,
        flags: if allow_fly { aurora_net::parcel_flags::ALLOW_FLY } else { 0 },
        ..Default::default()
    }
}

/// Make the conversation's friend remote without keeping a nearby object
/// or coarse position. Combine with existing contacts/profile/map scenarios.
pub fn friend_location(world: &mut crate::world::World) {
    let Ok(mode) = std::env::var("AURORA_DEMO_FRIEND_LOCATION") else {
        return;
    };
    if !matches!(
        mode.as_str(),
        "allowed"
            | "denied"
            | "offline"
            | "altitude"
            | "join-map"
            | "join-contact"
            | "join-fly"
            | "join-fly-blocked"
            | "join-fly-late"
            | "join-fly-custom"
    ) {
        return;
    }
    if let Some(idx) = world.objects.index_of_uuid(&DEMO_FRIEND) {
        world.objects.remove_idx(idx);
    }
    for positions in world.coarse.values_mut() {
        positions.retain(|(id, _)| *id != DEMO_FRIEND);
    }
    if let Some(f) = world.social.friends.iter_mut().find(|f| f.id == DEMO_FRIEND) {
        f.online = mode != "offline";
        f.rights_given = 3;
        f.rights_has = if mode == "denied" { 1 } else { 3 };
    }
    if friend_join_flight_scenario() {
        world.agent.flying = false;
    } else if mode == "altitude" || friend_join_scenario() {
        world
            .agent
            .get_off(glam::Vec3::new(world.agent.position.x, world.agent.position.y, 3000.0));
        world.agent.flying = true;
    }
}

/// The capabilities of the offline demo. The `AURORA_DEMO_INVENTORY` `fetch`
/// mode adds the inventory ones, so the background walk takes the AIS path
/// and a cold load can be shown.
fn caps() -> std::collections::HashMap<String, String> {
    let mut caps: std::collections::HashMap<String, String> = [("GetDisplayNames".to_owned(), "demo://names".to_owned())]
        .into_iter()
        .chain(sim_extras::caps())
        .chain(crate::build::demo_sim::caps())
        .chain(region::open_settings_caps())
        .chain(chatlog::service_caps())
        .collect();
    // AURORA_DEMO_REBAKE=1: a region with IncrementCOFVersion, so a rebake
    // steps the outfit version and then asks for its bake (both logged)
    if std::env::var_os("AURORA_DEMO_REBAKE").is_some() {
        caps.insert("IncrementCOFVersion".to_owned(), "demo://cof-version".to_owned());
    }
    if crate::world::inventory::demo::big().is_some_and(|big| big.fetch) {
        for (name, url) in [
            ("InventoryAPIv3", "demo://inventory"),
            ("LibraryAPIv3", "demo://library"),
            ("FetchInventoryDescendents2", "demo://fetch-inventory"),
            ("FetchLibDescendents2", "demo://fetch-library"),
            ("FetchInventory2", "demo://items"),
            ("FetchLib2", "demo://lib-items"),
        ] {
            caps.insert(name.to_owned(), url.to_owned());
        }
    }
    caps
}

pub fn events() -> Vec<NetEvent> {
    let agent = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0001);
    let login = LoginResponse {
        agent_id: agent,
        session_id: Uuid::nil(),
        secure_session_id: Uuid::nil(),
        first_name: "Aurora".into(),
        last_name: "Demo".into(),
        sim_ip: std::net::Ipv4Addr::LOCALHOST,
        sim_port: 0,
        circuit_code: 0,
        region_x: 256000,
        region_y: 256000,
        region_size_x: 256,
        region_size_y: 256,
        seed_capability: String::new(),
        look_at: Vec3::new(1.0, 0.3, 0.0),
        message: aurora_i18n::tr!("demo-offline-demo-mode-no-network-connection").into(),
        agent_appearance_service: String::new(),
        inventory_root: Uuid::nil(),
        mfa_hash: None,
        raw: demo_raw(),
    };
    let mut ev = vec![
        NetEvent::LoggedIn(Arc::new(login)),
        NetEvent::MainRegionChanged { handle: HANDLE },
        // only the People API (names) is simulated, what the scenarios of
        // sim_extras add, and the inventory capabilities of a `fetch` demo
        NetEvent::Capabilities {
            handle: HANDLE,
            caps: Arc::new(caps()),
        },
        NetEvent::RegionHandshake(Arc::new(RegionInfo {
            handle: HANDLE,
            name: aurora_i18n::tr!("common-aurora-demo").into(),
            // the Chat Service's context needs the region's id
            region_id: if chatlog::mode() == Some(chatlog::Mode::Service) {
                chatlog::SERVICE_REGION
            } else {
                Uuid::nil()
            },
            water_height: 20.0,
            sim_access: 13,
            region_flags: aurora_net::region_flags::ALLOW_VOICE
                | home::region_flag()
                | if no_direct_teleport() {
                    0
                } else {
                    aurora_net::region_flags::ALLOW_DIRECT_TELEPORT
                },
            terrain_base: [Uuid::nil(); 4],
            terrain_detail: region::terrain_ids().unwrap_or([Uuid::nil(); 4]),
            terrain_start_height: region::terrain_start_height(),
            terrain_height_range: if region::terrain_ids().is_some() { [120.0; 4] } else { [30.0; 4] },
            size_x: 256,
            size_y: 256,
            is_main: true,
            // AURORA_DEMO_REGION: the avatar may own the estate or manage it;
            // AURORA_DEMO_ENV_EDITOR=region: the avatar manages the estate
            owner: region::estate_owner(),
            is_estate_manager: region::is_manager() || env::estate_manager() || sim_extras::estate_manager() || land::estate_manager(),
            product_name: "Estate / Full Region".into(),
            billable_factor: 1.0,
        })),
    ];
    ev.extend(group::simulator_features());
    ev.extend(region::open_settings_event(HANDLE));
    // parcel overlay (mini-map property lines): four parcels split at
    // x = y = 128 m and a for-sale lot in the south-east corner
    let mut cells = vec![1u8; 64 * 64];
    for j in 0..64 {
        for i in 0..64 {
            let c = &mut cells[j * 64 + i];
            if i >= 48 && j < 16 {
                *c = 4;
            }
            if i == 32 || (i == 48 && j < 16) {
                *c |= 0x40;
            }
            if j == 32 || (j == 16 && i >= 48) {
                *c |= 0x80;
            }
        }
    }
    for q in 0..4 {
        ev.push(NetEvent::ParcelOverlay {
            handle: HANDLE,
            size: (256, 256),
            sequence: q as i32,
            data: cells[q * 1024..(q + 1) * 1024].to_vec(),
        });
    }
    // terrain
    let mut patches = Vec::new();
    for py in 0..16u32 {
        for px in 0..16u32 {
            let mut h = Vec::with_capacity(256);
            for j in 0..16 {
                for i in 0..16 {
                    h.push(height((px * 16 + i) as f32, (py * 16 + j) as f32));
                }
            }
            patches.push(TerrainPatch {
                x: px,
                y: py,
                size: 16,
                heights: h,
            });
        }
    }
    if late_land_wait().is_some() {
        *LATE_LAND.lock().unwrap_or_else(|e| e.into_inner()) = patches;
    } else {
        ev.push(NetEvent::Terrain { handle: HANDLE, patches });
    }

    // prims
    let g = |x: f32, y: f32| height(x, y);
    let violet = [0.545, 0.361, 0.965, 1.0];
    let indigo = [0.31, 0.275, 0.898, 1.0];
    let teal = [0.369, 0.918, 0.831, 1.0];
    let ink = [0.91, 0.93, 0.98, 1.0];
    let navy = [0.12, 0.13, 0.22, 1.0];
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let cyl = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0);
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let torus = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE, 175, 0, 0);
    let tube = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 30000, 0);
    let cutbox = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 20000, 12500);
    let mut objs = Vec::new();
    let mut id = 100;
    let mut add = |o: ObjectUpdate| {
        objs.push(o);
    };
    // plaza
    let (cx, cy) = (140.0, 130.0);
    add(prim(
        id,
        Vec3::new(cx, cy, g(cx, cy) + 0.1),
        Quat::IDENTITY,
        Vec3::new(24.0, 24.0, 0.5),
        cyl,
        te(navy, 2, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    id += 1;
    // a sign hanging in the air, which the far terrain's survey leaves out
    if far_terrain::scenario().is_some() {
        add(prim(
            id,
            Vec3::new(cx, cy, g(cx, cy) + 70.0),
            Quat::IDENTITY,
            Vec3::new(40.0, 40.0, 1.0),
            boxp,
            te([0.9, 0.1, 0.1, 1.0], 2, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
    }
    for k in 0..8 {
        let a = k as f32 / 8.0 * std::f32::consts::TAU;
        let (x, y) = (cx + a.cos() * 10.0, cy + a.sin() * 10.0);
        let c = if k % 2 == 0 { violet } else { indigo };
        add(prim(
            id,
            Vec3::new(x, y, g(cx, cy) + 3.0),
            Quat::IDENTITY,
            Vec3::new(0.6, 0.6, 5.5),
            cyl,
            te(c, 1, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
        add(prim(
            id,
            Vec3::new(x, y, g(cx, cy) + 6.0),
            Quat::IDENTITY,
            Vec3::new(0.9, 0.9, 0.9),
            sphere,
            te(teal, 0, true, 0.6),
            ExtraParams {
                light: Some(LightParams {
                    color: [0.37, 0.92, 0.83, 1.0],
                    radius: 9.0,
                    cutoff: 0.0,
                    falloff: 0.75,
                }),
                ..Default::default()
            },
            "",
        ));
        id += 1;
    }
    add(prim(
        id,
        Vec3::new(cx, cy, g(cx, cy) + 4.0),
        Quat::from_rotation_x(0.4),
        Vec3::new(5.0, 5.0, 5.0),
        torus,
        te(violet, 3, false, 0.0),
        ExtraParams::default(),
        // the graphics API this build draws with
        if cfg!(target_os = "macos") {
            aurora_i18n::tr!("demo-aurora-viewer-rust-metal")
        } else {
            aurora_i18n::tr!("demo-aurora-viewer-rust-vulkan")
        },
    ));
    id += 1;
    add(prim(
        id,
        Vec3::new(cx + 18.0, cy - 6.0, g(cx + 18.0, cy - 6.0) + 2.0),
        Quat::from_rotation_z(0.6),
        Vec3::new(4.0, 4.0, 4.0),
        cutbox,
        te(ink, 0, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    id += 1;
    add(prim(
        id,
        Vec3::new(cx - 16.0, cy + 8.0, g(cx - 16.0, cy + 8.0) + 3.0),
        Quat::IDENTITY,
        Vec3::new(3.0, 3.0, 6.0),
        tube,
        te(indigo, 2, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    id += 1;
    // alpha modes / legacy materials test panels (procedural textures)
    // Keep the manual click-action targets unobstructed. Reserve the same
    // ids so other demo objects and replies retain their identities.
    // AURORA_DEMO_TEXANIM puts its own panels there.
    let texanim = sprite::active();
    if !std::env::var("AURORA_DEMO_ACTIONS").is_ok_and(|m| m == "1") && std::env::var_os("AURORA_DEMO_WORLD_CLICKS").is_none() && !texanim {
        let yaw = 0.4f32.atan2(0.8);
        let across = Vec3::new(-yaw.sin(), yaw.cos(), 0.0);
        let center = Vec3::new(138.5, 125.5, 0.0);
        let floor = height(cx, cy) + 0.35;
        let alpha = panel_alpha(std::env::var("AURORA_DEMO_PANEL_ALPHA").ok().as_deref());
        for (k, (tex, mat, label)) in alpha_panels().iter().enumerate() {
            let p = center + across * ((k as f32 - 2.5) * 2.1);
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = *tex;
                f.color = [1.0, 1.0, 1.0, alpha];
                f.material_id = mat.unwrap_or(Uuid::nil());
            }
            add(prim(
                id,
                Vec3::new(p.x, p.y, floor + 1.25),
                Quat::from_rotation_z(yaw),
                panel_scale(k, label),
                boxp,
                Arc::new(t),
                ExtraParams::default(),
                label,
            ));
            id += 1;
        }
    } else {
        id += alpha_panels().len() as u32;
    }
    // AURORA_DEMO_FOLIAGE=1: the same cut-out foliage panel (2.5 m, alpha a
    // mask) at 5, 10, 20, 35 and 60 m along the start view, one side then
    // the other, to see it thin out (or not, AURORA_ALPHA_COVERAGE) with the
    // distance; from the start position, or AURORA_DEMO_POS="x,y" (an open
    // place: "80,100")
    if std::env::var_os("AURORA_DEMO_FOLIAGE").is_some() {
        let look = Vec3::new(0.8, 0.4, 0.0).normalize();
        let across = Vec3::new(-look.y, look.x, 0.0);
        let yaw = look.y.atan2(look.x);
        let eye = std::env::var("AURORA_DEMO_POS")
            .ok()
            .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
            .filter(|p| p.len() >= 2)
            .map_or(Vec3::new(132.0, 126.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
        for (k, dist) in [5.0f32, 10.0, 20.0, 35.0, 60.0].into_iter().enumerate() {
            let side = if k % 2 == 0 { 1.0 } else { -1.0 };
            let p = eye + look * dist + across * side * (1.6 + dist * 0.06);
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = TEX_FOLIAGE;
                f.color = [1.0, 1.0, 1.0, 1.0];
            }
            add(prim(
                id,
                Vec3::new(p.x, p.y, height(p.x, p.y) + 1.25),
                Quat::from_rotation_z(yaw),
                Vec3::new(0.02, 2.5, 2.5),
                boxp,
                Arc::new(t),
                ExtraParams::default(),
                "",
            ));
            id += 1;
        }
    }
    // AURORA_DEMO_GLOW_LAYERS=1: a faintly glowing layer over a faintly
    // glowing skin, as mesh bodies wear them (fixed ids: the other demo
    // objects keep theirs). Left panel: skin with glow 0.02; right panel:
    // skin without glow. Over the lower half of both, 1 cm in front, a pink
    // layer (alpha 0 to 1 from left to right) with glow 0.02.
    if let Ok(mode) = std::env::var("AURORA_DEMO_GLOW_LAYERS") {
        let shell = mode == "shell";
        let floor = height(cx, cy) + 0.35;
        let skin = [0.93, 0.84, 0.80, 1.0];
        for (k, skin_glow) in [0.02f32, 0.0].into_iter().enumerate() {
            let y = 110.9 + k as f32 * 2.2;
            add(prim(
                9701 + k as u32 * 2,
                Vec3::new(138.0, y, floor + 1.25),
                Quat::IDENTITY,
                Vec3::new(0.06, 1.8, 1.8),
                boxp,
                te(skin, 0, false, skin_glow),
                ExtraParams::default(),
                "",
            ));
            let mut layer = TextureEntry::default();
            // only the face turned to the west shows (the others are
            // invisible); "shell": all of them, the far side glows too
            for (i, f) in layer.faces.iter_mut().enumerate() {
                let shown = shell || i == 4;
                f.texture = TEX_GRADIENT;
                f.color = [1.0, 0.0, 0.5, if shown { 1.0 } else { 0.0 }];
                f.glow = if shown { 0.02 } else { 0.0 };
            }
            add(prim(
                9702 + k as u32 * 2,
                Vec3::new(137.955, y, floor + 0.8),
                Quat::IDENTITY,
                Vec3::new(0.01, 1.8, 0.9),
                boxp,
                Arc::new(layer),
                ExtraParams::default(),
                "",
            ));
        }
    }
    // AURORA_DEMO_PROJECTOR=1|point: a projector (a light with a light
    // texture) 4.5 m from a wall, turned to it, another one above the
    // ground turned down, with ambiance, a pool light under a slab and an
    // ordinary point light (fixed ids). The first lights the wall through
    // its image; the ground stays dark outside the frustums. `point`: the
    // projectors without their texture, as plain point lights, to compare.
    // AURORA_DEMO_FOG: the fog scenario's props (demo_fog.rs)
    for o in fog::objects() {
        add(o);
    }
    // AURORA_DEMO_LIGHT_PILLARS: the street (demo_light_pillars.rs)
    for o in light_pillars::objects() {
        add(o);
    }
    // AURORA_DEMO_PLACED_LIGHTS=texture… or gobo…: a pale wall behind our avatar, seen
    // from the photo mode's camera, for a studio spot's texture to be seen on
    if std::env::var("AURORA_DEMO_PLACED_LIGHTS").is_ok_and(|v| v.starts_with("texture") || v.starts_with("gobo")) {
        add(prim(
            9719,
            Vec3::new(134.65, 127.32, height(cx, cy) + 2.6),
            Quat::from_rotation_z(26.5f32.to_radians()),
            Vec3::new(0.2, 8.0, 4.5),
            boxp,
            te([0.82, 0.82, 0.82, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    if let Ok(mode) = std::env::var("AURORA_DEMO_PROJECTOR") {
        let floor = height(cx, cy) + 0.35;
        let wall = [0.82, 0.82, 0.82, 1.0];
        add(prim(
            9711,
            Vec3::new(139.0, 114.5, floor + 2.0),
            Quat::IDENTITY,
            Vec3::new(0.2, 6.0, 4.0),
            boxp,
            te(wall, 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        let image = (mode != "point").then_some(aurora_prim::extra::LightImageParams {
            texture: TEX_PROJECTED,
            params: Vec3::new(1.0, 0.0, 0.0),
        });
        // -Z of the prim to the east
        add(prim(
            9712,
            Vec3::new(134.5, 114.5, floor + 2.0),
            Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
            Vec3::new(0.3, 0.3, 0.1),
            boxp,
            te([1.0, 1.0, 1.0, 1.0], 0, true, 0.0),
            ExtraParams {
                light: Some(LightParams {
                    color: [1.0, 1.0, 1.0, 1.0],
                    radius: 10.0,
                    cutoff: 0.0,
                    falloff: 0.5,
                }),
                light_image: image,
                ..Default::default()
            },
            "",
        ));
        // above the ground, turned down, blurred from 1 m on, with ambiance
        add(prim(
            9713,
            Vec3::new(133.0, 114.6, floor + 2.5),
            Quat::IDENTITY,
            Vec3::new(0.3, 0.3, 0.1),
            boxp,
            te([1.0, 1.0, 1.0, 1.0], 0, true, 0.0),
            ExtraParams {
                light: Some(LightParams {
                    color: [0.5, 1.0, 1.0, 1.0],
                    radius: 6.0,
                    cutoff: 0.0,
                    falloff: 0.0,
                }),
                // a plain white image, as a projector left with the blank
                // texture: a single level here, and still soft edges
                light_image: image.map(|_| aurora_prim::extra::LightImageParams {
                    texture: BLANK_TEXTURE,
                    params: Vec3::new(1.4, 1.0, 0.3),
                }),
                ..Default::default()
            },
            "",
        ));
        // a pool light: a very wide projector turned down, 2 m under a
        // slab with a normal map and 4 m beside its middle. It lights
        // nothing above itself; as a point light, it lights the sides of
        // the slab's relief that lean towards it.
        let mut slab = TextureEntry::default();
        for f in slab.faces.iter_mut() {
            f.color = [0.85, 0.82, 0.8, 1.0];
            f.material_id = MAT_BUMPY;
        }
        let ground = g(136.4, 111.0);
        add(prim(
            9714,
            Vec3::new(136.4, 111.0, ground + 0.12),
            Quat::IDENTITY,
            Vec3::new(3.4, 3.4, 0.2),
            boxp,
            Arc::new(slab),
            ExtraParams::default(),
            "",
        ));
        add(prim(
            9715,
            Vec3::new(132.4, 110.6, ground - 2.0),
            Quat::IDENTITY,
            Vec3::new(0.3, 0.39, 0.18),
            boxp,
            te([1.0, 1.0, 1.0, 1.0], 0, true, 0.0),
            ExtraParams {
                light: Some(LightParams {
                    color: [0.5, 1.0, 1.0, 0.7],
                    radius: 20.0,
                    cutoff: 0.0,
                    falloff: 0.0,
                }),
                light_image: image.map(|i| aurora_prim::extra::LightImageParams {
                    params: Vec3::new(3.0, 20.0, 0.0),
                    ..i
                }),
                ..Default::default()
            },
            "",
        ));
        // a post in the first projector's beam: its shadow falls on the wall
        add(prim(
            9717,
            Vec3::new(137.2, 114.2, floor + 2.0),
            Quat::IDENTITY,
            Vec3::new(0.3, 0.3, 1.6),
            boxp,
            te([0.7, 0.7, 0.75, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        // #1494 reproduction: adjacent ceiling projectors, overlapping on
        // the same floor, each with a post that can cast a visible shadow.
        if mode.starts_with("cluster") {
            add(prim(
                9720,
                Vec3::new(135.0, 114.0, floor + 0.05),
                Quat::IDENTITY,
                Vec3::new(9.0, 9.0, 0.1),
                boxp,
                te([0.7, 0.7, 0.7, 1.0], 0, false, 0.0),
                ExtraParams::default(),
                "",
            ));
            for k in 0..12u32 {
                let x = 132.5 + (k % 3) as f32 * 2.0;
                let y = 111.0 + (k / 3) as f32 * 2.0;
                add(prim(
                    9721 + k * 2,
                    Vec3::new(x, y, floor + 4.0),
                    Quat::IDENTITY,
                    Vec3::new(0.3, 0.3, 0.1),
                    boxp,
                    te([1.0, 1.0, 1.0, 1.0], 0, true, 0.0),
                    ExtraParams {
                        light: Some(LightParams {
                            color: [1.0, 0.9, 0.7, 1.0],
                            radius: 10.0,
                            cutoff: 0.0,
                            falloff: 0.0,
                        }),
                        light_image: Some(aurora_prim::extra::LightImageParams {
                            texture: BLANK_TEXTURE,
                            params: Vec3::new(1.4, 0.0, 0.0),
                        }),
                        ..Default::default()
                    },
                    "",
                ));
                add(prim(
                    9722 + k * 2,
                    Vec3::new(x + 0.3, y, floor + 1.2),
                    Quat::IDENTITY,
                    Vec3::new(0.35, 0.35, 2.2),
                    boxp,
                    te([0.3, 0.3, 0.35, 1.0], 0, false, 0.0),
                    ExtraParams::default(),
                    "",
                ));
            }
        }
        // an ordinary point light beside them, the same in both modes
        add(prim(
            9716,
            Vec3::new(137.8, 117.2, floor + 1.0),
            Quat::IDENTITY,
            Vec3::splat(0.2),
            boxp,
            te([1.0, 0.7, 0.3, 1.0], 0, true, 0.0),
            ExtraParams {
                light: Some(LightParams {
                    color: [1.0, 0.7, 0.3, 1.0],
                    radius: 3.0,
                    cutoff: 0.0,
                    falloff: 0.5,
                }),
                ..Default::default()
            },
            "",
        ));
    }
    // a little city of boxes
    for i in 0..6 {
        for j in 0..4 {
            let x = 60.0 + i as f32 * 9.0;
            let y = 170.0 + j as f32 * 10.0;
            let hgt = 4.0 + ((i * 7 + j * 3) % 5) as f32 * 3.0;
            let c = [0.55 + 0.07 * (i % 3) as f32, 0.55, 0.62 + 0.05 * (j % 2) as f32, 1.0];
            add(prim(
                id,
                Vec3::new(x, y, g(x, y) + hgt * 0.5 - 0.3),
                Quat::IDENTITY,
                Vec3::new(6.0, 7.0, hgt),
                boxp,
                te(c, (i % 2) as u8, false, 0.0),
                ExtraParams::default(),
                "",
            ));
            id += 1;
        }
    }
    // AURORA_DEMO_OCCLUSION=edge: occlusion at the right and bottom edges of
    // the screen (#2459). A tall wall just ahead covers the left half of the
    // start view, and cubes stand in the open right half, behind the wall's
    // depth: every cube is in plain view and none may be culled. From
    // AURORA_DEMO_POS="x,y" (default an open place, 80,100) along the start
    // view, or `edge,<x>,<y>,<heading in degrees>` for another camera.
    let occlusion_mode = std::env::var("AURORA_DEMO_OCCLUSION").ok();
    let edge = occlusion_mode.as_deref().and_then(|m| {
        let mut parts = m.split(',');
        (parts.next()? == "edge").then(|| parts.filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
    });
    if let Some(at) = &edge {
        let (eye, look) = if let [x, y, heading] = at[..] {
            let h = heading.to_radians();
            (Vec3::new(x, y, 0.0), Vec3::new(h.cos(), h.sin(), 0.0))
        } else {
            let eye = std::env::var("AURORA_DEMO_POS")
                .ok()
                .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
                .filter(|p| p.len() >= 2)
                .map_or(Vec3::new(80.0, 100.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
            (eye, Vec3::new(0.8, 0.4, 0.0).normalize())
        };
        let left = Vec3::new(-look.y, look.x, 0.0);
        let yaw = look.y.atan2(look.x);
        // its right edge 0.3 m right of the view's axis
        let wall = eye + look * 1.5 + left * 5.7;
        add(prim(
            id,
            Vec3::new(wall.x, wall.y, g(wall.x, wall.y) + 5.0),
            Quat::from_rotation_z(yaw),
            Vec3::new(0.2, 12.0, 10.0),
            boxp,
            te(navy, 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
        for (k, ahead) in [4.0f32, 7.0, 11.0].into_iter().enumerate() {
            for (j, right) in [1.2f32, 2.6, 4.2].into_iter().enumerate() {
                let p = eye + look * ahead - left * (right + ahead * 0.15);
                let c = [0.3 + 0.3 * k as f32, 0.85 - 0.25 * j as f32, 0.4, 1.0];
                add(prim(
                    id,
                    Vec3::new(p.x, p.y, g(p.x, p.y) + 0.75 + 0.6 * j as f32),
                    Quat::from_rotation_z(yaw),
                    Vec3::splat(1.5),
                    boxp,
                    te(c, 0, false, 0.0),
                    ExtraParams::default(),
                    "",
                ));
                id += 1;
            }
        }
    }
    // AURORA_DEMO_OCCLUSION=1: occlusion test, a long wall in front of the
    // start position with 360 detailed objects behind it (a few towers rise
    // above it, so some must stay visible)
    if occlusion_mode.is_some() && edge.is_none() {
        let wx = 158.0;
        for k in 0..4 {
            let y = 100.0 + k as f32 * 20.0;
            add(prim(
                id,
                Vec3::new(wx, y, g(wx, y) + 12.0),
                Quat::IDENTITY,
                Vec3::new(1.0, 20.0, 30.0),
                boxp,
                te(ink, 0, false, 0.0),
                ExtraParams::default(),
                "",
            ));
            id += 1;
        }
        for i in 0..18 {
            for j in 0..20 {
                let x = 164.0 + i as f32 * 3.4;
                let y = 92.0 + j as f32 * 3.6;
                let tower = i % 6 == 5 && j % 5 == 2;
                let (vol, scale, z) = if tower {
                    (cyl, Vec3::new(1.5, 1.5, 40.0), g(x, y) + 20.0)
                } else if (i + j) % 2 == 0 {
                    (torus, Vec3::splat(2.6), g(x, y) + 2.0)
                } else {
                    (sphere, Vec3::splat(2.4), g(x, y) + 1.5)
                };
                let c = [0.4 + 0.03 * (i % 8) as f32, 0.45, 0.5 + 0.02 * (j % 10) as f32, 1.0];
                add(prim(
                    id,
                    Vec3::new(x, y, z),
                    Quat::from_rotation_z(i as f32 * 0.3),
                    scale,
                    vol,
                    te(c, (j % 3) as u8, false, 0.0),
                    ExtraParams::default(),
                    "",
                ));
                id += 1;
            }
        }
    }
    // AURORA_DEMO_HALL: a closed hall around the crowd
    for (local_id, pos, scale) in hall::boxes(floor_at) {
        add(prim(
            local_id,
            pos,
            Quat::IDENTITY,
            scale,
            boxp,
            te([0.62, 0.6, 0.56, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    // AURORA_DEMO_EDGE_FADE: objects of every kind from near to far
    for (pos, scale, kind) in edge_fade::objects(height) {
        let (volume, look) = match kind {
            edge_fade::Kind::Box => (boxp, te([0.75, 0.5, 0.3, 1.0], 0, false, 0.0)),
            edge_fade::Kind::Round => (cyl, te([0.35, 0.6, 0.4, 1.0], 1, false, 0.0)),
            edge_fade::Kind::Glass => (boxp, te([0.4, 0.6, 0.9, 0.45], 0, false, 0.0)),
            edge_fade::Kind::Lamp => (sphere, te([1.0, 0.9, 0.6, 1.0], 0, true, 0.3)),
        };
        add(prim(id, pos, Quat::IDENTITY, scale, volume, look, ExtraParams::default(), ""));
        id += 1;
    }
    // AURORA_DEMO_OVERDRAW=<n>: overdraw test, n rows of opaque walls (12
    // if the value is not a number) one behind another east of the plaza,
    // each taller than the one in front, sent from the farthest to the
    // nearest. Every wall shows above the next one, so the occlusion
    // culling keeps them all, and a scene pass that starts from an empty
    // depth shades each of them in full before the nearer ones cover it
    if let Ok(v) = std::env::var("AURORA_DEMO_OVERDRAW") {
        let n = v.trim().parse::<u32>().unwrap_or(12).clamp(1, 40);
        let base = g(160.0, 128.0);
        for k in (0..n).rev() {
            let h = 4.0 + 1.5 * k as f32;
            let c = [0.35 + 0.02 * (k % 8) as f32, 0.4, 0.55 - 0.02 * (k % 6) as f32, 1.0];
            add(prim(
                id,
                Vec3::new(160.0 + 2.0 * k as f32, 128.0, base + h * 0.5),
                Quat::IDENTITY,
                Vec3::new(0.5, 64.0, h),
                boxp,
                te(c, (k % 4) as u8, false, 0.0),
                ExtraParams::default(),
                "",
            ));
            id += 1;
        }
    }
    // AURORA_DEMO_PLANAR=1: planar texgen test, floor slabs of different
    // sizes ahead of the start position. The planar ones (two tile repeats
    // per metre, centers 0.5 m apart) must line up across slabs; the strip at
    // the back uses default mapping (one repeat stretched over 5 m); the cube
    // checks the side faces.
    if std::env::var_os("AURORA_DEMO_PLANAR").is_some() {
        let floor = height(cx, cy) + 0.35;
        let slabs: [(Vec3, Vec3, bool); 5] = [
            (Vec3::new(135.0, 127.0, 0.0), Vec3::new(2.0, 2.0, 0.1), true),
            (Vec3::new(137.5, 127.0, 0.0), Vec3::new(3.0, 2.0, 0.1), true),
            (Vec3::new(136.0, 124.5, 0.0), Vec3::new(4.0, 3.0, 0.1), true),
            (Vec3::new(136.5, 129.5, 0.0), Vec3::new(5.0, 3.0, 0.1), false),
            (Vec3::new(138.0, 124.5, 0.5), Vec3::new(1.0, 1.0, 1.0), true),
        ];
        for (p, scale, planar) in slabs {
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = TEX_TILES;
                f.color = [1.0, 1.0, 1.0, 1.0];
                // TEM_TEX_GEN_PLANAR (LLTextureEntry), under TEM_TEX_GEN_MASK
                if planar {
                    f.media_flags |= 0x02;
                }
            }
            add(prim(
                id,
                Vec3::new(p.x, p.y, floor + p.z + scale.z * 0.5),
                Quat::IDENTITY,
                scale,
                boxp,
                Arc::new(t),
                ExtraParams::default(),
                "",
            ));
            id += 1;
        }
    }
    // AURORA_DEMO_SATIN=1: satin metal (PBR, metallic 1) ahead of the start
    // position, for the glossy ray-traced reflections (rt_reflect.wgsl
    // `cs_gloss`): five strips on the ground from a roughness of 0.15 to
    // 0.55, the nearest the smoothest, which blur what stands beyond them
    // more and more, a normal map's bumps on half of each; and a window
    // frame of thin dark bars (a roughness of 0.35), which stay dark
    if let Ok(satin) = std::env::var("AURORA_DEMO_SATIN") {
        // `room`: inside the closed room of AURORA_DEMO_PROBE_ROOM, with an
        // upright satin panel that faces the start position: what it
        // mirrors stands behind the camera, lit by the room and not the sky
        let room = satin.trim() == "room";
        let (bx, by, floor) = if room {
            (101.5, 100.0, height(100.0, 100.0) + 0.2)
        } else {
            (134.0, 126.0, height(cx, cy) + 0.35)
        };
        let metal = |id: u32, pos: Vec3, scale: Vec3, mat: Uuid| {
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = BLANK_TEXTURE;
                f.color = [1.0, 1.0, 1.0, 1.0];
            }
            prim(
                id,
                pos,
                Quat::IDENTITY,
                scale,
                boxp,
                Arc::new(t),
                ExtraParams {
                    render_materials: (0..6).map(|f| (f, mat)).collect(),
                    ..Default::default()
                },
                "",
            )
        };
        for (k, (plain, bumpy)) in MAT_PBR_SATIN.into_iter().zip(MAT_PBR_SATIN_BUMPS).enumerate() {
            let x = bx + 1.1 * k as f32;
            for (y, mat) in [(by - 1.25, plain), (by + 1.25, bumpy)] {
                add(metal(id, Vec3::new(x, y, floor + 0.03), Vec3::new(1.0, 2.5, 0.06), mat));
                id += 1;
            }
        }
        if room {
            add(metal(
                id,
                Vec3::new(bx + 6.0, by, floor + 1.3),
                Vec3::new(0.1, 5.0, 2.4),
                MAT_PBR_SATIN[1],
            ));
            id += 1;
        }
        // the frame: two posts, three rails
        let (fx, fy, fz) = (bx + 1.0, by - 3.8, floor + 1.3);
        for y in [-1.0, 1.0] {
            add(metal(id, Vec3::new(fx, fy + y, fz), Vec3::new(0.06, 0.06, 2.6), MAT_PBR_SATIN_DARK));
            id += 1;
        }
        for z in [-1.27, 0.0, 1.27] {
            add(metal(id, Vec3::new(fx, fy, fz + z), Vec3::new(0.06, 2.0, 0.06), MAT_PBR_SATIN_DARK));
            id += 1;
        }
    }
    // AURORA_DEMO_GLOSSY_BUMPS=1: an upright polished panel (PBR, roughness
    // 0.05) with the bump normal map, seen along its face from the start
    // position: the far slope of each bump turns its mirror ray into the
    // panel (rt_reflect.wgsl `kept_above`)
    if std::env::var_os("AURORA_DEMO_GLOSSY_BUMPS").is_some() {
        let floor = height(cx, cy) + 0.35;
        let mut t = TextureEntry::default();
        for f in t.faces.iter_mut() {
            f.texture = BLANK_TEXTURE;
            f.color = [1.0, 1.0, 1.0, 1.0];
        }
        add(prim(
            id,
            Vec3::new(136.5, 127.3, floor + 1.5),
            Quat::IDENTITY,
            Vec3::new(7.0, 0.1, 3.0),
            boxp,
            Arc::new(t),
            ExtraParams {
                render_materials: (0..6).map(|f| (f, MAT_PBR_GLOSSY_BUMPS)).collect(),
                ..Default::default()
            },
            "",
        ));
        id += 1;
    }
    // AURORA_DEMO_CHROME_RIM=1: 4 m ahead of AURORA_DEMO_POS="x,y" (default
    // an open place, 80,100) along the start view, a dark upright panel
    // facing it and a polished rod (PBR metal, roughness 0.05) half sunk
    // into it, a degree off the level so that its edges cross the pixels'
    // rows: the rim of a mirror against a dark body, as a vehicle's
    // moulding (taa.wgsl `STILL_SIGMA`, rt_reflect.wgsl `FACING_MIN`,
    // object.wgsl `own_roughness`)
    if std::env::var_os("AURORA_DEMO_CHROME_RIM").is_some() {
        let eye = std::env::var("AURORA_DEMO_POS")
            .ok()
            .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
            .filter(|p| p.len() >= 2)
            .map_or(Vec3::new(80.0, 100.0, 0.0), |p| Vec3::new(p[0], p[1], 0.0));
        let look = Vec3::new(0.8, 0.4, 0.0).normalize();
        let yaw = Quat::from_rotation_z(look.y.atan2(look.x));
        let at = eye + look * 4.0;
        let at = Vec3::new(at.x, at.y, height(at.x, at.y) + 1.3);
        let mut dark = TextureEntry::default();
        for f in dark.faces.iter_mut() {
            f.texture = BLANK_TEXTURE;
            f.color = [0.03, 0.03, 0.035, 1.0];
        }
        add(prim(
            99770,
            at,
            yaw,
            Vec3::new(0.2, 3.6, 2.2),
            boxp,
            Arc::new(dark),
            ExtraParams::default(),
            "",
        ));
        let mut white = TextureEntry::default();
        for f in white.faces.iter_mut() {
            f.texture = BLANK_TEXTURE;
            f.color = [1.0, 1.0, 1.0, 1.0];
        }
        add(prim(
            99771,
            at - look * 0.1,
            yaw * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2 + 1f32.to_radians()),
            Vec3::new(0.15, 0.15, 3.2),
            shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0),
            Arc::new(white),
            ExtraParams {
                render_materials: (0..3).map(|f| (f, MAT_PBR_METAL[0])).collect(),
                ..Default::default()
            },
            "",
        ));
    }
    // AURORA_DEMO_PBR_MIXED=1: one cube with a white PBR metal on every face
    // but 4, which keeps a red-tinted legacy texture, for Select face on a
    // mixed prim (#4467): clicking the Blinn-Phong face 4 must leave the PBR
    // faces rendering.
    if std::env::var_os("AURORA_DEMO_PBR_MIXED").is_some() {
        let floor = height(cx, cy) + 0.35;
        let mut t = TextureEntry::default();
        for f in t.faces.iter_mut() {
            // distinct from the metal's white, so the two modes read apart
            f.texture = TEX_FRAMES;
            f.color = [1.0, 0.25, 0.25, 1.0];
        }
        add(prim(
            99750,
            Vec3::new(136.2, 130.5, floor + 1.15),
            Quat::IDENTITY,
            Vec3::splat(1.6),
            boxp,
            Arc::new(t),
            ExtraParams {
                render_materials: [0, 1, 2, 3, 5].into_iter().map(|f| (f, MAT_PBR_METAL[0])).collect(),
                ..Default::default()
            },
            "",
        ));
    }
    // AURORA_DEMO_PBR_OVERRIDE=1: two slabs with the same PBR material (one
    // tile over the whole face); the second one gets a GLTF material override
    // (4 × 4 repeats on every map, a tint), sent as the simulator's notation
    // payload so that the network parser is exercised too
    let mut overrides = Vec::new();
    if std::env::var_os("AURORA_DEMO_PBR_OVERRIDE").is_some() {
        let floor = height(cx, cy) + 0.35;
        for (k, (x, y)) in [(137.5f32, 129.0f32), (135.0, 127.5)].into_iter().enumerate() {
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = BLANK_TEXTURE;
                f.color = [1.0, 1.0, 1.0, 1.0];
            }
            let mut o = prim(
                id,
                Vec3::new(x, y, floor + 0.17),
                Quat::IDENTITY,
                Vec3::new(2.0, 2.0, 0.1),
                boxp,
                Arc::new(t),
                ExtraParams {
                    render_materials: (0..6).map(|f| (f, MAT_PBR_TILES)).collect(),
                    ..Default::default()
                },
                "",
            );
            if k == 1 {
                let ti = "{'s':[r4,r4]}";
                let payload = format!("{{'id':i{id},'te':[i0],'od':[{{'bc':[r1,r0.8,r0.7,r1],'ti':[{ti},{ti},{ti},{ti}]}}]}}");
                if let Some((local_id, sides)) = aurora_net::objects::parse_gltf_override(payload.as_bytes()) {
                    overrides.push(NetEvent::GltfOverrides {
                        handle: HANDLE,
                        local_id,
                        sides,
                    });
                }
                o.text = aurora_i18n::tr!("demo-override-4-4-tint").into();
            }
            add(o);
            id += 1;
        }
        // AURORA_DEMO_PBR_OVERRIDE=alpha: three upright panels of the same
        // opaque material, facing the start position, whose override zeroes
        // the base color alpha, as seen on a worn mesh attachment. Like the
        // Legacy Viewer, the opaque one stays drawn; the masked one is cut
        // by the shader, the blended one is not drawn.
        if std::env::var("AURORA_DEMO_PBR_OVERRIDE").is_ok_and(|v| v == "alpha") {
            let modes = [
                ("", aurora_i18n::tr!("demo-override-alpha-zero-opaque")),
                (",'am':i2", aurora_i18n::tr!("demo-override-alpha-zero-mask")),
                (",'am':i1", aurora_i18n::tr!("demo-override-alpha-zero-blend")),
            ];
            for (k, (am, label)) in modes.into_iter().enumerate() {
                let mut t = TextureEntry::default();
                for f in t.faces.iter_mut() {
                    f.texture = BLANK_TEXTURE;
                    f.color = [1.0, 1.0, 1.0, 1.0];
                }
                let mut o = prim(
                    id,
                    Vec3::new(134.5, 129.6 - 1.6 * k as f32, floor + 1.6),
                    Quat::IDENTITY,
                    Vec3::new(0.1, 1.2, 1.2),
                    boxp,
                    Arc::new(t),
                    ExtraParams {
                        render_materials: (0..6).map(|f| (f, MAT_PBR_TILES)).collect(),
                        ..Default::default()
                    },
                    "",
                );
                let od = format!("{{'bc':[r1,r1,r1,r0]{am}}}");
                let payload = format!("{{'id':i{id},'te':[i0,i1,i2,i3,i4,i5],'od':[{od},{od},{od},{od},{od},{od}]}}");
                if let Some((local_id, sides)) = aurora_net::objects::parse_gltf_override(payload.as_bytes()) {
                    overrides.push(NetEvent::GltfOverrides {
                        handle: HANDLE,
                        local_id,
                        sides,
                    });
                }
                o.text = label.into();
                add(o);
                id += 1;
            }
        }
    }
    // AURORA_DEMO_PBR_METAL=1: white metal (PBR, metallic 1) ahead of the
    // start position, three spheres from polished to rough and a slab: a
    // silver that reflects the place, not a tint of its own; then a polished
    // metal cube whose occlusion map is black but for a disc, which only
    // reflects in that disc (AURORA_PBR_OCCLUSION)
    if std::env::var_os("AURORA_DEMO_PBR_METAL").is_some() {
        let floor = height(cx, cy) + 0.35;
        let metal = |id: u32, pos: Vec3, scale: Vec3, path: _, mat: Uuid| {
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = BLANK_TEXTURE;
                f.color = [1.0, 1.0, 1.0, 1.0];
            }
            prim(
                id,
                pos,
                Quat::IDENTITY,
                scale,
                path,
                Arc::new(t),
                ExtraParams {
                    render_materials: (0..6).map(|f| (f, mat)).collect(),
                    ..Default::default()
                },
                "",
            )
        };
        for (k, mat) in MAT_PBR_METAL.into_iter().enumerate() {
            let y = 130.0 - 1.6 * k as f32;
            add(metal(id, Vec3::new(136.0, y, floor + 0.8), Vec3::splat(1.2), sphere, mat));
            id += 1;
        }
        add(metal(
            id,
            Vec3::new(136.0, 131.7, floor + 0.6),
            Vec3::splat(1.0),
            boxp,
            MAT_PBR_ORM_DISC,
        ));
        id += 1;
        add(metal(
            id,
            Vec3::new(137.5, 128.4, floor + 0.05),
            Vec3::new(1.5, 4.5, 0.1),
            boxp,
            MAT_PBR_METAL[0],
        ));
        id += 1;
        // left of the cube, an inside corner of the half-polished metal
        // (floor, back and side): its reflections fade into the corner with
        // GTAO's specular occlusion (AURORA_GTAO_SPECULAR)
        for (pos, scale) in [
            (Vec3::new(135.3, 133.6, floor + 0.05), Vec3::new(1.4, 1.4, 0.1)),
            (Vec3::new(136.0, 133.6, floor + 0.6), Vec3::new(0.1, 1.4, 1.2)),
            (Vec3::new(135.3, 134.25, floor + 0.6), Vec3::new(1.4, 0.1, 1.2)),
        ] {
            add(metal(id, pos, scale, boxp, MAT_PBR_METAL[1]));
            id += 1;
        }
    }
    // AURORA_DEMO_PBR_EMISSIVE=1: three dark spheres ahead of the start
    // position with the same orange emissive, opaque, alpha-masked and
    // blended: without HDR and Emissive (AURORA_HDR=0) the first two lose
    // their light, the blended one keeps it (HAS_EMISSIVE)
    if std::env::var("AURORA_DEMO_PBR_EMISSIVE").is_ok_and(|mode| mode == "sided") {
        // Only one face of each box exists visually: compare its front/back
        // without the opposite wall of a closed solid hiding the defect (#1727).
        let mesh = aurora_prim::generate_volume(&boxp, 2.0);
        if let Some(face) = mesh.faces.iter().position(|face| face.normals.first().is_some_and(|n| n[0] < -0.9)) {
            let floor = height(cx, cy) + 0.35;
            for k in 0..4 {
                let mut t = TextureEntry::default();
                for f in &mut t.faces {
                    f.texture = BLANK_TEXTURE;
                    f.color = [1.0, 1.0, 1.0, 0.0];
                }
                add(prim(
                    id,
                    Vec3::new(136.0, 123.0 + 2.0 * k as f32, floor + 2.6),
                    Quat::from_rotation_z(if k % 2 == 0 { 0.0 } else { std::f32::consts::PI }),
                    Vec3::new(0.02, 1.5, 2.0),
                    boxp,
                    Arc::new(t),
                    ExtraParams {
                        render_materials: vec![(face as u8, MAT_PBR_SIDED[k / 2])],
                        ..Default::default()
                    },
                    "",
                ));
                id += 1;
            }
        }
    } else if std::env::var_os("AURORA_DEMO_PBR_EMISSIVE").is_some() {
        let floor = height(cx, cy) + 0.35;
        for (k, mat) in MAT_PBR_EMISSIVE.into_iter().enumerate() {
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = BLANK_TEXTURE;
                f.color = [1.0, 1.0, 1.0, 1.0];
            }
            add(prim(
                id,
                Vec3::new(136.0, 124.0 + 2.0 * k as f32, floor + 2.6),
                Quat::IDENTITY,
                Vec3::splat(1.2),
                sphere,
                Arc::new(t),
                ExtraParams {
                    render_materials: (0..6).map(|f| (f, mat)).collect(),
                    ..Default::default()
                },
                "",
            ));
            id += 1;
        }
    }
    // AURORA_DEMO_SHIMMER=1: a long glossy plate ahead of the start position,
    // its fine normal map repeated many times, seen at a grazing angle: far
    // away its relief is smaller than a pixel and its highlights shimmer as
    // the camera moves, unless the specular anti-aliasing widens them
    // (AURORA_SPECULAR_AA)
    if std::env::var_os("AURORA_DEMO_SHIMMER").is_some() {
        let floor = height(cx, cy) + 0.35;
        let mut t = TextureEntry::default();
        for f in t.faces.iter_mut() {
            f.texture = BLANK_TEXTURE;
            f.color = [0.35, 0.36, 0.4, 1.0];
            f.material_id = MAT_SHIMMER;
        }
        add(prim(
            id,
            Vec3::new(142.0, 127.0, floor + 0.03),
            Quat::IDENTITY,
            Vec3::new(16.0, 6.0, 0.06),
            boxp,
            Arc::new(t),
            ExtraParams::default(),
            "",
        ));
        id += 1;
    }
    // AURORA_DEMO_BOUNCE=1: a white floor between a red wall and a green
    // one, with a white box against them, left of the start position: with
    // GTAO's indirect light the floor and the box take the walls' colours
    // near them (AURORA_SSIL)
    if std::env::var_os("AURORA_DEMO_BOUNCE").is_some() {
        let floor = height(cx, cy) + 0.35;
        let plain = |id: u32, pos: Vec3, scale: Vec3, color: [f32; 4]| {
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = BLANK_TEXTURE;
                f.color = color;
            }
            prim(id, pos, Quat::IDENTITY, scale, boxp, Arc::new(t), ExtraParams::default(), "")
        };
        let white = [0.9, 0.9, 0.9, 1.0];
        for (pos, scale, color) in [
            (Vec3::new(135.0, 137.0, floor + 0.05), Vec3::new(3.0, 3.0, 0.1), white),
            (
                Vec3::new(135.0, 138.55, floor + 1.0),
                Vec3::new(3.0, 0.1, 2.0),
                [0.9, 0.1, 0.08, 1.0],
            ),
            (
                Vec3::new(136.55, 137.0, floor + 1.0),
                Vec3::new(0.1, 3.0, 2.0),
                [0.1, 0.8, 0.15, 1.0],
            ),
            (Vec3::new(135.9, 137.9, floor + 0.4), Vec3::new(0.7, 0.7, 0.7), white),
        ] {
            add(plain(id, pos, scale, color));
            id += 1;
        }
    }
    // AURORA_DEMO_STAINED_GLASS=sun|lamp: a canopy of three panes, red,
    // green and blue at an alpha of 0.3, 0.5 and 0.7 (the panes of PR
    // #3821's demo, circuskid), 2.2 m over a white slab ahead of the start
    // position: with the shadows traced the light they let through colours
    // the slab, each pane by mix(1, rgb, a) * (1 - a) (aurora-render
    // rt_common.wgsl `glass_passes`). `lamp` adds a white lamp 1.4 m over
    // the middle pane, for the night (AURORA_DEMO_TOD=4).
    if let Ok(mode) = std::env::var("AURORA_DEMO_STAINED_GLASS") {
        let floor = height(cx, cy) + 0.35;
        let (x, y) = (136.0, 130.0);
        add(prim(
            id,
            Vec3::new(x, y, floor + 0.02),
            Quat::IDENTITY,
            Vec3::new(3.0, 5.0, 0.04),
            boxp,
            te([0.9, 0.9, 0.9, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
        for (k, color) in [[0.9, 0.1, 0.08, 0.3], [0.1, 0.8, 0.15, 0.5], [0.1, 0.25, 0.95, 0.7]]
            .into_iter()
            .enumerate()
        {
            add(prim(
                id,
                Vec3::new(x, y + (k as f32 - 1.0) * 1.3, floor + 2.2),
                Quat::IDENTITY,
                Vec3::new(1.2, 1.2, 0.02),
                boxp,
                te(color, 0, false, 0.0),
                ExtraParams::default(),
                "",
            ));
            id += 1;
        }
        if mode.trim() == "lamp" {
            add(prim(
                id,
                Vec3::new(x, y, floor + 3.6),
                Quat::IDENTITY,
                Vec3::splat(0.2),
                sphere,
                te([1.0, 1.0, 1.0, 1.0], 0, true, 0.0),
                ExtraParams {
                    // (bright on the slab: a weak lamp's colour is lost in
                    // the night's ambiance, which the panes do not colour)
                    light: Some(LightParams {
                        color: [1.0, 1.0, 1.0, 1.0],
                        radius: 12.0,
                        cutoff: 0.0,
                        falloff: 0.0,
                    }),
                    ..Default::default()
                },
                "",
            ));
            id += 1;
        }
    }
    // AURORA_DEMO_LIGHT_PANEL=1: a ceiling light panel, 2.4 m square, 2.6 m
    // over a white slab, its light at its middle, and a cube hung 1.2 m
    // under one of its sides, inside the sphere that holds the panel: the
    // traced rays pass the panel alone, so the cube casts on the slab;
    // with AURORA_RT_EMITTER=sphere they stop at the sphere and it casts
    // nothing (aurora-render rt_common.wgsl `shadows_but`). For the night
    // (AURORA_DEMO_TOD=4).
    if std::env::var("AURORA_DEMO_LIGHT_PANEL").is_ok() {
        let floor = height(cx, cy) + 0.35;
        let (x, y) = (136.0, 122.0);
        add(prim(
            id,
            Vec3::new(x, y, floor + 0.02),
            Quat::IDENTITY,
            Vec3::new(5.0, 5.0, 0.04),
            boxp,
            te([0.9, 0.9, 0.9, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
        add(prim(
            id,
            Vec3::new(x, y, floor + 2.6),
            Quat::IDENTITY,
            Vec3::new(2.4, 2.4, 0.05),
            boxp,
            te([1.0, 1.0, 1.0, 1.0], 0, true, 0.0),
            ExtraParams {
                light: Some(LightParams {
                    color: [0.8, 0.75, 0.68, 1.0],
                    radius: 10.0,
                    cutoff: 0.0,
                    falloff: 0.0,
                }),
                ..Default::default()
            },
            "",
        ));
        id += 1;
        // (1.34 m from the light, inside the panel's 1.7 m sphere; its
        // shadow lands 1.3 m from the slab's middle)
        add(prim(
            id,
            Vec3::new(x + 0.6, y, floor + 1.4),
            Quat::IDENTITY,
            Vec3::splat(0.3),
            boxp,
            te([0.8, 0.3, 0.2, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
    }
    // AURORA_DEMO_TEXANIM=1: texture animations (llSetTextureAnim) on a row
    // of panels facing the start position, in place of the alpha panels
    if texanim {
        use aurora_net::objects::TextureAnim as Ta;
        let anim = |mode: u8, face: i8, size: (u8, u8), start: f32, length: f32, rate: f32| Ta {
            mode: Ta::ON | mode,
            face,
            size_x: size.0,
            size_y: size.1,
            start,
            length,
            rate,
        };
        let smooth = Ta::SMOOTH | Ta::LOOP;
        // (texture, legacy material, PBR, animation, hover text); the scaled
        // one is alpha masked (prepass and shadow alpha tests animate too)
        let panels: [(Uuid, Uuid, bool, Ta, &str); 8] = [
            (
                TEX_TILES,
                Uuid::nil(),
                false,
                anim(smooth, -1, (1, 1), 0.0, 1.0, 0.25),
                aurora_i18n::tr!("demo-scrolling-smooth"),
            ),
            (
                TEX_FRAMES,
                Uuid::nil(),
                false,
                anim(Ta::LOOP, -1, (4, 4), 0.0, 0.0, 4.0),
                aurora_i18n::tr!("demo-4-4-grid-loop"),
            ),
            (
                TEX_FRAMES,
                Uuid::nil(),
                false,
                anim(Ta::LOOP | Ta::PING_PONG, -1, (4, 4), 0.0, 4.0, 2.0),
                aurora_i18n::tr!("extra-back-and-forth-ping-pong"),
            ),
            (
                TEX_TILES,
                Uuid::nil(),
                false,
                anim(smooth | Ta::ROTATE, -1, (1, 1), 0.0, std::f32::consts::TAU, 1.0),
                aurora_i18n::tr!("demo-rotation-rotate"),
            ),
            (
                TEX_HOLES,
                Uuid::nil(),
                false,
                anim(smooth | Ta::PING_PONG | Ta::SCALE, -1, (1, 1), 1.0, 2.0, 0.5),
                aurora_i18n::tr!("demo-scale-scale-alpha-mask"),
            ),
            (
                TEX_FRAMES,
                Uuid::nil(),
                false,
                anim(Ta::LOOP, 3, (4, 4), 0.0, 0.0, 4.0),
                aurora_i18n::tr!("demo-one-face-face-3"),
            ),
            (
                TEX_TILES,
                MAT_BUMPY,
                false,
                anim(smooth, -1, (1, 1), 0.0, 1.0, -0.25),
                aurora_i18n::tr!("demo-material-normals-follow"),
            ),
            (BLANK_TEXTURE, Uuid::nil(), true, anim(smooth, -1, (1, 1), 0.0, 1.0, 0.25), "PBR"),
        ];
        // two rows of four, right to left as seen from the start position
        let yaw = 0.4f32.atan2(0.8);
        let across = Vec3::new(-yaw.sin(), yaw.cos(), 0.0);
        let center = Vec3::new(138.5, 125.5, 0.0) + across * 3.3;
        let floor = height(cx, cy) + 0.35;
        for (k, (tex, mat, pbr, ta, label)) in panels.into_iter().enumerate() {
            let p = center + across * (((k % 4) as f32 - 1.5) * 1.75);
            let z = floor + if k < 4 { 2.9 } else { 0.95 };
            let mut t = TextureEntry::default();
            for f in t.faces.iter_mut() {
                f.texture = tex;
                f.color = [1.0, 1.0, 1.0, 1.0];
                f.material_id = mat;
            }
            // the single-face one is a cube turned to show two sides (faces 3
            // and 4: +Y and -X)
            let (rot, scale) = if ta.face >= 0 {
                (Quat::from_rotation_z(yaw + std::f32::consts::FRAC_PI_4), Vec3::splat(1.1))
            } else {
                (Quat::from_rotation_z(yaw), Vec3::new(0.06, 1.5, 1.5))
            };
            let extra = if pbr {
                ExtraParams {
                    render_materials: (0..6).map(|f| (f, MAT_PBR_TILES)).collect(),
                    ..Default::default()
                }
            } else {
                ExtraParams::default()
            };
            let mut o = prim(id, Vec3::new(p.x, p.y, z), rot, scale, boxp, Arc::new(t), extra, label);
            o.texture_anim = Some(ta);
            add(o);
            id += 1;
        }
        // a fifth in the lower row: a script's own frames
        let p = center + across * (2.5 * 1.75);
        add(sprite::panel(
            Vec3::new(p.x, p.y, floor + 0.95),
            Quat::from_rotation_z(yaw),
            Vec3::new(0.06, 1.5, 1.5),
            boxp,
        ));
    }
    // Scripted wind / smoke in front of a dark panel for a visible comparison.
    let particles_mode = std::env::var("AURORA_DEMO_PARTICLES").unwrap_or_default();
    if !particles_mode.is_empty() && particles_mode != "load" {
        let mode = particles_mode.as_str();
        let ground = floor_at(136.0, 127.0);
        add(prim(
            id,
            Vec3::new(139.0, 125.0, ground + 3.0),
            Quat::IDENTITY,
            Vec3::new(0.1, 24.0, 6.0),
            boxp,
            te([0.01, 0.01, 0.015, 1.0], 0, true, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
        for (wind, y, label) in [
            (true, 126.0, aurora_i18n::tr!("common-wind")),
            (false, 130.0, aurora_i18n::tr!("demo-smoke")),
        ] {
            if (mode == "wind" && !wind)
                || (mode == "smoke" && wind)
                || (mode == "legacy" && !wind)
                || mode == "leash"
                || mode == "track"
                || mode == "skid"
                || (mode == "worn" && wind)
                || mode == "aura"
                || mode == "crowd"
            {
                continue;
            }
            let mut o = prim(
                id,
                Vec3::new(137.0, y, ground + 2.5),
                Quat::IDENTITY,
                Vec3::splat(0.2),
                boxp,
                te(teal, 0, true, 0.0),
                ExtraParams::default(),
                label,
            );
            let particles = if matches!(mode, "region-wind" | "region-calm") {
                compressed_particle_block(&region_wind_particles(wind), true)
            } else {
                compressed_scripted_particles(wind, mode == "legacy")
            };
            if let Some(particles) = particles {
                o.particles = particles;
            }
            // `worn`: the smoke worn on our avatar's chest instead, for
            // RenderAttachedParticles (Preferences › Graphics)
            if mode == "worn" {
                o.parent_id = action_avatar(false).local_id;
                o.state = 0x10; // chest
                o.position = Vec3::new(0.0, 0.0, 0.3);
            }
            add(o);
            id += 1;
        }
        if mode == "leash" {
            // a collar and the hand that holds it, 5 m apart
            let hand = prim(
                id,
                Vec3::new(137.0, 126.5, ground + 3.5),
                Quat::IDENTITY,
                Vec3::splat(0.1),
                boxp,
                te(teal, 0, true, 0.0),
                ExtraParams::default(),
                "",
            );
            let target = hand.full_id;
            add(hand);
            id += 1;
            let mut collar = prim(
                id,
                Vec3::new(137.0, 121.5, ground + 3.0),
                Quat::IDENTITY,
                Vec3::splat(0.1),
                boxp,
                te(teal, 0, true, 0.0),
                ExtraParams::default(),
                "",
            );
            collar.particles = aurora_net::objects::ParticleUpdate::Set(leash_particles(target));
            add(collar);
            id += 1;
        }
        if mode == "aura" || mode == "crowd" {
            // an aura worn on our avatar's chest, its particles against the
            // body and the ground (no soft fade, as in the Legacy Viewer);
            // `crowd`: amid more fountains than the particle limit allows
            let mut o = prim(
                id,
                Vec3::ZERO,
                Quat::IDENTITY,
                Vec3::splat(0.05),
                boxp,
                te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
                ExtraParams::default(),
                "",
            );
            o.particles = aurora_net::objects::ParticleUpdate::Set(aura_particles());
            o.parent_id = action_avatar(false).local_id;
            o.state = 0x10; // chest
            add(o);
            id += 1;
        }
        if mode == "track" {
            // two emitters whose links drift away along -y: the first has
            // its Z axis across the ground (a track flat on it, 5 cm up),
            // the second is upright (the same ribbon standing as a fence)
            for (x, z, rot) in [
                (136.0, 0.05, Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)),
                (137.5, 1.0, Quat::IDENTITY),
            ] {
                let mut emitter = prim(
                    id,
                    Vec3::new(x, 129.0, ground + z),
                    rot,
                    Vec3::splat(0.1),
                    boxp,
                    te(teal, 0, true, 0.0),
                    ExtraParams::default(),
                    "",
                );
                emitter.particles = aurora_net::objects::ParticleUpdate::Set(track_particles(Vec3::new(0.0, -1.5, 0.0)));
                add(emitter);
                id += 1;
            }
        }
        if mode == "skid" {
            // three tire marks flat on the ground, by their picture: "Blank",
            // none (the default soft dot), transparent (nothing to see)
            for (x, texture) in [
                (135.5, BLANK_TEXTURE),
                (136.5, Uuid::nil()),
                (137.5, aurora_prim::te::TRANSPARENT_TEXTURE),
            ] {
                let mut emitter = prim(
                    id,
                    Vec3::new(x, 129.0, ground + 0.05),
                    Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
                    Vec3::splat(0.1),
                    boxp,
                    te(teal, 0, true, 0.0),
                    ExtraParams::default(),
                    "",
                );
                emitter.particles = aurora_net::objects::ParticleUpdate::Set(skid_particles(texture));
                add(emitter);
                id += 1;
            }
        }
    }
    // particle fountain at the plaza center (legacy 86-byte particle block)
    {
        let mut o = prim(
            id,
            Vec3::new(cx - 5.0, cy - 5.0, g(cx, cy) + 0.6),
            Quat::IDENTITY,
            Vec3::new(0.6, 0.6, 0.4),
            cyl,
            te(teal, 0, true, 0.3),
            ExtraParams::default(),
            "",
        );
        o.particles = aurora_net::objects::ParticleUpdate::Set(fountain_particles());
        // AURORA_DEMO_SOCIAL_MENU: the wolf's, for "Block particles"
        if social_menu::step().is_some() {
            o.owner_id = social_menu::RESIDENT;
        }
        add(o);
        id += 1;
    }
    // AURORA_DEMO_PARTICLES=load: a ring of 32 more fountains around the
    // plaza, about 4 000 particles alive (the particle steps of the profile).
    // `crowd`: 96, about 12 000 wanted, more than any particle limit, with
    // the aura worn above: a busy club where the limit is shared (#4558)
    let fountains = match particles_mode.as_str() {
        "load" => 32,
        "crowd" => 96,
        _ => 0,
    };
    if fountains > 0 {
        for i in 0..fountains {
            let a = i as f32 / fountains as f32 * std::f32::consts::TAU;
            let (x, y) = (cx + 14.0 * a.cos(), cy + 14.0 * a.sin());
            let mut o = prim(
                id,
                Vec3::new(x, y, g(x, y) + 0.6),
                Quat::IDENTITY,
                Vec3::new(0.6, 0.6, 0.4),
                cyl,
                te(teal, 0, true, 0.3),
                ExtraParams::default(),
                "",
            );
            o.particles = aurora_net::objects::ParticleUpdate::Set(fountain_particles());
            add(o);
            id += 1;
        }
    }
    // a mirror as built in SL: an invisible box reflection probe flagged as
    // mirror (its plane through the center, along its +Z), and a shiny
    // 10 cm panel through that plane, its face 5 cm in front of it, where
    // the Legacy Viewer gives it almost the whole mirror (tapHeroProbe)
    {
        let (center, rot) = mirror::placement();
        for o in mirror::mirror(id, center, rot, [0.85, 0.87, 0.9, 1.0]) {
            add(o);
        }
        id += 2;
    }
    // AURORA_DEMO_PROBES=1: two manual reflection probes on the plaza, as
    // invisible prims: a box turned on itself, which the crowd's camera
    // (AURORA_DEMO_POS="135,134") stands in, and a sphere east of it
    if std::env::var_os("AURORA_DEMO_PROBES").is_some() {
        for (offset, rot, scale, flags, ambiance) in [
            (
                Vec3::new(-2.0, 4.0, 3.0),
                Quat::from_rotation_z(0.4),
                Vec3::new(10.0, 8.0, 6.0),
                0x1,
                1.0,
            ),
            (Vec3::new(6.0, 2.0, 2.0), Quat::IDENTITY, Vec3::splat(12.0), 0x0, 0.5),
        ] {
            let (x, y) = (cx + offset.x, cy + offset.y);
            add(prim(
                id,
                Vec3::new(x, y, g(x, y) + offset.z),
                rot,
                scale,
                boxp,
                te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
                ExtraParams {
                    reflection_probe: Some(aurora_prim::extra::ReflectionProbeParams {
                        ambiance,
                        clip_distance: 0.0,
                        flags,
                    }),
                    ..Default::default()
                },
                "",
            ));
            id += 1;
        }
    }
    // AURORA_DEMO_FOOT_TRACES=1: a platform of spheres under the start
    // position (AURORA_DEMO_POS="x,y"): with Aurora feet on
    // (AURORA_GROUND_FEET=1) the placement traces test the spheres'
    // triangles every frame, which the `poses` lap of the perf summary
    // shows. Two layers, tops level just under the avatar's feet.
    if std::env::var_os("AURORA_DEMO_FOOT_TRACES").is_some() {
        let (sx, sy) = foot_traces_start();
        let top = foot_traces_top(sx, sy);
        for layer in 0..2i32 {
            let shift = if layer == 1 { 0.57 } else { 0.0 };
            for iy in -3..=3 {
                for ix in -3..=3 {
                    let (x, y) = (sx + ix as f32 * 1.15 + shift, sy + iy as f32 * 1.15 + shift);
                    let color = if (ix + iy + layer).rem_euclid(2) == 0 {
                        [1.0, 0.85, 0.25, 1.0]
                    } else {
                        [0.95, 0.95, 0.95, 1.0]
                    };
                    add(prim(
                        id,
                        Vec3::new(x, y, top - 0.65 - layer as f32 * 1.25),
                        Quat::IDENTITY,
                        Vec3::splat(1.3),
                        sphere,
                        te(color, 0, false, 0.0),
                        ExtraParams::default(),
                        "",
                    ));
                    id += 1;
                }
            }
        }
    }
    // AURORA_DEMO_SELECT_TRACES=1: a deep stack of large torus prims from
    // the start position (AURORA_DEMO_POS="x,y", else 132,126) toward the
    // plaza centre, along the start view's ray, fixed ids 98500..
    // (clear of the OIT column's 98100.. range): a
    // press/search ray down the stack meets the near tori's boxes (the
    // driver aims at a point on the front torus's tube, so the ray
    // drifts off the stack axis and the trailing tori fall outside it;
    // the counters show ~38 faces at the default start), so each trace
    // tests those tori's triangles — or, through their
    // hierarchies, walks them. Each torus carries a slightly
    // different profile hollow, so no two share a geometry key or a
    // hierarchy: like a many-object mesh build, every
    // object must be traced (and ask for its own hierarchy) on its own.
    // The build demo's `select-traces` spec presses and drags over the
    // front torus (98500) in saturated, cold and warm rounds, each
    // logged with its elapsed time and triangle/hierarchy counters.
    if std::env::var_os("AURORA_DEMO_SELECT_TRACES").is_some() {
        let (sx, sy) = foot_traces_start();
        // (along the fixed start view, like the other start-view fixtures:
        // towards the plaza centre only coincides with it at the default
        // start, and elsewhere the stack would lie behind the view)
        let dir = glam::Vec2::new(0.8, 0.4).normalize();
        let z = base_floor(sx, sy) + 3.0;
        for layer in 0..160u32 {
            let color = if layer % 2 == 0 {
                [0.25, 0.55, 1.0, 1.0]
            } else {
                [1.0, 0.6, 0.2, 1.0]
            };
            let d = 7.0 + layer as f32 * 1.2;
            // (a distinct geometry per torus: the hollow is part of the
            // prim's cache key, aurora_prim::VolumeParams::cache_key)
            let torus = shape(
                LL_PCODE_PATH_CIRCLE,
                LL_PCODE_PROFILE_CIRCLE,
                175,
                (layer as u16).wrapping_mul(37) % 50000,
                0,
            );
            add(prim(
                98500 + layer,
                Vec3::new(sx + dir.x * d, sy + dir.y * d, z),
                Quat::IDENTITY,
                Vec3::splat(6.0),
                torus,
                te(color, 0, false, 0.0),
                ExtraParams::default(),
                "",
            ));
        }
    }
    // AURORA_DEMO_PROBE_ROOM=<ambiance>[,box|inner][,shiny]: a closed room
    // with a lamp and a manual probe of that ambiance, at
    // AURORA_DEMO_POS="100,100" (#2217): a sphere that crosses the floor, a
    // box that fills the room, or a box on the inner faces of its walls,
    // floor and roof, as a creator sizes one to a room's inside; `shiny`
    // gives those faces a high shininess, which shows their reflection
    if let Ok(room) = std::env::var("AURORA_DEMO_PROBE_ROOM") {
        let mut values = room.split(',').map(str::trim);
        let ambiance = values.next().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.0);
        let options: Vec<&str> = values.collect();
        let filled = options.contains(&"box");
        let inner = options.contains(&"inner");
        let shiny = if options.contains(&"shiny") { 3 } else { 0 };
        let (x, y) = (100.0, 100.0);
        let z = g(x, y);
        let (half, height) = (8.0, 5.0);
        let matte = [0.72, 0.68, 0.6, 1.0];
        for (offset, scale) in [
            (Vec3::new(0.0, 0.0, 0.1), Vec3::new(2.0 * half, 2.0 * half, 0.2)),
            (Vec3::new(0.0, 0.0, height), Vec3::new(2.0 * half, 2.0 * half, 0.2)),
            (Vec3::new(half, 0.0, height / 2.0), Vec3::new(0.2, 2.0 * half, height)),
            (Vec3::new(-half, 0.0, height / 2.0), Vec3::new(0.2, 2.0 * half, height)),
            (Vec3::new(0.0, half, height / 2.0), Vec3::new(2.0 * half, 0.2, height)),
            (Vec3::new(0.0, -half, height / 2.0), Vec3::new(2.0 * half, 0.2, height)),
        ] {
            add(prim(
                id,
                Vec3::new(x, y, z) + offset,
                Quat::IDENTITY,
                scale,
                boxp,
                te(matte, shiny, false, 0.0),
                ExtraParams::default(),
                "",
            ));
            id += 1;
        }
        add(prim(
            id,
            Vec3::new(x - 4.0, y + 4.0, z + 3.5),
            Quat::IDENTITY,
            Vec3::splat(0.3),
            boxp,
            te([1.0, 0.85, 0.6, 1.0], 0, true, 0.2),
            ExtraParams {
                light: Some(LightParams {
                    color: [1.0, 0.8, 0.55, 1.0],
                    radius: 10.0,
                    cutoff: 0.0,
                    falloff: 0.75,
                }),
                ..Default::default()
            },
            "",
        ));
        id += 1;
        // (the walls, floor and roof are 0.2 m thick: their inner faces are
        // 0.1 m inside the walls' centres, the floor's top at 0.2 m and the
        // roof's underside at `height - 0.1`)
        let (center, scale, flags) = if inner {
            let (bottom, top) = (0.2, height - 0.1);
            (
                Vec3::new(x, y, z + (bottom + top) / 2.0),
                Vec3::new(2.0 * half - 0.2, 2.0 * half - 0.2, top - bottom),
                0x1,
            )
        } else if filled {
            (Vec3::new(x, y, z + height / 2.0), Vec3::new(2.0 * half, 2.0 * half, height), 0x1)
        } else {
            (Vec3::new(x + 3.0, y + 3.0, z + 0.2), Vec3::splat(4.0), 0x0)
        };
        add(prim(
            id,
            center,
            Quat::IDENTITY,
            scale,
            boxp,
            te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
            ExtraParams {
                reflection_probe: Some(aurora_prim::extra::ReflectionProbeParams {
                    ambiance,
                    clip_distance: 0.0,
                    flags,
                }),
                ..Default::default()
            },
            "",
        ));
        id += 1;
    }
    // AURORA_DEMO_PROBES=1: a yard built to make the probes cost, for
    // profiling their refresh rate (`AURORA_PROBE_REFRESH`, `AURORA_PROFILE`):
    // about 700 stacked prims of varied shapes and materials, lamps and six
    // manual probes around (108, 104). Start at AURORA_DEMO_POS="100,100",
    // in the notch the grid leaves at its south-west, looking into it.
    if std::env::var_os("AURORA_DEMO_PROBES").is_some() {
        let (px, py) = (108.0, 104.0);
        // a shiny slab under the yard's east half, which the probes
        // reflect in (west of it the prims sit on the terrain, and the
        // start at (100, 100) stands clear of it)
        add(prim(
            id,
            Vec3::new(px + 16.0, py, g(px + 16.0, py) + 0.1),
            Quat::IDENTITY,
            Vec3::new(40.0, 48.0, 0.2),
            boxp,
            te([0.35, 0.36, 0.4, 1.0], 3, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
        let mut seed = 0x1234_5678u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let shapes = [boxp, sphere, cyl, torus, tube, cutbox];
        for ix in 0..18 {
            for iy in 0..18 {
                let x = px - 20.4 + ix as f32 * 2.4 + (rnd() - 0.5) * 0.8;
                let y = py - 20.4 + iy as f32 * 2.4 + (rnd() - 0.5) * 0.8;
                if (x - 100.0).powi(2) + (y - 100.0).powi(2) < 9.0 {
                    continue;
                }
                let mut z = g(x, y) + 0.2;
                for _ in 0..(1 + (rnd() * 3.0) as u32) {
                    let size = 0.6 + rnd() * 1.6;
                    let scale = Vec3::new(size, size * (0.7 + rnd() * 0.8), size * (0.6 + rnd() * 1.2));
                    let hue = rnd();
                    let color = [
                        0.25 + 0.65 * hue,
                        0.25 + 0.65 * ((hue + 0.33) % 1.0),
                        0.25 + 0.65 * ((hue + 0.66) % 1.0),
                        1.0,
                    ];
                    add(prim(
                        id,
                        Vec3::new(x, y, z + scale.z * 0.5),
                        Quat::from_rotation_z(rnd() * std::f32::consts::PI),
                        scale,
                        shapes[(rnd() * 6.0) as usize % shapes.len()],
                        te(color, u8::from(rnd() < 0.4) * 3, rnd() < 0.1, if rnd() < 0.15 { 0.5 } else { 0.0 }),
                        ExtraParams::default(),
                        "",
                    ));
                    id += 1;
                    z += scale.z + 0.05;
                }
            }
        }
        // ten lamps on poles, a few of them coloured
        for k in 0..10u32 {
            let x = px - 18.0 + k as f32 * 4.0;
            let y = py + ((k % 3) as f32 - 1.0) * 14.0;
            let z = g(x, y);
            add(prim(
                id,
                Vec3::new(x, y, z + 2.0),
                Quat::IDENTITY,
                Vec3::new(0.15, 0.15, 4.0),
                boxp,
                te([0.2, 0.2, 0.22, 1.0], 0, false, 0.0),
                ExtraParams::default(),
                "",
            ));
            id += 1;
            let warm = k % 3 != 2;
            add(prim(
                id,
                Vec3::new(x, y, z + 4.2),
                Quat::IDENTITY,
                Vec3::splat(0.35),
                sphere,
                te([1.0, 0.85, 0.6, 1.0], 0, true, 0.4),
                ExtraParams {
                    light: Some(LightParams {
                        color: if warm { [1.0, 0.8, 0.55, 1.0] } else { [0.5, 0.65, 1.0, 1.0] },
                        radius: 12.0,
                        cutoff: 0.0,
                        falloff: 0.75,
                    }),
                    ..Default::default()
                },
                "",
            ));
            id += 1;
        }
        // six manual probes in the yard: five boxes and a sphere
        for (ox, oy) in [(-14.0, -12.0), (14.0, -12.0), (-14.0, 12.0), (14.0, 12.0), (0.0, 0.0)] {
            let (x, y) = (px + ox, py + oy);
            add(prim(
                id,
                Vec3::new(x, y, g(x, y) + 4.5),
                Quat::IDENTITY,
                Vec3::new(14.0, 14.0, 9.0),
                boxp,
                te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
                ExtraParams {
                    reflection_probe: Some(aurora_prim::extra::ReflectionProbeParams {
                        ambiance: 0.0,
                        clip_distance: 0.0,
                        flags: 0x1,
                    }),
                    ..Default::default()
                },
                "",
            ));
            id += 1;
        }
        add(prim(
            id,
            Vec3::new(px, py - 16.0, g(px, py - 16.0) + 4.0),
            Quat::IDENTITY,
            Vec3::splat(16.0),
            sphere,
            te([1.0, 1.0, 1.0, 0.0], 0, false, 0.0),
            ExtraParams {
                reflection_probe: Some(aurora_prim::extra::ReflectionProbeParams {
                    ambiance: 0.0,
                    clip_distance: 0.0,
                    flags: 0x0,
                }),
                ..Default::default()
            },
            "",
        ));
        id += 1;
    }
    // glass panel (alpha blend)
    add(prim(
        id,
        Vec3::new(cx + 6.0, cy + 14.0, g(cx + 6.0, cy + 14.0) + 2.0),
        Quat::IDENTITY,
        Vec3::new(6.0, 0.1, 3.5),
        boxp,
        te([0.6, 0.8, 1.0, 0.35], 3, false, 0.0),
        ExtraParams::default(),
        "",
    ));
    id += 1;
    if wet_layer::enabled() {
        let (sx, sy) = std::env::var("AURORA_DEMO_POS")
            .ok()
            .and_then(|v| {
                let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                (p.len() >= 2).then(|| (p[0], p[1]))
            })
            .unwrap_or((132.0, 126.0));
        for o in wet_layer::objects(id, sx, sy) {
            add(o);
        }
        id += wet_layer::COUNT;
    }
    if skin_layer::enabled() {
        let (sx, sy) = std::env::var("AURORA_DEMO_POS")
            .ok()
            .and_then(|v| {
                let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                (p.len() >= 2).then(|| (p[0], p[1]))
            })
            .unwrap_or((132.0, 126.0));
        for o in skin_layer::objects(id, sx, sy) {
            add(o);
        }
        id += skin_layer::COUNT;
    }
    if mirror::enabled() {
        for o in mirror::objects(id) {
            add(o);
        }
        id += mirror::count();
    }
    if neon_room::enabled() {
        for o in neon_room::objects(id) {
            add(o);
        }
        id += neon_room::count();
    }
    if lod_fade::enabled() {
        for o in lod_fade::objects(id) {
            add(o);
        }
        id += lod_fade::COUNT;
    }
    // AURORA_DEMO_HALO: a wide translucent pane 3 m ahead of the start
    // position, facing the camera, so that the avatar stands between the
    // camera and the pane (issue #556: no halo around the avatar on it)
    if std::env::var_os("AURORA_DEMO_HALO").is_some() {
        let (sx, sy) = std::env::var("AURORA_DEMO_POS")
            .ok()
            .and_then(|v| {
                let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                (p.len() >= 2).then(|| (p[0], p[1]))
            })
            .unwrap_or((132.0, 126.0));
        // the start look-at of AgentMovementComplete, (0.8, 0.4)
        let (dx, dy) = (0.894_427_2, 0.447_213_6);
        let (px, py) = (sx + dx * 3.0, sy + dy * 3.0);
        add(prim(
            id,
            Vec3::new(px, py, g(px, py) + 2.0),
            Quat::from_rotation_z(dy.atan2(dx)),
            Vec3::new(0.1, 8.0, 4.0),
            boxp,
            te([0.6, 0.8, 1.0, 0.35], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
    }
    // AURORA_DEMO_ALPHA_PLANES=<n>[,<alpha>[,<spacing>]]: n wide translucent panes
    // ahead of the start position, facing the camera, one every 0.25 m
    // from 3 m on, each wide enough to fill the view at its distance: the
    // fog planes, glass walls and skybox panes of a club, n blended layers
    // over nearly every pixel (the load of the order-independent
    // transparency, aurora-render oit_stochastic.rs). A hue ramp from the
    // nearest to the farthest, so that a wrong order shows.
    if let Some((n, alpha, spacing, materials)) = alpha_planes() {
        let (sx, sy) = std::env::var("AURORA_DEMO_POS")
            .ok()
            .and_then(|v| {
                let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                (p.len() >= 2).then(|| (p[0], p[1]))
            })
            .unwrap_or((132.0, 126.0));
        let (dx, dy) = (0.894_427_2, 0.447_213_6);
        for i in 0..n {
            // (spacing 0: the same place, size and depth for all of them)
            let d = 3.0 + spacing * i as f32;
            let (px, py) = (sx + dx * d, sy + dy * d);
            // the camera is about 3 m behind the avatar: a pane grows with
            // its distance from it, a little past the view
            let (w, h) = (4.0 + 1.6 * d, 2.0 + 0.8 * d);
            let t = i as f32 / n.max(2) as f32 * std::f32::consts::TAU;
            let color = [0.5 + 0.5 * t.sin(), 0.5 + 0.5 * (t + 2.1).sin(), 0.5 + 0.5 * (t + 4.2).sin(), alpha];
            let (entry, extra) = alpha_pane(materials, i, color);
            add(prim(
                id,
                Vec3::new(px, py, g(px, py) + 1.5 + 0.3 * d),
                Quat::from_rotation_z(dy.atan2(dx)),
                Vec3::new(0.05, w, h),
                boxp,
                entry,
                extra,
                "",
            ));
            id += 1;
        }
    }
    // AURORA_DEMO_GLASS_PATCH=<percent>[,<alpha>]: one translucent pane 3 m
    // ahead of the start position, facing the camera, covering that part of
    // the view (the area of the pane that fills it, scaled): the rest of
    // the view holds no blended face, so what the order-independent
    // transparency spends on the empty part shows (aurora-render
    // oit_stochastic.rs).
    if let Some((percent, alpha)) = glass_patch_spec(std::env::var("AURORA_DEMO_GLASS_PATCH").ok().as_deref()) {
        let (sx, sy) = std::env::var("AURORA_DEMO_POS")
            .ok()
            .and_then(|v| {
                let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                (p.len() >= 2).then(|| (p[0], p[1]))
            })
            .unwrap_or((132.0, 126.0));
        let (dx, dy) = (0.894_427_2, 0.447_213_6);
        // (a pane of 8.8 x 4.4 m fills the view at 3 m, as the first of
        // AURORA_DEMO_ALPHA_PLANES)
        let k = (percent / 100.0).sqrt();
        let d = 3.0;
        let (px, py) = (sx + dx * d, sy + dy * d);
        add(prim(
            id,
            Vec3::new(px, py, g(px, py) + 1.5 + 0.3 * d),
            Quat::from_rotation_z(dy.atan2(dx)),
            Vec3::new(0.05, 8.8 * k, 4.4 * k),
            boxp,
            te([0.6, 0.8, 1.0, alpha], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
        id += 1;
    }
    // AURORA_DEMO_POND=<percent>[,metal]: a flat blue pane lying 0.3 m over
    // the land north-east of the start position, that much opaque (30 by
    // default, from 1 to 100), or with `metal` a grey blended glTF metal: a
    // lake's water made of an object, for the maps' pictures (far_survey.rs's
    // see-through faces)
    if let Some((alpha, metal)) = pond_spec(std::env::var("AURORA_DEMO_POND").ok().as_deref()) {
        let (px, py) = (146.0, 140.0);
        // (over the highest land under it: flat, it would dip under a slope)
        let top = (0..=16)
            .flat_map(|i| (0..=12).map(move |j| (px - 8.0 + i as f32, py - 6.0 + j as f32)))
            .map(|(x, y)| g(x, y))
            .fold(g(px, py), f32::max);
        add(prim(
            id,
            Vec3::new(px, py, top + 0.3),
            Quat::IDENTITY,
            Vec3::new(16.0, 12.0, 0.1),
            boxp,
            te([0.15, 0.35, 0.8, alpha], 0, false, 0.0),
            ExtraParams {
                render_materials: if metal {
                    (0..6).map(|f| (f, MAT_PBR_POND)).collect()
                } else {
                    Vec::new()
                },
                ..Default::default()
            },
            "",
        ));
        id += 1;
    }
    // AURORA_DEMO_BLEND_AO: a face ahead of the start position, its left
    // and right halves alike but one blended (alpha 0.99, opaque to the
    // eye), with a nose across the middle, under a wide hat brim and
    // between two curtains of hair that occlude it (issue #882: the blended
    // half took no ambient occlusion, a line down the middle of the head)
    if std::env::var_os("AURORA_DEMO_BLEND_AO").is_some() && !skin_layer::enabled() {
        let (sx, sy) = std::env::var("AURORA_DEMO_POS")
            .ok()
            .and_then(|v| {
                let p: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                (p.len() >= 2).then(|| (p[0], p[1]))
            })
            .unwrap_or((132.0, 126.0));
        // the start look-at of AgentMovementComplete, (0.8, 0.4)
        let (dx, dy) = (0.894_427_2, 0.447_213_6);
        // to the left of our avatar and above its head, in view of the
        // start camera, the face turned towards it
        let (px, py) = (sx + dx * 4.0 - dy * 1.6, sy + dy * 4.0 + dx * 1.6);
        let head = Vec3::new(px, py, g(px, py) + 2.4);
        let facing = Quat::from_rotation_z(dy.atan2(dx));
        let ahead = Vec3::new(dx, dy, 0.0);
        let side = Vec3::new(-dy, dx, 0.0);
        let skin = |alpha: f32| te([0.92, 0.78, 0.72, alpha], 0, false, 0.0);
        let mut parts = vec![
            (head + side * 0.225, Vec3::new(0.04, 0.45, 0.7), boxp, skin(0.99)),
            (head - side * 0.225, Vec3::new(0.04, 0.45, 0.7), boxp, skin(1.0)),
            (
                head - ahead * 0.06,
                Vec3::splat(0.22),
                shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0),
                skin(1.0),
            ),
            (
                head + Vec3::Z * 0.37,
                Vec3::new(2.4, 2.4, 0.04),
                boxp,
                te([0.15, 0.12, 0.1, 1.0], 0, false, 0.0),
            ),
        ];
        for s in [-1.0, 1.0] {
            let hair = head + side * (s * 0.5) - ahead * 0.25 - Vec3::Z * 0.1;
            parts.push((hair, Vec3::new(0.5, 0.06, 1.0), boxp, te([0.85, 0.82, 0.8, 1.0], 0, false, 0.0)));
        }
        for (pos, scale, volume, entry) in parts {
            add(prim(id, pos, facing, scale, volume, entry, ExtraParams::default(), ""));
            id += 1;
        }
    }
    let _ = id;
    if let Ok(spec) = std::env::var("AURORA_DEMO_FLEXIBLE") {
        objs.clear();
        overrides.clear();
        let edit = spec == "edit";
        let count = if edit {
            1
        } else {
            spec.parse::<usize>().unwrap_or(6).clamp(6, 2000)
        };
        for k in 0..count {
            let mut volume = boxp;
            volume.path.curve_type = LL_PCODE_PATH_FLEXIBLE;
            if k % 3 == 1 {
                volume.profile.curve_type = LL_PCODE_PROFILE_CIRCLE;
            }
            if k % 3 == 2 {
                volume.profile.hollow = 0.45;
                volume.path.twist_end = 0.5;
                volume.path.scale = [0.4, 0.7];
            }
            let flex = aurora_prim::extra::FlexibleParams {
                softness: if edit { 2 } else { (k % 4) as u8 },
                tension: if k % 6 == 1 { 8.0 } else { 1.0 },
                air_friction: 2.0,
                gravity: if k % 6 == 2 { -3.0 } else { 3.0 },
                wind_sensitivity: if k % 6 == 3 { 10.0 } else { 0.0 },
                user_force: if k % 6 == 4 { Vec3::Y * 6.0 } else { Vec3::ZERO },
            };
            let x = 137.0 + (k % 6) as f32 * 1.6;
            let y = 132.0 + (k / 6) as f32 * 1.6;
            let z = height(x, y) + if edit { 5.0 } else { 3.0 };
            let mut o = prim(
                90000 + k as u32,
                Vec3::new(x, y, z),
                Quat::from_rotation_y(if edit {
                    std::f32::consts::FRAC_PI_4
                } else {
                    std::f32::consts::FRAC_PI_2
                }),
                if edit {
                    Vec3::new(1.0, 0.3, 4.0)
                } else {
                    Vec3::new(0.25, 0.4, 4.0)
                },
                volume,
                te([0.25 + 0.1 * (k % 6) as f32, 0.75, 0.6, 1.0], 0, false, 0.0),
                ExtraParams {
                    flexible: Some(flex),
                    ..Default::default()
                },
                "",
            );
            if spec == "rigid" {
                o.volume.path.curve_type = aurora_prim::params::LL_PCODE_PATH_LINE;
                o.extra.flexible = None;
            }
            if spec == "missing-params" {
                o.extra.flexible = None;
            }
            if k % 6 == 5 {
                // A moving linkset: child follows the rotating rigid root,
                // while its free end keeps inertia in world space.
                let root_id = 95000 + k as u32;
                let mut root = prim(
                    root_id,
                    o.position,
                    Quat::IDENTITY,
                    Vec3::splat(0.35),
                    boxp,
                    te([0.8, 0.3, 0.2, 1.0], 0, false, 0.0),
                    ExtraParams::default(),
                    "",
                );
                root.angular_velocity = Vec3::Z * 0.8;
                objs.push(root);
                o.parent_id = root_id;
                o.position = Vec3::Z;
            }
            objs.push(o);
        }
        ev.push(NetEvent::Wind {
            handle: HANDLE,
            grid: Box::new(aurora_net::terrain::WindGrid {
                velocities: [Vec3::new(3.0, 2.0, 0.0); 256],
            }),
        });
    }
    // A large existing platform exercises opening Edit without a size change.
    if std::env::var("AURORA_DEMO_BUILD").is_ok_and(|spec| spec.starts_with("megaprim,"))
        && let Some(object) = objs.iter_mut().find(|object| object.local_id == 118)
    {
        object.scale = Vec3::new(128.125, 96.25, 0.5);
        object.position = Vec3::new(cx, cy, g(cx, cy) - 0.5);
        object.rotation = Quat::IDENTITY;
    }
    ev.push(NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: objs,
    });
    ev.extend(overrides);
    if matches!(particles_mode.as_str(), "region-wind" | "region-calm") {
        ev.push(NetEvent::Wind {
            handle: HANDLE,
            grid: Box::new(aurora_net::terrain::WindGrid {
                velocities: [if particles_mode == "region-wind" {
                    Vec3::new(0.0, -3.0, 0.0)
                } else {
                    Vec3::ZERO
                }; 256],
            }),
        });
    }
    if let Some((wind, _)) = crate::scene::wind_sound::demo_spec() {
        ev.push(NetEvent::Wind {
            handle: HANDLE,
            grid: Box::new(aurora_net::terrain::WindGrid { velocities: [wind; 256] }),
        });
    }

    if std::env::var_os("AURORA_DEMO_REPLACE_PRIM").is_some() {
        ev.extend(crate::build::replace::demo::events(HANDLE, height(135.0, 125.0)));
    }
    if crate::build::deep_perms::demo::mode().is_some() {
        ev.extend(crate::build::deep_perms::demo::events(HANDLE, height(134.5, 127.5)));
    }
    // our avatar + a second one
    let mut avatars = Vec::new();
    for (k, (pos, first, last)) in [
        (Vec3::new(132.0, 126.0, 0.0), "Aurora", "Demo"),
        (
            Vec3::new(136.0, 128.5, 0.0),
            aurora_i18n::tr!("demo-wolf"),
            aurora_i18n::tr!("demo-purple"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        // standing on the plaza (top at plaza center height + 0.35)
        let z = height(140.0, 130.0) + 0.35 + 0.84; // object center: half the default body height (1.69 m)
        let mut o = prim(
            9000 + k as u32,
            Vec3::new(pos.x, pos.y, z),
            Quat::from_rotation_z(if k == 0 { 0.3 } else { 3.4 }),
            Vec3::new(0.45, 0.6, 1.9),
            boxp,
            te(ink, 0, false, 0.0),
            ExtraParams::default(),
            "",
        );
        o.pcode = LL_PCODE_LEGACY_AVATAR;
        o.full_id = if k == 0 {
            agent
        } else {
            Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0002)
        };
        o.name_values = format!("FirstName STRING RW SV {first}\nLastName STRING RW SV {last}\nTitle STRING RW SV Aurora");
        avatars.push(o);
    }
    // (AURORA_DEMO_AVATAR_CACHE sends them later, demo_avatar_cache.rs)
    if !avatar_cache::enabled() {
        avatars.extend(wolf_attachments(false));
        if inspect::enabled() {
            avatars.extend(inspect::outfit());
        }
    }
    let start = Vec3::new(132.0, 126.0, height(140.0, 130.0) + 0.35 + 0.84);
    if market::enabled() {
        avatars.extend(market::objects(start, &height));
    }
    // AURORA_DEMO_POS="x,y" moves the start position (captures)
    let dancers = crowd_skin::mode().is_some();
    let start = match std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
    {
        Some(p) if p.len() >= 2 => Vec3::new(p[0], p[1], height(p[0], p[1]).max(20.0) + 1.0),
        _ if dancers => Vec3::new(100.0, 90.0, height(100.0, 90.0).max(20.0) + 1.0),
        _ => start,
    };
    // AURORA_DEMO_FOOT_TRACES: the avatar starts standing on the
    // platform (its centre a standing half height over the spheres'
    // top, as the default start stands over the plaza)
    let start = if std::env::var_os("AURORA_DEMO_FOOT_TRACES").is_some() {
        Vec3::new(start.x, start.y, foot_traces_top(start.x, start.y) + 0.84)
    } else {
        start
    };
    // AURORA_DEMO_MIRROR: in front of the mirror, facing it
    let (start, look_at) = if mirror::enabled() {
        mirror::start()
    } else if neon_room::enabled() {
        // AURORA_DEMO_NEON_ROOM: inside the room, facing its pink strip
        neon_room::start()
    } else if dancers {
        (start, Vec3::X)
    } else {
        (start, Vec3::new(0.8, 0.4, 0.0))
    };
    ev.push(NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: avatars,
    });
    ev.push(NetEvent::AgentMovementComplete {
        handle: HANDLE,
        position: start,
        look_at,
    });
    // the parcel the demo avatar stands on (About Land)
    {
        use aurora_net::parcel_flags as pf;
        // AURORA_DEMO_RESTRICTED: a parcel that forbids everything (red icons
        // in the navigation bar), with damage on and 72 % health
        let restricted = std::env::var("AURORA_DEMO_RESTRICTED").is_ok_and(|v| v == "1");
        let flags = if restricted {
            pf::ALLOW_DAMAGE | pf::RESTRICT_PUSHOBJECT
        } else {
            pf::ALLOW_FLY | pf::CREATE_OBJECTS | pf::ALLOW_OTHER_SCRIPTS | pf::ALLOW_VOICE_CHAT | pf::RESTRICT_PUSHOBJECT
        };
        // AURORA_DEMO_VOICE_MODERATION: the estate's voice channel
        let flags = if sim_extras::estate_voice() {
            flags | pf::USE_ESTATE_VOICE_CHAN
        } else {
            flags
        };
        if restricted {
            ev.push(NetEvent::Health(72.0));
        }
        // AURORA_DEMO_MUSIC=<url>|1: parcel music, started by the radio toggle
        let music_url = match std::env::var("AURORA_DEMO_MUSIC").unwrap_or_default().trim() {
            "" | "0" => String::new(),
            "1" | "fade" => land::MUSIC_URL.into(),
            url => url.to_owned(),
        };
        // the parcel's cells: the 128 m square around the plaza (x and y
        // 64..192), one bit per 4 m cell (ParcelProperties Bitmap)
        let mut bitmap = vec![0u8; 512];
        for y in 16..48 {
            for x in 16..48 {
                let i = y * 64 + x;
                bitmap[i / 8] |= 1 << (i % 8);
            }
        }
        ev.push(NetEvent::AgentParcel(Arc::new(aurora_net::ParcelInfo {
            local_id: 1,
            name: aurora_i18n::tr!("common-aurora-plaza").into(),
            desc: aurora_i18n::tr!("demo-aurora-viewer-s-offline-demo-parcel").into(),
            // the environment editors' parcel scenarios: the avatar's own
            owner_id: if env::parcel_scenario() { DEMO_AGENT } else { u(100) },
            area: 16384,
            bitmap,
            max_prims: 3750,
            owner_prims: 47,
            other_prims: 2,
            sim_max_prims: 15000,
            sim_total_prims: 49,
            flags,
            see_avatars: !restricted,
            any_av_sounds: true,
            region_allow_env_override: true,
            music_url,
            ..Default::default()
        })));
    }
    for a in [agent, Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0002)] {
        ev.push(NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: a,
            anims: vec![(IDLE_ANIM, 1)],
        });
    }
    ev.push(NetEvent::Sun(SunInfo {
        sun_direction: Vec3::new(0.55, 0.35, 0.6).normalize(),
        sun_phase: 0.0,
        sec_per_day: 14400,
        usec_since_start: 0,
    }));
    // AURORA_DEMO_SKY=<gamma>[,<haze distance>[,<ambient>]]: a classic EEP sky (no
    // reflection probe ambiance) with the given sky gamma and a sunlight color
    // above 1, as most Second Life skies carry: shows the legacy gamma and
    // the normalized object light (Firestorm mSunDiffuse) without a grid.
    // With a haze distance multiplier (0.8 by default, 37 in a misty sky),
    // what is a few tens of metres away is hazed. With an ambient level (0.25
    // by default, above 1 in the brightest skies), what only dims the ambient
    // light shows: the ambient occlusion. With a reflection probe ambiance
    // (4th value, above 0) the sky is no longer classic: it is tone mapped.
    // The ambient is a grey level, or a colour as r:g:b (a warm 0.9:0.6:0.5).
    // AURORA_DEMO_SKY=midday: the library Midday's values instead (World ›
    // Environment), a non-classic sky with dense haze and half the sky clouded
    let sky = std::env::var("AURORA_DEMO_SKY").ok().and_then(|v| {
        if v.trim().eq_ignore_ascii_case("midday") {
            return Some(demo_day(midday_sky()));
        }
        let mut fields = v.split(',').map(str::trim);
        let gamma = fields.next()?.parse::<f64>().ok()?;
        let haze = fields.next().and_then(|s| s.parse::<f64>().ok());
        let ambient = fields.next().and_then(demo_ambient);
        let probe_ambiance = fields.next().and_then(|s| s.parse::<f64>().ok());
        let sunlight = fields.next().and_then(demo_ambient);
        Some(demo_sky(
            Vec3::new(0.55, 0.35, 0.6).normalize(),
            gamma,
            haze,
            ambient,
            probe_ambiance,
            sunlight,
        ))
    });
    if let Some(environment) = sky {
        // an EEP region: without the ExtEnvironment capability its day is
        // not shown (the simulator sun is)
        ev.push(NetEvent::Capabilities {
            handle: HANDLE,
            caps: Arc::new(
                [
                    ("GetDisplayNames".to_owned(), "demo://names".to_owned()),
                    ("ExtEnvironment".to_owned(), "demo://environment".to_owned()),
                ]
                .into_iter()
                .collect(),
            ),
        });
        ev.push(NetEvent::Environment {
            handle: HANDLE,
            parcel_id: -1,
            environment,
        });
    }
    ev.push(NetEvent::FriendsOnline {
        ids: vec![u(100), u(102)],
        online: true,
    });
    ev.push(NetEvent::Chat(aurora_net::ChatMessage {
        from_name: aurora_i18n::tr!("demo-violet-wolf").into(),
        source_id: Uuid::from_u128(2),
        owner_id: Uuid::nil(),
        source_type: aurora_net::ChatSourceType::Agent,
        chat_type: aurora_net::ChatType::Normal,
        region: Some(HANDLE),
        position: Vec3::ZERO,
        message: aurora_i18n::tr!("demo-welcome-to-the-aurora-viewer-demo").into(),
    }));
    // AURORA_DEMO_LSL_BRIDGE=1: a worn Firestorm bridge talking to the viewer
    // (all hidden from chat) between two ordinary llOwnerSay lines (shown)
    if std::env::var_os("AURORA_DEMO_LSL_BRIDGE").is_some() {
        let bridge = Uuid::from_u128(0xB81D_6E00_0000_0000_0000_0000_0000_0001);
        let (hud, bridge_name) = (aurora_i18n::tr!("common-demo-hud"), "#Firestorm LSL Bridge v2.32");
        for (from, name, text) in [
            (u(200), hud, aurora_i18n::tr!("demo-demo-the-next-bridge-line-must-stay-hidden")),
            (
                bridge,
                bridge_name,
                "<bridgeURL>https://sim.example.invalid:12043/cap/demo</bridgeURL><bridgeAuth>demo</bridgeAuth><bridgeVer>2.32</bridgeVer>",
            ),
            (bridge, bridge_name, "<bridgeMovelock state=0>"),
            (u(200), hud, aurora_i18n::tr!("demo-demo-end-of-bridge-test")),
        ] {
            ev.push(NetEvent::Chat(aurora_net::ChatMessage {
                from_name: name.into(),
                source_id: from,
                owner_id: agent,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: Some(HANDLE),
                position: Vec3::ZERO,
                message: text.into(),
            }));
        }
    }
    let dialog = std::env::var("AURORA_DEMO_DIALOG").ok().filter(|mode| !mode.is_empty());
    let inventory_offer = std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|mode| {
        matches!(
            mode.as_str(),
            "offer" | "offer-reject" | "offer-show" | "offer-auto" | "offer-auto-show"
        )
    }) || offer_card_scene().is_some();
    if std::env::var("AURORA_DEMO_INVENTORY")
        .is_ok_and(|mode| matches!(mode.as_str(), "offer-object-show" | "offer-object-auto" | "offer-object-auto-show"))
    {
        ev.push(NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: DEMO_GIVER,
            from_name: aurora_i18n::tr!("demo-gift-dispenser").into(),
            to_agent_id: agent,
            dialog: crate::world::notifications::im::TASK_INVENTORY_OFFERED,
            session_id: DEMO_TASK_OFFER,
            message: aurora_i18n::tr!("received-filing-demo-object").into(),
            offline: false,
            from_group: false,
            binary_bucket: vec![6],
            timestamp: 0,
        }));
    }
    ev.extend(notification_samples(
        std::env::var_os("AURORA_DEMO_NOTIF").is_some(),
        inventory_offer,
        dialog.as_deref(),
    ));
    if long_names_scenario().is_some() {
        ev.extend(long_name_events(agent));
    }
    if many_conversations_scenario() {
        ev.extend(many_conversation_events(agent));
    }
    if bubbles_scenario().is_some() {
        ev.extend(bubbles_events());
    }
    if chat_lines_scenario().is_some() {
        ev.extend(chat_lines_events());
    }
    if object_chat::scene().is_some() {
        ev.extend(object_chat::events(agent));
    }
    if emotes_scene().is_some() {
        ev.extend(emotes_events());
    }
    if let Some(scene) = aurora_scenario() {
        ev.extend(aurora_events(&scene));
    }
    if teleport_offer_scenario() {
        ev.extend(teleport_offer_events(agent));
    }
    if let Some(scene) = lure_scene() {
        ev.extend(lure_events(scene, agent));
    }
    ev.extend(sculpt::events());
    ev.extend(dome::events());
    ev.extend(plants::events());
    ev.extend(blend_shadows::events());
    ev.extend(soft_blend::events());
    ev.extend(soft_shadows::events());
    ev.extend(contact_shadows::events());
    ev.extend(lamp_rows::events());
    ev.extend(kept_lamps::events());
    ev.extend(tree_lights::events());
    ev.extend(reflect_edge::events());
    ev.extend(snow_traced::events());
    ev.extend(thin_shadows::events());
    ev.extend(lamp_walk::events());
    ev.extend(veils::events());
    ev.extend(alpha_mask_ab::events());
    ev.extend(oit_column::events());
    ev.extend(tortured_prims::events());
    ev.extend(bom_rezzed::events());
    ev.extend(land_beside_events());
    ev.extend(object_snap::events());
    ev.extend(parked::events());
    ev.extend(skirt::events());
    ev
}

/// AURORA_DEMO_LAND_BESIDE=1: a 4 m square frame lying on the bare ground
/// 5 m along the start view (a box prim hollowed at 85 %), with
/// AURORA_DEMO_POS="80,100" (open land: the plaza's floor is a prim). Its
/// box spans the ground in its middle, its surface does not: a right click
/// there is the land's (the land menu, Edit terrain), as beside a mesh whose
/// box covers the ground around it.
fn land_beside_events() -> Vec<NetEvent> {
    if !std::env::var("AURORA_DEMO_LAND_BESIDE").is_ok_and(|v| v.trim() == "1") {
        return Vec::new();
    }
    let eye = std::env::var("AURORA_DEMO_POS")
        .ok()
        .map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>())
        .filter(|p| p.len() >= 2)
        .map_or(glam::Vec2::new(80.0, 100.0), |p| glam::Vec2::new(p[0], p[1]));
    // the start view (AURORA_DEMO_FOLIAGE's `look`)
    let at = eye + glam::Vec2::new(0.8, 0.4).normalize() * 5.0;
    let (x, y) = (at.x, at.y);
    let frame = prim(
        99700,
        Vec3::new(x, y, height(x, y) + 0.15),
        Quat::IDENTITY,
        Vec3::new(4.0, 4.0, 0.3),
        // profile_hollow in 1/50000ths: 85 %
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 42500, 0),
        te([0.85, 0.55, 0.2, 1.0], 0, false, 0.0),
        Default::default(),
        "",
    );
    vec![NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![frame],
    }]
}

/// AURORA_DEMO_DIALOG=url: the link's button, pressed at frame 650.
pub fn dialog_press(frame: u64, list: &crate::world::notifications::Notifications) -> Option<(u64, crate::world::notifications::Response)> {
    use crate::world::notifications::{Data, Response};
    if frame != 650 || !std::env::var("AURORA_DEMO_DIALOG").is_ok_and(|mode| mode == "url") {
        return None;
    }
    let link = list.list.iter().find(|n| matches!(n.data, Data::Url(_)))?;
    Some((link.id, Response::OpenUrl))
}

/// Unrelated demos stay quiet; each explicit scenario gets only its fixtures.
fn notification_samples(notifications: bool, inventory_offer: bool, menu: Option<&str>) -> Vec<NetEvent> {
    let mut ev = Vec::new();
    let im = |dialog: u8, message: &str, bucket: Vec<u8>| {
        NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: DEMO_GIVER,
            from_name: aurora_i18n::tr!("demo-violet-wolf").into(),
            to_agent_id: Uuid::nil(),
            dialog,
            session_id: Uuid::new_v4(),
            message: message.into(),
            offline: false,
            from_group: false,
            binary_bucket: bucket,
            timestamp: 0,
        })
    };
    if notifications {
        ev.push(im(22, aurora_i18n::tr!("demo-come-see-the-lagoon-at-sunset"), Vec::new()));
    }
    // a resident's offer: asset type, then the item already in our inventory
    if notifications || inventory_offer {
        let mut offer = vec![6];
        offer.extend_from_slice(DEMO_OFFER.as_bytes());
        ev.push(im(4, aurora_i18n::tr!("demo-aurora-lantern"), offer));
    }
    if !notifications && menu.is_none() {
        return ev;
    }
    let menu = menu.unwrap_or_default();
    // `links` (#898): a menu whose text names residents, a group and a
    // place by their secondlife:///app links, as listing scripts write them
    if menu == "links" {
        let message = format!(
            "{}\n#1 secondlife:///app/agent/{DEMO_FRIEND}/about\n#2 secondlife:///app/agent/{DEMO_GIVER}/about\n\
             #3 secondlife:///app/group/{DEMO_GROUP1}/about\n#4 secondlife:///app/region/Aurora%20D%C3%A9mo/128/128/25",
            aurora_i18n::tr!("demo-pick-a-resident")
        );
        ev.push(NetEvent::ScriptDialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object_id: Uuid::from_u128(0xF1),
            object_name: aurora_i18n::tr!("demo-resident-picker").into(),
            owner_name: aurora_i18n::tr!("demo-violet-wolf").into(),
            owner_id: Uuid::nil(),
            message,
            channel: -4243,
            buttons: ["1", "2", "3", "4"].map(str::to_owned).to_vec(),
        });
        return ev;
    }
    // `emoji` (#5418): color pictures in the message and in the fixed
    // button grid, with a variation selector, a blank line and a web link.
    if menu == "emoji" {
        let labels = [
            format!("🌸 {}", aurora_i18n::tr!("demo-purple")),
            format!("❤️ {}", aurora_i18n::tr!("demo-turquoise")),
            format!("🎵 {}", aurora_i18n::tr!("demo-amber")),
            format!("🔥 {}", aurora_i18n::tr!("common-yes")),
            format!("💀 {}", aurora_i18n::tr!("common-no")),
            aurora_i18n::tr!("common-cancel").to_owned(),
        ];
        ev.push(NetEvent::ScriptDialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object_id: Uuid::from_u128(0xF0),
            object_name: aurora_i18n::tr!("demo-fountain").into(),
            owner_name: aurora_i18n::tr!("demo-violet-wolf").into(),
            owner_id: Uuid::nil(),
            message: format!(
                "{}\n\n{}\n🦋 https://x.invalid",
                aurora_i18n::tr!("demo-choose-a-color-for-the-water"),
                labels[..5].join("\n")
            ),
            channel: -4242,
            buttons: labels.to_vec(),
        });
        return ev;
    }
    // `symbols` (#6686): a script's triangles, text as in Firestorm's
    // dialogs, with each variation selector (which change nothing there); the
    // message: symbols the text fonts have, the same with U+FE0F (still
    // text), then emoji the text fonts have (text), those they lack (⭐ ⏱ ✅
    // in Firestorm's list, ❣ in no text face of Aurora) and those from
    // U+1F000 (pictures).
    if menu == "symbols" {
        let labels = [
            "▶ 25B6",
            "▶\u{FE0E} +FE0E",
            "▶\u{FE0F} +FE0F",
            "► 25BA",
            "⏵ 23F5",
            "▸ 25B8",
            "◀ 25C0",
            "◄ 25C4",
            "⏴ 23F4",
            "▷ 25B7",
            "▲ 25B2",
            "▼ 25BC",
        ];
        ev.push(NetEvent::ScriptDialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object_id: Uuid::from_u128(0xF0),
            object_name: aurora_i18n::tr!("demo-fountain").into(),
            owner_name: aurora_i18n::tr!("demo-violet-wolf").into(),
            owner_id: Uuid::nil(),
            message: "▶ ◀ ✔ ♥ ☺ ↔\n▶\u{FE0F} ◀\u{FE0F} ✔\u{FE0F} ♥\u{FE0F} ☺\u{FE0F} ↔\u{FE0F}\n⌚ ☕ ⚡ ⬜\n⭐ ⏱ ⏩ ❓ ❗ ⚽ ⛔ ⬛\n✅ ✨ ❌ ⏯ ❣ 🔥 🌡"
                .into(),
            channel: -4243,
            buttons: labels.iter().map(|l| (*l).to_owned()).collect(),
        });
        return ev;
    }
    // `repeat`: a fountain's menu clicked three times on one channel, then
    // once on another, and a game table's menu on the first channel
    // (Preferences › Chat › Notifications › Script dialogs per object): one
    // per channel keeps three, the fountain's third, its other channel and
    // the table; unlimited keeps the five
    if menu == "repeat" {
        let colors = vec![
            aurora_i18n::tr!("demo-purple").to_owned(),
            aurora_i18n::tr!("demo-turquoise").to_owned(),
            aurora_i18n::tr!("demo-amber").to_owned(),
        ];
        let dialog = |object: u128, name: &str, channel: i32, n: usize| NetEvent::ScriptDialog {
            sender: ([127, 0, 0, 1], 13000).into(),
            object_id: Uuid::from_u128(object),
            object_name: name.into(),
            owner_name: aurora_i18n::tr!("demo-violet-wolf").into(),
            owner_id: Uuid::nil(),
            message: format!("{} ({n})", aurora_i18n::tr!("demo-choose-a-color-for-the-water")),
            channel,
            buttons: colors.clone(),
        };
        let fountain = aurora_i18n::tr!("demo-fountain");
        for n in 1..=3 {
            ev.push(dialog(0xF0, fountain, -4242, n));
        }
        ev.push(dialog(0xF0, fountain, -4243, 4));
        ev.push(dialog(0xF7, aurora_i18n::tr!("demo-game-table"), -4242, 5));
        return ev;
    }
    // `url`: a shop's llLoadURL alone, its button pressed by the demo
    // (`dialog_press`)
    if menu == "url" {
        ev.push(NetEvent::LoadUrl {
            object_name: aurora_i18n::tr!("demo-shop").into(),
            object_id: Uuid::from_u128(0xF5),
            owner_id: DEMO_GIVER,
            owner_is_group: false,
            message: aurora_i18n::tr!("demo-scripted-url").into(),
            url: "https://example.invalid/shop".into(),
        });
        return ev;
    }
    // `scripted`: every window a scripted object sends (llDialog, llTextBox,
    // llRequestPermissions, llLoadURL, llGiveInventory), then four pieces of
    // information after them; the windows stay out until answered
    if menu == "scripted" {
        let sender: std::net::SocketAddr = ([127, 0, 0, 1], 13000).into();
        let owner = aurora_i18n::tr!("demo-violet-wolf");
        ev.push(NetEvent::ScriptDialog {
            sender,
            object_id: Uuid::from_u128(0xF0),
            object_name: aurora_i18n::tr!("demo-fountain").into(),
            owner_name: owner.into(),
            owner_id: Uuid::nil(),
            message: aurora_i18n::tr!("demo-choose-a-color-for-the-water").into(),
            channel: -4242,
            buttons: vec![
                aurora_i18n::tr!("demo-purple").into(),
                aurora_i18n::tr!("demo-turquoise").into(),
                aurora_i18n::tr!("demo-amber").into(),
            ],
        });
        ev.push(NetEvent::ScriptDialog {
            sender,
            object_id: Uuid::from_u128(0xF2),
            object_name: aurora_i18n::tr!("demo-land-script-sign").into(),
            owner_name: owner.into(),
            owner_id: Uuid::nil(),
            message: aurora_i18n::tr!("demo-scripted-textbox").into(),
            channel: -4244,
            buttons: vec!["!!llTextBox!!".into()],
        });
        ev.push(NetEvent::ScriptQuestion {
            task_id: Uuid::from_u128(0xF3),
            item_id: Uuid::from_u128(0xF4),
            object_name: aurora_i18n::tr!("demo-keywords-object-name").into(),
            owner_name: owner.into(),
            questions: 0x10,
            experience: Uuid::nil(),
            region: 0,
        });
        ev.push(NetEvent::LoadUrl {
            object_name: aurora_i18n::tr!("demo-shop").into(),
            object_id: Uuid::from_u128(0xF5),
            owner_id: DEMO_GIVER,
            owner_is_group: false,
            message: aurora_i18n::tr!("demo-scripted-url").into(),
            url: "https://example.invalid/shop".into(),
        });
        ev.push(NetEvent::InstantMessage(aurora_net::InstantMessage {
            from_agent_id: DEMO_GIVER,
            from_name: aurora_i18n::tr!("demo-gift-dispenser").into(),
            to_agent_id: Uuid::nil(),
            dialog: crate::world::notifications::im::TASK_INVENTORY_OFFERED,
            session_id: Uuid::from_u128(0xF6),
            message: aurora_i18n::tr!("received-filing-demo-object").into(),
            offline: false,
            from_group: false,
            binary_bucket: vec![7],
            timestamp: 0,
        }));
        for info in [
            aurora_i18n::tr!("demo-notifs-paid"),
            aurora_i18n::tr!("demo-notifs-group-notice"),
            aurora_i18n::tr!("demo-group-notice-sandbox"),
            aurora_i18n::tr!("demo-group-notice-rules"),
        ] {
            ev.push(im(crate::world::notifications::im::MESSAGEBOX, info, Vec::new()));
        }
        return ev;
    }
    let (object_name, message, buttons) = if !menu.is_empty() {
        let mut buttons = [
            aurora_i18n::tr!("status-close"),
            aurora_i18n::tr!("status-back"),
            "▶▶",
            "Threshold",
            "Triplex*",
            " ",
            "Last One",
            "NewCity 2",
            "Skiplit 2",
            "Bid & Block",
            "Can't Stop",
            "Hearts",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        if menu == "4" {
            buttons.truncate(4);
        }
        if menu == "long" {
            buttons[9] = aurora_i18n::tr!("demo-a-very-long-button-label").into();
        }
        (
            aurora_i18n::tr!("demo-game-table"),
            aurora_i18n::tr!("demo-game-table-current-game-category-8-players-select-a"),
            buttons,
        )
    } else {
        (
            aurora_i18n::tr!("demo-fountain"),
            aurora_i18n::tr!("demo-choose-a-color-for-the-water"),
            vec![
                aurora_i18n::tr!("demo-purple").into(),
                aurora_i18n::tr!("demo-turquoise").into(),
                aurora_i18n::tr!("demo-amber").into(),
            ],
        )
    };
    ev.push(NetEvent::ScriptDialog {
        sender: ([127, 0, 0, 1], 13000).into(),
        object_id: Uuid::from_u128(0xF0),
        object_name: object_name.into(),
        owner_name: aurora_i18n::tr!("demo-violet-wolf").into(),
        owner_id: Uuid::nil(),
        message: message.into(),
        channel: -4242,
        buttons,
    });
    ev
}

#[cfg(test)]
mod emotes_tests {
    use super::*;
    use crate::settings::ChatStyle;

    #[test]
    fn the_emotes_scenario_names_a_workspace_style_and_groups_them_on() {
        let scene = |style, on| Some(EmotesScene { style, on });
        assert_eq!(parse_emotes("aurora"), scene(ChatStyle::Aurora, false));
        assert_eq!(parse_emotes("1:on"), scene(ChatStyle::Aurora, true));
        assert_eq!(parse_emotes("compact:on"), scene(ChatStyle::Compact, true));
        assert_eq!(parse_emotes("legacy"), None);
        assert_eq!(parse_emotes(""), None);
    }
}

#[cfg(test)]
mod notification_tests {
    use super::*;

    #[test]
    fn default_demo_is_quiet_and_explicit_scenarios_keep_only_relevant_notifications() {
        assert!(notification_samples(false, false, None).is_empty());
        let events = notification_samples(true, false, None);
        assert_eq!(events.len(), 3);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, NetEvent::InstantMessage(im) if im.dialog == 22))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, NetEvent::InstantMessage(im) if im.dialog == 4))
        );
        assert!(events.iter().any(|event| matches!(event, NetEvent::ScriptDialog { .. })));
        for mode in ["4", "12", "long"] {
            let events = notification_samples(false, false, Some(mode));
            assert!(
                matches!(events.as_slice(), [NetEvent::ScriptDialog { buttons, .. }] if buttons.len() == if mode == "4" { 4 } else { 12 })
            );
        }
        let events = notification_samples(false, false, Some("emoji"));
        assert!(matches!(events.as_slice(), [NetEvent::ScriptDialog { message, buttons, .. }]
                if buttons.len() == 6 && buttons[1].starts_with("❤️") && message.contains("❤️") && message.contains("\n\n")));
        let events = notification_samples(false, true, None);
        assert!(matches!(events.as_slice(), [NetEvent::InstantMessage(im)] if im.dialog == 4));
        // every scripted window, then the information after them
        let events = notification_samples(false, false, Some("scripted"));
        assert!(matches!(
            events.as_slice(),
            [
                NetEvent::ScriptDialog { .. },
                NetEvent::ScriptDialog { buttons, .. },
                NetEvent::ScriptQuestion { .. },
                NetEvent::LoadUrl { .. },
                NetEvent::InstantMessage(gift),
                ..
            ] if buttons[0] == "!!llTextBox!!" && gift.dialog == crate::world::notifications::im::TASK_INVENTORY_OFFERED
        ));
        assert_eq!(events.len(), 9);
    }

    /// `repeat`: through the world, one per channel keeps the fountain's
    /// last menu on its channel, its other channel and the table's; a
    /// change of the limit closes them, and unlimited keeps all five.
    #[test]
    fn repeated_menus_follow_the_script_dialog_limit() {
        use crate::world::script_dialog_limit::Limit;
        let shown = |limit| {
            let mut world = crate::world::World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            world.set_script_dialog_limit(limit);
            for event in notification_samples(false, false, Some("repeat")) {
                world.apply(event);
            }
            world.notifications.list.iter().map(|n| n.body.clone()).collect::<Vec<_>>()
        };
        let one_per_channel = shown(Limit::PerChannel);
        assert_eq!(one_per_channel.len(), 3);
        for n in ["(3)", "(4)", "(5)"] {
            assert!(one_per_channel.iter().any(|body| body.ends_with(n)), "{n} in {one_per_channel:?}");
        }
        let one_per_object = shown(Limit::PerObject);
        assert_eq!(one_per_object.len(), 2);
        assert_eq!(shown(Limit::Unlimited).len(), 5);
    }
}

/// A procedural idle pose: arms down, slight breathing (demo only).
/// A short two-note chime (offline sound test).
pub fn chime() -> (Uuid, aurora_audio::SoundClip) {
    let rate = 48_000u32;
    let mut pcm = Vec::with_capacity(rate as usize);
    for i in 0..rate as usize {
        let t = i as f32 / rate as f32;
        let f = if t < 0.5 { 660.0 } else { 880.0 };
        let env = (1.0 - (t % 0.5) * 2.0).max(0.0).powi(2);
        pcm.push((t * f * std::f32::consts::TAU).sin() * env * 0.3);
    }
    (u(0x50_0001), aurora_audio::SoundClip::from_pcm(&pcm, 1, rate))
}

/// AURORA_DEMO_SOUND: an interface sound for the offline demo. A development
/// build reads it (never writes it) from the sound cache of grid sessions
/// when one already loaded it (`source`); otherwise a short tick whose pitch
/// depends on the asset (so that different sounds can be told apart).
pub fn ui_sound(id: Uuid) -> aurora_audio::SoundClip {
    let demo_cache = crate::settings::cache_dir();
    if source::reads_cache_files()
        && let Some(real) = demo_cache.parent()
        && let Ok(data) = crate::cache::read(
            crate::cache::sound_store(&real.join(crate::settings::ASSET_STORE))
                .join("sound")
                .join(format!("{}.ogg", crate::cache::keyed_name(&id))),
        )
        && let Ok(clip) = aurora_audio::SoundClip::decode_asset(&data)
    {
        return clip;
    }
    let rate = 48_000u32;
    let f = 500.0 + (id.as_u128() % 13) as f32 * 120.0;
    let n = rate as usize * 6 / 100;
    let pcm: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / rate as f32;
            let env = (1.0 - i as f32 / n as f32).powi(3);
            (t * f * std::f32::consts::TAU).sin() * env * 0.25
        })
        .collect();
    aurora_audio::SoundClip::from_pcm(&pcm, 1, rate)
}

/// Default page of AURORA_DEMO_MEDIA: animated (frame updates), a button
/// (clicks) and a text field (keyboard).
pub fn demo_media_page() -> &'static str {
    aurora_i18n::tr!("demo-media-page")
}

/// The type of a media of the demo, which asks no server: read from the end
/// of its address, a web page unless it is a film's or a sound's.
pub fn media_type(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let ending = path.rsplit('/').next().and_then(|name| name.rsplit_once('.'));
    match ending.map(|(_, ending)| ending.to_ascii_lowercase()).as_deref() {
        _ if url.starts_with("data:") => "text/html",
        Some("mp4" | "m4v" | "mov" | "mkv" | "webm") => "video/mp4",
        Some("m3u8") => "application/vnd.apple.mpegurl",
        Some("mp3" | "aac" | "m4a" | "ogg" | "opus" | "wav" | "flac") => "audio/mpeg",
        _ => "text/html",
    }
}

#[cfg(test)]
#[test]
fn the_demo_knows_a_film_by_its_address() {
    for (url, mime) in [
        ("https://a.example/films/one.MP4?x=1", "video/mp4"),
        ("https://a.example/live.m3u8", "application/vnd.apple.mpegurl"),
        ("https://a.example/song.ogg#t=3", "audio/mpeg"),
        ("https://a.example/", "text/html"),
        ("https://mp4", "text/html"),
        ("https://a.example/v1.mp4/page", "text/html"),
        ("data:text/html,one.mp4", "text/html"),
    ] {
        assert_eq!(media_type(url), mime, "{url}");
    }
}

/// `AURORA_DEMO_MEDIA=links`: the reproduction page of a `secondlife://`
/// link clicked in a page shown on a prim (issue #3518), with an anchor and
/// a script navigation for the chat bridge and for a place.
pub fn demo_media_links_page() -> String {
    use base64::Engine as _;
    let region = aurora_i18n::tr!("common-aurora-demo");
    let html = include_str!("demo_media_links.html")
        .replace("{{REGION}}", &crate::slurl::encode(region))
        .replace("{{REGION_NAME}}", region);
    format!("data:text/html;base64,{}", base64::engine::general_purpose::STANDARD.encode(html))
}

/// AURORA_DEMO_MEDIA: a 4 × 2.25 m screen ahead-left of the start position whose
/// west face (towards the avatar) carries media. Returns the update, the
/// object id and the face index.
pub fn media_screen() -> (NetEvent, Uuid, u8) {
    media_screen_at(900, 135.5, 129.5)
}

/// AURORA_DEMO_NEARBY_MEDIA: the other screens, the same as
/// [`media_screen`]: one further north in the plaza's parcel, one outside
/// it (east of x = 192 m).
pub fn nearby_media_screens() -> [(NetEvent, Uuid, u8); 2] {
    [media_screen_at(901, 141.5, 137.5), media_screen_at(902, 196.0, 129.5)]
}

fn media_screen_at(n: u32, x: f32, y: f32) -> (NetEvent, Uuid, u8) {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    // the box face looking down -X
    let mesh = aurora_prim::generate_volume(&boxp, 1.0);
    let face = mesh
        .faces
        .iter()
        .enumerate()
        .max_by(|a, b| {
            let nx = |f: &aurora_prim::VolumeFace| -f.normals.iter().map(|n| n[0]).sum::<f32>() / f.normals.len().max(1) as f32;
            nx(a.1).partial_cmp(&nx(b.1)).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i as u8)
        .unwrap_or(4);
    let mut t = TextureEntry::default();
    for f in t.faces.iter_mut() {
        f.texture = BLANK_TEXTURE;
        f.color = [0.12, 0.12, 0.16, 1.0];
    }
    // media 1024 x 576 in a 1024² texture, aligned like the edit tools'
    // "Align" button: the face shows the bottom 56 % (GL rows) of the texture
    let f = &mut t.faces[face as usize];
    f.color = [1.0, 1.0, 1.0, 1.0];
    f.media_flags |= 1;
    f.scale_t = 576.0 / 1024.0;
    f.offset_t = -(1.0 - f.scale_t) * 0.5;
    let o = prim(
        n,
        Vec3::new(x, y, floor_at(x, y) + 1.9),
        Quat::IDENTITY,
        Vec3::new(0.1, 4.0, 2.25),
        boxp,
        Arc::new(t),
        ExtraParams::default(),
        "",
    );
    let id = o.full_id;
    (
        NetEvent::ObjectUpdates {
            handle: HANDLE,
            objects: vec![o],
        },
        id,
        face,
    )
}

/// AURORA_DEMO_PARCEL_MEDIA: placeholder texture of the parcel media (the
/// first alpha test panel's texture).
pub fn parcel_media_texture() -> Uuid {
    alpha_panels()[0].0
}

/// A pillar of the plaza loops the chime; another one is triggered once.
pub fn sound_events(chime: Uuid) -> Vec<NetEvent> {
    // first pillar of the plaza (prim id 101)
    let pillar = Uuid::from_u128(0xA0E0_0000_0000_0000_0000_0000_0000_0000 | 101u128);
    vec![
        NetEvent::AttachedSound {
            object: pillar,
            sound: chime,
            owner: u(100),
            gain: 0.6,
            flags: 1,
        },
        NetEvent::SoundTrigger {
            sound: chime,
            owner: u(100),
            object: u(102),
            parent: Uuid::nil(),
            handle: HANDLE,
            position: glam::Vec3::new(140.0, 130.0, 25.0),
            gain: 0.8,
        },
    ]
}

/// AURORA_DEMO_SOUND=wolf: Violet Wolf's hat loops the chime by an
/// AttachedSound packet alone, as a resident's worn music player does: the
/// hat's own update names no owner, the packet names the wolf (`wolf`), so
/// Block worn sounds on the wolf silences it (issue #6689).
pub fn wolf_sound_events(chime: Uuid, wolf: Uuid) -> Vec<NetEvent> {
    vec![NetEvent::AttachedSound {
        object: wolf_hat(),
        sound: chime,
        owner: wolf,
        gain: 0.6,
        flags: 1,
    }]
}

pub fn idle_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, RotKey};
    use glam::Quat;
    let k = |t: f32, q: Quat| RotKey { time: t, rotation: q };
    let joint = |name: &str, keys: Vec<RotKey>| JointMotion {
        joint_name: name.into(),
        priority: -1,
        rot_keys: keys,
        pos_keys: Vec::new(),
    };
    let down = 1.3f32;
    let breathe = |a: f32| Quat::from_rotation_y(a);
    aurora_assets::Animation {
        base_priority: 2,
        duration: 4.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 4.0,
        looping: true,
        ends_after: None,
        ease_in: 0.3,
        ease_out: 0.3,
        // relaxed, the upload window's default (hands at rest)
        hand_pose: 1,
        joints: vec![
            joint(
                "mShoulderLeft",
                vec![
                    k(0.0, Quat::from_rotation_x(-down)),
                    k(2.0, Quat::from_rotation_x(-down + 0.04)),
                    k(4.0, Quat::from_rotation_x(-down)),
                ],
            ),
            joint(
                "mShoulderRight",
                vec![
                    k(0.0, Quat::from_rotation_x(down)),
                    k(2.0, Quat::from_rotation_x(down - 0.04)),
                    k(4.0, Quat::from_rotation_x(down)),
                ],
            ),
            joint("mElbowLeft", vec![k(0.0, Quat::from_rotation_z(0.25))]),
            joint("mElbowRight", vec![k(0.0, Quat::from_rotation_z(-0.25))]),
            joint("mHipLeft", vec![k(0.0, Quat::IDENTITY)]),
            joint("mHipRight", vec![k(0.0, Quat::IDENTITY)]),
            joint("mKneeLeft", vec![k(0.0, Quat::IDENTITY)]),
            joint("mKneeRight", vec![k(0.0, Quat::IDENTITY)]),
            joint("mChest", vec![k(0.0, breathe(0.0)), k(2.0, breathe(-0.03)), k(4.0, breathe(0.0))]),
            joint(
                "mHead",
                vec![
                    k(0.0, Quat::from_rotation_z(0.0)),
                    k(2.0, Quat::from_rotation_z(0.08)),
                    k(4.0, Quat::from_rotation_z(0.0)),
                ],
            ),
        ],
    }
}

/// `AURORA_DEMO_TYPING=1`: we type in the nearby chat from our arrival on,
/// without a key (our typing animation and our plate's dots).
pub fn typing_scenario() -> bool {
    std::env::var_os("AURORA_DEMO_TYPING").is_some()
}

/// The typing animation (ANIM_AGENT_TYPE), a grid asset the demo has no
/// server for: the arms only, over the stand, forearms forward and the
/// wrists tapping, for our typing in the nearby chat and the crowd's.
pub fn typing_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, RotKey};
    let joint = |name: &str, keys: Vec<(f32, Quat)>| JointMotion {
        joint_name: name.into(),
        priority: -1,
        rot_keys: keys.into_iter().map(|(time, rotation)| RotKey { time, rotation }).collect(),
        pos_keys: Vec::new(),
    };
    // the upper arms hang (as the stand's), the elbows bend forward about
    // the same lateral axis: -Z for the left arm, +Z for the right
    let (down, bend) = (1.3f32, 1.45f32);
    // a wrist up every other quarter second, the two hands in turn
    let tap = |side: f32, phase: usize| {
        (0..=4usize)
            .map(|i| {
                (
                    i as f32 * 0.25,
                    Quat::from_rotation_z(if (i + phase).is_multiple_of(2) { 0.0 } else { side * 0.25 }),
                )
            })
            .collect::<Vec<_>>()
    };
    aurora_assets::Animation {
        base_priority: 3,
        duration: 1.0,
        emote_name: String::new(),
        loop_in: 0.0,
        loop_out: 1.0,
        looping: true,
        ends_after: None,
        ease_in: 0.3,
        ease_out: 0.3,
        hand_pose: 0,
        joints: vec![
            joint("mShoulderLeft", vec![(0.0, Quat::from_rotation_x(-down))]),
            joint("mShoulderRight", vec![(0.0, Quat::from_rotation_x(down))]),
            joint("mElbowLeft", vec![(0.0, Quat::from_rotation_z(-bend))]),
            joint("mElbowRight", vec![(0.0, Quat::from_rotation_z(bend))]),
            joint("mWristLeft", tap(1.0, 0)),
            joint("mWristRight", tap(-1.0, 1)),
        ],
    }
}

pub const IDLE_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0001);
/// AURORA_DEMO_ANIMATION_EXPLORER: a worn object's motion, stopped since.
pub const EXPLORER_WAVE_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0130);

pub const ANIMESH_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0100);
pub const ANIMESH_TEXTURE: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0101);

/// `ANIMESH_TEXTURE`'s texels: 32 by 32, white, its edge fading out.
pub fn animesh_texture() -> Vec<u8> {
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let alpha = if x < 4 || y < 4 || x > 27 || y > 27 {
                0
            } else if x < 6 || y < 6 || x > 25 || y > 25 {
                100
            } else {
                255
            };
            rgba.extend([255, 255, 255, alpha]);
        }
    }
    rgba
}
pub const ANIMESH_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0102);
pub const ANIMESH_UNRIGGED_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0103);
/// AURORA_DEMO_ANIMESH=points: a bar rigged to an attachment point alone,
/// which the animesh's animation turns (#1492).
pub const ANIMESH_POINT_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0104);
pub const ANIMESH_POINT: &str = "Groin";
/// The bar's prim, a child of the worn animesh 9203.
pub const ANIMESH_POINT_PRIM: u32 = 9207;
/// AURORA_DEMO_ANIMESH=points: a stem rigged between "Avatar Center" (on
/// the root) and mPelvis, which the animation moves by position: its root
/// end stays, its pelvis end follows, as a seat's flower stem (#1492).
pub const ANIMESH_STEM_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0105);
pub const ANIMESH_STEM_PRIM: u32 = 9208;

pub fn animesh_points() -> bool {
    std::env::var("AURORA_DEMO_ANIMESH").is_ok_and(|v| v == "points")
}

/// AURORA_DEMO_ANIMESH=far: the ground animesh's animation carries its
/// pelvis 8 m forward (drawn 3 m from its object, draw_limits.rs), and the
/// worn animesh sits 5 m from its attachment point (drawn at 3.5 m).
pub fn animesh_far() -> bool {
    std::env::var("AURORA_DEMO_ANIMESH").is_ok_and(|v| v == "far")
}

/// AURORA_DEMO_ANIMESH=far: the animation the ground animesh plays too.
pub const ANIMESH_FAR_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0106);

/// The worn animesh's offset from its point with AURORA_DEMO_ANIMESH=far.
pub const ANIMESH_FAR_WORN: Vec3 = Vec3::new(4.0, 3.0, 0.0);

/// AURORA_DEMO_ANIMESH=churn: the ground animesh changes its mesh asset every
/// `ANIMESH_CHURN_FRAMES` frames, as rigged meshes come and go on a grid.
pub fn animesh_churn() -> bool {
    std::env::var("AURORA_DEMO_ANIMESH").is_ok_and(|v| v == "churn")
}

pub const ANIMESH_CHURN_FRAMES: u64 = 240;

/// Mesh asset of the ground animesh after its `generation`-th change.
pub fn animesh_churn_mesh(generation: u32) -> Uuid {
    Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0001_0000_0000 | generation as u128)
}

/// The ground animesh updated with the mesh of `generation`.
pub fn animesh_churn_events(generation: u32) -> Vec<NetEvent> {
    let mut objects = animesh_objects(animesh_churn_mesh(generation));
    objects.retain(|o| o.local_id == 9200);
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// Root mesh, linked mesh driven by a child's signal, and a worn root mesh.
pub fn animesh_events() -> Vec<NetEvent> {
    let mut objects = animesh_objects(ANIMESH_MESH);
    if std::env::var("AURORA_DEMO_ANIMESH").is_ok_and(|v| matches!(v.as_str(), "alpha" | "alpha-cycle")) {
        make_animesh_invisible(&mut objects);
    }
    let mut events: Vec<_> = objects
        .iter()
        .filter(|o| o.volume.is_mesh())
        .map(|o| NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar: o.full_id,
            anims: if animesh_far() && o.local_id == 9200 {
                vec![(ANIMESH_ANIM, 1), (ANIMESH_FAR_ANIM, 2)]
            } else {
                vec![(ANIMESH_ANIM, 1)]
            },
        })
        .collect();
    // Signals deliberately arrive before their objects, as on a grid.
    events.push(NetEvent::ObjectUpdates { handle: HANDLE, objects });
    events
}

/// Enable after the normal zero-record path has loaded, then exercise
/// cleanup, the non-rigged filter and reactivation without a scene reload.
pub fn animesh_alpha_step(frame: u64) -> Option<Option<bool>> {
    if !std::env::var("AURORA_DEMO_ANIMESH").is_ok_and(|v| v == "alpha-cycle") {
        return None;
    }
    match frame {
        720 | 1440 => Some(Some(true)),
        960 => Some(None),
        1200 => Some(Some(false)),
        _ => None,
    }
}

/// Invisible unrigged mesh children on ground/worn animesh linksets, plus
/// a skinned zero-alpha neighbour for the independent rigged filter.
pub(crate) fn make_animesh_invisible(objects: &mut Vec<ObjectUpdate>) {
    if let Some(te) = objects
        .iter_mut()
        .find(|o| o.local_id == 9202)
        .and_then(|o| o.texture_entry.as_mut())
    {
        for face in &mut Arc::make_mut(te).faces {
            face.color[3] = 0.0;
        }
    }
    for (local, parent) in [(9205, 9200), (9206, 9203)] {
        let sculpt = SculptParams {
            texture: ANIMESH_UNRIGGED_MESH,
            sculpt_type: LL_SCULPT_TYPE_MESH,
        };
        let mut object = prim(
            local,
            Vec3::new(0.2, 0.0, 0.4),
            Quat::IDENTITY,
            Vec3::new(1.7, 0.8, 0.9),
            aurora_prim::VolumeParams {
                sculpt: Some(sculpt),
                ..Default::default()
            },
            te([0.0; 4], 0, false, 0.0),
            ExtraParams {
                sculpt: Some(sculpt),
                ..Default::default()
            },
            "",
        );
        object.parent_id = parent;
        objects.push(object);
    }
}

/// Objects of the animesh demo; the ground root mesh (9200) is `ground_mesh`.
pub(crate) fn animesh_objects(ground_mesh: Uuid) -> Vec<ObjectUpdate> {
    let ground = floor_at(134.0, 126.0) + 0.2;
    let mut objects = Vec::new();
    for (id, pos, parent, animated, is_mesh, color) in [
        (9200, Vec3::new(134.0, 126.0, ground), 0, true, true, [0.9, 0.45, 0.1, 1.0]),
        (9201, Vec3::new(134.0, 127.5, ground), 0, true, false, [0.0; 4]),
        (9202, Vec3::ZERO, 9201, false, true, [0.1, 0.85, 0.65, 1.0]),
        (9203, Vec3::new(0.15, 0.0, 0.2), 9001, true, true, [0.55, 0.35, 0.9, 1.0]),
        (ANIMESH_POINT_PRIM, Vec3::ZERO, 9203, false, true, [0.95, 0.3, 0.4, 1.0]),
        (ANIMESH_STEM_PRIM, Vec3::ZERO, 9203, false, true, [0.3, 0.9, 0.35, 1.0]),
        (
            9204,
            Vec3::new(134.5, 127.0, ground - 0.17),
            0,
            false,
            false,
            [0.7, 0.72, 0.75, 1.0],
        ),
    ] {
        let mut t = (*te(color, 0, false, 0.0)).clone();
        for f in &mut t.faces {
            f.texture = if is_mesh { ANIMESH_TEXTURE } else { BLANK_TEXTURE };
        }
        if matches!(id, ANIMESH_POINT_PRIM | ANIMESH_STEM_PRIM) && !animesh_points() {
            continue;
        }
        let mesh = SculptParams {
            texture: match id {
                9200 => ground_mesh,
                ANIMESH_POINT_PRIM => ANIMESH_POINT_MESH,
                ANIMESH_STEM_PRIM => ANIMESH_STEM_MESH,
                _ => ANIMESH_MESH,
            },
            sculpt_type: LL_SCULPT_TYPE_MESH,
        };
        let volume = aurora_prim::VolumeParams {
            sculpt: is_mesh.then_some(mesh),
            ..Default::default()
        };
        let mut o = prim(
            id,
            pos,
            Quat::IDENTITY,
            Vec3::splat(0.1),
            volume,
            Arc::new(t),
            ExtraParams {
                sculpt: is_mesh.then_some(mesh),
                extended_mesh_flags: animated.then_some(aurora_prim::extra::EXTENDED_MESH_ANIMATED),
                ..Default::default()
            },
            "",
        );
        o.parent_id = parent;
        if id == 9204 {
            o.scale = Vec3::new(7.0, 5.0, 0.02);
        }
        if parent == 9001 {
            o.state = 0x60;
            if animesh_far() {
                o.position = ANIMESH_FAR_WORN;
            }
        } // Right hand.
        objects.push(o);
    }
    objects
}

/// AURORA_DEMO_CLICKS=...,rigged: the rigged demo mesh worn on the chest of
/// the avatar `wearer` (ours), so every kind of rigged target is in the scene
/// with AURORA_DEMO_ANIMESH: an animesh on the ground (9200, 9202), one
/// worn by another avatar (9203), a rigged mesh worn by another avatar (the
/// crowd's) and this one.
pub const OWN_RIGGED: u32 = 9210;

pub fn own_rigged_events(wearer: u32) -> Vec<NetEvent> {
    let mesh = SculptParams {
        texture: ANIMESH_MESH,
        sculpt_type: LL_SCULPT_TYPE_MESH,
    };
    let mut t = (*te([0.95, 0.8, 0.3, 1.0], 0, false, 0.0)).clone();
    for f in &mut t.faces {
        f.texture = ANIMESH_TEXTURE;
    }
    let mut worn = prim(
        OWN_RIGGED,
        Vec3::ZERO,
        Quat::IDENTITY,
        Vec3::splat(0.1),
        aurora_prim::VolumeParams {
            sculpt: Some(mesh),
            ..Default::default()
        },
        Arc::new(t),
        ExtraParams {
            sculpt: Some(mesh),
            ..Default::default()
        },
        "",
    );
    worn.parent_id = wearer;
    worn.state = 0x10; // chest
    vec![NetEvent::ObjectUpdates {
        handle: HANDLE,
        objects: vec![worn],
    }]
}

/// AURORA_DEMO_RT_WALK=1: our avatar walks with what makes an avatar of the
/// grid heavy for the ray tracer, to see its traced shadow follow it
/// (app/double_click.rs `demo_rt_walk_steps`).
pub fn rt_walk() -> bool {
    std::env::var("AURORA_DEMO_RT_WALK").is_ok_and(|v| v.trim() == "1")
}

/// What `wearer` (our avatar) wears for AURORA_DEMO_RT_WALK: the rigged
/// demo mesh twice, on the chest and the pelvis (with AURORA_DEMO_ANIMESH
/// and AURORA_DEMO_ANIMESH_TRIS=315000, more triangles than the ray tracer
/// poses again in a frame besides the nearest skeleton's), and a hat, a
/// prim on the skull: from the camera behind the avatar it is nearer than
/// the body, and it moves as the body does.
pub fn rt_walk_events(wearer: u32) -> Vec<NetEvent> {
    let mesh = SculptParams {
        texture: ANIMESH_MESH,
        sculpt_type: LL_SCULPT_TYPE_MESH,
    };
    let mut objects = Vec::new();
    for (k, state) in [0x10u8, 0xA0].into_iter().enumerate() {
        let mut worn = prim(
            OWN_RIGGED + 1 + k as u32,
            Vec3::ZERO,
            Quat::IDENTITY,
            Vec3::splat(0.1),
            aurora_prim::VolumeParams {
                sculpt: Some(mesh),
                ..Default::default()
            },
            te([0.85, 0.85, 0.9, 1.0], 0, false, 0.0),
            ExtraParams {
                sculpt: Some(mesh),
                ..Default::default()
            },
            "",
        );
        worn.parent_id = wearer;
        // (chest, pelvis)
        worn.state = state;
        objects.push(worn);
    }
    let mut hat = prim(
        OWN_RIGGED + 3,
        Vec3::new(0.0, 0.0, 0.12),
        Quat::IDENTITY,
        Vec3::new(0.3, 0.3, 0.12),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0),
        te([0.75, 0.2, 0.25, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    hat.parent_id = wearer;
    // (skull)
    hat.state = 0x20;
    objects.push(hat);
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// Bakes of AURORA_DEMO_CLASSIC: a skin whose alpha is partly soft and cut
/// by holes (an alpha layer), and hair in strands that fade out.
pub const TEX_BAKE_SKIN: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0030);
pub const TEX_BAKE_HAIR: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0031);
/// Eyes of AURORA_DEMO_CLASSIC: a white sclera fading to a black pupil, so
/// the gaze reads in captures (the system iris is too soft to tell).
pub const TEX_BAKE_EYES: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0032);

/// Pixels of a classic avatar bake, RGBA8 at 128 × 128.
fn bake_texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    match *id {
        TEX_BAKE_SKIN => Some(classic_skin()),
        TEX_BAKE_HAIR => Some(classic_hair()),
        TEX_BAKE_EYES => Some(classic_eyes()),
        _ => None,
    }
}

/// Skin of the classic body: soft alpha in a band (blended, the body would
/// show what is behind it) and a row of holes (its alpha layer).
fn classic_skin() -> (Vec<u8>, u32, u32) {
    const N: u32 = 128;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (u, v) = (x as f32 / N as f32, y as f32 / N as f32);
            let band = if (0.40..0.60).contains(&v) {
                0.35 + 0.5 * (v - 0.5).abs() / 0.1
            } else {
                1.0
            };
            let (cx, cy) = ((x % 32) as f32 - 16.0, y as f32 - 100.0);
            let hole = cx * cx + cy * cy < 36.0;
            let a = if hole { 0.0 } else { band };
            let tone = 0.9 + 0.1 * (u * 40.0).sin() * (v * 40.0).sin();
            px.extend([(214.0 * tone) as u8, (168.0 * tone) as u8, (140.0 * tone) as u8, (a * 255.0) as u8]);
        }
    }
    (px, N, N)
}

/// Hair of the classic head: strands along v, opaque at their root and
/// fading to nothing.
fn classic_hair() -> (Vec<u8>, u32, u32) {
    const N: u32 = 128;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (u, v) = (x as f32 / N as f32, y as f32 / N as f32);
            let strand = 0.5 + 0.5 * (u * std::f32::consts::TAU * 24.0).sin();
            let a = (strand * 1.6 - 0.2).clamp(0.0, 1.0) * (1.15 - v).clamp(0.0, 1.0);
            let shade = 0.55 + 0.45 * strand;
            px.extend([(150.0 * shade) as u8, (96.0 * shade) as u8, (52.0 * shade) as u8, (a * 255.0) as u8]);
        }
    }
    (px, N, N)
}

/// Eyes of the classic head: a white sclera fading to a black pupil at the
/// texture's centre, which the eyeball's UVs put at the front of the eye.
fn classic_eyes() -> (Vec<u8>, u32, u32) {
    const N: u32 = 128;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    let c = (N as f32 - 1.0) * 0.5;
    for y in 0..N {
        for x in 0..N {
            let d = (((x as f32 - c) / (N as f32 * 0.5)).powi(2) + ((y as f32 - c) / (N as f32 * 0.5)).powi(2)).sqrt();
            let lvl = (((d - 0.30) / 0.30).clamp(0.0, 1.0) * 255.0) as u8;
            px.extend([lvl, lvl, lvl, 255]);
        }
    }
    (px, N, N)
}

#[cfg(test)]
mod classic_bake_tests {
    use super::*;

    #[test]
    fn the_classic_bakes_are_served_and_the_eyes_have_a_readable_pupil() {
        for id in [TEX_BAKE_SKIN, TEX_BAKE_HAIR, TEX_BAKE_EYES] {
            assert_eq!(local_texture(&id).expect("classic bake served").1, 128, "{id}");
        }
        let (rgba, w, _) = local_texture(&TEX_BAKE_EYES).expect("eye bake");
        let luma = |x: u32, y: u32| rgba[((y * w + x) * 4) as usize];
        // the eyeball's UVs face the texture's centre outwards: a black pupil
        // there, a white sclera at the edge
        assert!(luma(63, 63) < 16, "pupil not dark");
        assert!(luma(2, 2) > 240, "sclera not bright");
        assert!(
            local_texture(&Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0033)).is_none(),
            "an id outside the bake range"
        );
    }
}

/// AURORA_DEMO_CLASSIC: the two avatars of the plaza as classic avatars, the
/// system body with bakes whose alpha is not only 0 or 1 and two shapes far
/// from the default one: ours male with long hair at the back, the wolf
/// heavy with big hair and pigtails. Their bodies must be solid (never
/// see-through), cut by the holes of the alpha layer, each with its own
/// build; the hair shows its strands.
pub fn classic_events(shapes: &crate::scene::shape::ShapeParams) -> Vec<NetEvent> {
    use crate::scene::avatar::{BAKES, IMG_DEFAULT_AVATAR};
    let mut bakes = TextureEntry::default();
    for (slot, name, _) in BAKES {
        if let Some(f) = bakes.faces.get_mut(slot) {
            f.texture = match name {
                "head" | "upper" | "lower" => TEX_BAKE_SKIN,
                "hair" => TEX_BAKE_HAIR,
                // the system eyes' texture is blank: use a generated pupil
                "eyes" => TEX_BAKE_EYES,
                _ => IMG_DEFAULT_AVATAR,
            };
        }
    }
    let bakes = Arc::new(bakes);
    // (parameter, weight): male 80, body fat 637, belly 157, breasts 105,
    // hair volume 763, hair front / sides / back 133 to 135, pigtails 785
    let looks: [(Uuid, &[(i32, f32)]); 2] = [
        (DEMO_AGENT, &[(80, 1.0), (135, 0.8)]),
        (
            DEMO_LOUP,
            &[(637, 1.0), (157, 1.0), (105, 0.9), (763, 1.0), (133, 1.0), (134, 1.0), (785, 1.0)],
        ),
    ];
    looks
        .into_iter()
        .map(|(avatar_id, changed)| {
            NetEvent::Appearance(aurora_net::AvatarAppearance {
                avatar_id,
                texture_entry: Some(bakes.clone()),
                visual_params: shapes.values_with(changed),
                cof_version: 1,
                appearance_version: 1,
                hover_height: 0.0,
                attachments: Vec::new(),
            })
        })
        .collect()
}

/// Mesh worn in AURORA_DEMO_CLOUD=self: an asset the asset server does not
/// have (`MeshStreamer::insert_demo_unavailable`).
pub const CLOUD_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0110);

/// AURORA_DEMO_CLOUD=self (issue #121): the demo agent dressed like the
/// residents who stayed a cloud for the whole 60 s limit. Its appearance has
/// a head bake hidden by an alpha layer (IMG_INVISIBLE) with textured upper
/// and lower bakes, and it wears a mesh that cannot be downloaded next to a
/// plain hat. It must show a few seconds after its parts are there, without
/// its head and without the mesh.
pub fn cloud_self_events(shapes: &crate::scene::shape::ShapeParams) -> Vec<NetEvent> {
    use crate::scene::avatar::{BAKES, IMG_DEFAULT_AVATAR, IMG_INVISIBLE};
    let mut bakes = TextureEntry::default();
    for (slot, name, _) in BAKES {
        if let Some(f) = bakes.faces.get_mut(slot) {
            f.texture = match name {
                "head" => IMG_INVISIBLE,
                "upper" | "lower" => TEX_TILES,
                _ => IMG_DEFAULT_AVATAR,
            };
        }
    }
    let mesh = SculptParams {
        texture: CLOUD_MESH,
        sculpt_type: LL_SCULPT_TYPE_MESH,
    };
    let state = |point: u8| ((point & 0x0F) << 4) | ((point & 0xF0) >> 4);
    // chest: the mesh that never comes
    let mut worn_mesh = prim(
        9110,
        Vec3::new(0.12, 0.0, 0.0),
        Quat::IDENTITY,
        Vec3::splat(0.3),
        aurora_prim::VolumeParams {
            sculpt: Some(mesh),
            ..Default::default()
        },
        te([0.37, 0.92, 0.83, 1.0], 0, false, 0.0),
        ExtraParams {
            sculpt: Some(mesh),
            ..Default::default()
        },
        "",
    );
    worn_mesh.parent_id = 9000;
    worn_mesh.state = state(1);
    // skull: a hat, where the hidden head would be
    let mut hat = prim(
        9111,
        Vec3::new(0.0, 0.0, 0.1),
        Quat::IDENTITY,
        Vec3::new(0.26, 0.26, 0.2),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0),
        te([0.77, 0.71, 0.99, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    );
    hat.parent_id = 9000;
    hat.state = state(2);
    vec![
        NetEvent::ObjectUpdates {
            handle: HANDLE,
            objects: vec![worn_mesh, hat],
        },
        NetEvent::Appearance(aurora_net::AvatarAppearance {
            avatar_id: DEMO_AGENT,
            texture_entry: Some(Arc::new(bakes)),
            visual_params: shapes.values_with(&[]),
            cof_version: 1,
            appearance_version: 1,
            hover_height: 0.0,
            attachments: Vec::new(),
        }),
    ]
}

/// AURORA_DEMO_TEXTURES=<n>: texture stress test, `n` small cubes (9000 for
/// any value that is not a number, as many textures as a busy region), each
/// with its own texture. Returns the cube count.
/// AURORA_DEMO_HOVER=1: the cursor swept over the window from frame 300,
/// then left still, in turns of 240 frames (hover search and kept answers,
/// scene/hover.rs). The cursor position at `frame` in a window of `size`.
/// AURORA_DEMO_HOVER="x,y": the cursor left on that pixel instead (on an
/// avatar of the crowd, on the ground beside it).
pub fn hover_sweep(frame: u64, (w, h): (u32, u32)) -> Option<(f32, f32)> {
    static ON: std::sync::OnceLock<Option<Option<(f32, f32)>>> = std::sync::OnceLock::new();
    let fixed = (*ON.get_or_init(|| {
        let v = std::env::var("AURORA_DEMO_HOVER").ok()?;
        Some(
            v.split_once(',')
                .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))),
        )
    }))?;
    if frame < 300 {
        return None;
    }
    if fixed.is_some() {
        return fixed;
    }
    let f = frame - 300;
    // (the last position of a sweep is held while the cursor rests)
    let moving = f / 240 * 120 + (f % 240).min(119);
    let t = moving as f32 * 0.021;
    let x = 0.5 + 0.42 * (t * 1.3).sin();
    let y = 0.55 + 0.3 * (t * 0.9 + 1.0).sin();
    Some(((x * w as f32).floor(), (y * h as f32).floor()))
}

pub fn texture_stress_count() -> Option<u32> {
    let v = std::env::var("AURORA_DEMO_TEXTURES").ok()?;
    Some(v.trim().parse().unwrap_or(9000).min(20_000))
}

/// Texture of stress cube `i`.
pub fn stress_texture(i: u32) -> Uuid {
    Uuid::from_u128(0xDE40_7E57_0000_0000_0000_0000_0000_0000 | i as u128)
}

/// The stress cube index of a texture of `stress_texture`, if it is one.
pub fn stress_index(id: &Uuid) -> Option<u32> {
    let v = id.as_u128();
    (v >> 32 == 0xDE40_7E57_0000_0000_0000_0000).then_some(v as u32)
}

/// Level-0 sizes of the stress textures, cycled: the common square and
/// oblong powers of two, plus one size that is not a power of two.
const STRESS_SIZES: [(u32, u32); 8] = [(64, 64), (32, 32), (128, 64), (64, 128), (128, 128), (16, 16), (48, 48), (64, 32)];

/// Mip chain of stress texture `i` at a discard level (level 0 halved
/// `discard` times), down to 1×1: a 4 × 4 checker of a color proper to the
/// texture and its inverse, so a texture showing in the wrong place or at
/// the wrong level is visible.
pub fn stress_texture_mips(i: u32, discard: u32) -> Vec<(u32, u32, Vec<u8>)> {
    let (w, h) = STRESS_SIZES[i as usize % STRESS_SIZES.len()];
    let base = [(i * 97 % 256) as u8, (i * 57 % 256) as u8, (i * 31 % 256) as u8];
    let mut out = Vec::new();
    let mut level = discard;
    loop {
        let (lw, lh) = ((w >> level).max(1), (h >> level).max(1));
        let mut px = Vec::with_capacity((lw * lh * 4) as usize);
        for y in 0..lh {
            for x in 0..lw {
                let on = (x * 4 / lw + y * 4 / lh) % 2 == 0;
                let c = if on { base } else { base.map(|v| 255 - v) };
                px.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        out.push((lw, lh, px));
        if lw == 1 && lh == 1 {
            break;
        }
        level += 1;
    }
    out
}

/// The cubes of AURORA_DEMO_TEXTURES: a square field east of the plaza,
/// facing the start position, 0.5 m cubes every 0.8 m.
pub fn texture_stress_events(n: u32) -> Vec<NetEvent> {
    stress_cubes(n, |_| true, 0)
}

/// AURORA_DEMO_TP_AWAY=1: the arrival in a region out of reach at frame 760,
/// then back in the demo region at frame 960, before its simulator would
/// have closed it: the objects of the demo region are parked, then come
/// back as they were (world/parked.rs). The demo region's simulator still
/// sends its coarse locations at frame 800, as the grid's does while we are
/// its child (`kept` holds them from the departure): they wait with its
/// objects (issue #1000). The events of `frame`, if any.
pub fn away_teleport(frame: u64, world: &crate::world::World, kept: &mut Vec<(Uuid, Vec3)>) -> Option<Vec<NetEvent>> {
    let handle = match frame {
        760 => HANDLE + ((100 * 256u64) << 32),
        800 => {
            std::env::var_os("AURORA_DEMO_TP_AWAY")?;
            return Some(vec![NetEvent::CoarseLocations {
                handle: HANDLE,
                positions: std::mem::take(kept),
            }]);
        }
        960 => HANDLE,
        _ => return None,
    };
    std::env::var_os("AURORA_DEMO_TP_AWAY")?;
    if frame == 760 {
        *kept = world.coarse.get(&HANDLE).cloned().unwrap_or_default();
    }
    let (position, look_at) = (world.agent.position, world.agent.forward());
    Some(vec![
        NetEvent::TeleportFinished { handle, flying: false },
        NetEvent::MainRegionChanged { handle },
        NetEvent::AgentMovementComplete { handle, position, look_at },
    ])
}

/// AURORA_DEMO_TP_AWAY=snow (#3664): the same trip over lying snow. The
/// ground fills with snow at frame 300 in calm weather (the Weather window's
/// snow-fill button), and the arrivals go through the app as from the
/// network, which cleans the snow left behind.
pub fn away_snow() -> bool {
    std::env::var("AURORA_DEMO_TP_AWAY").is_ok_and(|v| v == "snow")
}

/// AURORA_DEMO_TEXTURES_CHURN=1: streaming churn on top of the stress test,
/// as in a busy region where objects come and go. The cubes of
/// `stress_churned` are removed at frame 300 (their textures are evicted a
/// few seconds later, which frees layers and compacts pages), then put back
/// at frame 700 with new textures (placeholders in the freed slots, then
/// low and full resolution).
pub fn texture_churn() -> bool {
    std::env::var_os("AURORA_DEMO_TEXTURES_CHURN").is_some()
}

pub fn stress_churned(i: u32) -> bool {
    i.is_multiple_of(3)
}

pub fn texture_churn_kill(n: u32) -> Vec<NetEvent> {
    vec![NetEvent::ObjectsKilled {
        handle: HANDLE,
        local_ids: (0..n).filter(|&i| stress_churned(i)).map(|i| 50_000 + i).collect(),
    }]
}

/// The removed cubes back, each with texture `n + i`.
pub fn texture_churn_respawn(n: u32) -> Vec<NetEvent> {
    stress_cubes(n, stress_churned, n)
}

fn stress_cubes(n: u32, keep: impl Fn(u32) -> bool, texture_offset: u32) -> Vec<NetEvent> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let side = (n as f32).sqrt().ceil().max(1.0) as u32;
    let mut objects = Vec::with_capacity(n as usize);
    for i in (0..n).filter(|&i| keep(i)) {
        let (x, y) = (
            146.0 + (i / side) as f32 * 0.8,
            126.0 + ((i % side) as f32 - side as f32 * 0.5) * 0.8,
        );
        let mut t = (*te([1.0; 4], 0, false, 0.0)).clone();
        for f in &mut t.faces {
            f.texture = stress_texture(texture_offset + i);
        }
        objects.push(prim(
            50_000 + i,
            Vec3::new(x, y, height(x, y) + 0.25),
            Quat::IDENTITY,
            Vec3::splat(0.5),
            boxp,
            Arc::new(t),
            ExtraParams::default(),
            "",
        ));
    }
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// AURORA_DEMO_CROWD=<n>: `n` extra avatars (40 for any value that is not a
/// number), as in a busy shop or club. Returns the avatar count.
pub fn crowd_count() -> Option<u32> {
    let v = std::env::var("AURORA_DEMO_CROWD").ok()?;
    Some(v.split(',').next().unwrap_or("").trim().parse().unwrap_or(40).min(CROWD_LIMIT))
}

// Keep the ground objects and HUD outside every dancer's attachment
// range. A shared local ID silently replaces a garment on arrival.
const CROWD_LIMIT: u32 = 400;
const CROWD_WORN_START: u32 = 2_000_000;
const CROWD_WORN_STRIDE: u32 = 512;
const BUSY_PROPS: u32 = CROWD_WORN_START + CROWD_LIMIT * CROWD_WORN_STRIDE;

/// AURORA_DEMO_CROWD=<n>,busy: the crowd with what a busy place adds to
/// the scene sync ([`crowd_busy_events`]).
pub fn crowd_busy() -> bool {
    std::env::var("AURORA_DEMO_CROWD").is_ok_and(|v| v.split(',').skip(1).any(|p| p.trim() == "busy"))
}

/// Prims of the HUD our avatar wears in the busy crowd (its root included).
pub const BUSY_HUD_PRIMS: u32 = 250;
/// Spinning objects on the ground of the busy crowd, each with a prim
/// linked below it.
pub const BUSY_SPINNERS: u32 = 60;

/// What our avatar wears for AURORA_DEMO_STROBE: a ponytail, a see-through veil
/// and a skirt of six panels, all of them flexible, so that they bend another way
/// in each pose; and a small lamp in its hand.
pub fn strobe_outfit() -> Vec<NetEvent> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut flexp = boxp;
    flexp.path.curve_type = aurora_prim::params::LL_PCODE_PATH_FLEXIBLE;
    let mut objects = Vec::new();
    // (the attachment points: 2 the skull, 10 the pelvis, 6 the right hand)
    let mut wear = |point: u8, place: (Vec3, Quat, Vec3), color: [f32; 4], volume, glow: bool, extra: ExtraParams| {
        let id = 88_000 + objects.len() as u32;
        let (at, turn, size) = place;
        let mut worn = prim(
            id,
            at,
            turn,
            size,
            volume,
            te(color, 0, glow, if glow { 0.3 } else { 0.0 }),
            extra,
            "",
        );
        worn.parent_id = 9000;
        worn.state = point.rotate_right(4);
        objects.push(worn);
    };
    let bends = || ExtraParams {
        flexible: Some(crate::build::edits::FLEX_DEFAULT),
        ..Default::default()
    };
    let hangs = Quat::from_rotation_y(-1.9);
    let tail = (Vec3::new(-0.3, 0.0, 0.05), hangs, Vec3::new(0.03, 0.1, 0.55));
    wear(2, tail, [0.25, 0.1, 0.05, 1.0], flexp, false, bends());
    let veil = (Vec3::new(-0.3, 0.12, 0.05), hangs, Vec3::new(0.02, 0.12, 0.6));
    wear(2, veil, [0.9, 0.5, 0.9, 0.45], flexp, false, bends());
    for panel in 0..6 {
        let out = Quat::from_rotation_z(panel as f32 * std::f32::consts::TAU / 6.0);
        let place = (
            out * Vec3::new(0.27, 0.0, -0.16),
            out * Quat::from_rotation_y(2.6),
            Vec3::new(0.01, 0.16, 0.45),
        );
        wear(10, place, [0.75, 0.1, 0.2, 1.0], flexp, false, bends());
    }
    let light = aurora_prim::extra::LightParams {
        color: [1.0, 0.75, 0.4, 0.8],
        radius: 3.0,
        cutoff: 0.0,
        falloff: 0.75,
    };
    let lamp = ExtraParams {
        light: Some(light),
        ..Default::default()
    };
    let hand = (Vec3::new(0.0, 0.0, -0.05), Quat::IDENTITY, Vec3::splat(0.07));
    wear(6, hand, [1.0, 0.8, 0.5, 1.0], boxp, true, lamp);
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// Its dance: it turns once while it crosses two metres of the plaza, its arms up
/// and down, a leg out, in four seconds.
pub fn strobe_dance() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey, RotKey};
    const SECONDS: f32 = 4.0;
    let mut a = idle_animation();
    a.duration = SECONDS;
    a.loop_out = SECONDS;
    let turns = |name: &str, keys: &[Quat]| JointMotion {
        joint_name: name.into(),
        priority: 5,
        rot_keys: keys
            .iter()
            .enumerate()
            .map(|(k, rotation)| RotKey {
                time: k as f32 * SECONDS / (keys.len() - 1) as f32,
                rotation: *rotation,
            })
            .collect(),
        pos_keys: Vec::new(),
    };
    let about = |axis: Vec3, angles: [f32; 5]| angles.map(|angle| Quat::from_axis_angle(axis, angle));
    let steps = [(-1.1, 0.0), (-0.55, 0.1), (0.0, 0.0), (0.55, 0.1), (1.1, 0.0)];
    let around: Vec<Quat> = (0..=8)
        .map(|k| Quat::from_rotation_z(k as f32 * std::f32::consts::FRAC_PI_4))
        .collect();
    a.joints = vec![
        JointMotion {
            pos_keys: (0..)
                .zip(steps)
                .map(|(k, (y, z))| PosKey {
                    time: k as f32 * SECONDS / 4.0,
                    position: Vec3::new(0.0, y, z),
                })
                .collect(),
            ..turns("mPelvis", &around)
        },
        turns("mShoulderLeft", &about(Vec3::X, [-1.2, 0.3, 1.0, 0.2, -1.2])),
        turns("mShoulderRight", &about(Vec3::X, [1.2, -0.3, -1.0, -0.2, 1.2])),
        turns("mElbowLeft", &about(Vec3::Z, [0.0, -0.8, -0.2, -1.0, 0.0])),
        turns("mElbowRight", &about(Vec3::Z, [0.0, 0.8, 0.2, 1.0, 0.0])),
        turns("mHipLeft", &about(Vec3::Y, [0.0, -0.9, 0.0, 0.4, 0.0])),
        turns("mHipRight", &about(Vec3::Y, [0.0, 0.3, 0.0, -0.9, 0.0])),
        turns("mKneeRight", &about(Vec3::Y, [0.0, 0.0, 0.0, 0.9, 0.0])),
        turns("mTorso", &about(Vec3::Y, [0.0, 0.2, -0.15, 0.2, 0.0])),
    ];
    a
}

/// What a busy place has besides worn prims and meshes, for `n` crowd
/// avatars: on each of them a flexible ribbon and a spinning ornament with
/// two prims linked below it (the ribbon left to the sync, the ornament
/// placed by the GPU from a mover, `AURORA_MOVING_ANCHORS`);
/// on our avatar a HUD of [`BUSY_HUD_PRIMS`] prims; and
/// [`BUSY_SPINNERS`] spinning objects on the ground.
pub fn crowd_busy_events(n: u32) -> Vec<NetEvent> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let mut flexp = boxp;
    flexp.path.curve_type = aurora_prim::params::LL_PCODE_PATH_FLEXIBLE;
    let worn_on = |o: &mut ObjectUpdate, avatar: u32, point: u8| {
        o.parent_id = avatar;
        o.state = ((point & 0x0F) << 4) | ((point & 0xF0) >> 4);
    };
    let mut objects = Vec::new();
    for k in 0..n {
        // (the crowd's avatars and the ids their attachments leave free)
        let avatar_id = 100_000 + k * 64;
        let mut ribbon = prim(
            avatar_id + 57,
            Vec3::new(-0.12, 0.0, 0.1),
            Quat::from_rotation_y(std::f32::consts::PI),
            Vec3::new(0.02, 0.06, 0.5),
            flexp,
            te([0.9, 0.3, 0.5, 1.0], 0, false, 0.0),
            ExtraParams {
                flexible: Some(crate::build::edits::FLEX_DEFAULT),
                ..Default::default()
            },
            "",
        );
        worn_on(&mut ribbon, avatar_id, 1);
        objects.push(ribbon);
        let mut ornament = prim(
            avatar_id + 58,
            Vec3::new(0.0, 0.0, 0.3),
            Quat::IDENTITY,
            Vec3::splat(0.06),
            boxp,
            te([1.0, 0.85, 0.2, 1.0], 2, false, 0.0),
            ExtraParams::default(),
            "",
        );
        ornament.angular_velocity = Vec3::Z * 1.5;
        worn_on(&mut ornament, avatar_id, 2);
        objects.push(ornament);
        for (c, side) in [(59, -1.0), (61, 1.0)] {
            let mut gem = prim(
                avatar_id + c,
                Vec3::new(0.08 * side, 0.0, 0.0),
                Quat::IDENTITY,
                Vec3::splat(0.03),
                boxp,
                te([0.3, 0.7, 1.0, 1.0], 2, false, 0.0),
                ExtraParams::default(),
                "",
            );
            gem.parent_id = avatar_id + 58;
            objects.push(gem);
        }
    }
    for i in 0..BUSY_SPINNERS {
        let (x, y) = (132.0 + (i % 12) as f32 * 2.2, 118.0 + (i / 12) as f32 * 2.2);
        let id = BUSY_PROPS + i * 2;
        let mut root = prim(
            id,
            Vec3::new(x, y, floor_at(x, y) + 0.6),
            Quat::IDENTITY,
            Vec3::splat(0.3),
            boxp,
            te([0.5, 0.9, 0.6, 1.0], 1, false, 0.0),
            ExtraParams::default(),
            "",
        );
        root.angular_velocity = Vec3::Z * (0.03 + 0.02 * (i % 5) as f32);
        objects.push(root);
        let mut arm = prim(
            id + 1,
            Vec3::new(0.4, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::new(0.5, 0.06, 0.06),
            boxp,
            te([0.9, 0.9, 0.9, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        );
        arm.parent_id = id;
        objects.push(arm);
    }
    // the HUD: a root and a panel of small tiles, bottom centre (point 36)
    let hud_id = BUSY_PROPS + 2 * BUSY_SPINNERS;
    for i in 0..BUSY_HUD_PRIMS {
        let mut tile = if i == 0 {
            let mut root = prim(
                hud_id,
                Vec3::new(0.0, 0.17, 0.02),
                Quat::IDENTITY,
                Vec3::new(0.004, 0.012, 0.012),
                boxp,
                te([0.75, 0.65, 1.0, 1.0], 0, true, 0.0),
                ExtraParams::default(),
                "",
            );
            worn_on(&mut root, 9000, 36);
            root
        } else {
            let (col, row) = (i % 25, i / 25);
            let mut tile = prim(
                hud_id + i,
                Vec3::new(0.0, -(col as f32) * 0.014, row as f32 * 0.014),
                Quat::IDENTITY,
                Vec3::new(0.004, 0.012, 0.012),
                boxp,
                te([0.3 + 0.028 * col as f32, 0.9 - 0.08 * row as f32, 0.8, 1.0], 0, true, 0.0),
                ExtraParams::default(),
                "",
            );
            tile.parent_id = hud_id;
            tile
        };
        tile.owner_id = DEMO_AGENT;
        objects.push(tile);
    }
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// AURORA_DEMO_ANIMESH_TRIS=<n>: triangles added to the demo's rigged mesh
/// (0 without the variable), in opaque faces of 45 000.
pub fn animesh_dense_triangles() -> usize {
    std::env::var("AURORA_DEMO_ANIMESH_TRIS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

/// AURORA_DEMO_CROWD=<n>,<worn>[,<triangles>]: the crowd of a club. Each
/// avatar dances and wears `worn` more rigged meshes (300 at most), one in
/// a hundred of them scripted, see-through and of `triangles` triangles
/// (20,000 unless given): what the hover search meets among dressed
/// avatars. Needs AURORA_DEMO_ANIMESH. Returns (worn, triangles).
pub fn crowd_worn() -> Option<(u32, u32)> {
    let v = std::env::var("AURORA_DEMO_CROWD").ok()?;
    let mut fields = v.split(',').skip(1).map(|f| f.trim().parse::<u32>().ok());
    let worn = fields.next()??.min(300);
    let triangles = fields.next().flatten().unwrap_or(20_000).clamp(12, 200_000);
    (worn > 0).then_some((worn, triangles))
}

pub const CROWD_DENSE_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0110);
pub const CROWD_DANCE_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0111);

/// The dance of AURORA_DEMO_CROWD=<n>,<worn>: the whole body sways half a
/// meter and turns, arms swinging, so everything worn moves at each frame.
pub fn crowd_dance_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey, RotKey};
    let mut a = idle_animation();
    a.duration = 2.0;
    a.loop_out = 2.0;
    let swing = |name: &str, axis: Vec3, angle: f32| JointMotion {
        joint_name: name.into(),
        priority: 4,
        rot_keys: [(0.0, -1.0), (1.0, 1.0), (2.0, -1.0)]
            .into_iter()
            .map(|(time, s)| RotKey {
                time,
                rotation: Quat::from_axis_angle(axis, s * angle),
            })
            .collect(),
        pos_keys: Vec::new(),
    };
    a.joints.retain(|j| j.joint_name != "mElbowLeft" && j.joint_name != "mElbowRight");
    a.joints.extend([
        swing("mTorso", Vec3::Z, 0.5),
        swing("mElbowLeft", Vec3::Z, 0.9),
        swing("mElbowRight", Vec3::Z, 0.9),
        JointMotion {
            joint_name: "mPelvis".into(),
            priority: 4,
            rot_keys: Vec::new(),
            pos_keys: [
                (0.0, -0.25, 0.0),
                (0.5, 0.0, 0.06),
                (1.0, 0.25, 0.0),
                (1.5, 0.0, -0.06),
                (2.0, -0.25, 0.0),
            ]
            .into_iter()
            .map(|(time, y, z)| PosKey {
                time,
                position: Vec3::new(0.0, y, z),
            })
            .collect(),
        },
    ]);
    a
}

/// AURORA_DEMO_MATERIAL_ARRIVALS=<seconds>: the crowd's worn prims and
/// meshes use a legacy material, and a material nobody uses arrives every
/// `seconds` (2 if not a number), as the materials of the avatars coming in
/// do in a busy place; `AURORA_MATERIAL_REBUILD=alt` compares the sync that
/// rebuilt every material user at each arrival (mat_changes.rs).
pub fn material_arrivals() -> Option<f32> {
    let v = std::env::var("AURORA_DEMO_MATERIAL_ARRIVALS").ok()?;
    Some(v.trim().parse::<f32>().ok().filter(|s| *s > 0.0).unwrap_or(2.0))
}

/// The `n`th material arriving with `material_arrivals`: used by nothing.
pub fn arriving_material(n: u32) -> (Uuid, crate::scene::legacy_mat::LegacyMaterial) {
    let (_, m) = legacy_materials().into_iter().next().expect("the demo has legacy materials");
    (Uuid::from_u128(0xDE40_3A70_0000_0000_0001_0000_0000_0000 | n as u128), m)
}

/// The material arriving now, when `material_arrivals`' period has passed
/// since the last one (the first after 5 s, once the crowd is built).
pub fn material_arrival_due() -> Option<(Uuid, crate::scene::legacy_mat::LegacyMaterial)> {
    static NEXT: std::sync::Mutex<Option<(std::time::Instant, u32)>> = std::sync::Mutex::new(None);
    let every = material_arrivals()?;
    let now = std::time::Instant::now();
    let mut next = NEXT.lock().ok()?;
    let (at, n) = next.get_or_insert((now + std::time::Duration::from_secs(5), 0));
    if now < *at {
        return None;
    }
    *at = now + std::time::Duration::from_secs_f32(every);
    *n += 1;
    Some(arriving_material(*n))
}

/// AURORA_DEMO_IMPOSTOR_FLIP=<seconds>: the avatar limit alternates between
/// its setting and one every `seconds` (2 if not a number), so that the
/// crowd's avatars go from impostor to drawn in full and back.
pub fn impostor_flip(limit: usize) -> usize {
    static START: std::sync::OnceLock<Option<(std::time::Instant, f32)>> = std::sync::OnceLock::new();
    let start = START.get_or_init(|| {
        let v = std::env::var("AURORA_DEMO_IMPOSTOR_FLIP").ok()?;
        Some((
            std::time::Instant::now(),
            v.trim().parse().ok().filter(|&s: &f32| s > 0.0).unwrap_or(2.0),
        ))
    });
    match start {
        Some((at, every)) if (at.elapsed().as_secs_f32() / every) as u64 % 2 == 1 => 1,
        _ => limit,
    }
}

/// A crowd prim's faces: with `material_arrivals`, a legacy material too.
fn crowd_te(color: [f32; 4], shiny: u8) -> Arc<TextureEntry> {
    let t = te(color, shiny, false, 0.0);
    if material_arrivals().is_none() {
        return t;
    }
    let mut t = (*t).clone();
    for f in &mut t.faces {
        f.material_id = MAT_NONE;
    }
    Arc::new(t)
}

/// The crowd: avatars on a grid north-east of the start, each playing the
/// demo idle animation and wearing eight attachment linksets (a root and six
/// child prims) on bones all over the body, so every worn prim follows its
/// animated bone each frame. With `rigged` (AURORA_DEMO_ANIMESH, whose mesh
/// and skin are installed), each also wears the rigged demo mesh.
/// The id of the `k`-th avatar of the crowd ("Foule<k> Resident").
pub const fn crowd_avatar(k: u32) -> Uuid {
    Uuid::from_u128(0xA0E0_C0D0_0000_0000_0000_0000_0000_0000 | k as u128)
}

pub fn crowd_events(n: u32, rigged: bool) -> Vec<NetEvent> {
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    // chest, skull, shoulders, hands, feet (attachment points 1-8)
    const POINTS: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    let mut objects = Vec::new();
    let mut anims = Vec::new();
    let club = crowd_worn().filter(|_| rigged);
    // One dense shirt per dancer. The usual quadruped meshes would
    // override the skeleton's rest positions. Keep the eight linksets.
    let shirts = club.is_some() && crowd_skin::mode().is_some();
    let crowd = std::env::var("AURORA_DEMO_CROWD").unwrap_or_default();
    let shirt_option = |name| shirts && crowd.split(',').skip(1).any(|s| s.trim() == name);
    let sheer = shirt_option("sheer");
    let panels = shirt_option("panels");
    for k in 0..n {
        let avatar_id = crowd_skin::local_id(k);
        let mut a = prim(
            avatar_id,
            crowd_skin::origin(k, n, shirts),
            Quat::from_rotation_z(k as f32 * 0.7),
            Vec3::new(0.45, 0.6, 1.9),
            boxp,
            te([1.0; 4], 0, false, 0.0),
            ExtraParams::default(),
            "",
        );
        a.pcode = LL_PCODE_LEGACY_AVATAR;
        a.full_id = crowd_avatar(k);
        a.name_values = format!("FirstName STRING RW SV Foule{k}\nLastName STRING RW SV Resident");
        anims.push(NetEvent::AvatarAnimations {
            avatar: a.full_id,
            anims: vec![(if club.is_some() { CROWD_DANCE_ANIM } else { IDLE_ANIM }, 1)],
            sources: Vec::new(),
        });
        objects.push(a);
        // the meshes of a dressed avatar: body, hair, clothes; some with a
        // script and see-through faces, which the hover search must test
        for i in 0..club.map_or(0, |c| if shirts { 1 } else { c.0 }) {
            let dense = i % 100 == 0;
            let mesh = SculptParams {
                texture: if dense { CROWD_DENSE_MESH } else { ANIMESH_MESH },
                sculpt_type: LL_SCULPT_TYPE_MESH,
            };
            let mut t = (*te([0.6, 0.7, 0.9, 1.0], 0, false, 0.0)).clone();
            for (face, f) in t.faces.iter_mut().enumerate() {
                f.texture = if dense && !shirts { ANIMESH_TEXTURE } else { BLANK_TEXTURE };
                if shirts {
                    let colors = [[0.08, 0.70, 0.75, 1.0], [0.98, 0.38, 0.15, 1.0], [0.65, 0.25, 0.85, 1.0]];
                    f.color = colors[k as usize % 3];
                    if panels {
                        // Alternate the light sleeve, heavy sleeve and
                        // torso so gaps occur even within a single draw.
                        f.color[3] = [0.97, 0.35, 0.68][(k as usize + face) % 3];
                    } else if sheer {
                        f.color[3] = 0.35;
                    }
                }
                if material_arrivals().is_some() {
                    f.material_id = MAT_NONE;
                }
            }
            let mut worn = prim(
                CROWD_WORN_START + k * CROWD_WORN_STRIDE + i,
                Vec3::ZERO,
                Quat::IDENTITY,
                Vec3::splat(if dense { 1.0 } else { 0.1 }),
                aurora_prim::VolumeParams {
                    sculpt: Some(mesh),
                    ..Default::default()
                },
                Arc::new(t),
                ExtraParams {
                    sculpt: Some(mesh),
                    ..Default::default()
                },
                "",
            );
            worn.parent_id = avatar_id;
            let point = POINTS[i as usize % POINTS.len()];
            worn.state = ((point & 0x0F) << 4) | ((point & 0xF0) >> 4);
            if dense {
                // (a touch script)
                worn.update_flags = 1 << 7;
            }
            objects.push(worn);
        }
        let hue = k as f32 / n.max(1) as f32;
        for (s, &point) in POINTS.iter().enumerate() {
            let root_id = avatar_id + 1 + s as u32 * 7;
            let color = [0.3 + 0.6 * hue, 0.8 - 0.5 * hue, 0.3 + 0.08 * s as f32, 1.0];
            let mut root = prim(
                root_id,
                Vec3::new(0.0, 0.0, 0.04),
                Quat::IDENTITY,
                Vec3::splat(0.08),
                sphere,
                crowd_te(color, 1),
                ExtraParams::default(),
                "",
            );
            root.parent_id = avatar_id;
            root.state = ((point & 0x0F) << 4) | ((point & 0xF0) >> 4);
            objects.push(root);
            for c in 0..6u32 {
                let angle = c as f32 * std::f32::consts::TAU / 6.0;
                let mut child = prim(
                    root_id + 1 + c,
                    Vec3::new(angle.cos() * 0.07, angle.sin() * 0.07, 0.0),
                    Quat::from_rotation_z(angle),
                    Vec3::new(0.05, 0.02, 0.02),
                    boxp,
                    crowd_te(color, 0),
                    ExtraParams::default(),
                    "",
                );
                child.parent_id = root_id;
                objects.push(child);
            }
        }
        if rigged && !shirts {
            let mesh = SculptParams {
                texture: ANIMESH_MESH,
                sculpt_type: LL_SCULPT_TYPE_MESH,
            };
            let mut t = (*te([0.85, 0.85, 0.9, 1.0], 0, false, 0.0)).clone();
            // the fur on the mesh's own face; the faces of
            // AURORA_DEMO_ANIMESH_TRIS stay opaque
            let fur = if animesh_dense_triangles() > 0 { 1 } else { t.faces.len() };
            for f in t.faces.iter_mut().take(fur) {
                f.texture = ANIMESH_TEXTURE;
            }
            let mut worn = prim(
                avatar_id + 60,
                Vec3::ZERO,
                Quat::IDENTITY,
                Vec3::splat(0.1),
                aurora_prim::VolumeParams {
                    sculpt: Some(mesh),
                    ..Default::default()
                },
                Arc::new(t),
                ExtraParams {
                    sculpt: Some(mesh),
                    ..Default::default()
                },
                "",
            );
            worn.parent_id = avatar_id;
            worn.state = 0x10; // chest
            objects.push(worn);
        }
    }
    let mut events = vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }];
    events.extend(anims);
    events
}

/// The most lights AURORA_DEMO_LIGHTS makes.
const DEMO_LIGHTS_MAX: u32 = 4096;

/// Where AURORA_DEMO_LIGHTS puts its lights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightsLayout {
    /// The crowd's place first (256 of them, 1.6 m apart), then a disc of
    /// 2 m spacing around it.
    #[default]
    Spread,
    /// All within a metre of one spot of the crowd's place: every one of
    /// them reaches every surface near it (the worst case).
    Stack,
    /// Lamps on both sides of parallel streets, one in eight a projector
    /// turned down.
    Street,
    /// All at one point, as lamps rezzed again and again in one place.
    Same,
    /// The same, each a few millimetres from the next: no two alike.
    Near,
    /// In front of a high wall, most of them too far from it to light it:
    /// what looking at each lamp costs where few of them give light.
    Wall,
    /// The bulbs of one chandelier: many small lamps in
    /// one place, as a builder makes them.
    Chandelier,
}

/// AURORA_DEMO_LIGHTS=<n>[,stack|,street|,same|,near|,wall|,chandelier]: `n`
/// small local lights (64 for any value that is not a number, 4096 at most),
/// over the crowd's place and around it, as the face lights avatars wear and
/// the lamps of a club, at one spot, along streets, before a wall or in a
/// chandelier ([`LightsLayout`]). The renderer takes those that reach the
/// view first (#1032).
pub fn lights_count() -> Option<(u32, LightsLayout)> {
    Some(lights_asked(&std::env::var("AURORA_DEMO_LIGHTS").ok()?))
}

fn lights_asked(v: &str) -> (u32, LightsLayout) {
    let mut parts = v.split(',').map(str::trim);
    let n = parts.next().and_then(|n| n.parse().ok()).unwrap_or(64).min(DEMO_LIGHTS_MAX);
    let layout = match parts.next() {
        Some("stack") => LightsLayout::Stack,
        Some("street") => LightsLayout::Street,
        Some("same") => LightsLayout::Same,
        Some("near") => LightsLayout::Near,
        Some("wall") => LightsLayout::Wall,
        Some("chandelier") => LightsLayout::Chandelier,
        _ => LightsLayout::Spread,
    };
    (n, layout)
}

/// Where light `k` of a [`LightsLayout::Spread`] stands.
fn spread_light_at(k: u32) -> (f32, f32) {
    if k < 256 {
        return (138.8 + (k % 10) as f32 * 1.6, 132.8 + (k / 10) as f32 * 1.6);
    }
    // a sunflower's seeds: 4 square metres each, whatever their number
    let j = (k - 256) as f32 + 0.5;
    let (r, a) = ((j * 4.0 / std::f32::consts::PI).sqrt(), j * 2.399_963_2);
    (146.0 + r * a.cos(), 152.0 + r * a.sin())
}

/// The lights of [`lights_count`]: small glowing spheres, each a light of
/// 3 m (4.5 m once extended as Firestorm's deferred lights are), the lamps
/// of the streets of 6 m (9 m) and 3 m up, each before a house front, the
/// bulbs of the chandelier of 5 m (7.5 m).
pub fn lights_events(n: u32, layout: LightsLayout) -> Vec<NetEvent> {
    let sphere = shape(LL_PCODE_PATH_CIRCLE, LL_PCODE_PROFILE_CIRCLE_HALF, 100, 0, 0);
    let objects = (0..n)
        .map(|k| {
            let hue = k as f32 * 0.37;
            let mut color = [
                0.6 + 0.4 * hue.sin(),
                0.6 + 0.4 * (hue + 2.1).sin(),
                0.6 + 0.4 * (hue + 4.2).sin(),
                1.0,
            ];
            let (mut up, mut radius, mut intensity, mut projector) = (1.9, 3.0, 0.6, false);
            let (x, y) = match layout {
                LightsLayout::Spread => spread_light_at(k),
                LightsLayout::Stack => {
                    // (dim: thousands of them add up at one spot)
                    intensity = 0.06;
                    let (r, a) = (((k as f32 + 0.5) / n as f32).sqrt(), k as f32 * 2.399_963_2);
                    up = 1.4 + (k % 11) as f32 * 0.1;
                    (146.0 + r * a.cos(), 143.0 + r * a.sin())
                }
                LightsLayout::Street => {
                    color = if projector_lamp(k) {
                        [1.0, 1.0, 1.0, 1.0]
                    } else {
                        [1.0, 0.78, 0.5, 1.0]
                    };
                    (up, radius, intensity, projector) = (3.0, 6.0, 1.0, projector_lamp(k));
                    street_at(k, 0.0)
                }
                LightsLayout::Same | LightsLayout::Near => {
                    intensity = 0.06;
                    if layout == LightsLayout::Same {
                        // (one lamp rezzed again and again: of one hue)
                        color = [1.0, 0.78, 0.5, 1.0];
                    }
                    // (a lattice of 16 x 16 x 16, 5 mm apart)
                    let step = if layout == LightsLayout::Near { 0.005 } else { 0.0 };
                    up += (k / 256) as f32 * step;
                    (146.0 + (k % 16) as f32 * step, 143.0 + (k / 16 % 16) as f32 * step)
                }
                LightsLayout::Wall => {
                    let at = wall_light_at(k, n);
                    (up, intensity) = (at.z, 1.0);
                    (at.x, at.y)
                }
                LightsLayout::Chandelier => {
                    // (warm, and dim: a hundred of them light the floor)
                    color = [1.0, 0.8, 0.55, 1.0];
                    (radius, intensity) = (5.0, 0.05);
                    let at = bulb_at(k, n);
                    up = at.z;
                    (CHANDELIER.x + at.x, CHANDELIER.y + at.y)
                }
            };
            // the wall and the chandelier are level, whatever the ground does
            let ground = match layout {
                LightsLayout::Wall | LightsLayout::Chandelier => floor_at(96.0, 84.0),
                _ => floor_at(x, y),
            };
            prim(
                300_000 + k,
                Vec3::new(x, y, ground + up),
                Quat::IDENTITY,
                Vec3::splat(if layout == LightsLayout::Street { 0.25 } else { 0.06 }),
                sphere,
                te(color, 0, true, 0.3),
                ExtraParams {
                    light: Some(LightParams {
                        color: [color[0], color[1], color[2], intensity],
                        radius,
                        cutoff: 0.0,
                        falloff: 0.75,
                    }),
                    light_image: projector.then_some(aurora_prim::extra::LightImageParams {
                        texture: TEX_PROJECTED,
                        params: Vec3::new(2.0, 0.0, 0.0),
                    }),
                    ..Default::default()
                },
                "",
            )
        })
        .chain((0..if layout == LightsLayout::Street { n } else { 0 }).map(street_front))
        .chain((layout == LightsLayout::Wall).then(wall_front))
        .chain(lights_floor())
        .collect();
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// The direction of the streets: the start view's.
const STREET: Vec3 = Vec3::new(0.894_427_2, 0.447_213_6, 0.0);

/// Where lamp `k` of the streets stands, or a point `back` metres behind it.
/// Eight streets 16 m apart, a lamp every 7 m on each side, the nearest to
/// (96, 84) first: the middle of a street.
fn street_at(k: u32, back: f32) -> (f32, f32) {
    let (street, side, along) = ((k / 2 + 4) % 8, k % 2, k / 16);
    let out = along.div_ceil(2) as f32 * if along % 2 == 0 { 7.0 } else { -7.0 };
    let across = (street as f32 - 4.0) * 16.0 + if side == 0 { -4.0 - back } else { 4.0 + back };
    let at = Vec3::new(96.0, 84.0, 0.0) + STREET * out + Vec3::Z.cross(STREET) * across;
    (at.x, at.y)
}

/// The house front behind lamp `k` of the streets, pale, so that its light
/// shows.
fn street_front(k: u32) -> ObjectUpdate {
    let (x, y) = street_at(k, 1.6);
    prim(
        310_000 + k,
        Vec3::new(x, y, floor_at(x, y) + 2.0),
        Quat::from_rotation_arc(Vec3::X, STREET),
        Vec3::new(6.0, 0.4, 5.0),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.8, 0.78, 0.74, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    )
}

/// Metres from (96, 84) to the wall of [`LightsLayout::Wall`], along the
/// start view's direction, and its width and height.
const WALL: (f32, f32, f32) = (22.0, 44.0, 14.0);

/// Where light `k` of `n` before the wall stands (z: over the ground there):
/// spread evenly over it, 4.6 to 5.6 m before it, out of reach (4.5 m), one
/// in sixteen of them 3 m before it.
fn wall_light_at(k: u32, n: u32) -> Vec3 {
    // (the golden ratio's steps: even at any number)
    let across = (k as f32 * 0.618_034).fract() - 0.5;
    let up = (k as f32 + 0.5) / n as f32;
    let before = if k % 16 == 7 { 3.0 } else { 4.6 + (k % 11) as f32 * 0.1 };
    Vec3::new(96.0, 84.0, 0.0) + STREET * (WALL.0 - before) + Vec3::Z.cross(STREET) * (across * WALL.1) + Vec3::Z * (up * WALL.2)
}

/// The wall itself, pale as the house fronts.
fn wall_front() -> ObjectUpdate {
    let at = Vec3::new(96.0, 84.0, floor_at(96.0, 84.0) + WALL.2 * 0.5) + STREET * (WALL.0 + 0.2);
    prim(
        310_000,
        at,
        Quat::from_rotation_arc(Vec3::X, STREET),
        Vec3::new(0.4, WALL.1, WALL.2),
        shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
        te([0.8, 0.78, 0.74, 1.0], 0, false, 0.0),
        ExtraParams::default(),
        "",
    )
}

/// Under the chandelier: 7 m ahead of (96, 84), along the start view.
const CHANDELIER: Vec2 = Vec2::new(102.26, 87.13);

/// Where bulb `k` of `n` hangs (from [`CHANDELIER`]; z: over the ground):
/// three rings, the widest and lowest with half of the bulbs, the next with
/// a third, the top one with the others.
fn bulb_at(k: u32, n: u32) -> Vec3 {
    let (low, middle) = (n.div_ceil(2), n.div_ceil(3));
    let (first, bulbs, r, up) = if k < low {
        (0, low, 1.2, 3.2)
    } else if k < low + middle {
        (low, middle, 0.8, 3.5)
    } else {
        (low + middle, n - low - middle, 0.4, 3.8)
    };
    let a = (k - first) as f32 / bulbs as f32 * std::f32::consts::TAU;
    Vec3::new(r * a.cos(), r * a.sin(), up)
}

/// AURORA_DEMO_LIGHTS_FLOOR=1: a floor in front of (147, 144) that shows
/// every light above it, four strips side by side: white metal from polished
/// to rough (AURORA_DEMO_PBR_METAL's), and Blinn-Phong at high shininess.
fn lights_floor() -> Vec<ObjectUpdate> {
    if std::env::var_os("AURORA_DEMO_LIGHTS_FLOOR").is_none() {
        return Vec::new();
    }
    lights_floor_strips()
}

fn lights_floor_strips() -> Vec<ObjectUpdate> {
    // one plane for the four, as steep as the hill they lie on, just over the
    // ground everywhere: level, their far ends were inside it
    const CENTRE: Vec2 = Vec2::new(148.0, 144.5);
    let across = Vec3::Z.cross(STREET);
    let ground = |along: f32, side: f32| {
        let at = CENTRE + STREET.truncate() * along + across.truncate() * side;
        floor_at(at.x, at.y)
    };
    let slope = Vec2::new(
        (ground(8.0, 0.0) - ground(-8.0, 0.0)) / 16.0,
        (ground(0.0, 6.0) - ground(0.0, -6.0)) / 12.0,
    );
    let points = (-32..=32).flat_map(|a| (-24..=24).map(move |s| (a as f32 * 0.25, s as f32 * 0.25)));
    let height = points
        .map(|(a, s)| ground(a, s) - slope.dot(Vec2::new(a, s)))
        .fold(f32::MIN, f32::max);
    let along = (STREET + Vec3::Z * slope.x).normalize();
    let up = (Vec3::Z - STREET * slope.x - across * slope.y).normalize();
    let turn = Quat::from_mat3(&glam::Mat3::from_cols(along, up.cross(along), up));
    let start = CENTRE.extend(height + 0.06);
    (0..4usize)
        .map(|k| {
            let metal = MAT_PBR_METAL.get(k);
            prim(
                320_000 + k as u32,
                start + turn * Vec3::Y * (k as f32 - 1.5) * 3.0,
                turn,
                Vec3::new(16.0, 3.0, 0.1),
                shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0),
                te([0.7, 0.7, 0.7, 1.0], if metal.is_some() { 0 } else { 3 }, false, 0.0),
                ExtraParams {
                    render_materials: metal.map_or_else(Default::default, |mat| (0..6).map(|f| (f, *mat)).collect()),
                    ..Default::default()
                },
                "",
            )
        })
        .collect()
}

/// Whether lamp `k` of the streets is a projector.
fn projector_lamp(k: u32) -> bool {
    k % 8 == 5
}

/// AURORA_DEMO_HAIR=<layers>[,<segments>[,<empty %>[,<period>]]]: the load
/// of the blended pass around avatars. Our avatar and each one of the crowd
/// (AURORA_DEMO_CROWD) wear `layers` nested rigged shells around the head
/// and the torso, as the stacked cards of mesh hair and layered clothes:
/// `segments` quads along each side of a shell (its triangle count), a
/// texture of strands `period` texels apart of which `empty` percent of the
/// texels are fully transparent. AURORA_DEMO_LASHES=1: our avatar also
/// wears a small red ball inside the head shell, blended, on the side the
/// camera sees (eyelashes behind a fringe). AURORA_DEMO_HAIR_CARDS=<n>
/// (with or without AURORA_DEMO_HAIR): our avatar also wears one rigged
/// mesh whose single face holds `n` strand cards hanging around the back of
/// the head, overlapping in a shuffled order, their strands fading softly
/// (#935: the triangles of one face, not drawn back to front).
/// AURORA_DEMO_HAIR_CARDS=<n>,long: they hang to the waist.
/// AURORA_DEMO_HAIR_CARDS=<n>,layered: the cards of a hair as it is made:
/// listed from the head outwards, the inner ones dark, the outer ones light,
/// strands mostly opaque with a short soft edge and nothing between them,
/// drawn in the Legacy Viewer's triangle order like a mesh asset (#935);
/// `<n>,layered,outer`: listed from the outside in instead.
/// AURORA_DEMO_SHEER=1 (with or without the others): our avatar also wears
/// a sheer white dress around the torso, its alpha wavering from texel to
/// texel between 0.25 and 0.75 (a knit), and under it a red layer (a body
/// add-on), attached first on the same point so that it is drawn after the
/// dress (#1300).
/// AURORA_DEMO_SOFT_MASK=1 (with or without the others): our avatar also
/// wears a rigged band around the hips, skin-toned, mapped onto the thin
/// strip of an atlas texture where the alpha fades from 0.1 to 0.95 and
/// back. The rest of the atlas is opaque or clear, so the texture counts as
/// a mask; worn and rigged, the band must still fade softly instead of being
/// cut (#1492).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HairDemo {
    pub layers: u32,
    pub segments: u32,
    pub empty: u32,
    pub period: u32,
    pub lashes: bool,
    pub cards: u32,
    pub layered: bool,
    pub outer_first: bool,
    /// Whether they hang to the waist.
    pub long: bool,
    pub sheer: bool,
    pub soft_mask: bool,
}

pub fn hair_demo() -> Option<HairDemo> {
    let cards_var = std::env::var("AURORA_DEMO_HAIR_CARDS").unwrap_or_default();
    let mut cards_args = cards_var.split(',').map(str::trim);
    let cards = cards_args.next().and_then(|v| v.parse::<u32>().ok()).map_or(0, |n| n.clamp(1, 400));
    let cards_args: Vec<&str> = cards_args.collect();
    let layered = cards > 0 && cards_args.contains(&"layered");
    let outer_first = layered && cards_args.contains(&"outer");
    let long = cards > 0 && cards_args.contains(&"long");
    let sheer = std::env::var("AURORA_DEMO_SHEER").is_ok_and(|v| v.trim() == "1") || sheer_skin().is_some();
    let soft_mask = std::env::var("AURORA_DEMO_SOFT_MASK").is_ok_and(|v| v.trim() == "1");
    let demo = match std::env::var("AURORA_DEMO_HAIR").ok() {
        Some(v) => hair_demo_from(&v),
        None if cards > 0 || sheer || soft_mask => HairDemo {
            layers: 0,
            ..hair_demo_from("")
        },
        None => return None,
    };
    Some(HairDemo {
        lashes: std::env::var("AURORA_DEMO_LASHES").is_ok_and(|v| v.trim() == "1"),
        cards,
        layered,
        outer_first,
        long,
        sheer,
        soft_mask,
        ..demo
    })
}

fn hair_demo_from(v: &str) -> HairDemo {
    let mut p = v.split(',').map(|s| s.trim().parse::<u32>().ok());
    let mut next = |default: u32| p.next().flatten().unwrap_or(default);
    HairDemo {
        layers: next(8).clamp(1, 32),
        // (a shell face keeps 16-bit indices: at most 181² vertices)
        segments: next(24).clamp(4, 180),
        // (above, the texture would count as a mask)
        empty: next(60).min(90),
        period: next(16).clamp(4, 256),
        lashes: false,
        cards: 0,
        layered: false,
        outer_first: false,
        long: false,
        sheer: false,
        soft_mask: false,
    }
}

/// Knit texture of the dress of AURORA_DEMO_SHEER.
pub const TEX_SHEER: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0023);

/// AURORA_DEMO_SHEER=skin, skin254 or skinsolid: the layer
/// alone, as the skin of a mesh body: skin-toned and opaque to the eye
/// (alpha 255, or 254). `skin` and `skin254` fade out at one end, which
/// makes the texture a blended one under 0.95 opaque on average;
/// `skinsolid` does not, and is drawn opaque: the one to compare with.
/// The alpha of the opaque part, and the rows that fade.
pub fn sheer_skin() -> Option<(u8, u32)> {
    match std::env::var("AURORA_DEMO_SHEER").ok()?.trim() {
        "skin" => Some((255, 40)),
        "skin254" => Some((254, 40)),
        "skinsolid" => Some((255, 0)),
        _ => None,
    }
}

/// The texture of [`sheer_skin`].
pub const TEX_SHEER_SKIN: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0025);

/// Mesh assets of AURORA_DEMO_SHEER: the dress, and the layer under it.
pub const SHEER_DRESS_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0002_0000_0300);
pub const SHEER_LAYER_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0002_0000_0301);

/// Atlas texture of AURORA_DEMO_SOFT_MASK.
pub const TEX_SOFT_MASK: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0024);

/// Mesh asset of AURORA_DEMO_SOFT_MASK: the band around the hips.
pub const SOFT_MASK_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0002_0000_0400);

/// Rows of [`TEX_SOFT_MASK`] whose alpha fades, the only see-through ones
/// that are not fully clear: few enough for `classify_alpha` to call the
/// texture a mask.
const SOFT_MASK_ROWS: std::ops::Range<u32> = 126..131;

/// Strand texture of the hair demo.
pub const TEX_HAIR: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0020);

/// Strand texture of the cards of AURORA_DEMO_HAIR_CARDS.
pub const TEX_HAIR_CARD: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0021);

/// Strand texture of `AURORA_DEMO_HAIR_CARDS=<n>,layered`.
pub const TEX_HAIR_CARD_LAYERED: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0022);

/// Mesh asset of AURORA_DEMO_HAIR_CARDS (one face of strand cards).
pub const HAIR_CARDS_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0002_0000_0200);

/// Mesh asset of the ball of AURORA_DEMO_LASHES.
pub const LASHES_MESH: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0002_0000_0100);

/// Mesh asset of one layer of the hair demo (a head shell and a torso shell).
pub fn hair_mesh(layer: u32) -> Uuid {
    Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0002_0000_0000 | layer as u128)
}

/// The shells worn by our avatar and by the `crowd` avatars of
/// [`crowd_events`]: one rigged mesh per layer, blended (the texture's alpha).
pub fn hair_events(demo: HairDemo, crowd: u32) -> Vec<NetEvent> {
    let mut objects = Vec::new();
    let avatars = std::iter::once(9000).chain((0..crowd).map(|k| 100_000 + k * 64));
    for (k, avatar_id) in avatars.enumerate() {
        for layer in 0..demo.layers {
            let mesh = SculptParams {
                texture: hair_mesh(layer),
                sculpt_type: LL_SCULPT_TYPE_MESH,
            };
            let shade = 0.55 + 0.45 * (layer as f32 / demo.layers as f32);
            let mut t = (*te([shade, 0.8 * shade, 0.6 * shade, 1.0], 0, false, 0.0)).clone();
            for f in &mut t.faces {
                f.texture = TEX_HAIR;
            }
            // the inner layer attached last (the greatest local id), so
            // that it is drawn first, as a hair made for the Legacy Viewer
            // (blend_order.rs)
            let mut worn = prim(
                200_000 + k as u32 * 64 + (demo.layers - 1 - layer),
                Vec3::ZERO,
                Quat::IDENTITY,
                Vec3::splat(0.1),
                aurora_prim::VolumeParams {
                    sculpt: Some(mesh),
                    ..Default::default()
                },
                Arc::new(t),
                ExtraParams {
                    sculpt: Some(mesh),
                    ..Default::default()
                },
                "",
            );
            worn.parent_id = avatar_id;
            worn.state = 0x10; // chest
            objects.push(worn);
        }
    }
    if demo.cards > 0 {
        let mesh = SculptParams {
            texture: HAIR_CARDS_MESH,
            sculpt_type: LL_SCULPT_TYPE_MESH,
        };
        let (tint, texture) = if demo.layered {
            ([1.0, 1.0, 1.0, 1.0], TEX_HAIR_CARD_LAYERED)
        } else {
            ([0.55, 0.42, 0.3, 1.0], TEX_HAIR_CARD)
        };
        let mut t = (*te(tint, 0, false, 0.0)).clone();
        for f in &mut t.faces {
            f.texture = texture;
        }
        let mut cards = prim(
            200_050,
            Vec3::ZERO,
            Quat::IDENTITY,
            Vec3::splat(0.1),
            aurora_prim::VolumeParams {
                sculpt: Some(mesh),
                ..Default::default()
            },
            Arc::new(t),
            ExtraParams {
                sculpt: Some(mesh),
                ..Default::default()
            },
            "",
        );
        cards.parent_id = 9000;
        cards.state = 0x10; // chest
        objects.push(cards);
    }
    if demo.lashes {
        let mesh = SculptParams {
            texture: LASHES_MESH,
            sculpt_type: LL_SCULPT_TYPE_MESH,
        };
        // blended by its color's alpha, nearly opaque
        let mut lashes = prim(
            200_040,
            Vec3::ZERO,
            Quat::IDENTITY,
            Vec3::splat(0.1),
            aurora_prim::VolumeParams {
                sculpt: Some(mesh),
                ..Default::default()
            },
            te([1.0, 0.1, 0.1, 0.95], 0, true, 0.0),
            ExtraParams {
                sculpt: Some(mesh),
                ..Default::default()
            },
            "",
        );
        lashes.parent_id = 9000;
        lashes.state = 0x10; // chest
        objects.push(lashes);
    }
    if demo.sheer {
        // the layer attached first (the smaller local id): drawn after the
        // dress, as a body add-on worn before the clothes over it
        // (`sheer_skin`: the layer alone, with the skin's texture)
        let worn = if sheer_skin().is_some() {
            vec![(200_060, SHEER_LAYER_MESH, [1.0, 1.0, 1.0, 1.0], Some(TEX_SHEER_SKIN))]
        } else {
            vec![
                (200_060, SHEER_LAYER_MESH, [0.85, 0.12, 0.15, 0.95], None),
                (200_061, SHEER_DRESS_MESH, [1.0, 1.0, 1.0, 1.0], Some(TEX_SHEER)),
            ]
        };
        for (local, mesh, color, texture) in worn {
            let mesh = SculptParams {
                texture: mesh,
                sculpt_type: LL_SCULPT_TYPE_MESH,
            };
            let mut t = (*te(color, 0, false, 0.0)).clone();
            if let Some(texture) = texture {
                for f in &mut t.faces {
                    f.texture = texture;
                }
            }
            let mut worn = prim(
                local,
                Vec3::ZERO,
                Quat::IDENTITY,
                Vec3::splat(0.1),
                aurora_prim::VolumeParams {
                    sculpt: Some(mesh),
                    ..Default::default()
                },
                Arc::new(t),
                ExtraParams {
                    sculpt: Some(mesh),
                    ..Default::default()
                },
                "",
            );
            worn.parent_id = 9000;
            worn.state = 0x10; // chest
            objects.push(worn);
        }
    }
    if demo.soft_mask {
        let mesh = SculptParams {
            texture: SOFT_MASK_MESH,
            sculpt_type: LL_SCULPT_TYPE_MESH,
        };
        // the whole band on the fading strip: its width once around the
        // hips (the mesh's u runs to 4), three rows of it in height
        let mut t = (*te([1.0, 1.0, 1.0, 1.0], 0, false, 0.0)).clone();
        for f in &mut t.faces {
            f.texture = TEX_SOFT_MASK;
            f.scale_s = 0.25;
            f.scale_t = 3.0 / 256.0;
        }
        let mut band = prim(
            200_070,
            Vec3::ZERO,
            Quat::IDENTITY,
            Vec3::splat(0.1),
            aurora_prim::VolumeParams {
                sculpt: Some(mesh),
                ..Default::default()
            },
            Arc::new(t),
            ExtraParams {
                sculpt: Some(mesh),
                ..Default::default()
            },
            "",
        );
        band.parent_id = 9000;
        band.state = 0x10; // chest
        objects.push(band);
    }
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// AURORA_DEMO_FEET=opaque|blend: our avatar and each one of the crowd
/// (AURORA_DEMO_CROWD) wear a shoe on each foot, a box on the foot's
/// attachment point, opaque or blended (its color's alpha 0.95, as the
/// many mesh bodies and shoes whose faces are blended though they look
/// opaque): what the contact shadows see of what touches the ground. Two
/// blocks also stand on the ground in front of the start position of
/// AURORA_DEMO_POS="129,134", left of the view: an opaque one and, further
/// left, a blended one; nearer, a hoof on the ground and a shoe hovering
/// 2 cm above it (the thick casters of issue 988).
pub fn feet_demo() -> Option<bool> {
    match std::env::var("AURORA_DEMO_FEET").ok()?.trim() {
        "blend" => Some(true),
        "opaque" => Some(false),
        _ => None,
    }
}

/// AURORA_DEMO_SUN=<azimuth>,<elevation> (degrees, azimuth 0 east, 90
/// north): the direction towards the sun for the lighting and the shadows,
/// the sky keeping its own. The demo camera looks east, so `0,10` puts a low
/// sun in front of it, the light that shows the contact shadows' outlines
/// under thick casters (issue 988).
pub fn sun_override() -> Option<Vec3> {
    static SUN: std::sync::OnceLock<Option<Vec3>> = std::sync::OnceLock::new();
    *SUN.get_or_init(|| match std::env::var("AURORA_DEMO_SUN").ok() {
        Some(v) => parse_sun(&v),
        None => fog::sun().or_else(light_pillars::sun).or_else(soft_shadows::sun),
    })
}

/// [`sun_override`], turned by `AURORA_DEMO_SUN_TURN=<degrees per second>`
/// about the vertical since the first frame: what the shadows do under a
/// day cycle (a four-hour day turns the sun by 0.025 degree a second).
pub fn sun_now() -> Option<Vec3> {
    static TURN: std::sync::OnceLock<(Option<f32>, std::time::Instant)> = std::sync::OnceLock::new();
    let (rate, start) = *TURN.get_or_init(|| {
        let rate = std::env::var("AURORA_DEMO_SUN_TURN").ok().and_then(|v| parse_sun_turn(&v));
        (rate, std::time::Instant::now())
    });
    let sun = sun_override()?;
    Some(rate.map_or(sun, |rate| sun_turned(sun, rate, start.elapsed().as_secs_f64())))
}

fn parse_sun_turn(v: &str) -> Option<f32> {
    v.trim().parse::<f32>().ok().filter(|rate| rate.is_finite() && *rate != 0.0)
}

/// `sun` after `seconds` at `rate` degrees a second about the vertical.
fn sun_turned(sun: Vec3, rate: f32, seconds: f64) -> Vec3 {
    let angle = (f64::from(rate) * seconds).to_radians();
    let (sin, cos) = (angle.sin() as f32, angle.cos() as f32);
    Vec3::new(sun.x * cos - sun.y * sin, sun.x * sin + sun.y * cos, sun.z)
}

fn parse_sun(v: &str) -> Option<Vec3> {
    let mut it = v.split(',').map(|s| s.trim().parse::<f32>().ok());
    let (azimuth, elevation) = (it.next()??.to_radians(), it.next()??.to_radians());
    Some(Vec3::new(
        elevation.cos() * azimuth.cos(),
        elevation.cos() * azimuth.sin(),
        elevation.sin(),
    ))
}

/// The shoes of [`feet_demo`] (`blend`: blended faces).
pub fn feet_events(blend: bool, crowd: u32) -> Vec<NetEvent> {
    let alpha = if blend { 0.95 } else { 1.0 };
    let mut objects = Vec::new();
    let avatars = std::iter::once(9000).chain((0..crowd).map(|k| 100_000 + k * 64));
    for (k, avatar_id) in avatars.enumerate() {
        // left foot, right foot
        for (side, point) in [7u8, 8].into_iter().enumerate() {
            let mut shoe = prim(
                210_000 + k as u32 * 4 + side as u32,
                Vec3::new(0.0, 0.04, -0.05),
                Quat::IDENTITY,
                Vec3::new(0.12, 0.26, 0.1),
                aurora_prim::VolumeParams::default(),
                te([0.25, 0.12, 0.35, alpha], 0, false, 0.0),
                ExtraParams::default(),
                "",
            );
            shoe.parent_id = avatar_id;
            shoe.state = point;
            objects.push(shoe);
        }
    }
    for (i, (x, y, a)) in [(130.6, 137.4, 1.0), (131.4, 138.8, 0.95)].into_iter().enumerate() {
        objects.push(prim(
            210_900 + i as u32,
            Vec3::new(x, y, floor_at(x, y) + 0.3),
            Quat::IDENTITY,
            Vec3::new(0.3, 0.3, 0.6),
            aurora_prim::VolumeParams::default(),
            te([0.25, 0.12, 0.35, a], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    // thick casters about a foot's size nearer the camera (issue 988): a
    // hoof standing on the ground and a shoe hovering 2 cm above it, blended
    // as the shoes are
    let hoof = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_CIRCLE, 100, 0, 0);
    let shoe = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    for (i, (x, y, lift, size, volume)) in [
        (130.2, 136.3, 0.0, Vec3::new(0.14, 0.14, 0.1), hoof),
        (130.3, 135.9, 0.02, Vec3::new(0.26, 0.12, 0.1), shoe),
    ]
    .into_iter()
    .enumerate()
    {
        objects.push(prim(
            210_902 + i as u32,
            Vec3::new(x, y, floor_at(x, y) + lift + size.z * 0.5),
            Quat::IDENTITY,
            size,
            volume,
            te([0.25, 0.12, 0.35, alpha], 0, false, 0.0),
            ExtraParams::default(),
            "",
        ));
    }
    vec![NetEvent::ObjectUpdates { handle: HANDLE, objects }]
}

/// Pixels of [`TEX_HAIR`] (RGBA8, 256×256): strands along t, `period`
/// texels apart, `empty` percent of each period fully transparent; the
/// strands thin out from the roots (top) to the tips.
fn hair_texture(empty: u32, period: u32) -> (Vec<u8>, u32, u32) {
    const N: u32 = 256;
    let period = period.clamp(1, N);
    let filled = (period as f32 * (1.0 - empty.min(100) as f32 / 100.0)).round() as u32;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        let fade = 1.0 - 0.6 * y as f32 / (N - 1) as f32;
        for x in 0..N {
            let (strand, at) = (x / period, x % period);
            let alpha = if at < filled {
                // soft on the strand's first and last texel
                let edge = if filled > 2 && (at == 0 || at + 1 == filled) { 0.5 } else { 1.0 };
                (230.0 * fade * edge) as u8
            } else {
                0
            };
            let tone = 0.75 + 0.25 * ((strand * 37 % 11) as f32 / 10.0);
            px.extend_from_slice(&[(214.0 * tone) as u8, (170.0 * tone) as u8, (110.0 * tone) as u8, alpha]);
        }
    }
    (px, N, N)
}

/// Pixels of [`TEX_HAIR_CARD`] (RGBA8, 256×256): eight strands across,
/// each 0.95 opaque in its middle and fading over many texels on both
/// sides (most of the texture is nearly transparent, never quite empty
/// near a strand), thinning from the roots (top) to the tips.
fn hair_card_texture() -> (Vec<u8>, u32, u32) {
    const N: u32 = 256;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        let fade = 1.0 - 0.75 * y as f32 / (N - 1) as f32;
        for x in 0..N {
            let d = (x % 32) as f32 - 15.5;
            let alpha = 0.95 * (-(d / 6.0) * (d / 6.0)).exp() * fade;
            let tone = 0.8 + 0.2 * (((x / 32) * 37 % 11) as f32 / 10.0);
            px.extend_from_slice(&[
                (200.0 * tone) as u8,
                (150.0 * tone) as u8,
                (100.0 * tone) as u8,
                (255.0 * alpha) as u8,
            ]);
        }
    }
    (px, N, N)
}

/// Pixels of [`TEX_HAIR_CARD_LAYERED`] (RGBA8, 256×256), as the strand
/// texture of a mesh hair: the left half dark blue strands (the inner cards,
/// so that one showing over an outer card stands out), the right half
/// near-white ones (the outer cards), 16 texels apart, each 88 %
/// opaque across most of its width with a soft edge of about three texels
/// and nothing between strands, thinning from the roots (top) to the tips.
fn hair_card_layered_texture() -> (Vec<u8>, u32, u32) {
    const N: u32 = 256;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        let fade = 1.0 - 0.5 * y as f32 / (N - 1) as f32;
        for x in 0..N {
            let d = ((x % 16) as f32 - 7.5).abs();
            let alpha = 0.88 * ((6.5 - d) / 3.0).clamp(0.0, 1.0) * fade;
            let tone = 0.85 + 0.15 * (((x / 16) * 37 % 11) as f32 / 10.0);
            let rgb = if x < N / 2 { [20.0, 30.0, 140.0] } else { [255.0, 250.0, 245.0] };
            px.extend_from_slice(&[
                (rgb[0] * tone) as u8,
                (rgb[1] * tone) as u8,
                (rgb[2] * tone) as u8,
                (255.0 * alpha) as u8,
            ]);
        }
    }
    (px, N, N)
}

/// Pixels of [`TEX_SHEER`] (RGBA8, 256×256): a white knit whose alpha
/// wavers between 0.25 and 0.75 from one 4-texel stitch to the next, so
/// that it crosses one half everywhere, even through the coarser mips.
fn sheer_texture() -> (Vec<u8>, u32, u32) {
    const N: u32 = 256;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let stitch = (x / 4).wrapping_mul(73_856_093) ^ (y / 4).wrapping_mul(19_349_663);
            let h = stitch.wrapping_mul(2_654_435_761) >> 24;
            let alpha = 0.25 + 0.5 * h as f32 / 255.0;
            px.extend_from_slice(&[245, 243, 240, (255.0 * alpha) as u8]);
        }
    }
    (px, N, N)
}

/// Pixels of [`TEX_SHEER_SKIN`] (RGBA8, 256×256): skin, its
/// alpha `opaque` but on the first `fade` rows, where it rises from 0.
fn sheer_skin_texture(opaque: u8, fade: u32) -> (Vec<u8>, u32, u32) {
    const N: u32 = 256;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        let alpha = if y < fade { (u32::from(opaque) * y / fade) as u8 } else { opaque };
        for _ in 0..N {
            px.extend_from_slice(&[224, 172, 140, alpha]);
        }
    }
    (px, N, N)
}

/// Pixels of [`TEX_SOFT_MASK`] (RGBA8, 256×256, no mips): skin above
/// [`SOFT_MASK_ROWS`], clear below, and on those rows the alpha going from
/// 0.1 to 0.95 and back across the width.
fn soft_mask_texture() -> (Vec<u8>, u32, u32) {
    const N: u32 = 256;
    const SKIN: [u8; 3] = [224, 172, 140];
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let alpha = if SOFT_MASK_ROWS.contains(&y) {
                let across = 1.0 - (2.0 * (x as f32 + 0.5) / N as f32 - 1.0).abs();
                0.1 + 0.85 * across
            } else if y < SOFT_MASK_ROWS.start {
                1.0
            } else {
                0.0
            };
            px.extend_from_slice(&[SKIN[0], SKIN[1], SKIN[2], (255.0 * alpha).round() as u8]);
        }
    }
    (px, N, N)
}

/// Fifty-second offline performance trial, with fifteen seconds of warm-up.
pub fn projector_bench_done() -> bool {
    static START: std::sync::OnceLock<Option<std::time::Instant>> = std::sync::OnceLock::new();
    START
        .get_or_init(|| {
            (std::env::var("AURORA_DEMO_PROJECTOR").as_deref() == Ok("cluster-bench")).then(|| {
                log::info!("projector benchmark begin");
                std::time::Instant::now()
            })
        })
        .is_some_and(|start| start.elapsed().as_secs() >= 50)
}

/// Fixed framing of the #1494 offline fixture, or a repeatable camera sweep.
pub fn projector_camera(frame: u64) -> Option<(Vec3, Vec3)> {
    // (AURORA_DEMO_FOG's camera and AURORA_DEMO_LIGHT_PILLARS's, placed the
    // same way)
    if let Some(view) = fog::camera_at(frame).or_else(light_pillars::camera) {
        return Some(view);
    }
    let mode = std::env::var("AURORA_DEMO_PROJECTOR").ok()?;
    if !mode.starts_with("cluster") {
        return None;
    }
    let floor = height(140.0, 130.0) + 0.35;
    let t = frame.saturating_sub(700) as f32;
    let angle = -2.35
        + if mode == "cluster-orbit" {
            t * 0.003
        } else if mode == "cluster-scan" {
            (t * 0.02).sin() * 0.7
        } else {
            0.0
        };
    let target = Vec3::new(135.0, 114.0, floor + 0.8);
    let eye = Vec3::new(135.0 + 8.0 * angle.cos(), 114.0 + 8.0 * angle.sin(), floor + 5.0);
    Some((eye, target))
}

/// The procedural texture `id` takes a mip chain (the others are the
/// 64-texel test panels, kept as they are).
pub fn local_texture_mips(id: &Uuid) -> bool {
    *id == TEX_HAIR
        || *id == TEX_HAIR_CARD
        || *id == TEX_HAIR_CARD_LAYERED
        || *id == TEX_SHEER
        || *id == TEX_SHEER_SKIN
        || *id == TEX_PROJECTED
        || *id == TEX_FOLIAGE
        || *id == hud::TEX_MASK_PANEL
        || plants::is_texture(id)
        || neon_room::is_normal_map(id)
        || light_texture::is_texture(id)
        || tree_lights::is_texture(id)
}

#[cfg(test)]
mod sun_tests {
    use super::*;

    #[test]
    fn demo_sun_is_east_at_azimuth_zero_and_rises_with_elevation() {
        let east = parse_sun("0, 10").expect("two angles");
        assert!(east.x > 0.98 && east.y.abs() < 1e-6 && (east.z - 10f32.to_radians().sin()).abs() < 1e-6);
        let north = parse_sun("90,0").expect("two angles");
        assert!(north.x.abs() < 1e-6 && (north.y - 1.0).abs() < 1e-6);
        assert!((parse_sun("200,35").expect("two angles").length() - 1.0).abs() < 1e-6);
        assert_eq!(parse_sun("10"), None);
        assert_eq!(parse_sun("east,10"), None);
        // a quarter turn about the vertical: what was east is north, as high
        let low = parse_sun("0,30").expect("two angles");
        let turned = sun_turned(low, 9.0, 10.0);
        assert!((turned - parse_sun("90,30").expect("two angles")).length() < 1e-6);
        // a four-hour day, a frame later: the turn the shadows follow
        let next = sun_turned(low, 0.025, 1.0 / 60.0);
        // (by the sine: an angle this small is lost in a cosine in f32)
        assert!((next.cross(low).length() - 0.025f32.to_radians() / 60.0 * 30f32.to_radians().cos()).abs() < 1e-7);
        assert_eq!(parse_sun_turn("0.025"), Some(0.025));
        assert_eq!(parse_sun_turn("0"), None);
        assert_eq!(parse_sun_turn("fast"), None);
    }

    #[test]
    fn alpha_planes_read_their_count_opacity_and_spacing() {
        assert_eq!(alpha_planes_spec(None), None);
        assert_eq!(alpha_planes_spec(Some("20")), Some((20, 0.3, 0.25)));
        assert_eq!(alpha_planes_spec(Some("6, 0.5")), Some((6, 0.5, 0.25)));
        // coplanar panes: no spacing
        assert_eq!(alpha_planes_spec(Some("2,0.5,0")), Some((2, 0.5, 0.0)));
        // not a number: the defaults; kept within 1 to 64 panes, never
        // fully transparent, at most 2 m apart
        assert_eq!(alpha_planes_spec(Some("on")), Some((8, 0.3, 0.25)));
        assert_eq!(alpha_planes_spec(Some("500,0,9")), Some((64, 0.02, 2.0)));
    }

    #[test]
    fn alpha_panes_alternate_whole_materials_and_keep_the_plain_default() {
        use PaneMaterial::{Legacy, Pbr, Plain};
        let color = [0.4, 0.6, 0.8, 0.3];
        for (mode, expected) in [
            (None, [Plain; 4]),
            (Some("other"), [Plain; 4]),
            (Some("legacy"), [Legacy; 4]),
            (Some("pbr"), [Pbr; 4]),
            (Some("mixed"), [Legacy, Pbr, Legacy, Pbr]),
        ] {
            for (i, kind) in expected.into_iter().enumerate() {
                let (entry, extra) = alpha_pane(pane_materials(mode), i as u32, color);
                let legacy = if kind == Legacy { MAT_ALPHA_LEGACY } else { Uuid::nil() };
                assert!(entry.faces.iter().all(|face| face.material_id == legacy && face.color == color));
                if kind == Pbr {
                    assert!(extra.render_materials.iter().copied().eq((0..6).map(|face| (face, MAT_ALPHA_PBR))));
                } else {
                    assert!(extra.render_materials.is_empty());
                }
            }
        }
    }

    #[test]
    fn the_pond_reads_its_opacity() {
        assert_eq!(pond_spec(None), None);
        assert_eq!(pond_spec(Some("on")), Some((0.3, false)));
        assert_eq!(pond_spec(Some("45%")), Some((0.45, false)));
        assert_eq!(pond_spec(Some("0")), Some((0.01, false)));
        assert_eq!(pond_spec(Some("nan")), Some((0.3, false)));
        assert_eq!(pond_spec(Some("70, Metal")), Some((0.7, true)));
        assert_eq!(pond_spec(Some("metal")), Some((0.3, false)));
    }

    #[test]
    fn the_glass_patch_reads_its_share_and_opacity() {
        assert_eq!(glass_patch_spec(None), None);
        assert_eq!(glass_patch_spec(Some("25")), Some((25.0, 0.5)));
        assert_eq!(glass_patch_spec(Some("5, 0.3")), Some((5.0, 0.3)));
        // not a number: the defaults; kept within 1 to 100 %, never fully
        // transparent
        assert_eq!(glass_patch_spec(Some("on")), Some((10.0, 0.5)));
        assert_eq!(glass_patch_spec(Some("500,0")), Some((100.0, 0.02)));
        assert_eq!(glass_patch_spec(Some("nan,inf")), Some((10.0, 0.5)));
    }
}

#[cfg(test)]
mod hair_tests {
    use super::*;
    use crate::scene::jobs::{AlphaKind, classify_alpha};

    #[test]
    fn hair_demo_reads_its_parameters() {
        let d = hair_demo_from("1");
        assert_eq!((d.layers, d.segments, d.empty, d.period), (1, 24, 60, 16));
        let d = hair_demo_from("on");
        assert_eq!((d.layers, d.segments, d.empty, d.period), (8, 24, 60, 16));
        let d = hair_demo_from("32, 96, 90, 128");
        assert_eq!((d.layers, d.segments, d.empty, d.period), (32, 96, 90, 128));
        // kept within what a shell face and a blended texture can be
        let d = hair_demo_from("500,1000,100,1");
        assert_eq!((d.layers, d.segments, d.empty, d.period), (32, 180, 90, 4));
    }

    /// Whatever the share of empty texels, the strands stay a blended
    /// texture (never a mask, never opaque), and the share is the one asked.
    #[test]
    fn hair_texture_is_blended_with_the_asked_share_of_empty_texels() {
        for (empty, period) in [(0, 16), (60, 16), (90, 16), (60, 128), (90, 256), (50, 4)] {
            let (px, w, h) = hair_texture(empty, period);
            assert_eq!(px.len(), (w * h * 4) as usize);
            assert_eq!(classify_alpha(&px), AlphaKind::Blend, "{empty} % empty, period {period}");
            let transparent = px.as_chunks::<4>().0.iter().filter(|p| p[3] == 0).count() as f32 / (w * h) as f32;
            assert!((transparent - empty as f32 / 100.0).abs() < 0.05, "{empty} % asked, {transparent}");
        }
    }

    /// The strands of `AURORA_DEMO_HAIR_CARDS=<n>,layered` are a blended
    /// texture, most of each strand at least half covered (drawn first,
    /// `RiggedBlendDepth::Split`) and a soft edge under it.
    #[test]
    fn layered_card_strands_are_blended_mostly_half_covered() {
        let (px, w, h) = hair_card_layered_texture();
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert_eq!(classify_alpha(&px), AlphaKind::Blend);
        // the top row: the roots, at full strength
        let row = &px[..(w * 4) as usize];
        let alphas: Vec<u8> = row.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        let half = alphas.iter().filter(|&&a| a >= 128).count();
        let soft = alphas.iter().filter(|&&a| a > 0 && a < 128).count();
        assert!(half > soft && soft > 0, "{half} half covered, {soft} soft");
        assert!(alphas.contains(&0));
    }

    /// The atlas of `AURORA_DEMO_SOFT_MASK` counts as a mask, so that the
    /// scenario shows the faces that must stay blended anyway; the strip the
    /// band shows fades on both sides of the 0.33 cut-off.
    #[test]
    fn the_soft_mask_atlas_is_a_mask_with_a_fading_strip() {
        let (px, w, h) = soft_mask_texture();
        assert_eq!(px.len(), (w * h * 4) as usize);
        assert_eq!(classify_alpha(&px), AlphaKind::Mask);
        let row = SOFT_MASK_ROWS.start as usize * (w * 4) as usize;
        let alphas: Vec<u8> = px[row..row + (w * 4) as usize].as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        let below = alphas.iter().filter(|&&a| (13..84).contains(&a)).count();
        let above = alphas.iter().filter(|&&a| (84..243).contains(&a)).count();
        assert!(below > 0 && above > below, "{below} under the cut-off, {above} over it");
    }

    #[test]
    fn every_avatar_wears_its_layers() {
        let demo = hair_demo_from("5");
        let events = hair_events(demo, 3);
        let [NetEvent::ObjectUpdates { objects, .. }] = events.as_slice() else {
            panic!("one update of objects");
        };
        // our avatar and three of the crowd, each parent of its five meshes
        assert_eq!(objects.len(), 4 * 5);
        for parent in [9000, 100_000, 100_064, 100_128] {
            assert_eq!(objects.iter().filter(|o| o.parent_id == parent).count(), 5);
        }
        assert!(objects.iter().all(|o| o.volume.is_mesh()));
        let ids: std::collections::HashSet<u32> = objects.iter().map(|o| o.local_id).collect();
        assert_eq!(ids.len(), objects.len());
        assert_eq!(lights_events(70, LightsLayout::Spread).len(), 1);
    }

    #[test]
    fn the_lights_asked_for_are_laid_out_as_asked() {
        assert_eq!(lights_asked("150"), (150, LightsLayout::Spread));
        assert_eq!(lights_asked("yes"), (64, LightsLayout::Spread));
        assert_eq!(lights_asked("9000, stack"), (4096, LightsLayout::Stack));
        for layout in [LightsLayout::Spread, LightsLayout::Stack, LightsLayout::Street] {
            let [NetEvent::ObjectUpdates { objects, .. }] = &lights_events(4096, layout)[..] else {
                panic!("one update");
            };
            let objects: Vec<_> = objects.iter().filter(|o| o.extra.light.is_some()).collect();
            let places: std::collections::HashSet<[u32; 3]> = objects.iter().map(|o| o.position.to_array().map(f32::to_bits)).collect();
            assert_eq!(places.len(), 4096, "{layout:?}: two lights at one place");
            if layout == LightsLayout::Spread {
                assert!(
                    objects
                        .iter()
                        .all(|o| (1.0..255.0).contains(&o.position.x) && (1.0..255.0).contains(&o.position.y))
                );
            }
            let projectors = objects.iter().filter(|o| o.extra.light_image.is_some()).count();
            assert_eq!(projectors, if layout == LightsLayout::Street { 512 } else { 0 });
        }
    }

    #[test]
    fn lights_stand_at_one_point_a_few_millimetres_apart_or_before_a_wall() {
        let places = |layout: LightsLayout| -> Vec<Vec3> {
            let [NetEvent::ObjectUpdates { objects, .. }] = &lights_events(4096, layout)[..] else {
                panic!("one update");
            };
            objects.iter().filter(|o| o.extra.light.is_some()).map(|o| o.position).collect()
        };
        assert_eq!(lights_asked("4096,same"), (4096, LightsLayout::Same));
        let same = places(LightsLayout::Same);
        assert_eq!(same.len(), 4096);
        assert!(same.iter().all(|p| *p == same[0]));

        assert_eq!(lights_asked("4096,near"), (4096, LightsLayout::Near));
        let near = places(LightsLayout::Near);
        let distinct: std::collections::HashSet<[u32; 3]> = near.iter().map(|p| p.to_array().map(f32::to_bits)).collect();
        assert_eq!(distinct.len(), 4096);
        // (13 cm from corner to corner, and the slope of the ground)
        assert!(near.iter().all(|p| p.distance(near[0]) < 0.25));

        // a light reaches 4.5 m: one in sixteen lights the wall
        assert_eq!(lights_asked("4096,wall"), (4096, LightsLayout::Wall));
        let wall = places(LightsLayout::Wall);
        let before = |p: &Vec3| WALL.0 - (*p - Vec3::new(96.0, 84.0, p.z)).dot(STREET);
        assert_eq!(wall.iter().filter(|p| before(p) < 4.5).count(), 256);
        assert!(wall.iter().all(|p| before(p) < 5.7));
    }

    #[test]
    fn the_bulbs_of_a_chandelier_hang_in_three_rings() {
        assert_eq!(lights_asked("100,chandelier"), (100, LightsLayout::Chandelier));
        for n in [1, 2, 7, 100] {
            let [NetEvent::ObjectUpdates { objects, .. }] = &lights_events(n, LightsLayout::Chandelier)[..] else {
                panic!("one update");
            };
            let bulbs: Vec<Vec3> = objects.iter().filter(|o| o.extra.light.is_some()).map(|o| o.position).collect();
            assert_eq!((bulbs.len(), objects.len()), (n as usize, n as usize));
            let places: std::collections::HashSet<[u32; 3]> = bulbs.iter().map(|p| p.to_array().map(f32::to_bits)).collect();
            assert_eq!(places.len(), bulbs.len());
            assert!(bulbs.iter().all(|p| p.truncate().distance(CHANDELIER) < 1.21));
        }
    }

    #[test]
    fn the_lights_floor_has_three_metals_and_a_blinn_phong_strip() {
        let strips = lights_floor_strips();
        let materials: Vec<Option<Uuid>> = strips.iter().map(|o| o.extra.render_materials.first().map(|m| m.1)).collect();
        assert_eq!(
            materials,
            [Some(MAT_PBR_METAL[0]), Some(MAT_PBR_METAL[1]), Some(MAT_PBR_METAL[2]), None]
        );
    }

    /// The strips lie over the ground from end to end, and under the lamps.
    #[test]
    fn the_lights_floor_is_over_the_ground_and_under_the_lamps() {
        let strips = lights_floor_strips();
        let over = |strip: &ObjectUpdate, p: Vec3| {
            let local = strip.rotation.inverse() * (p - strip.position);
            (local.x.abs() <= 8.0 && local.y.abs() <= 1.5).then_some(local.z - 0.05)
        };
        for strip in &strips {
            for along in -80..=80 {
                for side in -15..=15 {
                    let top = strip.position + strip.rotation * Vec3::new(along as f32 * 0.1, side as f32 * 0.1, 0.05);
                    let ground = floor_at(top.x, top.y);
                    assert!(top.z > ground && top.z < ground + 1.5, "{top}, the ground at {ground}");
                }
            }
        }
        let lamps = (0..150).map(|k| {
            let (x, y) = spread_light_at(k);
            Vec3::new(x, y, floor_at(x, y) + 1.9)
        });
        let above: Vec<f32> = lamps.filter_map(|p| strips.iter().find_map(|s| over(s, p))).collect();
        assert!(above.len() > 40 && above.iter().all(|&h| h > 0.3), "{above:?}");
    }
}

pub fn animesh_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, RotKey};
    let mut a = idle_animation();
    a.duration = 2.0;
    a.loop_out = 2.0;
    a.joints = ["mHead", "mTail1"]
        .into_iter()
        .map(|name| JointMotion {
            joint_name: name.into(),
            priority: 4,
            rot_keys: [(0.0, -0.65), (1.0, 0.65), (2.0, -0.65)]
                .into_iter()
                .map(|(time, angle)| RotKey {
                    time,
                    rotation: Quat::from_rotation_z(angle),
                })
                .collect(),
            pos_keys: Vec::new(),
        })
        .collect();
    if animesh_points() {
        a.joints.extend(point_animation().joints);
    }
    a
}

/// AURORA_DEMO_ANIMESH=points: the attachment point the bar is rigged to,
/// swung up and down, and the pelvis moved forward and down by position,
/// as a sit (#1492).
pub fn point_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey, RotKey};
    let mut a = idle_animation();
    a.duration = 2.0;
    a.loop_out = 2.0;
    a.joints = vec![JointMotion {
        joint_name: ANIMESH_POINT.into(),
        priority: 4,
        rot_keys: [(0.0, -0.9), (1.0, 0.9), (2.0, -0.9)]
            .into_iter()
            .map(|(time, angle)| RotKey {
                time,
                rotation: Quat::from_rotation_y(angle),
            })
            .collect(),
        pos_keys: Vec::new(),
    }];
    a.joints.push(JointMotion {
        joint_name: "mPelvis".into(),
        priority: 4,
        rot_keys: Vec::new(),
        pos_keys: [(0.0, Vec3::ZERO), (1.0, Vec3::new(0.3, 0.0, -0.2)), (2.0, Vec3::ZERO)]
            .into_iter()
            .map(|(time, position)| PosKey { time, position })
            .collect(),
    });
    a
}

/// AURORA_DEMO_ANIMESH=far: the pelvis held 8 m forward, as an animation
/// with a large root motion.
pub fn far_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey};
    let mut a = idle_animation();
    a.duration = 2.0;
    a.loop_out = 2.0;
    a.joints = vec![JointMotion {
        joint_name: "mPelvis".into(),
        priority: 4,
        rot_keys: Vec::new(),
        pos_keys: [0.0, 2.0]
            .into_iter()
            .map(|time| PosKey {
                time,
                position: Vec3::new(8.0, 0.0, 0.0),
            })
            .collect(),
    }];
    a
}

/// Offline seam test: different first/last poses, first key at 1/15 s.
pub fn loop_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey, RotKey};
    use glam::Quat;
    let mut anim = idle_animation();
    anim.duration = 1.0;
    anim.loop_out = 1.0;
    anim.ease_in = 0.6;
    anim.ease_out = 0.6;
    for joint in &mut anim.joints {
        joint.rot_keys.truncate(1);
    }
    for (name, axis, amplitude) in [
        ("mElbowLeft", Vec3::Z, 0.8),
        ("mElbowRight", Vec3::Z, -0.8),
        ("mHipLeft", Vec3::Y, 0.35),
        ("mHipRight", Vec3::Y, -0.35),
    ] {
        anim.joints.retain(|joint| joint.joint_name != name);
        anim.joints.push(JointMotion {
            joint_name: name.into(),
            priority: -1,
            rot_keys: [(1.0 / 15.0, 1.0), (0.5, -1.0), (1.0, -0.5)]
                .into_iter()
                .map(|(time, value)| RotKey {
                    time,
                    rotation: Quat::from_axis_angle(axis, value * amplitude),
                })
                .collect(),
            pos_keys: Vec::new(),
        });
    }
    anim.joints.push(JointMotion {
        joint_name: "mPelvis".into(),
        priority: -1,
        rot_keys: Vec::new(),
        pos_keys: [(1.0 / 15.0, 0.04), (0.5, 0.0), (1.0, -0.04)]
            .into_iter()
            .map(|(time, z)| PosKey {
                time,
                position: Vec3::Z * z,
            })
            .collect(),
    });
    anim
}

/// `AURORA_DEMO_PELVIS_CONSTRAINT`: the loop below, with a pelvis constraint
/// that carries the body out of sight for the last 4 s of every 8 s.
pub fn pelvis_constraint_animation() -> (aurora_assets::Animation, Vec<aurora_assets::anim::Constraint>) {
    let mut anim = loop_animation();
    anim.duration = 8.0;
    anim.loop_out = 8.0;
    let constraint = aurora_assets::anim::Constraint {
        chain_length: 0,
        constraint_type: 0,
        source_volume: "PELVIS".into(),
        source_offset: Vec3::new(0.0, 0.0, f32::MAX),
        target_volume: "PELVIS".into(),
        target_offset: Vec3::ZERO,
        target_dir: Vec3::ZERO,
        ease_in_start: 4.0,
        ease_in_stop: 163_840.0,
        ease_out_start: 163_840.0,
        ease_out_stop: 163_840.0,
    };
    (anim, vec![constraint])
}

pub const SYNC_LEADER_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0021);
pub const SYNC_DELAYED_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0022);

pub fn animation_sync_demo() -> bool {
    std::env::var("AURORA_DEMO_ANIM_LOOP").is_ok_and(|v| matches!(v.as_str(), "sync" | "sync-edit"))
}

pub fn animation_edit_demo() -> bool {
    std::env::var("AURORA_DEMO_ANIM_LOOP").is_ok_and(|v| v == "sync-edit")
}

pub fn animation_resync_demo() -> bool {
    std::env::var("AURORA_DEMO_ANIM_LOOP").is_ok_and(|v| v == "resync")
}

/// Sequence changes every 120 frames; a real stop/restart every 1200.
/// In sync mode the second avatar's asset is withheld until frame 300.
pub fn loop_animation_events(frame: u64) -> Vec<NetEvent> {
    let step = frame % 1200;
    if step != 1020 && !frame.is_multiple_of(120) {
        return Vec::new();
    }
    log::info!(
        "demo animation loop: frame {frame}, {}",
        if step == 960 { "stop" } else { "sequence" }
    );
    [DEMO_AGENT, Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0002)]
        .into_iter()
        .map(|avatar| NetEvent::AvatarAnimations {
            sources: Vec::new(),
            avatar,
            anims: if step == 960 {
                Vec::new()
            } else {
                let id = if animation_sync_demo() || animation_resync_demo() {
                    if avatar == DEMO_AGENT {
                        SYNC_LEADER_ANIM
                    } else {
                        SYNC_DELAYED_ANIM
                    }
                } else {
                    IDLE_ANIM
                };
                vec![(id, (frame / 120 + 1) as i32)]
            },
        })
        .collect()
}

/// Offline voice: the other avatar talks in bursts; our own outline follows
/// the transmitted microphone. AURORA_DEMO_VOICE exercises both tags without
/// microphone input: speaking / loud / listening / off / cycle (4 s / 3 s / 2 s).
/// `sweep` keeps the real microphone here and makes a plate of the name
/// plates scene go from a whisper to a shout (`demo::tags::voice`).
pub fn voice_levels(
    t: f64,
    me: Uuid,
    enabled: bool,
    talking: bool,
    mic_level: f32,
    mode: Option<&str>,
) -> std::collections::HashMap<Uuid, (f32, bool)> {
    let mut m = std::collections::HashMap::new();
    // Menu fixtures use the ordinary per-frame participant list. A one-shot
    // calls.voice_peers insertion would be replaced before the menu is drawn.
    if matches!(
        object_menu::mode(),
        Some("avatar-menu" | "attachment-menu" | "customize-avatar" | "customize-other-attachment")
    ) {
        m.insert(DEMO_NOVA, (0.0, false));
    }
    let t = t as f32;
    let mode = match mode {
        Some("cycle") => Some(if t.rem_euclid(9.0) < 4.0 {
            "speaking"
        } else if t.rem_euclid(9.0) < 7.0 {
            "listening"
        } else {
            "off"
        }),
        mode => mode,
    };
    let synthetic = matches!(mode, Some("speaking" | "loud" | "listening"));
    if mode == Some("off") || (!synthetic && !enabled) {
        return m;
    }
    let other = Uuid::from_u128(0xA0E0_A6E1_0000_0000_0000_0000_0000_0002);
    let burst = match mode {
        Some("speaking" | "loud") => true,
        Some("listening") => false,
        _ => t.rem_euclid(6.0) < 3.5,
    };
    let level = if mode == Some("loud") {
        // Reach red with a realistic WebRTC participant level, below clipping.
        0.60
    } else if burst {
        0.35 + 0.26 * (t * 2.3).sin().abs() * (0.6 + 0.4 * (t * 7.1).sin())
    } else {
        0.0
    };
    m.insert(other, (level, burst && level > 0.2));
    let mine = if synthetic {
        level
    } else if talking {
        participant_level(mic_level)
    } else {
        0.0
    };
    m.insert(me, (mine, mine > aurora_voice::SPEAKING_AUDIO_LEVEL));
    m
}

/// The microphone meter's level (the tuning scale of `MicCapture::level`:
/// 0.8 at full scale, 0.01 a decibel) on the participant scale our own
/// level has on the grid (`0.18 + 0.005 × dB` of a 16-bit RMS, about 0.63
/// at full scale, aurora_voice::transmit), both over the same 300 ms: the
/// demo's own tag then lights up, and turns red, at the same loudness.
fn participant_level(tuning: f32) -> f32 {
    if tuning <= 0.0 {
        return 0.0;
    }
    crate::ui::nameplate::level_at_dbfs((tuning - 0.8) * 100.0).max(0.0)
}

#[cfg(test)]
mod voice_tests {
    use super::*;

    #[test]
    fn own_demo_tag_respects_voice_and_transmission() {
        assert!(voice_levels(1.0, DEMO_AGENT, false, true, 0.6, None).is_empty());
        assert_eq!(voice_levels(1.0, DEMO_AGENT, true, false, 0.6, None)[&DEMO_AGENT], (0.0, false));
        let (level, speaking) = voice_levels(1.0, DEMO_AGENT, true, true, 0.6, None)[&DEMO_AGENT];
        assert!((level - participant_level(0.6)).abs() < 1e-6 && speaking, "{level}");
    }

    #[test]
    fn a_real_shout_on_the_microphone_turns_our_plate_red_and_normal_speech_does_not() {
        use crate::ui::nameplate::overdrive;
        // the meter at full scale is the participant level at full scale
        assert!((participant_level(0.8) - 0.6315).abs() < 1e-4);
        // the meter's levels (0.01 a dB, 0.8 at full scale) of a voice
        let at = |dbfs: f32| participant_level(0.8 + dbfs / 100.0);
        let speaking = |dbfs: f32| at(dbfs) > aurora_voice::SPEAKING_AUDIO_LEVEL;
        // silence and room noise: no voice; a whisper speaks
        assert_eq!(participant_level(0.0), 0.0);
        assert!(!speaking(-70.0) && speaking(-45.0));
        // normal speech, even raised: green
        for dbfs in [-30.0, -27.0, -24.0, -20.0] {
            assert_eq!(overdrive(at(dbfs)), 0.0, "{dbfs} dBFS");
        }
        // a shout turns red on the way, a hard shout fully
        assert!(overdrive(at(-15.0)) > 0.4, "{}", overdrive(at(-15.0)));
        assert_eq!(overdrive(at(-11.0)), 1.0);
    }

    #[test]
    fn scripted_voice_exercises_speaking_listening_and_disconnection_on_both_tags() {
        let speaking = voice_levels(1.0, DEMO_AGENT, false, false, 0.0, Some("cycle"));
        assert_eq!(speaking.len(), 2);
        assert!(speaking.values().all(|(_, speaking)| *speaking));
        let loud = voice_levels(1.0, DEMO_AGENT, false, false, 0.0, Some("loud"));
        assert_eq!(loud.len(), 2);
        assert!(loud.values().all(|(level, speaking)| *speaking && (0.58..0.632).contains(level)));
        let listening = voice_levels(5.0, DEMO_AGENT, false, false, 0.0, Some("cycle"));
        assert_eq!(listening.len(), 2);
        assert!(listening.values().all(|v| *v == (0.0, false)));
        assert!(voice_levels(8.0, DEMO_AGENT, true, true, 0.6, Some("cycle")).is_empty());
    }
}

// ---------------------------------------------------------------- alpha tests

/// Procedural demo textures (offline): alpha gradient, holes, bump normals.
pub const TEX_GRADIENT: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0001);
/// Opaque parcel placeholder isolated from the alpha-regression panels.
pub const ACTION_MEDIA_TEX: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0011);
pub const TEX_HOLES: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0002);
pub const TEX_BUMPS: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0003);
/// Floor tiles of AURORA_DEMO_PLANAR: 2 × 2 tiles with grout lines, the
/// top-left tile marked so the orientation shows.
pub const TEX_TILES: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0004);
/// Frames of AURORA_DEMO_TEXANIM: a 4 × 4 grid, one hue per frame (frame 0
/// top left, red, then along the rows), each cell framed in dark.
pub const TEX_FRAMES: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0005);
/// Parcel snapshot of AURORA_DEMO_PLACE: a night landscape (sky with an
/// aurora, hills, water), top row first.
pub const TEX_SNAPSHOT: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0006);
/// Image of the demo projectors (AURORA_DEMO_PROJECTOR): four colored
/// quarters, red at the top left, around a white disc.
pub const TEX_PROJECTED: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0007);
/// Packed occlusion-roughness-metal map of AURORA_DEMO_PBR_METAL: occlusion
/// (red) 0 but for a centred disc, roughness 0.1, metallic 1.
pub const TEX_ORM_DISC: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0008);
/// Foliage of AURORA_DEMO_FOLIAGE (256 × 256, alpha a mask): thin blades
/// and small leaves, about a sixth of the texels drawn.
pub const TEX_FOLIAGE: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0009);
/// Chain of the demo leash (AURORA_DEMO_PARTICLES=leash): a horizontal band
/// of two links, transparent above and below, as leash textures are drawn.
const TEX_LEASH_CHAIN: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_000A);

/// Two metal links along x, 12 texels thick in the middle rows. A ribbon
/// lays u along its segment: turned 90° it draws a crossbar per link.
fn leash_chain_texture() -> (Vec<u8>, u32, u32) {
    const N: u32 = 64;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let across = (y as f32 + 0.5 - N as f32 * 0.5).abs() / 6.0;
            // a darker joint where two links meet
            let joint = (x % 32) < 3;
            let shade = if joint { 110 } else { (235.0 - across * 90.0) as u8 };
            let a = if across < 1.0 { 255 } else { 0 };
            px.extend_from_slice(&[shade, shade, shade.saturating_add(12), a]);
        }
    }
    (px, N, N)
}

#[cfg(test)]
mod foliage_tests {
    use super::*;
    use crate::scene::jobs::{AlphaKind, classify_alpha};
    use aurora_render::{MASK_CUTOFF, alpha_coverage, build_mips, preserve_alpha_coverage};

    #[test]
    fn the_demo_foliage_is_a_mask_that_keeps_its_coverage() {
        let (px, w, h) = foliage_texture();
        assert_eq!(classify_alpha(&px), AlphaKind::Mask);
        let plain = build_mips(w, h, px, 16);
        let mut kept = plain.clone();
        preserve_alpha_coverage(&mut kept, MASK_CUTOFF);
        let target = alpha_coverage(&plain[0].2, MASK_CUTOFF);
        let row = |m: &[(u32, u32, Vec<u8>)]| {
            m.iter()
                .map(|(_, _, d)| format!("{:.3}", alpha_coverage(d, MASK_CUTOFF)))
                .collect::<Vec<_>>()
                .join(" ")
        };
        eprintln!("foliage coverage per level, plain: {}", row(&plain));
        eprintln!("foliage coverage per level, kept:  {}", row(&kept));
        // plain mips lose it a few levels down; kept ones hold it to 8 × 8
        // (within what the alpha values of a level allow: 2-texel blades are
        // 128 or 255 one level down)
        assert!(alpha_coverage(&plain[4].2, MASK_CUTOFF) < target * 0.5);
        for (w, _, d) in kept.iter().take_while(|(w, _, _)| *w >= 8) {
            assert!(
                (alpha_coverage(d, MASK_CUTOFF) - target).abs() < 0.08,
                "{w}: {}",
                alpha_coverage(d, MASK_CUTOFF)
            );
        }
    }
}

/// Blades of grass and small leaves on a transparent ground: the thin cut
/// out shapes that thin out with the distance when their mips are averaged.
fn foliage_texture() -> (Vec<u8>, u32, u32) {
    const N: u32 = 256;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32, y as f32);
            // blades: 2 texels wide, leaning, one every 12 texels
            let lean = fx + fy * 0.18;
            let blade = (lean % 12.0) < 2.0 && fy > (x * 37 % 97) as f32 * 0.6;
            // leaves: small ellipses on a 24-texel grid, shifted every row
            let (cx, cy) = ((fx + (y / 24 % 2) as f32 * 12.0) % 24.0 - 12.0, fy % 24.0 - 12.0);
            let leaf = (cx / 5.0).powi(2) + (cy / 2.5).powi(2) < 1.0;
            let on = blade || leaf;
            let g = 120 + ((x * 7 + y * 3) % 60) as u8;
            px.extend_from_slice(&[40, g, 52, if on { 255 } else { 0 }]);
        }
    }
    (px, N, N)
}
const MAT_NONE: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0001);
pub(crate) const MAT_MASK: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0002);
const MAT_EMISSIVE: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0003);
const MAT_BUMPY: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0004);
const MAT_BLEND: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0005);
const MAT_ALPHA_LEGACY: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_A0B1);
const MAT_ALPHA_PBR: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_A0B2);
/// Mask with a cutoff of 0 (AURORA_DEMO_MASK_ZERO): every texel drawn.
const MAT_MASK_ZERO: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0006);
const MAT_MASK_255: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0007);
/// Glossy plate of AURORA_DEMO_SHIMMER: the bumps repeated many times.
const MAT_SHIMMER: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0020);
pub(crate) const TEX_PICK_ZERO: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0012);
const TEX_PICK_FAINT: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0013);
const TEX_PICK_HALF: Uuid = Uuid::from_u128(0xDE40_7E10_0000_0000_0000_0000_0000_0014);

/// Size of a test panel; AURORA_DEMO_BUMP=tall or wide stretches the
/// normal-mapped one 4:1, its texture four times denser across or along
/// it (the tangent frame of `perturb_normal`, AURORA_TANGENTS).
fn panel_scale(k: usize, label: &str) -> Vec3 {
    let bumpy = k == 5 && label == aurora_i18n::tr!("demo-normal-specular");
    match std::env::var("AURORA_DEMO_BUMP").as_deref() {
        Ok("tall") if bumpy => Vec3::new(0.06, 0.45, 1.8),
        Ok("wide") if bumpy => Vec3::new(0.06, 1.8, 0.45),
        _ => Vec3::new(0.06, 1.8, 1.8),
    }
}

/// Face alpha of the alpha-mode test panels: AURORA_DEMO_PANEL_ALPHA=<0..1>
/// (0.98 is the build floater's 2 % transparency, #4517); opaque without it
/// or with a value that does not parse.
fn panel_alpha(spec: Option<&str>) -> f32 {
    spec.and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|a| a.is_finite())
        .map_or(1.0, |a| a.clamp(0.0, 1.0))
}

#[cfg(test)]
mod panel_alpha_tests {
    use super::panel_alpha;

    #[test]
    fn the_panel_alpha_is_opaque_unless_a_valid_value_is_given() {
        assert_eq!(panel_alpha(None), 1.0);
        assert_eq!(panel_alpha(Some("0.98")), 0.98);
        assert_eq!(panel_alpha(Some(" 0.5 ")), 0.5);
        assert_eq!(panel_alpha(Some("2")), 1.0);
        assert_eq!(panel_alpha(Some("-1")), 0.0);
        assert_eq!(panel_alpha(Some("NaN")), 1.0);
        assert_eq!(panel_alpha(Some("half")), 1.0);
    }
}

/// (texture, legacy material, hover text) of the test panels;
/// AURORA_DEMO_MASK_ZERO=1 gives the holed one a Mask material with a
/// cutoff of 0, drawn whole like the Legacy Viewer.
fn alpha_panels() -> [(Uuid, Option<Uuid>, &'static str); 6] {
    let holes = if std::env::var_os("AURORA_DEMO_MASK_ZERO").is_some() {
        (TEX_HOLES, Some(MAT_MASK_ZERO), aurora_i18n::tr!("demo-mask-zero-cutoff"))
    } else {
        (TEX_HOLES, None, aurora_i18n::tr!("demo-auto-mask"))
    };
    [
        (TEX_GRADIENT, None, aurora_i18n::tr!("demo-auto-blend")),
        (TEX_GRADIENT, Some(MAT_NONE), aurora_i18n::tr!("demo-alpha-mode-none")),
        (TEX_GRADIENT, Some(MAT_MASK), aurora_i18n::tr!("demo-mask-50-cutoff")),
        (TEX_GRADIENT, Some(MAT_EMISSIVE), aurora_i18n::tr!("common-emissive-mask")),
        holes,
        (BLANK_TEXTURE, Some(MAT_BUMPY), aurora_i18n::tr!("demo-normal-specular")),
    ]
}

/// Pixels and dimensions of a procedural demo texture (RGBA8).
pub fn local_texture(id: &Uuid) -> Option<(Vec<u8>, u32, u32)> {
    if let Some(texture) = alpha_sort::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = legacy_bump::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = wet_layer::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = skin_layer::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = mirror::texture(id) {
        return Some(texture);
    }
    if *id == hud::TEX_MASK_PANEL {
        return Some(hud::mask_cutoff_texture());
    }
    if let Some(texture) = clouds::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = alpha_mask_ab::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = skirt::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = oit_column::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = coplanar_decal::texture(id) {
        return Some(texture);
    }
    if let Some(pixels) = texture_library::texture(id) {
        return Some(pixels);
    }
    if let Some(texture) = light_texture::texture(id) {
        return Some(texture);
    }
    if let Some(texture) = tree_lights::texture(id) {
        return Some(texture);
    }
    let alpha = match *id {
        TEX_PICK_ZERO => Some(0),
        TEX_PICK_FAINT => Some(1),
        TEX_PICK_HALF => Some(128),
        _ => None,
    };
    if let Some(alpha) = alpha {
        return Some(([196, 181, 253, alpha].repeat(64 * 64), 64, 64));
    }
    if *id == TEX_HAIR {
        let (empty, period) = hair_demo().map_or((60, 16), |h| (h.empty, h.period));
        return Some(hair_texture(empty, period));
    }
    if *id == TEX_HAIR_CARD_LAYERED {
        return Some(hair_card_layered_texture());
    }
    if *id == TEX_SHEER {
        return Some(sheer_texture());
    }
    if *id == TEX_SHEER_SKIN {
        let (opaque, fade) = sheer_skin().unwrap_or((255, 0));
        return Some(sheer_skin_texture(opaque, fade));
    }
    if *id == TEX_SOFT_MASK {
        return Some(soft_mask_texture());
    }
    if *id == TEX_HAIR_CARD {
        return Some(hair_card_texture());
    }
    if *id == TEX_FOLIAGE {
        return Some(foliage_texture());
    }
    if *id == TEX_LEASH_CHAIN {
        return Some(leash_chain_texture());
    }
    if let Some(species) = plants::texture(id) {
        return Some(species);
    }
    if let Some(placeholder) = bom_rezzed::texture(id) {
        return Some(placeholder);
    }
    if let Some(pane) = blend_shadows::texture(id) {
        return Some(pane);
    }
    if let Some(glass) = soft_blend::texture(id) {
        return Some(glass);
    }
    if let Some(grain) = neon_room::texture(id) {
        return Some(grain);
    }
    if let Some(lace) = veils::texture(id) {
        return Some(lace);
    }
    if let Some(picture) = tags::picture_pixels(id) {
        return Some(picture);
    }
    if let Some(snapshot) = pick_snapshot(id) {
        return Some(snapshot);
    }
    if let Some(bake) = bake_texture(id) {
        return Some(bake);
    }
    if let Some(sky) = sky::texture(id) {
        return Some(sky);
    }
    if let Some(baked) = tangents::texture(id) {
        return Some(baked);
    }
    const N: u32 = 64;
    let tau = std::f32::consts::TAU;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32, y as f32);
            let p: [u8; 4] = if *id == ACTION_MEDIA_TEX {
                [255, 255, 255, 255]
            } else if *id == TEX_GRADIENT {
                [196, 181, 253, (fx / (N - 1) as f32 * 255.0) as u8]
            } else if *id == TEX_HOLES {
                let (cx, cy) = ((fx % 32.0) - 16.0, (fy % 32.0) - 16.0);
                let hole = cx * cx + cy * cy < 100.0;
                [94, 234, 212, if hole { 0 } else { 255 }]
            } else if *id == TEX_BUMPS {
                // domes on a flat face, never dents, so that a reversed
                // relief shows: height h = max(sin(x) sin(y), 0)², normal =
                // normalize(-dh/dx, -dh/dup, 1) with +Y up the image (rows
                // run down), as SL normal maps
                let k = tau / 16.0;
                let s = ((fx * k).sin() * (fy * k).sin()).max(0.0);
                let dx = 2.0 * s * k * (fx * k).cos() * (fy * k).sin();
                let dy = 2.0 * s * k * (fx * k).sin() * (fy * k).cos();
                let n = Vec3::new(-dx * 3.0, dy * 3.0, 1.0).normalize();
                let e = |v: f32| ((v * 0.5 + 0.5) * 255.0) as u8;
                [e(n.x), e(n.y), e(n.z), 255]
            } else if *id == TEX_FRAMES {
                let (lx, ly) = (x % 16, y % 16);
                let frame = (y / 16) * 4 + x / 16;
                if lx < 1 || ly < 1 || lx > 14 || ly > 14 {
                    [24, 22, 30, 255]
                } else {
                    // hue frame / 16 at full saturation
                    let h = frame as f32 / 16.0 * 6.0;
                    let c = |o: f32| {
                        let k = (o + h) % 6.0;
                        let v = 1.0 - (k.min(4.0 - k).clamp(0.0, 1.0));
                        (v * 230.0 + 20.0) as u8
                    };
                    [c(5.0), c(3.0), c(1.0), 255]
                }
            } else if *id == TEX_SNAPSHOT {
                let (u, v) = (fx / (N - 1) as f32, fy / (N - 1) as f32);
                let hill = 0.58 - 0.07 * (u * 7.0).sin() - 0.04 * (u * 17.0 + 1.0).sin();
                let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
                    let t = t.clamp(0.0, 1.0);
                    [
                        (a[0] + (b[0] - a[0]) * t) as u8,
                        (a[1] + (b[1] - a[1]) * t) as u8,
                        (a[2] + (b[2] - a[2]) * t) as u8,
                        255,
                    ]
                };
                if v > 0.72 {
                    // water, with the aurora's reflection
                    let glint = (1.0 - ((v - 0.72) * 12.0 - (u * 9.0).sin() * 0.4).abs()).max(0.0) * 0.5;
                    mix([24.0, 34.0, 78.0], [94.0, 234.0, 212.0], glint * (0.5 + 0.5 * (u * 3.0).sin()))
                } else if v > hill {
                    mix([28.0, 30.0, 52.0], [18.0, 20.0, 36.0], (v - hill) * 6.0)
                } else {
                    let sky = mix([22.0, 18.0, 64.0], [150.0, 110.0, 200.0], v / 0.6);
                    let band = 0.22 + 0.06 * (u * 6.0).sin();
                    let a = (1.0 - (v - band).abs() / 0.07).max(0.0);
                    let s = [sky[0] as f32, sky[1] as f32, sky[2] as f32];
                    mix(s, [94.0, 234.0, 212.0], a * 0.85)
                }
            } else if *id == TEX_TILES {
                let (tx, ty) = (x / 32, y / 32);
                let (lx, ly) = (x % 32, y % 32);
                if lx < 2 || ly < 2 {
                    [40, 36, 48, 255]
                } else if tx == 0 && ty == 0 && (8..24).contains(&lx) && (8..24).contains(&ly) {
                    [124, 58, 237, 255]
                } else if (tx + ty) % 2 == 0 {
                    [214, 196, 160, 255]
                } else {
                    [170, 120, 84, 255]
                }
            } else if *id == TEX_ORM_DISC {
                let (dx, dy) = (fx - 31.5, fy - 31.5);
                [if dx * dx + dy * dy < 256.0 { 255 } else { 0 }, 26, 255, 255]
            } else if *id == deck::TEX_NO_GLOW {
                [0, 0, 0, 255]
            } else if *id == TEX_PROJECTED {
                let (dx, dy) = (fx - 31.5, fy - 31.5);
                if dx * dx + dy * dy < 100.0 {
                    [255, 255, 255, 255]
                } else if dx.abs() < 1.5 || dy.abs() < 1.5 {
                    [0, 0, 0, 255]
                } else {
                    match (dx < 0.0, dy < 0.0) {
                        (true, true) => [230, 40, 40, 255],
                        (false, true) => [40, 200, 60, 255],
                        (true, false) => [50, 80, 230, 255],
                        (false, false) => [230, 210, 40, 255],
                    }
                }
            } else {
                return None;
            };
            px.extend_from_slice(&p);
        }
    }
    Some((px, N, N))
}

/// PBR material of AURORA_DEMO_PBR_OVERRIDE: the floor tiles with the
/// bumps as normal map.
const MAT_PBR_TILES: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0010);

/// The PBR surface of `face_mapping_events`: the tiles with a base color
/// transform.
const MAT_PBR_FACE_MAPPED: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0050);

/// White metals of AURORA_DEMO_PBR_METAL, polished to rough.
const MAT_PBR_METAL: [Uuid; 3] = [
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0011),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0012),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0013),
];

/// Satin metals of AURORA_DEMO_SATIN, by roughness (`SATIN_ROUGHNESS`):
/// plain, with the bump normal map, and the frame's dark one.
const MAT_PBR_SATIN: [Uuid; 5] = [
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0018),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0019),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_001A),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_001B),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_001C),
];
const MAT_PBR_SATIN_BUMPS: [Uuid; 5] = [
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0028),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0029),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_002A),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_002B),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_002C),
];
const MAT_PBR_SATIN_DARK: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_001D);
const SATIN_ROUGHNESS: [f32; 5] = [0.15, 0.25, 0.35, 0.45, 0.55];
/// Polished bumpy panel of AURORA_DEMO_GLOSSY_BUMPS.
const MAT_PBR_GLOSSY_BUMPS: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0017);

/// Polished metal cube of AURORA_DEMO_PBR_METAL, occluded but for a disc.
const MAT_PBR_ORM_DISC: Uuid = Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0014);

/// Orange emissive spheres of AURORA_DEMO_PBR_EMISSIVE: opaque, alpha-masked,
/// blended.
const MAT_PBR_EMISSIVE: [Uuid; 3] = [
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0030),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0031),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0032),
];

/// The same translucent material, single- and double-sided (#1727).
const MAT_PBR_SIDED: [Uuid; 2] = [
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0040),
    Uuid::from_u128(0xDE40_3A70_0000_0000_0000_0000_0000_0041),
];

/// PBR materials of the demo (normally fetched as assets).
pub fn pbr_materials() -> Vec<(Uuid, aurora_assets::PbrMaterial)> {
    let mut list = vec![(
        MAT_PBR_TILES,
        aurora_assets::PbrMaterial {
            base_color_texture: Some(TEX_TILES),
            normal_texture: Some(TEX_BUMPS),
            metallic_factor: 0.0,
            roughness_factor: 0.6,
            ..Default::default()
        },
    )];
    for (k, roughness) in SATIN_ROUGHNESS.into_iter().enumerate() {
        for (mat, normal_texture) in [(MAT_PBR_SATIN[k], None), (MAT_PBR_SATIN_BUMPS[k], Some(TEX_BUMPS))] {
            list.push((
                mat,
                aurora_assets::PbrMaterial {
                    normal_texture,
                    metallic_factor: 1.0,
                    roughness_factor: roughness,
                    ..Default::default()
                },
            ));
        }
    }
    list.push((
        MAT_PBR_SATIN_DARK,
        aurora_assets::PbrMaterial {
            base_color_factor: [0.12, 0.1, 0.08, 1.0],
            metallic_factor: 1.0,
            roughness_factor: 0.35,
            ..Default::default()
        },
    ));
    list.push((
        MAT_PBR_GLOSSY_BUMPS,
        aurora_assets::PbrMaterial {
            normal_texture: Some(TEX_BUMPS),
            metallic_factor: 0.0,
            roughness_factor: 0.05,
            ..Default::default()
        },
    ));
    list.push((
        MAT_PBR_FACE_MAPPED,
        aurora_assets::PbrMaterial {
            base_color_texture: Some(TEX_TILES),
            metallic_factor: 0.0,
            roughness_factor: 0.7,
            transforms: [
                aurora_assets::TextureTransform {
                    offset: [0.2, 0.1],
                    scale: [2.0, 3.0],
                    rotation: 0.6,
                },
                Default::default(),
                Default::default(),
                Default::default(),
            ],
            ..Default::default()
        },
    ));
    if legacy_bump::enabled() {
        list.push((legacy_bump::PBR_MATERIAL, legacy_bump::pbr_material()));
    }
    list.extend(neon_room::materials());
    list.extend(neon_room::glitter_materials());
    list.push(neon_room::mirror_material());
    list.extend(deck::materials());
    list.extend(dome::materials());
    list.extend(contact_shadows::materials());
    list.extend(water::materials());
    list.extend(parked::materials());
    for (mat, double_sided) in MAT_PBR_SIDED.into_iter().zip([false, true]) {
        list.push((
            mat,
            aurora_assets::PbrMaterial {
                base_color_factor: [0.15, 0.6, 0.9, 0.6],
                emissive_factor: [0.05, 0.2, 0.3],
                metallic_factor: 0.0,
                roughness_factor: 0.5,
                alpha_mode: aurora_assets::AlphaMode::Blend,
                double_sided,
                ..Default::default()
            },
        ));
    }
    for (mat, roughness) in MAT_PBR_METAL.into_iter().zip([0.05, 0.3, 0.6]) {
        list.push((
            mat,
            aurora_assets::PbrMaterial {
                metallic_factor: 1.0,
                roughness_factor: roughness,
                ..Default::default()
            },
        ));
    }
    list.push((
        MAT_PBR_ORM_DISC,
        aurora_assets::PbrMaterial {
            metallic_roughness_texture: Some(TEX_ORM_DISC),
            metallic_factor: 1.0,
            roughness_factor: 1.0,
            ..Default::default()
        },
    ));
    for (mat, (alpha_mode, alpha)) in MAT_PBR_EMISSIVE.into_iter().zip([
        (aurora_assets::AlphaMode::Opaque, 1.0),
        (aurora_assets::AlphaMode::Mask, 1.0),
        (aurora_assets::AlphaMode::Blend, 0.6),
    ]) {
        list.push((
            mat,
            aurora_assets::PbrMaterial {
                base_color_factor: [0.08, 0.08, 0.08, alpha],
                metallic_factor: 0.0,
                roughness_factor: 0.5,
                emissive_factor: [1.0, 0.45, 0.1],
                alpha_mode,
                alpha_cutoff: 0.5,
                ..Default::default()
            },
        ));
    }
    list.push((
        region::terrain_replacement(),
        aurora_assets::PbrMaterial {
            base_color_factor: [0.035, 0.3, 0.055, 1.0],
            metallic_factor: 0.0,
            roughness_factor: 0.9,
            ..Default::default()
        },
    ));
    list.push((
        region::terrain_mask(),
        aurora_assets::PbrMaterial {
            base_color_texture: Some(TEX_HOLES),
            normal_texture: Some(TEX_BUMPS),
            metallic_factor: 0.0,
            roughness_factor: 0.7,
            alpha_mode: aurora_assets::AlphaMode::Mask,
            alpha_cutoff: 0.5,
            ..Default::default()
        },
    ));
    if bom_rezzed::pbr() {
        list.push((bom_rezzed::MATERIAL, bom_rezzed::material()));
    }
    if let Some((_, alpha, _, materials)) = alpha_planes()
        && materials.contains(&PaneMaterial::Pbr)
    {
        // The glTF factor replaces the face tint, including its opacity.
        list.push((
            MAT_ALPHA_PBR,
            aurora_assets::PbrMaterial {
                base_color_factor: [0.35, 0.6, 0.8, alpha],
                normal_texture: Some(TEX_BUMPS),
                metallic_factor: 0.1,
                roughness_factor: 0.6,
                alpha_mode: aurora_assets::AlphaMode::Blend,
                ..Default::default()
            },
        ));
    }
    if let Some((alpha, true)) = pond_spec(std::env::var("AURORA_DEMO_POND").ok().as_deref()) {
        list.push((
            MAT_PBR_POND,
            aurora_assets::PbrMaterial {
                base_color_factor: [0.32, 0.3, 0.27, alpha],
                metallic_factor: 1.0,
                roughness_factor: 1.0,
                alpha_mode: aurora_assets::AlphaMode::Blend,
                ..Default::default()
            },
        ));
    }
    list
}

/// Legacy materials of the test panels (normally fetched from the region).
pub fn legacy_materials() -> Vec<(Uuid, crate::scene::legacy_mat::LegacyMaterial)> {
    use crate::scene::legacy_mat::{LegacyMaterial, alpha_mode};
    let base = LegacyMaterial {
        normal_map: Uuid::nil(),
        normal_st: [1.0, 1.0, 0.0, 0.0],
        normal_rot: 0.0,
        specular_map: Uuid::nil(),
        specular_st: [1.0, 1.0, 0.0, 0.0],
        specular_rot: 0.0,
        specular_color: [255, 255, 255, 255],
        specular_exp: 51,
        env_intensity: 0,
        diffuse_alpha_mode: alpha_mode::BLEND,
        alpha_cutoff: 0,
    };
    let mut list = vec![
        (tangents::MAT, tangents::material()),
        (MAT_BLEND, base.clone()),
        (
            MAT_NONE,
            LegacyMaterial {
                diffuse_alpha_mode: alpha_mode::NONE,
                ..base.clone()
            },
        ),
        (
            MAT_MASK,
            LegacyMaterial {
                diffuse_alpha_mode: alpha_mode::MASK,
                alpha_cutoff: 128,
                ..base.clone()
            },
        ),
        (
            MAT_MASK_ZERO,
            LegacyMaterial {
                diffuse_alpha_mode: alpha_mode::MASK,
                alpha_cutoff: 0,
                ..base.clone()
            },
        ),
        (
            MAT_MASK_255,
            LegacyMaterial {
                diffuse_alpha_mode: alpha_mode::MASK,
                alpha_cutoff: 255,
                ..base.clone()
            },
        ),
        (
            MAT_EMISSIVE,
            LegacyMaterial {
                diffuse_alpha_mode: alpha_mode::EMISSIVE,
                ..base.clone()
            },
        ),
        (
            MAT_BUMPY,
            LegacyMaterial {
                normal_map: TEX_BUMPS,
                normal_st: [2.0, 2.0, 0.0, 0.0],
                specular_exp: 220,
                env_intensity: 120,
                diffuse_alpha_mode: alpha_mode::NONE,
                ..base.clone()
            },
        ),
        (
            MAT_SHIMMER,
            LegacyMaterial {
                normal_map: TEX_BUMPS,
                normal_st: [48.0, 18.0, 0.0, 0.0],
                specular_exp: 245,
                env_intensity: 60,
                diffuse_alpha_mode: alpha_mode::NONE,
                ..base
            },
        ),
    ];
    if legacy_bump::enabled() {
        list.push((legacy_bump::LEGACY_MATERIAL, legacy_bump::legacy_material()));
    }
    if wet_layer::enabled() {
        list.push((wet_layer::MATERIAL, wet_layer::material()));
    }
    if alpha_planes().is_some_and(|(_, _, _, materials)| materials.contains(&PaneMaterial::Legacy)) {
        list.push((
            MAT_ALPHA_LEGACY,
            LegacyMaterial {
                normal_map: TEX_BUMPS,
                normal_st: [2.0, 2.0, 0.0, 0.0],
                diffuse_alpha_mode: alpha_mode::BLEND,
                ..Default::default()
            },
        ));
    }
    list
}

/// AURORA_DEMO_CAMERA="sit": a seat with a sit camera (llSetCameraEyeOffset
/// / llSetCameraAtOffset); it appears at frame 250, we sit on it at 300, it
/// turns like a vehicle from 400 and we stand up at 700.
pub fn sit_events(frame: u64) -> Vec<NetEvent> {
    const SEAT: u32 = 950;
    let boxp = shape(LL_PCODE_PATH_LINE, LL_PCODE_PROFILE_SQUARE, 100, 0, 0);
    let (x, y) = (128.0, 121.0);
    let z = floor_at(x, y) + 0.2;
    let seat = |f: u64| {
        let turn = f.saturating_sub(400) as f32 * 0.01;
        prim(
            SEAT,
            Vec3::new(x, y, z),
            Quat::from_rotation_z(turn),
            Vec3::new(1.0, 1.0, 0.4),
            boxp,
            te([0.48, 0.3, 0.75, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            aurora_i18n::tr!("demo-seat-seat-camera"),
        )
    };
    let me = |parent: u32, pos: Vec3| {
        let mut o = prim(
            9000,
            pos,
            Quat::from_rotation_z(0.3),
            Vec3::new(0.45, 0.6, 1.9),
            boxp,
            te([0.91, 0.93, 0.98, 1.0], 0, false, 0.0),
            ExtraParams::default(),
            "",
        );
        o.pcode = LL_PCODE_LEGACY_AVATAR;
        o.full_id = DEMO_AGENT;
        o.parent_id = parent;
        o.name_values = "FirstName STRING RW SV Aurora\nLastName STRING RW SV Demo\nTitle STRING RW SV Aurora".into();
        o
    };
    let update = |objects: Vec<ObjectUpdate>| NetEvent::ObjectUpdates { handle: HANDLE, objects };
    match frame {
        250 => {
            let mut child = seat(frame);
            child.local_id = 951;
            child.full_id = Uuid::from_u128(951);
            child.parent_id = SEAT;
            child.position = Vec3::new(0.0, 0.0, -0.1);
            child.scale = Vec3::splat(0.1);
            vec![update(vec![seat(frame), child])]
        }
        300 => vec![
            NetEvent::SitResponse {
                object: seat(frame).full_id,
                camera_eye: Vec3::new(-3.0, 1.5, 1.5),
                camera_at: Vec3::new(0.0, 0.0, 0.8),
                force_mouselook: false,
                auto_pilot: false,
                sit_rotation: Quat::IDENTITY,
            },
            update(vec![me(SEAT, Vec3::new(0.0, 0.0, 0.4))]),
            NetEvent::AvatarAnimations {
                avatar: DEMO_AGENT,
                anims: vec![(SEAT_ANIM, 1), (IDLE_ANIM, 1)],
                sources: vec![Uuid::from_u128(951)],
            },
        ],
        f if f > 400 && f < 700 && f.is_multiple_of(5) => vec![update(vec![seat(f)])],
        700 => vec![update(vec![me(0, Vec3::new(x + 1.2, y, floor_at(x + 1.2, y) + 0.84))])],
        _ => Vec::new(),
    }
}

pub const SEAT_ANIM: Uuid = Uuid::from_u128(0xD0D0_A111_0000_0000_0000_0000_0000_0103);

/// A seat's scripted animation (legs bent, pelvis position explicitly reset).
/// The simulator leaves it signaled at frame 700 until the viewer requests a
/// stop, so AURORA_DEMO_CAMERA=sit exercises the complete source/stop path.
pub fn seat_animation() -> aurora_assets::Animation {
    use aurora_assets::anim::{JointMotion, PosKey, RotKey};
    let mut a = idle_animation();
    a.base_priority = 4;
    for (name, rotation) in [
        ("mHipLeft", Quat::from_rotation_y(-1.45)),
        ("mHipRight", Quat::from_rotation_y(-1.45)),
        ("mKneeLeft", Quat::from_rotation_y(1.55)),
        ("mKneeRight", Quat::from_rotation_y(1.55)),
        ("mPelvis", Quat::IDENTITY),
    ] {
        a.joints.retain(|joint| joint.joint_name != name);
        a.joints.push(JointMotion {
            joint_name: name.into(),
            priority: -1,
            rot_keys: vec![RotKey { time: 0.0, rotation }],
            pos_keys: if name == "mPelvis" {
                vec![PosKey {
                    time: 0.0,
                    position: Vec3::ZERO,
                }]
            } else {
                Vec::new()
            },
        });
    }
    a
}

/// Day cycle with a single classic sky frame (see AURORA_DEMO_SKY).
/// The ambient of AURORA_DEMO_SKY: a grey level (`0.25`) or a colour
/// (`0.9:0.6:0.5`).
fn demo_ambient(s: &str) -> Option<[f64; 3]> {
    let parts: Vec<f64> = s.split(':').map(|c| c.trim().parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [a] => Some([a, a, a]),
        [r, g, b] => Some([r, g, b]),
        _ => None,
    }
}

fn demo_sky(
    sun: Vec3,
    gamma: f64,
    haze_distance: Option<f64>,
    ambient: Option<[f64; 3]>,
    probe_ambiance: Option<f64>,
    sunlight: Option<[f64; 3]>,
) -> Llsd {
    use aurora_llsd::llsd_map;
    let q = Quat::from_rotation_arc(Vec3::X, sun);
    let arr = |v: &[f64]| Llsd::Array(v.iter().map(|x| Llsd::Real(*x)).collect());
    let mut sky = llsd_map! {
        "type" => "sky",
        "sun_rotation" => arr(&[q.x as f64, q.y as f64, q.z as f64, q.w as f64]),
        "sunlight_color" => arr(&sunlight.unwrap_or([2.2, 2.34, 2.7])),
        "gamma" => gamma,
    };
    let mut haze = aurora_llsd::Map::new();
    if let Some(d) = haze_distance {
        haze.insert("distance_multiplier".into(), Llsd::Real(d));
    }
    if let Some(a) = ambient {
        haze.insert("ambient".into(), arr(&a));
    }
    if let (false, Llsd::Map(m)) = (haze.is_empty(), &mut sky) {
        m.insert("legacy_haze".into(), Llsd::Map(haze));
    }
    if let (Some(a), Llsd::Map(m)) = (probe_ambiance, &mut sky) {
        m.insert("reflection_probe_ambiance".into(), Llsd::Real(a));
    }
    demo_day(sky)
}

/// The library Midday sky (AURORA_DEMO_SKY=midday): what the World ›
/// Environment menu applies, a non-classic sky (probe ambiance 1) without
/// ambient, with a strong haze, half the sky in clouds and a bluish sun.
fn midday_sky() -> Llsd {
    use aurora_llsd::llsd_map;
    let arr = |v: &[f64]| Llsd::Array(v.iter().map(|x| Llsd::Real(*x)).collect());
    llsd_map! {
        "type" => "sky",
        "sun_rotation" => arr(&[0.171733, -0.481749, 0.288542, 0.809425]),
        "sunlight_color" => arr(&[1.74118, 1.74118, 1.92941]),
        "gamma" => 1.0,
        "reflection_probe_ambiance" => 1.0,
        "max_y" => 2272.7,
        "glow" => arr(&[5.0, 0.001, -0.48]),
        "cloud_color" => arr(&[0.541176, 0.541176, 0.541176]),
        "cloud_pos_density1" => arr(&[0.73, 0.71, 0.26]),
        "cloud_pos_density2" => arr(&[0.62, 0.49, 0.89]),
        "cloud_scale" => 0.75,
        "cloud_scroll_rate" => arr(&[0.0, 0.0]),
        "cloud_shadow" => 0.54,
        "cloud_variance" => 0.0,
        "star_brightness" => 0.0,
        "legacy_haze" => llsd_map! {
            "ambient" => arr(&[0.0, 0.0, 0.0]),
            "blue_density" => arr(&[0.1792, 0.3696, 0.9408]),
            "blue_horizon" => arr(&[0.345098, 0.345098, 0.345098]),
            "density_multiplier" => 0.0001126,
            "distance_multiplier" => 6.54,
            "haze_density" => 0.78,
            "haze_horizon" => 0.25,
        },
    }
}

/// Day cycle with a single sky frame (and the default water, or the one
/// `AURORA_DEMO_WATER_EEP` asks for).
fn demo_day(sky: Llsd) -> Llsd {
    use aurora_llsd::llsd_map;
    let mut frames = aurora_llsd::Map::new();
    frames.insert("sky".into(), sky);
    // a valid day needs a water track too (Firestorm recordEnvironment)
    let water = std::env::var("AURORA_DEMO_WATER_EEP")
        .ok()
        .map(|v| demo_water_eep(&v))
        .unwrap_or_else(|| llsd_map! { "type" => "water" });
    frames.insert("water".into(), water);
    let key = |name: &str| Llsd::Array(vec![llsd_map! { "key_keyframe" => 0.0, "key_name" => name }]);
    let mut day = llsd_map! {
        "frames" => Llsd::Map(frames),
        "tracks" => Llsd::Array(vec![key("water"), key("sky")]),
    };
    // AURORA_DEMO_SKY_FLAGS: the day's settings flags (0 as a viewer saves
    // them by default; `none` leaves the key out, which reads as 0)
    match std::env::var("AURORA_DEMO_SKY_FLAGS").ok().as_deref().map(str::trim) {
        Some("none") => {}
        flags => {
            let flags = flags.and_then(|f| f.parse::<i32>().ok()).unwrap_or(0);
            day.insert("flags", flags);
        }
    }
    llsd_map! {
        "day_length" => 14400,
        "day_offset" => 0,
        "day_cycle" => day,
    }
}

/// AURORA_DEMO_WATER_EEP=<fresnel offset>,<fresnel scale>,<blur>,<normal
/// scale>[,<fog r>,<fog g>,<fog b>[,<fog density>]]: the water of the demo's
/// EEP day (with AURORA_DEMO_SKY), as a region's asset carries it,
/// out-of-range values included; a missing or unreadable value keeps the
/// default.
fn demo_water_eep(v: &str) -> Llsd {
    use aurora_llsd::llsd_map;
    let n: Vec<Option<f64>> = v.split(',').map(|s| s.trim().parse::<f64>().ok()).collect();
    let at = |i: usize, default: f64| n.get(i).copied().flatten().unwrap_or(default);
    let arr = |v: &[f64]| Llsd::Array(v.iter().map(|x| Llsd::Real(*x)).collect());
    let scale = at(3, 2.0);
    let mut water = llsd_map! {
        "type" => "water",
        "fresnel_offset" => at(0, 0.5),
        "fresnel_scale" => at(1, 0.3999),
        "blur_multiplier" => at(2, 0.04),
        "normal_scale" => arr(&[scale, scale, scale]),
        "water_fog_color" => arr(&[at(4, 0.0156), at(5, 0.149), at(6, 0.2509), 1.0]),
    };
    if let Some(density) = n.get(7).copied().flatten() {
        water.insert("water_fog_density", density);
    }
    water
}

#[cfg(test)]
mod particle_tests {
    use super::*;

    #[test]
    fn demo_sky_ambient_is_a_grey_level_or_a_colour() {
        assert_eq!(demo_ambient("0.25"), Some([0.25, 0.25, 0.25]));
        assert_eq!(demo_ambient("0.9:0.6:0.5"), Some([0.9, 0.6, 0.5]));
        assert_eq!(demo_ambient("0.9:0.6"), None);
        assert_eq!(demo_ambient("warm"), None);
    }

    #[test]
    fn particle_wind_demo_emitters_only_differ_by_the_wind_mask() {
        use aurora_prim::particles as ps;
        let parse = |wind| {
            let Some(aurora_net::objects::ParticleUpdate::Set(block)) = compressed_particle_block(&region_wind_particles(wind), true)
            else {
                panic!("compressed particle update");
            };
            ps::parse(&block).expect("region wind particle data")
        };
        let mut wind = parse(true);
        let calm = parse(false);
        assert_eq!(wind.part.max_age, 6.0);
        assert_ne!(wind.part.flags & ps::LL_PART_WIND_MASK, 0);
        wind.part.flags &= !ps::LL_PART_WIND_MASK;
        assert_eq!(wind, calm);
    }

    #[test]
    fn demo_leash_is_a_sagging_ribbon_towards_its_target() {
        use aurora_prim::particles as ps;
        let target = Uuid::from_u128(1049);
        let d = ps::parse(&leash_particles(target)).expect("leash particle data");
        assert_eq!(d.pattern, ps::LL_PART_SRC_PATTERN_DROP);
        assert_eq!(d.burst_rate, ps::MIN_BURST_RATE);
        assert_eq!(d.burst_part_count, 2);
        assert_eq!(d.part_accel, Vec3::new(0.0, 0.0, -1.0));
        assert_eq!(d.target_id, target);
        assert_eq!(d.part_image_id, TEX_LEASH_CHAIN);
        assert!(local_texture(&TEX_LEASH_CHAIN).is_some());
        assert_eq!(d.part.flags & ps::LL_PART_RIBBON_MASK, ps::LL_PART_RIBBON_MASK);
        assert_eq!(d.part.max_age, 3.5);
        assert_eq!(d.part.start_scale, glam::Vec2::new(0.0625, 2.5));
    }

    #[test]
    fn demo_track_is_a_ribbon_that_drifts_away_and_fades() {
        use aurora_prim::particles as ps;
        let d = ps::parse(&track_particles(Vec3::new(0.0, -1.5, 0.0))).expect("track particle data");
        assert_eq!(d.pattern, ps::LL_PART_SRC_PATTERN_DROP);
        assert_eq!(d.burst_part_count, 1);
        assert_eq!(d.part_accel, Vec3::new(0.0, -1.5, 0.0));
        assert!(d.target_id.is_nil());
        assert_eq!(d.part_image_id, TEX_LEASH_CHAIN);
        let wanted = ps::LL_PART_RIBBON_MASK | ps::LL_PART_INTERP_COLOR_MASK;
        assert_eq!(d.part.flags & wanted, wanted);
        // (it stays where it is laid: it neither follows the source nor a target)
        assert_eq!(d.part.flags & (ps::LL_PART_FOLLOW_SRC_MASK | ps::LL_PART_TARGET_POS_MASK), 0);
        assert_eq!(d.part.max_age, 3.5);
        assert_eq!(d.part.start_scale.x, 0.375);
        assert_eq!((d.part.start_color[3], d.part.end_color[3]), (1.0, 0.0));
    }

    #[test]
    fn demo_skid_marks_are_dark_ribbons_with_the_picture_asked() {
        use aurora_prim::particles as ps;
        for texture in [BLANK_TEXTURE, Uuid::nil(), aurora_prim::te::TRANSPARENT_TEXTURE] {
            let d = ps::parse(&skid_particles(texture)).expect("skid particle data");
            assert_eq!(d.part_image_id, texture);
            assert_eq!((d.burst_rate, d.burst_part_count), (0.25, 1));
            let wanted = ps::LL_PART_RIBBON_MASK | ps::LL_PART_INTERP_COLOR_MASK;
            assert_eq!(d.part.flags & (wanted | ps::LL_PART_EMISSIVE_MASK), wanted);
            assert_eq!(d.part.start_scale.x, 0.1875);
            assert_eq!(d.part.end_color[3], 0.0);
        }
    }

    #[test]
    fn agent_jitter_stays_within_its_size_and_changes_every_twelve_frames() {
        let mut distinct = std::collections::HashSet::new();
        for frame in 0..1200 {
            let o = agent_jitter_offset(frame, 0.6);
            assert!(o.abs().max_element() <= 0.0006 + 1e-9, "{o:?}");
            assert_eq!(o, agent_jitter_offset(frame / 12 * 12, 0.6));
            distinct.insert(o.to_array().map(f32::to_bits));
        }
        assert!(distinct.len() > 90);
    }

    #[test]
    fn motorcycle_script_survives_compressed_update_and_simulation() {
        use aurora_net::objects::ParticleUpdate;
        use aurora_prim::particles::{self as ps, ParticleSource, SourceContext};
        for (wind, legacy) in [(true, false), (false, false), (true, true)] {
            let ParticleUpdate::Set(bytes) = compressed_scripted_particles(wind, legacy).expect("compressed update") else {
                panic!("scripted particle source missing");
            };
            let data = ps::parse(&bytes).expect("scripted particle block");
            assert_eq!(data.part.max_age, 2.0);
            assert_eq!(data.burst_part_count, 3);
            assert_eq!(data.part_accel.y, if wind { -80.0 } else { 0.0 });
            assert_eq!(data.part.start_scale.y, if wind { 4.0 } else { 0.5 });
            assert_eq!(data.part.start_glow > 0.0, !legacy);
            let mut source = ParticleSource::new(data, 1);
            let ctx = SourceContext {
                pos: Vec3::new(10.0, 10.0, 10.0),
                ..Default::default()
            };
            let mut budget = 100;
            for _ in 0..10 {
                source.update(0.1, &ctx, &mut budget);
            }
            let parts = source.particles();
            assert!(!parts.is_empty());
            assert!(parts.iter().all(|p| p.flags & ps::LL_PART_FOLLOW_VELOCITY_MASK != 0));
            if wind {
                assert!(parts.iter().any(|p| p.vel.y < -50.0 && p.size.y > 2.5));
            } else {
                assert!(parts.iter().any(|p| p.vel.z > 0.1));
            }
        }
    }
}

/// AURORA_DEMO_TERRAIN_CROSSING=1: retain the viewpoint while changing
/// the render origin twice, so terrain continuity can be compared directly.
pub fn terrain_crossing_step(world: &mut crate::world::World, frame: u64) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| std::env::var_os("AURORA_DEMO_TERRAIN_CROSSING").is_some()) {
        return;
    }
    let neighbour = HANDLE + (256_u64 << 32);
    if frame == 60 {
        let Some(region) = world.regions.get(&HANDLE) else { return };
        let Some(info) = &region.info else { return };
        let mut info = (**info).clone();
        let heightmap = region.heightmap.clone();
        info.handle = neighbour;
        info.is_main = false;
        info.name = "Aurora Demo Neighbour".into();
        info.region_id = Uuid::from_u128(0xded00000_0000_0000_0000_000000002335);
        world.apply(NetEvent::RegionHandshake(Arc::new(info)));
        if let Some(region) = world.regions.get_mut(&neighbour) {
            region.heightmap = heightmap;
            region.dirty_chunks.extend(0..region.heightmap.chunk_count());
        }
    }
    if matches!(frame, 600 | 900) {
        let handle = if frame == 600 { neighbour } else { HANDLE };
        let Some(offset) = world.region_offset(handle) else { return };
        let position = world.agent.position - offset;
        world.apply(NetEvent::AgentMovementComplete {
            handle,
            position,
            look_at: Vec3::X,
        });
        log::info!("terrain crossing demo: render origin changed at frame {frame}, viewpoint retained");
    }
}

/// `AURORA_DEMO_JOB_HOLD=<frame>[:<seconds>]`, with `AURORA_DEMO` only: at
/// that frame a thread of its own, counted with the background jobs, takes
/// the renderer's staging memory and keeps it until `<seconds>` (8 by
/// default) after the quit's 5 s wait for the jobs has begun, past that
/// wait, so that the quit leaves that memory to the process
/// (`App::exiting`). The frame and the hold.
pub fn job_hold() -> Option<(u64, std::time::Duration)> {
    static HOLD: std::sync::OnceLock<Option<(u64, std::time::Duration)>> = std::sync::OnceLock::new();
    *HOLD.get_or_init(|| {
        let value = std::env::var_os("AURORA_DEMO_JOB_HOLD")?;
        let hold = value.to_str().and_then(parse_job_hold);
        if hold.is_none() {
            // (a typo would otherwise run as a quit with no hold)
            log::warn!("AURORA_DEMO_JOB_HOLD={value:?} not understood, no hold: <frame>[:<seconds>]");
        }
        hold
    })
}

fn parse_job_hold(value: &str) -> Option<(u64, std::time::Duration)> {
    let (frame, seconds) = match value.split_once(':') {
        Some((frame, seconds)) => (frame, seconds.trim().parse().ok()?),
        None => (value, 8.0),
    };
    Some((frame.trim().parse().ok()?, std::time::Duration::try_from_secs_f32(seconds).ok()?))
}

#[cfg(test)]
mod job_hold_tests {
    use std::time::Duration;

    #[test]
    fn the_job_hold_takes_a_frame_and_seconds() {
        assert_eq!(super::parse_job_hold("300"), Some((300, Duration::from_secs(8))));
        assert_eq!(super::parse_job_hold("300:5.5"), Some((300, Duration::from_millis(5500))));
        assert_eq!(super::parse_job_hold("x:5"), None);
        assert_eq!(super::parse_job_hold("300:-1"), None);
    }
}
