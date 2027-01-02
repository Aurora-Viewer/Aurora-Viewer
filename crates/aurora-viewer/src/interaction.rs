// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llcommon/indra_constants.h, llprimitive/llprimitive.h,
//   newview/llagentcamera.cpp,
//   newview/llfloaterbuy.cpp, newview/llfloaterbuy.h,
//   newview/llfloaterbuycontents.cpp, newview/llfloaterbuycontents.h,
//   newview/llfloateropenobject.cpp,
//   newview/llfloaterpay.cpp, newview/llfloaterpay.h,
//   newview/llfolderviewmodelinventory.cpp,
//   newview/llpanelobjectinventory.cpp, newview/llpanelobjectinventory.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h, newview/llstatusbar.cpp,
//   newview/lltool.cpp, newview/lltoolgrab.cpp, newview/lltoolpie.cpp,
//   newview/lltoolpie.h, newview/lltoolselect.cpp,
//   newview/llviewermenu.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llvovolume.cpp, newview/llvovolume.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, FIRE-16812, last amount
//     paid kept), Kitty Barnett (RLVa:KB, selection held by the Buy windows,
//     @interact check)
//   [Firestorm] newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Port of LLToolPie::final_click_action / cursorFromObject / handleLeftClickPick
//! (Firestorm indra/newview/lltoolpie.cpp, originally LGPL 2.1).

use crate::world::{World, objects::ObjKey};
use aurora_net::{
    NetCommand,
    build::{ObjectProps, TaskItem, perm},
    objects::ObjectUpdate,
};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

mod check;
pub use check::{Holder, Refusal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Touch,
    Grab,
    Sit,
    Buy,
    Pay,
    Open,
    Play,
    OpenMedia,
    Zoom,
    Disabled,
}

/// indra_constants.h: NONE and TOUCH are the same wire value.
pub mod code {
    pub const NONE: u8 = 0;
    pub const TOUCH: u8 = NONE;
    pub const SIT: u8 = 1;
    pub const BUY: u8 = 2;
    pub const PAY: u8 = 3;
    pub const OPEN: u8 = 4;
    pub const PLAY: u8 = 5;
    pub const OPEN_MEDIA: u8 = 6;
    pub const ZOOM: u8 = 7;
    pub const DISABLED: u8 = 8;
    pub const IGNORE: u8 = 9;
}

pub(crate) fn root(world: &World, idx: usize) -> Option<(usize, bool)> {
    let mut current = idx;
    for _ in 0..64 {
        let o = world.objects.get(current)?;
        if o.is_avatar() {
            return None;
        }
        if o.parent_id == 0 {
            return Some((current, false));
        }
        let parent = world.objects.parent_of(o)?;
        if world.objects.get(parent)?.is_avatar() {
            return Some((current, true));
        }
        current = parent;
    }
    None
}

pub fn final_action(world: &World, idx: usize) -> Option<u8> {
    let clicked = world.objects.get(idx)?;
    if clicked.is_client_preview() {
        return Some(code::DISABLED);
    }
    let (root_idx, attached) = root(world, idx)?;
    let root = world.objects.get(root_idx)?;
    if clicked.click_action == code::DISABLED {
        return Some(code::DISABLED);
    }
    if attached {
        return Some(code::TOUCH);
    }
    Some(if root.click_action == code::DISABLED || clicked.click_action != code::TOUCH {
        clicked.click_action
    } else {
        root.click_action
    })
}

/// LLViewerObject::specialHoverCursor (indra/newview/llviewerobject.cpp):
/// physics, a touch script or a click action on this prim itself (its root
/// does not count). Its faces at alpha 0 stay pickable without
/// `pick_transparent` (LLVOVolume::lineSegmentIntersect).
pub fn special_hover_cursor(o: &crate::world::objects::Object) -> bool {
    o.update_flags & (USE_PHYSICS | crate::ui::context::flags::HANDLE_TOUCH) != 0 || o.click_action != 0
}

/// FLAGS_USE_PHYSICS (llprimitive.h).
const USE_PHYSICS: u32 = 1 << 0;

fn use_action(world: &World, idx: usize) -> bool {
    let Some((r, attached)) = root(world, idx) else { return false };
    !attached
        && [idx, r].into_iter().any(|i| {
            world
                .objects
                .get(i)
                .is_some_and(|o| o.click_action != code::NONE && o.click_action != code::DISABLED)
        })
}

#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub action: Action,
    pub clicked: ObjKey,
    pub clicked_id: Uuid,
    pub key: ObjKey,
    pub object: Uuid,
    pub root: Uuid,
    /// Chosen from a menu (`menu_target`), not by the click action: the
    /// purchase is rechecked against the menu's rules, whatever the click
    /// action (LLFloaterBuy buys the selection).
    pub menu: bool,
}

/// Attachments and avatars do not expose these one-click actions. A child's
/// explicit action wins; Touch inherits the root unless the root is Disabled.
pub fn target(world: &World, idx: usize, props: &HashMap<Uuid, ObjectProps>) -> Option<Target> {
    let clicked = world.objects.get(idx)?;
    if clicked.pcode != aurora_prim::params::LL_PCODE_VOLUME || clicked.click_action == code::IGNORE {
        return None;
    }
    let (root_idx, _) = root(world, idx)?;
    let root = world.objects.get(root_idx)?;
    let code = final_action(world, idx)?;
    let flags = clicked.update_flags | root.update_flags;
    let action = match code {
        code::SIT if !world.agent.is_sitting() => Action::Sit,
        code::BUY if props.get(&root.full_id).is_none_or(|p| (1..=3).contains(&p.sale_type)) => Action::Buy,
        code::PAY if flags & (1 << 9) != 0 => Action::Pay,
        code::OPEN => Action::Open,
        code::PLAY => Action::Play,
        code::OPEN_MEDIA => Action::OpenMedia,
        code::ZOOM => Action::Zoom,
        // Disabled suppresses touch / inheritance. Firestorm still allows
        // physical grabbing when no one-click action is active.
        code::DISABLED if use_action(world, idx) || flags & 1 == 0 => Action::Disabled,
        _ if flags & 1 != 0 => Action::Grab,
        _ if clicked.click_action != code::DISABLED && flags & (1 << 7) != 0 => Action::Touch,
        _ => return None,
    };
    let object = if matches!(action, Action::Buy | Action::Open) {
        root
    } else {
        clicked
    };
    Some(Target {
        action,
        clicked: clicked.key,
        clicked_id: clicked.full_id,
        key: object.key,
        object: object.full_id,
        root: root.full_id,
        menu: false,
    })
}

/// What a left press with Ctrl held acts on: the touch script or the physics
/// of the prim or its root, never the click action, so that a seat set to
/// sit on a click can still be touched. LLToolPie::useClickAction wants no
/// modifier key; the press then goes to LLToolGrabBase::handleObjectHit,
/// from LLToolPie::getOverrideTool in the Second Life viewer (EnableGrab
/// on) and from handleLeftClickPick in Firestorm (off). On a Disabled prim
/// they differ, and this follows Firestorm: no touch. Dragging an object
/// that has neither (EnableGrab) is not ported.
pub fn touch_target(world: &World, idx: usize) -> Option<Target> {
    let clicked = world.objects.get(idx)?;
    if clicked.pcode != aurora_prim::params::LL_PCODE_VOLUME || clicked.click_action == code::IGNORE || clicked.is_client_preview() {
        return None;
    }
    let (root_idx, _) = root(world, idx)?;
    let root = world.objects.get(root_idx)?;
    let flags = clicked.update_flags | root.update_flags;
    let action = if flags & USE_PHYSICS != 0 {
        Action::Grab
    } else if clicked.click_action != code::DISABLED && flags & crate::ui::context::flags::HANDLE_TOUCH != 0 {
        Action::Touch
    } else {
        return None;
    };
    Some(Target {
        action,
        clicked: clicked.key,
        clicked_id: clicked.full_id,
        key: clicked.key,
        object: clicked.full_id,
        root: root.full_id,
        menu: false,
    })
}

/// Whether a press on a worn HUD stops at it (its touch or physical grab).
/// LLToolPie::useClickAction never applies a click action to an
/// attachment, so a Disabled HUD does not eat the press as a Disabled prim
/// of the world does: with neither a touch script nor physics it falls to
/// LLTool::handleMouseDown and the scripts that took the left button hear
/// it (#6228: vehicle HUDs are often set to Disabled).
pub fn hud_takes_press(target: &Target) -> bool {
    target.action != Action::Disabled
}

/// Whether `idx` is a prim worn by our own avatar (or a child of one).
pub fn own_attachment(world: &World, idx: usize) -> bool {
    let mut current = idx;
    for _ in 0..64 {
        let Some(o) = world.objects.get(current) else {
            return false;
        };
        let Some(parent) = world.objects.parent_of(o) else {
            return false;
        };
        match world.objects.get(parent) {
            Some(p) if p.is_avatar() => return p.full_id == world.agent_id,
            Some(_) => current = parent,
            None => return false,
        }
    }
    false
}

/// teleportToClickedLocation's `has_click_action` (lltoolpie.cpp): a click
/// action or a touch script on the prim or its root, unless Disabled. Ignore
/// counts as none: the Legacy Viewer's pick goes through such a prim.
fn has_click_action(world: &World, idx: usize) -> bool {
    let Some(code) = final_action(world, idx) else { return false };
    let root = root(world, idx).and_then(|(r, _)| world.objects.get(r));
    let flags = world.objects.get(idx).map_or(0, |o| o.update_flags) | root.map_or(0, |r| r.update_flags);
    let touch = flags & crate::ui::context::flags::HANDLE_TOUCH != 0;
    (code != code::NONE || touch) && !matches!(code, code::DISABLED | code::IGNORE)
}

/// The prim `idx` that the second press of a double click landed on, for
/// `autopilot::object_takes_double_click`. `target` is its one-click
/// target; None when the press fell through to the ground path, for
/// example on a Sit prim we already sit on (`target` gives no Sit then, but
/// the Legacy Viewer still sees its click action and refuses).
pub fn double_click_pick(world: &World, idx: usize, target: Option<&Target>) -> crate::autopilot::ObjectPick {
    let Some(o) = world.objects.get(idx) else {
        return Default::default();
    };
    crate::autopilot::ObjectPick {
        // `objp->getClickAction() != CLICK_ACTION_SIT`; a press that would
        // sit (a Sit inherited from the root) is kept too, slightly stricter
        sit: o.click_action == code::SIT || target.is_some_and(|t| t.action == Action::Sit),
        // Grab: a physical prim with neither a click action nor a script
        click_action: target.map_or_else(
            || has_click_action(world, idx),
            |t| !matches!(t.action, Action::Disabled | Action::Grab),
        ),
        hud_or_self: o.full_id == world.agent_id || world.objects.worn_on_hud(idx) || own_attachment(world, idx),
    }
}

/// Target of a right-click menu entry (Pay, Buy, Open), whatever
/// the click action: Pay keeps the clicked prim when it or its root takes
/// money (enable_pay_object, LLFloaterPay::payViaObject); Buy and Open use the root.
pub fn menu_target(world: &World, idx: usize, action: Action) -> Option<Target> {
    let clicked = world.objects.get(idx)?;
    let (root_idx, _) = root(world, idx)?;
    let root = world.objects.get(root_idx)?;
    let object = match action {
        Action::Pay if (clicked.update_flags | root.update_flags) & (1 << 9) != 0 => clicked,
        Action::Pay => return None,
        _ => root,
    };
    Some(Target {
        action,
        clicked: clicked.key,
        clicked_id: clicked.full_id,
        key: object.key,
        object: object.full_id,
        root: root.full_id,
        menu: true,
    })
}

/// LLViewerObject::allowOpen: task inventory must be nonempty and editable,
/// and with RLVa the object one that may be edited (RlvActions::canEdit).
pub fn allow_open(world: &World, idx: usize) -> bool {
    root(world, idx)
        .and_then(|(i, _)| world.objects.get(i))
        .is_some_and(|o| o.update_flags & (1 << 11) == 0 && o.update_flags & ((1 << 5) | (1 << 2)) != 0)
        && world.rlva_can_edit(idx)
}

pub fn cursor_action(world: &World, idx: usize, props: &HashMap<Uuid, ObjectProps>) -> Option<Action> {
    let action = target(world, idx, props)?.action;
    if !use_action(world, idx) {
        return (action != Action::Disabled).then_some(action);
    }
    match final_action(world, idx)? {
        code::TOUCH => Some(action),
        code::SIT if action == Action::Sit => Some(action),
        code::BUY if action == Action::Buy => Some(action),
        code::PAY if action == Action::Pay => Some(action),
        code::OPEN if allow_open(world, idx) => Some(action),
        code::PLAY | code::OPEN_MEDIA if world.parcel.is_some() => Some(action),
        code::ZOOM => Some(action),
        _ => None,
    }
}

pub struct Dialog {
    pub target: Target,
    pub props: Option<ObjectProps>,
    pub amount: String,
    pub prices: Option<(i32, Vec<i32>)>,
    pub inventory: Option<Result<Vec<TaskItem>, String>>,
    pub error: Option<String>,
    pub opened: Instant,
    /// Until the region has said that this is the object it has there: what
    /// it answers about it waits in here, and the window has nothing to show
    /// nor to confirm.
    check: Option<check::Check>,
}

#[derive(Default)]
pub struct Interactions {
    pub props: HashMap<Uuid, ObjectProps>,
    requested: HashMap<Uuid, Instant>,
    pub dialog: Option<Dialog>,
    /// The dialog of the payment to an object just made, kept at hand: the
    /// terminal of the Aurora look shows it accepted for a moment before
    /// its window closes by itself (`ui::pay::PayUi::show_object`). Whoever
    /// does not show it clears it.
    pub paid: Option<Dialog>,
    pub contents: Option<Contents>,
    pub held: Option<Held>,
    /// What the menus and windows about an object were opened on (`hold`).
    picks: HashMap<check::Holder, check::Picked>,
    /// Objects a check or a window refused (`refuse`).
    refused: std::collections::HashSet<Uuid>,
    /// The checks asked so far: the number of the last one.
    checks: u64,
    pub media_url: Option<String>,
    last_amount: i32,
    /// L$ missing for the last confirmed payment or purchase: the app opens
    /// Buy L$ for them (`take_shortfall`).
    shortfall: Option<i32>,
}

pub struct Contents {
    pub target: Target,
    pub result: Option<Result<Vec<aurora_net::inventory::InvItem>, String>>,
    pub opened: Instant,
}
pub struct Held {
    pub target: Target,
    pub offset: glam::Vec3,
    pub position: glam::Vec3,
    /// Camera-relative virtual point used by nonphysical grabs. `position`
    /// is the current global point sent through the object's region frame.
    pub grab_motion: Option<GrabMotion>,
    pub surface: aurora_net::TouchSurface,
    /// The surface was read from the faces the GPU drew (a rigged mesh, a
    /// worn mesh, a worn prim with an action: scene/drawn.rs): the CPU
    /// cannot follow the cursor on it, so the faces drawn under the cursor
    /// are asked for again while it is held (`drawn`, `latest`).
    pub shown: bool,
    /// The request for the faces drawn under the cursor and the cursor it
    /// was made at, while the answer is on its way.
    pub drawn: Option<(u64, (f32, f32))>,
    /// When the faces drawn were last asked for.
    pub asked: Instant,
    /// The surface the newest answer gave and the cursor it was asked at
    /// (the press until the first answer).
    pub latest: (aurora_net::TouchSurface, (f32, f32)),
    pub cursor: (f32, f32),
    pub last: Instant,
    pub physical: bool,
}

/// Camera-relative grab point from LLToolGrabBase::startGrab and
/// handleHoverNonPhysical (indra/newview/lltoolgrab.cpp). It is virtual:
/// moving it updates GrabPosition, never the object's transform.
#[derive(Debug, Clone, Copy)]
pub struct GrabMotion {
    hidden_offset: glam::Vec3,
    cursor: (f32, f32),
}

impl GrabMotion {
    pub fn new(position: glam::Vec3, camera: glam::Vec3, cursor: (f32, f32)) -> Self {
        Self {
            hidden_offset: position - camera,
            cursor,
        }
    }

    /// Returns the virtual global point. Cursor deltas use logical pixels;
    /// camera movement is included even with a stationary cursor.
    pub fn update(
        &mut self,
        cursor: (f32, f32),
        camera: glam::Vec3,
        forward: glam::Vec3,
        vertical: bool,
        pixels_per_point: f32,
    ) -> glam::Vec3 {
        let left = glam::Vec3::Z.cross(forward).normalize_or(glam::Vec3::Y);
        let up = forward.cross(left).normalize_or(glam::Vec3::Z);
        let y_axis = if vertical {
            up
        } else {
            left.cross(glam::Vec3::Z).normalize_or(glam::Vec3::X)
        };
        let scale = if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
            pixels_per_point
        } else {
            1.0
        };
        let dx = (cursor.0 - self.cursor.0) / scale;
        let dy = (self.cursor.1 - cursor.1) / scale;
        if forward.is_finite() && left.is_finite() && y_axis.is_finite() {
            self.hidden_offset += (left * -dx + y_axis * dy) * 0.0075;
        }
        self.cursor = cursor;
        let point = camera + self.hidden_offset;
        if point.is_finite() { point } else { camera }
    }
}

/// The linkset of root `root_id`, while the prim `idx` is still part of it.
fn still_linked(world: &World, idx: usize, root_id: Uuid) -> Option<usize> {
    let (idx, _) = root(world, idx)?;
    (world.objects.get(idx)?.full_id == root_id).then_some(idx)
}

/// The prim a Pay or Buy window was opened on, while the simulator still
/// gives it, and the object paid or bought (the root for Buy), the number it
/// had: `Interactions::confirm` pays or buys no other, `ObjectBuy` naming the
/// object by that number alone. A renumbered one (a region restarted, an
/// object that crossed a border) leaves a window that can only be closed.
fn clicked_prim(world: &World, target: &Target) -> Option<usize> {
    let named = |key: &ObjKey, id: Uuid| {
        world
            .objects
            .index_of(key)
            .filter(|&i| world.objects.get(i).is_some_and(|o| o.full_id == id))
    };
    named(&target.key, target.object)?;
    named(&target.clicked, target.clicked_id)
}

impl Interactions {
    /// The objects whose Pay, Buy or Open window is up, whole linksets
    /// (true = root colour), for the outline that says which object the
    /// window is about. LLToolPie::handleLeftClickPick (Firestorm,
    /// indra/newview/lltoolpie.cpp, through LLToolSelect, lltoolselect.cpp)
    /// selects the linkset for these three actions, "Edit linked" or not, and
    /// the windows (LLFloaterPay, LLFloaterBuy, LLFloaterBuyContents,
    /// LLFloaterOpenObject: llfloaterpay.cpp, llfloaterbuy.cpp,
    /// llfloaterbuycontents.cpp, llfloateropenobject.cpp) hold that selection
    /// until they close. A payment made ends it, even while the terminal
    /// still shows it (`paid`).
    ///
    /// Only an outline here: nothing is selected for the build tools, and it
    /// stays as long as the window does, where Firestorm drops the selection,
    /// not the window, once the avatar is too far
    /// (LLSelectMgr::deselectAllIfTooFar, llselectmgr.cpp). RLVa's part of
    /// that rule holds: under @interact only a HUD keeps it.
    ///
    /// An object relinked while its window is up loses the outline once it is
    /// not the one the window names: the prim clicked for Pay and Buy, found
    /// as `confirm` finds it (`clicked_prim`), the root for Open, whose
    /// contents are listed. The outline says which object the window is
    /// about, not that `confirm` will accept it.
    ///
    /// None in mouselook, which ends the selection in Firestorm
    /// (LLAgentCamera::changeCameraToMouselook, llagentcamera.cpp) and puts
    /// the windows away: here both come back after it.
    pub fn outline(&self, world: &World, mouselook: bool) -> Vec<(usize, bool)> {
        if mouselook {
            return Vec::new();
        }
        let dialog = self
            .dialog
            .as_ref()
            .and_then(|d| Some((clicked_prim(world, &d.target)?, d.target.root)));
        let contents = self
            .contents
            .as_ref()
            .and_then(|c| Some((world.objects.index_of_uuid(&c.target.object)?, c.target.root)));
        let roots: Vec<ObjKey> = dialog
            .into_iter()
            .chain(contents)
            .filter_map(|(prim, root)| still_linked(world, prim, root))
            .filter(|&idx| crate::build::rlva_keeps_menu_selection(world, idx))
            .filter_map(|idx| Some(world.objects.get(idx)?.key))
            .collect();
        crate::build::highlighted_of(world, &roots, false)
    }

    /// The L$ a refused confirmation was missing, once.
    pub fn take_shortfall(&mut self) -> Option<i32> {
        self.shortfall.take()
    }

    pub fn on_purchase_inventory(&mut self, object: Uuid, result: &Result<Vec<TaskItem>, String>) {
        if let Some(d) = &mut self.dialog
            && d.target.action == Action::Buy
            && d.target.root == object
        {
            let inventory = d.check.as_mut().map_or(&mut d.inventory, |c| &mut c.inventory);
            *inventory = Some(result.clone());
        }
    }
    pub fn on_contents(&mut self, object: Uuid, mut result: Result<Vec<aurora_net::inventory::InvItem>, String>) {
        if let Some(c) = &mut self.contents
            && c.target.object == object
        {
            // The Open window lists the contents by name, numbers by value,
            // like LLPanelObjectInventory's folder view (LLInventorySort,
            // indra/newview/llfolderviewmodelinventory.cpp).
            if let Ok(items) = &mut result {
                items.sort_by_cached_key(|i| crate::natural_order::key(&i.name));
            }
            c.result = Some(result);
        }
    }
    pub fn hover_request(&mut self, target: Target) -> Option<NetCommand> {
        if !matches!(target.action, Action::Buy | Action::Open) {
            return None;
        }
        self.tip_request(target.key.region, target.root)
    }

    /// ObjectPropertiesFamily of a hovered root (LLSelectMgr::setHoverObject
    /// asks it as the pointer comes on it): at most every 5 s while it has
    /// not answered, every 30 s once it has.
    pub fn tip_request(&mut self, handle: aurora_net::RegionHandle, root: Uuid) -> Option<NetCommand> {
        let now = Instant::now();
        let wait = Duration::from_secs(if self.props.contains_key(&root) { 30 } else { 5 });
        if self.requested.get(&root).is_some_and(|t| now.duration_since(*t) < wait) {
            return None;
        }
        self.requested.insert(root, now);
        Some(NetCommand::RequestObjectProperties { handle, object: root })
    }

    /// The Pay or Buy window of `target`, and what is asked about its object:
    /// `open_checked` puts the check in front of it.
    fn open(&mut self, target: Target) -> Vec<NetCommand> {
        self.paid = None;
        self.dialog = Some(Dialog {
            target,
            props: None,
            amount: if self.last_amount > 0 {
                self.last_amount.to_string()
            } else {
                String::new()
            },
            prices: None,
            inventory: None,
            error: None,
            opened: Instant::now(),
            check: None,
        });
        let mut out = vec![NetCommand::RequestObjectProperties {
            handle: target.key.region,
            object: target.root,
        }];
        if target.action == Action::Pay {
            out.push(NetCommand::RequestPayPrice {
                handle: target.key.region,
                object: target.object,
            });
        } else if target.action == Action::Buy {
            out.push(NetCommand::RequestTaskInventory {
                handle: target.key.region,
                local_id: target.key.local_id,
                object: target.root,
            });
        }
        out
    }

    /// A window as it is once the region has confirmed its object.
    #[cfg(test)]
    pub(crate) fn open_unchecked(&mut self, target: Target) {
        self.open(target);
    }

    pub fn on_properties(&mut self, props: &[ObjectProps]) {
        for p in props {
            self.props.insert(p.object_id, p.clone());
            if let Some(d) = &mut self.dialog
                && d.target.root == p.object_id
            {
                let props = d.check.as_mut().map_or(&mut d.props, |c| &mut c.props);
                props.get_or_insert_with(|| p.clone());
            }
        }
    }

    pub fn on_prices(&mut self, object: Uuid, default: i32, buttons: Vec<i32>) {
        if let Some(d) = &mut self.dialog
            && d.target.action == Action::Pay
            && d.target.object == object
        {
            let prices = d.check.as_mut().map_or(&mut d.prices, |c| &mut c.prices);
            // llSetPayPrice: -1 hides the entry, -2 keeps its default; other
            // values select their absolute value (LLFloaterPay::processPayPriceReply).
            // The first answer only: Area Search may have asked too, and a
            // second one would write over the amount being typed.
            if prices.is_none() && default != -1 && default != -2 {
                d.amount = default.saturating_abs().to_string();
            }
            *prices = Some((default, buttons.into_iter().take(4).collect()));
        }
    }

    /// Recheck object identity/flags and sale before producing a transaction.
    /// ObjectBuy carries the confirmed sale info; the simulator rejects a changed price.
    pub fn confirm(&mut self, world: &World, amount: Option<i32>) -> Option<NetCommand> {
        let d = self.dialog.as_mut().filter(|d| d.check.is_none())?;
        let idx = clicked_prim(world, &d.target)?;
        // LLFloaterPay::give pays the selected prim regardless of its normal
        // click action, and LLFloaterBuy buys the selection: a payment, or a
        // purchase chosen from a menu, rechecks its eligibility itself.
        let current = if d.target.action == Action::Pay || d.target.menu {
            menu_target(world, idx, d.target.action)?
        } else {
            target(world, idx, &self.props)?
        };
        if current.action != d.target.action || current.object != d.target.object || current.root != d.target.root {
            return None;
        }
        let p = d.props.as_ref()?;
        if let Some(latest) = self.props.get(&d.target.root)
            && (latest.owner_id != p.owner_id
                || (d.target.action == Action::Buy && (latest.sale_type != p.sale_type || latest.sale_price != p.sale_price)))
        {
            d.error = Some(aurora_i18n::tr!("interaction-the-offer-or-owner-has-changed-close-and-try").into());
            return None;
        }
        let price = match d.target.action {
            Action::Buy => p.sale_price,
            Action::Pay => amount?,
            _ => return None,
        };
        if price < 0 || (d.target.action == Action::Pay && (price == 0 || d.prices.is_none())) {
            return None;
        }
        // give_money / can_afford_transaction: short of L$, the Buy L$ window
        // opens for what is missing (an unknown balance counts as 0, like
        // the status bar's); the dialog stays open to try again
        let balance = world.balance.unwrap_or(0);
        if price > balance {
            self.shortfall = Some(price - balance.max(0));
            return None;
        }
        let out = if d.target.action == Action::Buy {
            if !(1..=3).contains(&p.sale_type) {
                return None;
            }
            if p.sale_type == 3
                && !d.inventory.as_ref().is_some_and(|r| {
                    r.as_ref()
                        .is_ok_and(|items| items.iter().any(|item| purchase_item(item, world.agent_id, 3)))
                })
            {
                return None;
            }
            let folder = if p.sale_type == 3 {
                world.inventory.root
            } else {
                world
                    .inventory
                    .folders
                    .values()
                    .find(|f| !f.library && f.info.type_default == 6)
                    .map(|f| f.info.id)
                    .unwrap_or(world.inventory.root)
            };
            if folder.is_nil() {
                d.error = Some(aurora_i18n::tr!("interaction-the-objects-folder-is-not-available-yet").into());
                return None;
            }
            NetCommand::BuyObject {
                handle: d.target.key.region,
                local_id: d.target.key.local_id,
                folder,
                sale_type: p.sale_type,
                price,
                // packAgentGroupAndCatID reads gAgent.getGroupID() when the
                // purchase is sent: the active group now, nil for none
                group_id: world.groups.active,
            }
        } else {
            let (default, buttons) = d.prices.as_ref()?;
            if *default == -1 && !buttons.contains(&price) {
                return None;
            }
            self.last_amount = price;
            NetCommand::PayObject {
                handle: d.target.key.region,
                object: d.target.object,
                amount: price,
                description: p.name.clone(),
            }
        };
        // the dialog of a payment stays at hand for the terminal of the
        // Aurora look (`paid`); a purchase's is done with
        let done = self.dialog.take();
        self.paid = done.filter(|d| d.target.action == Action::Pay);
        Some(out)
    }
}

/// LLFloaterBuy / LLFloaterBuyContents::inventoryChanged: only transferable
/// items are delivered; a contents sale also requires the seller to copy them.
pub fn purchase_item(item: &TaskItem, buyer: Uuid, sale_type: u8) -> bool {
    !item.is_folder
        && item.asset_type >= 0
        && ((!item.group_owned && item.owner_id == buyer) || item.owner_mask & perm::TRANSFER != 0)
        && (sale_type != 3 || item.owner_mask & perm::COPY != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn world() -> World {
        let mut w = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for ev in crate::demo::events() {
            w.apply(ev);
        }
        for ev in crate::demo::action_events() {
            w.apply(ev);
        }
        w
    }
    #[test]
    fn inheritance_overrides_disabled_and_attachments() {
        let mut w = world();
        let root_idx = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child_idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let props = HashMap::new();
        assert_eq!(target(&w, child_idx, &props).unwrap().action, Action::Buy);
        w.objects.get_mut(child_idx).unwrap().click_action = 3;
        w.objects.get_mut(child_idx).unwrap().update_flags = 1 << 9;
        assert_eq!(target(&w, child_idx, &props).unwrap().action, Action::Pay);
        w.objects.get_mut(child_idx).unwrap().click_action = 8;
        assert_eq!(target(&w, child_idx, &props).unwrap().action, Action::Disabled);
        w.objects.get_mut(child_idx).unwrap().click_action = 0;
        w.objects.get_mut(root_idx).unwrap().click_action = 8;
        assert!(target(&w, child_idx, &props).is_none());
        w.objects.get_mut(root_idx).unwrap().parent_id = 9000;
        assert!(target(&w, child_idx, &props).is_none());
    }
    #[test]
    fn ctrl_click_touches_a_scripted_prim_whatever_its_click_action() {
        use crate::ui::context::flags::HANDLE_TOUCH;
        let mut w = world();
        let root_idx = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child_idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let set = |w: &mut World, idx: usize, action: u8, flags: u32| {
            let o = w.objects.get_mut(idx).unwrap();
            o.click_action = action;
            o.update_flags = flags;
        };
        let props = HashMap::new();
        for action in [
            code::NONE,
            code::SIT,
            code::BUY,
            code::PAY,
            code::OPEN,
            code::PLAY,
            code::OPEN_MEDIA,
            code::ZOOM,
        ] {
            set(&mut w, root_idx, action, HANDLE_TOUCH);
            set(&mut w, child_idx, code::NONE, 0);
            // the script of the root answers for its child, which stays the
            // prim touched (llDetectedLinkNumber)
            for idx in [root_idx, child_idx] {
                let t = touch_target(&w, idx).unwrap();
                assert_eq!(t.action, Action::Touch, "click action {action}");
                assert_eq!(t.object, w.objects.get(idx).unwrap().full_id);
                assert_eq!(t.root, w.objects.get(root_idx).unwrap().full_id);
            }
        }
        // the plain click still sits
        set(&mut w, root_idx, code::SIT, HANDLE_TOUCH);
        assert_eq!(target(&w, child_idx, &props).unwrap().action, Action::Sit);
        // no script, no physics: nothing to touch, and no sitting either
        set(&mut w, root_idx, code::SIT, 0);
        assert!(touch_target(&w, root_idx).is_none());
        assert!(touch_target(&w, child_idx).is_none());
        set(&mut w, root_idx, code::SIT, USE_PHYSICS);
        assert_eq!(touch_target(&w, child_idx).unwrap().action, Action::Grab);
        // Disabled refuses the touch, Ignore is never picked
        set(&mut w, root_idx, code::NONE, HANDLE_TOUCH);
        for action in [code::DISABLED, code::IGNORE] {
            set(&mut w, child_idx, action, HANDLE_TOUCH);
            assert!(touch_target(&w, child_idx).is_none());
        }
    }
    #[test]
    fn a_double_click_takes_a_scripted_prim_but_not_one_we_wear_nor_our_seat() {
        use crate::autopilot::object_takes_double_click;
        let mut w = world();
        let props = HashMap::new();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let o = w.objects.get_mut(idx).unwrap();
        o.click_action = code::NONE;
        o.update_flags = crate::ui::context::flags::HANDLE_TOUCH;
        let pick = |w: &World| double_click_pick(w, idx, target(w, idx, &props).as_ref());
        // a touch script in world: the setting decides
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Touch);
        assert!(object_takes_double_click(pick(&w), true));
        assert!(!object_takes_double_click(pick(&w), false));
        // the same prim worn by us keeps its touch ("Don't teleport to self")
        let me = w.objects.index_of_uuid(&w.agent_id).unwrap();
        let me = w.objects.get(me).unwrap().key.local_id;
        w.objects.get_mut(idx).unwrap().parent_id = me;
        assert!(own_attachment(&w, idx));
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Touch);
        assert!(pick(&w).hud_or_self);
        assert!(!object_takes_double_click(pick(&w), true));
        // a Sit prim: no Sit target once we sit on it, still refused
        let o = w.objects.get_mut(idx).unwrap();
        o.parent_id = 0;
        o.click_action = code::SIT;
        o.update_flags = 0;
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Sit);
        assert!(!object_takes_double_click(pick(&w), true));
        w.agent.seated = true;
        assert!(target(&w, idx, &props).is_none());
        assert!(!object_takes_double_click(pick(&w), true));
        assert!(!object_takes_double_click(pick(&w), false));
        // a prim without any click action: the ground path goes on
        w.objects.get_mut(idx).unwrap().click_action = code::NONE;
        assert!(object_takes_double_click(pick(&w), false));
    }

    #[test]
    fn a_hud_without_touch_or_physics_leaves_the_press_to_scripts_even_disabled() {
        // world_press sends LBUTTON_DOWN / UP to the scripts that took the
        // button unless the HUD takes the press (#6228, LLToolPie: neither
        // touchable nor physical; no click action on attachments).
        let mut w = world();
        for ev in crate::demo::hud::events() {
            w.apply(ev);
        }
        let props = HashMap::new();
        let idx = w.objects.index_of_uuid(&crate::demo::hud::object(31, false).full_id).unwrap();
        assert!(w.objects.worn_on_hud(idx));
        let takes = |w: &World| target(w, idx, &props).is_some_and(|t| hud_takes_press(&t));
        // a touch script takes it
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Touch);
        assert!(takes(&w));
        // an empty HUD does not
        let o = w.objects.get_mut(idx).unwrap();
        o.update_flags &= !crate::ui::context::flags::HANDLE_TOUCH;
        o.click_action = code::NONE;
        assert!(target(&w, idx, &props).is_none());
        assert!(!takes(&w), "an empty HUD leaves the press to scripts");
        // nor a Disabled one, as the grid's vehicle HUD (click_action 8)
        w.objects.get_mut(idx).unwrap().click_action = code::DISABLED;
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Disabled);
        assert!(!takes(&w), "a Disabled HUD leaves the press to scripts");
        // Disabled silences its touch script too (handleLeftClickPick's
        // `touchable` needs a click action other than Disabled)
        w.objects.get_mut(idx).unwrap().update_flags |= crate::ui::context::flags::HANDLE_TOUCH;
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Disabled);
        assert!(!takes(&w), "a Disabled HUD with a touch script leaves it too");
        w.objects.get_mut(idx).unwrap().update_flags &= !crate::ui::context::flags::HANDLE_TOUCH;
        // a physical HUD is grabbed, Disabled or not
        w.objects.get_mut(idx).unwrap().update_flags |= USE_PHYSICS;
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Grab);
        assert!(takes(&w));
    }

    #[test]
    fn world_click_other_residents_attachment_needs_touch_and_edits_nothing() {
        let mut w = world();
        let (wearer, owner) = w
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != w.agent_id)
            .map(|(_, o)| (o.key.local_id, o.full_id))
            .expect("another demo resident");
        let root_idx = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child_idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let root = w.objects.get_mut(root_idx).unwrap();
        root.parent_id = wearer;
        root.owner_id = owner;
        root.update_flags = 1 << 7;
        let props = HashMap::new();
        for idx in [root_idx, child_idx] {
            let picked = w.objects.get(idx).unwrap();
            let result = target(&w, idx, &props).expect("scripted attachment");
            assert_eq!(result.action, Action::Touch);
            assert_eq!(result.clicked, picked.key);
            assert_eq!(result.key, picked.key, "ObjectGrab and ObjectDeGrab address the clicked prim");
            assert_eq!(result.root, crate::demo::action_id(971));
            // selectable to look at, as in the Legacy Viewer, never to change
            assert!(crate::build::selectable(&w, idx));
            assert!(crate::build::worn_by_other(&w, idx));
        }
        w.objects.get_mut(root_idx).unwrap().update_flags = 0;
        assert!(target(&w, child_idx, &props).is_none());
    }
    #[test]
    fn every_wire_action_and_default_touch_physics_and_open_permissions() {
        let mut w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let props = HashMap::new();
        w.objects.get_mut(idx).unwrap().update_flags = (1 << 7) | (1 << 9) | (1 << 5);
        for (code, expected) in [
            (0, Action::Touch),
            (1, Action::Sit),
            (2, Action::Buy),
            (3, Action::Pay),
            (4, Action::Open),
            (5, Action::Play),
            (6, Action::OpenMedia),
            (7, Action::Zoom),
            (8, Action::Disabled),
        ] {
            w.objects.get_mut(idx).unwrap().click_action = code;
            assert_eq!(target(&w, idx, &props).unwrap().action, expected);
            assert_eq!(cursor_action(&w, idx, &props), (code != 8).then_some(expected));
        }
        w.objects.get_mut(idx).unwrap().click_action = code::IGNORE;
        assert!(target(&w, idx, &props).is_none());
        w.objects.get_mut(idx).unwrap().click_action = code::NONE;
        w.objects.get_mut(idx).unwrap().update_flags = 1;
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Grab);
        w.objects.get_mut(idx).unwrap().click_action = code::DISABLED;
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Grab);
        assert_eq!(cursor_action(&w, idx, &props), Some(Action::Grab));
        w.objects.get_mut(idx).unwrap().click_action = code::NONE;
        w.objects.get_mut(idx).unwrap().update_flags = 0;
        assert!(target(&w, idx, &props).is_none());
        w.objects.get_mut(idx).unwrap().click_action = code::OPEN;
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Open);
        assert!(cursor_action(&w, idx, &props).is_none());
        w.objects.get_mut(idx).unwrap().update_flags = (1 << 5) | (1 << 11);
        assert!(!allow_open(&w, idx));
        w.objects.get_mut(idx).unwrap().update_flags = 1 << 2;
        assert!(allow_open(&w, idx));
        w.objects.get_mut(idx).unwrap().click_action = code::PLAY;
        w.parcel = None;
        assert!(cursor_action(&w, idx, &props).is_none());
    }
    #[test]
    fn disabled_root_does_not_disable_children_and_ignore_is_per_prim() {
        let mut w = world();
        let root = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let props = HashMap::new();
        w.objects.get_mut(root).unwrap().click_action = code::DISABLED;
        w.objects.get_mut(child).unwrap().update_flags = 1 << 7;
        assert_eq!(target(&w, child, &props).unwrap().action, Action::Touch);
        w.objects.get_mut(root).unwrap().click_action = code::IGNORE;
        assert_eq!(target(&w, child, &props).unwrap().action, Action::Touch);
        assert!(cursor_action(&w, child, &props).is_none());
        w.objects.get_mut(root).unwrap().click_action = code::BUY;
        w.objects.get_mut(child).unwrap().click_action = code::IGNORE;
        assert!(target(&w, child, &props).is_none());
        w.objects.get_mut(root).unwrap().parent_id = 9000;
        w.objects.get_mut(child).unwrap().click_action = code::SIT;
        assert_eq!(target(&w, child, &props).unwrap().action, Action::Touch);
    }

    pub(super) fn index(w: &World, local_id: u32) -> usize {
        w.objects.index_of_uuid(&crate::demo::action_id(local_id)).unwrap()
    }

    fn contents_of(target: Target) -> Contents {
        Contents {
            target,
            result: None,
            opened: Instant::now(),
        }
    }

    #[test]
    fn an_open_window_outlines_its_whole_object_until_it_closes() {
        let w = world();
        let mut state = Interactions::default();
        assert!(state.outline(&w, false).is_empty());

        // Pay
        let pay = index(&w, 972);
        state.open(target(&w, pay, &state.props).unwrap());
        assert_eq!(state.outline(&w, false), vec![(pay, true)]);

        // Buy, clicked on a child: the root and the child
        let (root, child) = (index(&w, 971), index(&w, 974));
        state.open(target(&w, child, &state.props).unwrap());
        assert_eq!(state.outline(&w, false), vec![(root, true), (child, false)]);
        state.dialog = None;
        assert!(state.outline(&w, false).is_empty());

        // Open, beside a Pay window of its own
        let open = index(&w, 976);
        state.contents = Some(contents_of(target(&w, open, &state.props).unwrap()));
        assert_eq!(state.outline(&w, false), vec![(open, true)]);
        state.open(target(&w, pay, &state.props).unwrap());
        assert_eq!(state.outline(&w, false), vec![(pay, true), (open, true)]);
        // mouselook puts the windows away, and the outlines with them
        assert!(state.outline(&w, true).is_empty());
        // both windows on one object: outlined once
        state.contents = Some(contents_of(menu_target(&w, pay, Action::Open).unwrap()));
        assert_eq!(state.outline(&w, false), vec![(pay, true)]);
        state.dialog = None;
        state.contents = None;
        assert!(state.outline(&w, false).is_empty());
    }

    #[test]
    fn a_window_from_the_menu_outlines_the_linkset_of_the_paid_child() {
        let mut w = world();
        let (root, child) = (index(&w, 971), index(&w, 974));
        w.objects.get_mut(child).unwrap().update_flags |= 1 << 9;
        let mut state = Interactions::default();
        state.open(menu_target(&w, child, Action::Pay).unwrap());
        assert_eq!(state.outline(&w, false), vec![(root, true), (child, false)]);
    }

    #[test]
    fn a_payment_made_or_an_object_gone_ends_the_outline() {
        let mut w = world();
        w.balance = Some(100);
        let pay = index(&w, 972);
        let mut state = Interactions::default();
        let t = target(&w, pay, &state.props).unwrap();
        state.open(t);
        state.on_properties(&[ObjectProps {
            object_id: t.root,
            name: "Tip jar".into(),
            ..Default::default()
        }]);
        state.on_prices(t.object, -1, vec![20]);
        assert!(state.confirm(&w, Some(20)).is_some());
        assert!(state.paid.is_some(), "the terminal still shows the payment");
        assert!(state.outline(&w, false).is_empty());

        state.open(t);
        assert_eq!(state.outline(&w, false).len(), 1);
        w.apply(aurora_net::NetEvent::ObjectsKilled {
            handle: t.clicked.region,
            local_ids: vec![t.clicked.local_id],
        });
        assert!(state.outline(&w, false).is_empty());
    }

    /// The outline never shows another object than the window's: gone once the
    /// linkset it was opened on is no longer that one.
    #[test]
    fn an_object_relinked_under_its_window_loses_the_outline() {
        fn relink(w: &mut World, local_id: u32, parent_id: u32) {
            for event in crate::demo::action_events() {
                if let aurora_net::NetEvent::ObjectUpdates { handle, objects } = event
                    && let Some(mut update) = objects.into_iter().find(|o| o.local_id == local_id)
                {
                    update.parent_id = parent_id;
                    w.apply(aurora_net::NetEvent::ObjectUpdates {
                        handle,
                        objects: vec![update],
                    });
                    return;
                }
            }
            panic!("no demo object {local_id}");
        }
        let mut w = world();
        let (root, child) = (index(&w, 971), index(&w, 974));
        w.objects.get_mut(child).unwrap().update_flags |= 1 << 9;
        let (mut buy, mut pay, mut open) = (Interactions::default(), Interactions::default(), Interactions::default());
        buy.open(target(&w, child, &buy.props).unwrap());
        pay.open(menu_target(&w, child, Action::Pay).unwrap());
        open.contents = Some(contents_of(menu_target(&w, child, Action::Open).unwrap()));
        for state in [&buy, &pay, &open] {
            assert_eq!(state.outline(&w, false), vec![(root, true), (child, false)]);
        }

        // the child clicked is unlinked: an object of its own, that Pay and
        // Buy refuse; the contents listed are still the root's
        relink(&mut w, 974, 0);
        let root = index(&w, 971);
        assert!(buy.outline(&w, false).is_empty());
        assert!(pay.outline(&w, false).is_empty());
        assert_eq!(open.outline(&w, false), vec![(root, true)]);

        // the root is linked under another object: that one is not outlined
        relink(&mut w, 971, 972);
        assert!(open.outline(&w, false).is_empty());
        relink(&mut w, 971, 0);
        assert_eq!(open.outline(&w, false), vec![(index(&w, 971), true)]);
    }

    /// The simulator sends the demo object `id` again, under another number
    /// and parent.
    fn renumber(w: &mut World, id: Uuid, local_id: u32, parent_id: u32) {
        for event in crate::demo::action_events() {
            if let aurora_net::NetEvent::ObjectUpdates { handle, objects } = event
                && let Some(mut update) = objects.into_iter().find(|o| o.full_id == id)
            {
                update.local_id = local_id;
                update.parent_id = parent_id;
                w.apply(aurora_net::NetEvent::ObjectUpdates {
                    handle,
                    objects: vec![update],
                });
                return;
            }
        }
        panic!("no demo object {id}");
    }

    /// Buy names the root by its number: once the root has another one, the
    /// old number could be another object's. The prim clicked keeps its own
    /// here, still linked to that root.
    #[test]
    fn a_renumbered_root_is_neither_bought_nor_outlined() {
        let mut w = world();
        w.balance = Some(100);
        let (root, child) = (index(&w, 971), index(&w, 974));
        let mut buy = Interactions::default();
        let t = target(&w, child, &buy.props).unwrap();
        buy.open(t);
        buy.on_properties(&[ObjectProps {
            object_id: t.root,
            sale_type: 2,
            sale_price: 10,
            ..Default::default()
        }]);
        assert_eq!(buy.outline(&w, false), vec![(root, true), (child, false)]);

        renumber(&mut w, t.root, 9971, 0);
        renumber(&mut w, t.clicked_id, 974, 9971);
        let now = target(&w, child, &buy.props).unwrap();
        assert_eq!(
            (now.clicked, now.root, now.key.local_id),
            (t.clicked, t.root, 9971),
            "the same linkset"
        );
        assert!(buy.confirm(&w, None).is_none());
        assert!(buy.outline(&w, false).is_empty());

        renumber(&mut w, t.root, 971, 0);
        renumber(&mut w, t.clicked_id, 974, 971);
        assert_eq!(buy.outline(&w, false), vec![(root, true), (child, false)]);
        assert!(matches!(buy.confirm(&w, None), Some(NetCommand::BuyObject { local_id: 971, .. })));
    }

    /// The simulator can give a prim another number: `confirm` then refuses
    /// the window opened on the old one, which must not stay outlined.
    #[test]
    fn a_renumbered_prim_loses_the_outline_of_the_window_confirm_refuses() {
        let mut w = world();
        w.balance = Some(100);
        let (root, child) = (index(&w, 971), index(&w, 974));
        w.objects.get_mut(child).unwrap().update_flags |= 1 << 9;
        let (mut buy, mut pay, mut open) = (Interactions::default(), Interactions::default(), Interactions::default());
        buy.open(target(&w, child, &buy.props).unwrap());
        let t = menu_target(&w, child, Action::Pay).unwrap();
        pay.open(t);
        pay.on_properties(&[ObjectProps {
            object_id: t.root,
            name: "Tip jar".into(),
            ..Default::default()
        }]);
        pay.on_prices(t.object, -1, vec![20]);
        open.contents = Some(contents_of(menu_target(&w, child, Action::Open).unwrap()));
        for state in [&buy, &pay, &open] {
            assert_eq!(state.outline(&w, false), vec![(root, true), (child, false)]);
        }

        renumber(&mut w, t.clicked_id, 9974, 971);
        w.objects.get_mut(child).unwrap().update_flags |= 1 << 9;
        assert_eq!(w.objects.index_of_uuid(&t.clicked_id), Some(child), "the same prim, still linked");
        assert!(pay.confirm(&w, Some(20)).is_none());
        assert!(pay.outline(&w, false).is_empty());
        assert!(buy.outline(&w, false).is_empty());
        // the Open window lists the root's contents by its id
        assert_eq!(open.outline(&w, false), vec![(root, true), (child, false)]);

        renumber(&mut w, t.clicked_id, t.clicked.local_id, 971);
        w.objects.get_mut(child).unwrap().update_flags |= 1 << 9;
        assert_eq!(pay.outline(&w, false), vec![(root, true), (child, false)]);
        assert!(pay.confirm(&w, Some(20)).is_some());
    }

    /// LLSelectMgr::deselectAllIfTooFar: @interact leaves only a HUD.
    #[test]
    fn rlva_interact_leaves_the_outline_of_a_hud_only() {
        let mut w = world();
        for event in crate::demo::worn::events().into_iter().chain(crate::demo::hud::events()) {
            w.apply(event);
        }
        let pay = index(&w, 972);
        let mut state = Interactions::default();
        state.open(target(&w, pay, &state.props).unwrap());
        let restrict = |w: &mut World, text: &str| {
            w.rlva.receive(&aurora_net::ChatMessage {
                from_name: "Test object".to_owned(),
                source_id: Uuid::from_u128(1),
                owner_id: Uuid::from_u128(2),
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: text.to_owned(),
            })
        };
        // RLVa off: the restriction does not exist
        w.rlva.configure(false);
        restrict(&mut w, "@interact=n");
        assert_eq!(state.outline(&w, false), vec![(pay, true)]);

        w.rlva.configure(true);
        assert_eq!(state.outline(&w, false), vec![(pay, true)]);
        assert!(restrict(&mut w, "@interact=n"));
        assert!(state.outline(&w, false).is_empty());

        let hud = w
            .objects
            .index_of_uuid(&crate::demo::hud::object(31, false).full_id)
            .expect("the demo HUD");
        assert!(w.hud_root(hud).is_some());
        state.contents = Some(contents_of(menu_target(&w, hud, Action::Open).unwrap()));
        let outlined = state.outline(&w, false);
        assert!(!outlined.is_empty());
        assert!(outlined.iter().all(|&(idx, _)| w.hud_root(idx).is_some()));

        assert!(restrict(&mut w, "@interact=y"));
        assert!(state.outline(&w, false).contains(&(pay, true)));
    }
    #[test]
    fn no_sale_no_money_and_price_reply_for_another_object() {
        let mut w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(972)).unwrap();
        let mut state = Interactions::default();
        let t = target(&w, idx, &state.props).unwrap();
        state.open(t);
        state.on_prices(Uuid::nil(), 20, vec![20]);
        assert!(state.dialog.as_ref().unwrap().prices.is_none());
        w.objects.get_mut(idx).unwrap().update_flags = 0;
        assert!(target(&w, idx, &state.props).is_none());
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        state.on_properties(&[ObjectProps {
            object_id: crate::demo::action_id(971),
            sale_type: 0,
            ..Default::default()
        }]);
        assert!(target(&w, idx, &state.props).is_none());
    }
    #[test]
    fn a_second_price_answer_keeps_the_amount_typed() {
        let w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(972)).unwrap();
        let mut state = Interactions::default();
        let t = target(&w, idx, &state.props).unwrap();
        state.open(t);
        state.on_prices(t.object, 20, vec![20]);
        assert_eq!(state.dialog.as_ref().unwrap().amount, "20", "filled in by the first answer");
        state.dialog.as_mut().unwrap().amount = "75".into();
        // the answer to Area Search's own question
        state.on_prices(t.object, 30, vec![30, 40]);
        let d = state.dialog.as_ref().unwrap();
        assert_eq!(d.amount, "75");
        assert_eq!(d.prices, Some((30, vec![30, 40])), "the buttons are up to date");
    }
    #[test]
    fn confirmation_is_required_and_sends_the_clicked_prim() {
        let mut w = world();
        w.balance = Some(100);
        let mut state = Interactions::default();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(972)).unwrap();
        let t = target(&w, idx, &state.props).unwrap();
        let requests = state.open(t);
        assert!(
            requests
                .iter()
                .all(|c| matches!(c, NetCommand::RequestPayPrice { .. } | NetCommand::RequestObjectProperties { .. }))
        );
        assert!(state.confirm(&w, Some(20)).is_none());
        state.on_properties(&[ObjectProps {
            object_id: t.root,
            name: "Test".into(),
            ..Default::default()
        }]);
        state.on_prices(t.object, -1, vec![20]);
        assert!(state.confirm(&w, Some(30)).is_none());
        assert!(state.confirm(&w, Some(200)).is_none());
        assert!(matches!(state.confirm(&w, Some(20)), Some(NetCommand::PayObject { object, amount: 20, .. }) if object == t.object));
        assert!(state.confirm(&w, Some(20)).is_none());
    }
    #[test]
    fn menu_payments_do_not_require_a_pay_click_action() {
        let mut w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(972)).unwrap();
        for action in 0..=9 {
            w.objects.get_mut(idx).unwrap().click_action = action;
            let mut state = Interactions::default();
            let t = menu_target(&w, idx, Action::Pay).expect("the object takes money");
            state.open(t);
            state.on_properties(&[ObjectProps {
                object_id: t.root,
                name: "Tip jar".into(),
                ..Default::default()
            }]);
            state.on_prices(t.object, 10, vec![1, 5, 10, 20]);
            assert!(
                matches!(state.confirm(&w, Some(10)), Some(NetCommand::PayObject { object, amount: 10, .. }) if object == t.clicked_id),
                "context-menu payment with click action {action}"
            );
            assert!(state.dialog.is_none());
            assert!(state.confirm(&w, Some(10)).is_none(), "a payment cannot be sent twice");
        }
    }
    #[test]
    fn linked_menu_payments_query_and_pay_the_clicked_prim() {
        let mut w = world();
        let root = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        for (root_takes_money, child_takes_money) in [(true, false), (false, true), (true, true)] {
            w.objects.get_mut(root).unwrap().update_flags = u32::from(root_takes_money) << 9;
            w.objects.get_mut(child).unwrap().update_flags = u32::from(child_takes_money) << 9;
            let mut state = Interactions::default();
            let t = menu_target(&w, child, Action::Pay).unwrap();
            assert_eq!(t.object, crate::demo::action_id(974));
            let requests = state.open(t);
            assert!(
                requests
                    .iter()
                    .any(|c| matches!(c, NetCommand::RequestPayPrice { object, .. } if *object == t.clicked_id))
            );
            assert!(
                requests
                    .iter()
                    .any(|c| matches!(c, NetCommand::RequestObjectProperties { object, .. } if *object == t.root))
            );
            state.on_properties(&[ObjectProps {
                object_id: t.root,
                name: "Linked tip jar".into(),
                ..Default::default()
            }]);
            state.on_prices(t.root, 10, vec![10]);
            assert!(state.confirm(&w, Some(10)).is_none(), "only the clicked prim's prices apply");
            state.on_prices(t.object, -1, vec![10]);
            assert!(
                matches!(state.confirm(&w, Some(10)), Some(NetCommand::PayObject { object, handle, amount: 10, description })
                if object == t.clicked_id && handle == t.clicked.region && description == "Linked tip jar")
            );
        }
        w.objects.get_mut(root).unwrap().update_flags = 0;
        w.objects.get_mut(child).unwrap().update_flags = 0;
        assert!(menu_target(&w, child, Action::Pay).is_none());
    }
    #[test]
    fn menu_payments_recheck_identity_money_flags_and_owner() {
        let mut w = world();
        let root = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        for change in ["identity", "root", "money", "owner", "balance"] {
            let original = w.objects.get(child).unwrap();
            let (original_id, original_parent) = (original.full_id, original.parent_id);
            let root_flags = w.objects.get(root).unwrap().update_flags;
            w.objects.get_mut(root).unwrap().update_flags |= 1 << 9;
            let mut state = Interactions::default();
            let t = menu_target(&w, child, Action::Pay).unwrap();
            state.open(t);
            let mut props = ObjectProps {
                object_id: t.root,
                owner_id: Uuid::from_u128(1),
                ..Default::default()
            };
            state.on_properties(&[props.clone()]);
            state.on_prices(t.object, 10, vec![10]);
            match change {
                "identity" => w.objects.get_mut(child).unwrap().full_id = Uuid::nil(),
                "root" => w.objects.get_mut(child).unwrap().parent_id = 972,
                "money" => w.objects.get_mut(root).unwrap().update_flags &= !(1 << 9),
                "owner" => {
                    props.owner_id = Uuid::from_u128(2);
                    state.on_properties(&[props]);
                }
                "balance" => w.balance = Some(5),
                _ => unreachable!(),
            }
            assert!(state.confirm(&w, Some(10)).is_none(), "payment must reject changed {change}");
            assert!(state.dialog.is_some());
            w.objects.get_mut(child).unwrap().full_id = original_id;
            w.objects.get_mut(child).unwrap().parent_id = original_parent;
            w.objects.get_mut(root).unwrap().update_flags = root_flags;
        }
    }
    #[test]
    fn buy_root_quote_cannot_change_after_opening() {
        let w = world();
        let mut state = Interactions::default();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let t = target(&w, idx, &state.props).unwrap();
        assert_eq!(t.object, crate::demo::action_id(971));
        state.open(t);
        let mut p = ObjectProps {
            object_id: t.root,
            sale_type: 2,
            sale_price: 10,
            ..Default::default()
        };
        state.on_properties(&[p.clone()]);
        p.sale_price = 100;
        state.on_properties(&[p]);
        assert_eq!(state.dialog.as_ref().unwrap().props.as_ref().unwrap().sale_price, 10);
        assert!(state.confirm(&w, None).is_none());
        assert!(state.dialog.as_ref().unwrap().error.is_some());
    }
    #[test]
    fn buy_on_a_child_overrides_a_different_root_action_and_rechecks_the_child() {
        let mut w = world();
        let root = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        w.objects.get_mut(root).unwrap().click_action = code::NONE;
        w.objects.get_mut(child).unwrap().click_action = code::BUY;
        let mut state = Interactions::default();
        let t = target(&w, child, &state.props).unwrap();
        state.open(t);
        state.on_properties(&[ObjectProps {
            object_id: t.root,
            sale_type: 2,
            sale_price: 10,
            ..Default::default()
        }]);
        assert!(matches!(state.confirm(&w, None), Some(NetCommand::BuyObject { local_id: 971, .. })));
        state.open(t);
        state.on_properties(&[ObjectProps {
            object_id: t.root,
            sale_type: 2,
            sale_price: 10,
            ..Default::default()
        }]);
        w.objects.get_mut(child).unwrap().click_action = code::DISABLED;
        assert!(state.confirm(&w, None).is_none());
    }
    /// LLFloaterBuy buys the selection: Buy from the menu, the hover tip or
    /// Area Search completes whatever the click action (a boxed product
    /// keeps the default Touch), still rechecking identity and sale.
    #[test]
    fn menu_purchases_do_not_require_a_buy_click_action() {
        let mut w = world();
        let root = w.objects.index_of_uuid(&crate::demo::action_id(971)).unwrap();
        let child = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        for action in [code::TOUCH, code::SIT, code::PAY, code::OPEN, code::DISABLED] {
            w.objects.get_mut(root).unwrap().click_action = action;
            w.objects.get_mut(child).unwrap().click_action = action;
            let mut state = Interactions::default();
            let t = menu_target(&w, child, Action::Buy).unwrap();
            assert_eq!(t.object, crate::demo::action_id(971));
            state.open(t);
            let props = ObjectProps {
                object_id: t.root,
                sale_type: 2,
                sale_price: 10,
                ..Default::default()
            };
            state.on_properties(std::slice::from_ref(&props));
            assert!(
                matches!(
                    state.confirm(&w, None),
                    Some(NetCommand::BuyObject {
                        local_id: 971,
                        price: 10,
                        ..
                    })
                ),
                "menu purchase with click action {action}"
            );
            // the price changed since the dialog opened
            state.open(t);
            state.on_properties(std::slice::from_ref(&props));
            state.on_properties(&[ObjectProps { sale_price: 20, ..props }]);
            assert!(state.confirm(&w, None).is_none());
        }
    }

    /// give_money / can_afford_transaction: short of L$, nothing is sent
    /// and the missing amount is handed to Buy L$, once.
    #[test]
    fn a_short_balance_asks_for_the_missing_l() {
        let mut w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        for (balance, missing) in [(Some(4), 6), (Some(-3), 10), (None, 10)] {
            w.balance = balance;
            let mut state = Interactions::default();
            let t = target(&w, idx, &state.props).unwrap();
            state.open(t);
            state.on_properties(&[ObjectProps {
                object_id: t.root,
                sale_type: 2,
                sale_price: 10,
                ..Default::default()
            }]);
            assert!(state.confirm(&w, None).is_none());
            assert_eq!(state.take_shortfall(), Some(missing), "balance {balance:?}");
            assert_eq!(state.take_shortfall(), None);
            assert!(state.dialog.is_some());
            w.balance = Some(10);
            assert!(matches!(state.confirm(&w, None), Some(NetCommand::BuyObject { price: 10, .. })));
            assert_eq!(state.take_shortfall(), None);
        }
    }

    #[test]
    fn confirms_original_copy_to_objects_and_contents_to_inventory_root() {
        let w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        for sale_type in 1..=3 {
            let mut state = Interactions::default();
            let t = target(&w, idx, &state.props).unwrap();
            state.open(t);
            state.on_properties(&[ObjectProps {
                object_id: t.root,
                sale_type,
                sale_price: 10,
                ..Default::default()
            }]);
            if sale_type == 3 {
                assert!(state.confirm(&w, None).is_none());
                state.on_purchase_inventory(
                    t.root,
                    &Ok(vec![TaskItem {
                        asset_type: 6,
                        owner_mask: perm::COPY | perm::TRANSFER,
                        ..Default::default()
                    }]),
                );
            }
            let expected_folder = if sale_type == 3 {
                w.inventory.root
            } else {
                w.inventory
                    .folders
                    .values()
                    .find(|f| !f.library && f.info.type_default == 6)
                    .map(|f| f.info.id)
                    .unwrap_or(w.inventory.root)
            };
            assert!(
                matches!(state.confirm(&w, None), Some(NetCommand::BuyObject { local_id: 971, price: 10, sale_type: ty, folder, .. }) if ty == sale_type && folder == expected_folder)
            );
        }
    }

    /// OpenSim / Kitely contents buys at 0 L$ (sale type 3) still send ObjectBuy.
    #[test]
    fn confirms_zero_price_contents_buy_to_inventory_root() {
        let w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let mut state = Interactions::default();
        let t = target(&w, idx, &state.props).unwrap();
        state.open(t);
        state.on_properties(&[ObjectProps {
            object_id: t.root,
            sale_type: 3,
            sale_price: 0,
            ..Default::default()
        }]);
        state.on_purchase_inventory(
            t.root,
            &Ok(vec![TaskItem {
                asset_type: 6,
                owner_mask: perm::COPY | perm::TRANSFER,
                ..Default::default()
            }]),
        );
        assert!(matches!(
            state.confirm(&w, None),
            Some(NetCommand::BuyObject {
                local_id: 971,
                price: 0,
                sale_type: 3,
                folder,
                ..
            }) if folder == w.inventory.root
        ));
    }

    /// packAgentGroupAndCatID sends gAgent.getGroupID() when the purchase is
    /// confirmed: the bought object takes the active group of that moment,
    /// one chosen while the dialog was open included, and none without one
    /// (#2793).
    #[test]
    fn a_purchase_carries_the_active_group_at_confirmation() {
        let mut w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let land_group = Uuid::from_u128(0x2793);
        for (active, expected) in [(Some(land_group), land_group), (None, Uuid::nil())] {
            w.apply(aurora_net::NetEvent::ActiveGroup {
                id: Uuid::from_u128(5),
                name: "Before".into(),
                title: String::new(),
            });
            let mut state = Interactions::default();
            let t = target(&w, idx, &state.props).unwrap();
            state.open(t);
            state.on_properties(&[ObjectProps {
                object_id: t.root,
                sale_type: 2,
                sale_price: 10,
                ..Default::default()
            }]);
            w.apply(aurora_net::NetEvent::ActiveGroup {
                id: active.unwrap_or_default(),
                name: active.map(|_| "Land group".to_owned()).unwrap_or_default(),
                title: String::new(),
            });
            assert!(
                matches!(state.confirm(&w, None), Some(NetCommand::BuyObject { group_id, .. }) if group_id == expected),
                "active group {active:?}"
            );
        }
    }

    #[test]
    fn purchase_preview_filters_items_by_delivery_permissions() {
        let buyer = Uuid::from_u128(1);
        let mut item = TaskItem {
            asset_type: 7,
            owner_id: Uuid::from_u128(2),
            owner_mask: perm::TRANSFER,
            ..Default::default()
        };
        assert!(purchase_item(&item, buyer, 1));
        assert!(purchase_item(&item, buyer, 2));
        assert!(!purchase_item(&item, buyer, 3));
        item.owner_mask |= perm::COPY;
        assert!(purchase_item(&item, buyer, 3));
        item.owner_mask = perm::COPY;
        assert!(!purchase_item(&item, buyer, 2));
        item.owner_id = buyer;
        assert!(purchase_item(&item, buyer, 3));
        item.group_owned = true;
        assert!(!purchase_item(&item, buyer, 3));
        item.owner_mask |= perm::TRANSFER;
        item.is_folder = true;
        assert!(!purchase_item(&item, buyer, 3));
        item.is_folder = false;
        item.asset_type = -1;
        assert!(!purchase_item(&item, buyer, 2));
    }

    #[test]
    fn purchase_inventory_is_requested_on_the_root_and_empty_contents_cannot_be_bought() {
        let w = world();
        let mut state = Interactions::default();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(974)).unwrap();
        let t = target(&w, idx, &state.props).unwrap();
        assert!(
            state
                .open(t)
                .iter()
                .any(|cmd| matches!(cmd, NetCommand::RequestTaskInventory {object, local_id: 971, ..} if *object == t.root))
        );
        state.on_purchase_inventory(t.clicked_id, &Ok(Vec::new()));
        assert!(state.dialog.as_ref().unwrap().inventory.is_none());
        state.on_properties(&[ObjectProps {
            object_id: t.root,
            sale_type: 3,
            sale_price: 10,
            ..Default::default()
        }]);
        state.on_purchase_inventory(t.root, &Ok(Vec::new()));
        assert!(state.confirm(&w, None).is_none());
        state.on_purchase_inventory(t.root, &Err(aurora_i18n::tr!("ui-media-unavailable").into()));
        assert!(state.confirm(&w, None).is_none());
    }
    #[test]
    fn sit_disappears_while_seated_and_full_updates_keep_the_action() {
        let mut w = world();
        let idx = w.objects.index_of_uuid(&crate::demo::action_id(970)).unwrap();
        let props = HashMap::new();
        assert_eq!(target(&w, idx, &props).unwrap().action, Action::Sit);
        w.agent
            .on_server_update(glam::Vec3::ZERO, glam::Vec3::ZERO, glam::Vec3::ZERO, true, true);
        assert!(target(&w, idx, &props).is_none());
        for ev in crate::demo::action_events() {
            w.apply(ev);
        }
        assert_eq!(w.objects.get(idx).unwrap().click_action, 1);
    }
}
