//! The region that a teleport leads to, when the viewer can tell it from the
//! request alone, seconds before the simulator does: the textures of a known
//! place are loaded meanwhile (scene/texture_travel.rs).

use super::World;
use super::landmarks::Resolved;
use super::teleport_invites::InviteKind;
use aurora_net::{NetCommand, RegionHandle, handle_to_origin, origin_to_handle};

/// The region at a place of the grid, in metres.
fn region_at(x: f64, y: f64) -> Option<RegionHandle> {
    let corner = |at: f64| (0.0..f64::from(u32::MAX)).contains(&at).then_some(at as u32 / 256 * 256);
    Some(origin_to_handle(corner(x)?, corner(y)?))
}

impl World {
    /// None: another command, or a place known by its name alone or not at all.
    pub fn teleport_region(&self, command: &NetCommand) -> Option<RegionHandle> {
        let cell = self.teleport_cell(command)?;
        // (a region of OpenSim may span several cells: the map knows its corner)
        let (x, y) = handle_to_origin(cell);
        let region = self.map.sim_at(x / 256, y / 256);
        Some(region.map_or(cell, |((x, y), _)| origin_to_handle(x * 256, y * 256)))
    }

    /// The cell of the map, 256 m wide, that it leads to.
    fn teleport_cell(&self, command: &NetCommand) -> Option<RegionHandle> {
        match command {
            NetCommand::TeleportTo { handle, .. } => Some(*handle),
            NetCommand::TeleportHome => self.map.home.and_then(|(x, y, _)| region_at(x, y)),
            NetCommand::TeleportLandmark(asset) => match self.landmarks.peek(*asset) {
                // (the corner of its region, which the map may not have yet)
                Resolved::Ready { region_pos, global, .. } => {
                    let corner = |at: f64, inside: f32| (at - f64::from(inside)).round();
                    region_at(corner(global.x, region_pos.x), corner(global.y, region_pos.y))
                }
                _ => None,
            },
            NetCommand::AcceptLure { lure_id, .. } => {
                let place = self.teleport_invites.list.iter().find_map(|invite| match &invite.kind {
                    InviteKind::Offer { lure, place, .. } if lure == lure_id => place.as_ref(),
                    _ => None,
                })?;
                Some(origin_to_handle(place.grid.0.checked_mul(256)?, place.grid.1.checked_mul(256)?))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::teleport_invites::{Answer, Invite, Place, Rating};
    use glam::Vec3;
    use std::sync::Arc;
    use uuid::Uuid;

    const REGION: RegionHandle = (256_000 << 32) | 256_512;

    fn world() -> World {
        World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()))
    }

    #[test]
    fn a_place_of_the_grid_is_in_the_region_of_its_corner() {
        assert_eq!(region_at(256_000.0, 256_512.0), Some(REGION));
        assert_eq!(region_at(256_255.9, 256_767.9), Some(REGION));
        assert_ne!(region_at(256_256.0, 256_512.0), Some(REGION));
        for nowhere in [-1.0, f64::NAN, f64::INFINITY, 1e12] {
            assert_eq!(region_at(nowhere, 256_512.0), None);
            assert_eq!(region_at(256_000.0, nowhere), None);
        }
    }

    #[test]
    fn a_request_tells_where_it_leads() {
        let mut w = world();
        let at = NetCommand::TeleportTo {
            handle: REGION,
            position: Vec3::ZERO,
            look_at: Vec3::X,
        };
        assert_eq!(w.teleport_region(&at), Some(REGION));

        assert_eq!(w.teleport_region(&NetCommand::TeleportHome), None, "no home known");
        w.map.home = Some((256_100.0, 256_552.0, 29.0));
        assert_eq!(w.teleport_region(&NetCommand::TeleportHome), Some(REGION));

        let landmark = Uuid::from_u128(7);
        assert_eq!(w.teleport_region(&NetCommand::TeleportLandmark(landmark)), None, "not read yet");
        w.landmarks
            .on_data(landmark, Some(b"Landmark version 1\nposition 256010 256600 30\n"));
        assert_eq!(w.teleport_region(&NetCommand::TeleportLandmark(landmark)), Some(REGION));

        assert_eq!(w.teleport_region(&NetCommand::TeleportCancel), None);
    }

    /// A region of OpenSim may be larger than a cell of the map.
    #[test]
    fn a_place_far_inside_a_large_region_leads_to_its_corner() {
        let mut w = world();
        let region = Uuid::from_u128(8);
        let [newer, older] = [9, 10].map(Uuid::from_u128);
        let text = format!("Landmark version 2\nregion_id {region}\nlocal_pos 300.4 511.9 30\n");
        w.landmarks.on_data(newer, Some(text.as_bytes()));
        w.landmarks.on_region_handle(region, REGION);
        w.landmarks.on_data(older, Some(b"Landmark version 1\nposition 256300 257023 30\n"));
        w.map.home = Some((256_300.0, 256_600.0, 29.0));
        let on_the_map = NetCommand::TeleportTo {
            handle: origin_to_handle(256_256, 256_512),
            position: Vec3::ZERO,
            look_at: Vec3::X,
        };
        let places = [NetCommand::TeleportLandmark(older), NetCommand::TeleportHome, on_the_map];
        assert_eq!(w.teleport_region(&NetCommand::TeleportLandmark(newer)), Some(REGION));
        assert!(places.iter().all(|to| w.teleport_region(to) != Some(REGION)), "not on the map yet");
        let large = crate::world::worldmap::SimInfo {
            name: "Large".into(),
            access: 13,
            flags: 0,
            image: Uuid::nil(),
            size_x: 512,
            size_y: 512,
        };
        w.map.sims.insert((1000, 1002), large);
        assert!(places.iter().all(|to| w.teleport_region(to) == Some(REGION)));
    }

    #[test]
    fn an_offer_tells_it_when_it_says_its_place() {
        let mut w = world();
        let mut offer = |lure: u128, grid: Option<(u32, u32)>| {
            w.teleport_invites.list.push(Invite {
                id: lure as u64,
                from: Uuid::from_u128(1),
                kind: InviteKind::Offer {
                    lure: Uuid::from_u128(lure),
                    place: grid.map(|grid| Place {
                        grid,
                        pos: Vec3::ZERO,
                        region: None,
                    }),
                    godlike: false,
                },
                message: String::new(),
                rating: Rating::Allowed,
                answer: Answer::Pending,
                notification: 0,
                presented: None,
            });
        };
        offer(10, None);
        offer(11, Some((1000, 1002)));
        offer(12, Some((u32::MAX, 1002)));
        let accept = |lure| NetCommand::AcceptLure {
            lure_id: Uuid::from_u128(lure),
            godlike: false,
        };
        assert_eq!(w.teleport_region(&accept(11)), Some(REGION));
        for unknown in [10, 12, 13] {
            assert_eq!(w.teleport_region(&accept(unknown)), None);
        }
    }
}
