//! What both sides know of dropped items (the server's
//! `defaria_server::dropped_item` keeps them): how big one is, and which
//! one, if any, a player's crosshair is on.
//!
//! A player picks one up by using it (right click), the first step of a
//! use ([`UseStep::PickUp`](crate::use_action::UseStep::PickUp)): the
//! nearest item the crosshair runs into within
//! the player's reach (`Content::player_rules`), before any solid block it hits
//! ([`solid_target`](crate::block_edit::solid_target): a plant an item
//! lies in doesn't hide it). The
//! server takes it; the client notes the use is on an item, so it
//! doesn't predict placing a block, and outlines the item. Where the
//! player's rules have `pickup`, the server also has them collect the
//! items they walk near.

use bevy::math::DVec3;

use crate::{block_edit::Hit, content::Content, physics::Aabb};

/// How wide and tall a dropped item's box is, in blocks.
pub const SIZE: f64 = 0.25;

/// How much further than its box the crosshair finds an item, each way,
/// so a small thing on the ground isn't fiddly to aim at.
pub const TARGET_MARGIN: f64 = 0.05;

/// The box of an item lying with the middle of its bottom at `feet`.
pub fn item_box(feet: DVec3) -> Aabb {
    Aabb::standing(feet, DVec3::splat(SIZE))
}

/// The box the crosshair finds an item at `feet` in: a little bigger
/// than [`item_box`].
pub fn target_box(feet: DVec3) -> Aabb {
    let aabb = item_box(feet);
    Aabb::new(
        aabb.min - DVec3::splat(TARGET_MARGIN),
        aabb.max + DVec3::splat(TARGET_MARGIN),
    )
}

/// How far along a ray from `origin` going `direction` (a unit vector) it
/// meets `aabb`, if it does at all ahead of it: 0 from inside it.
pub fn ray_meets(origin: DVec3, direction: DVec3, aabb: Aabb) -> Option<f64> {
    let mut near = 0.0_f64;
    let mut far = f64::INFINITY;
    for axis in 0..3 {
        let (o, d) = (origin[axis], direction[axis]);
        let (min, max) = (aabb.min[axis], aabb.max[axis]);
        if d.abs() < 1e-12 {
            if o < min || o > max {
                return None;
            }
            continue;
        }
        let (a, b) = ((min - o) / d, (max - o) / d);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
        if near > far {
            return None;
        }
    }
    Some(near)
}

/// How far from the eyes the crosshair's block hit is, if any: where it
/// met the block.
fn block_distance(eyes: &crate::player::EyePose, block: Option<&Hit>) -> f64 {
    block.map_or(f64::INFINITY, |hit| {
        let at = hit.block.as_dvec3() + hit.at.as_dvec3();
        eyes.translation.distance(at)
    })
}

/// The item the crosshair of eyes at `eyes` is on: the nearest of
/// `items` (each a key and where its feet are) that its ray meets within
/// the player's reach (`Content::player_rules`), and before `block`, the solid
/// block it hits, if any
/// ([`solid_target`](crate::block_edit::solid_target)).
pub fn targeted_item<T>(
    content: &Content,
    eyes: &crate::player::EyePose,
    block: Option<&Hit>,
    items: impl IntoIterator<Item = (T, DVec3)>,
) -> Option<T> {
    let origin = eyes.translation;
    let direction = eyes.forward().as_dvec3();
    let limit = block_distance(eyes, block).min(content.player_rules().reach.into());
    items
        .into_iter()
        .filter_map(|(key, feet)| {
            let distance = ray_meets(origin, direction, target_box(feet))?;
            (distance <= limit).then_some((distance, key))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, key)| key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::fixture;
    use bevy::prelude::*;

    fn eyes_at(at: Vec3, looking: Vec3) -> crate::player::EyePose {
        Transform::from_translation(at)
            .looking_at(at + looking, Vec3::Y)
            .into()
    }

    #[test]
    fn rays_meet_boxes_ahead_of_them() {
        let aabb = Aabb::new(DVec3::splat(1.0), DVec3::splat(2.0));
        let hit = ray_meets(DVec3::new(0.0, 1.5, 1.5), DVec3::X, aabb);
        assert_eq!(hit, Some(1.0));
        assert_eq!(
            ray_meets(DVec3::new(0.0, 1.5, 1.5), DVec3::NEG_X, aabb),
            None
        );
        assert_eq!(ray_meets(DVec3::new(0.0, 3.0, 1.5), DVec3::X, aabb), None);
        assert_eq!(
            ray_meets(DVec3::splat(1.5), DVec3::X, aabb),
            Some(0.0),
            "inside"
        );
    }

    /// The nearest item the crosshair meets, within reach and in front of
    /// the block it hits.
    #[test]
    fn the_crosshair_finds_the_nearest_item_before_the_block() {
        // Looking down at the ground from 1.6 up, items ahead of the feet.
        let eyes = eyes_at(Vec3::new(0.5, 1.6, 0.5), Vec3::new(0.0, -1.6, -1.0));
        let near = DVec3::new(0.5, 0.0, -0.5);
        let items = [
            ("near", near),
            ("off to the side", DVec3::new(3.0, 0.0, -0.5)),
        ];
        assert_eq!(targeted_item(fixture(), &eyes, None, items), Some("near"));
        // Two on the line: the nearer.
        let further = DVec3::new(0.5, -1.6, -1.5);
        assert_eq!(
            targeted_item(
                fixture(),
                &eyes,
                None,
                [("further", further), ("near", near)]
            ),
            Some("near")
        );
        // A block hit in front of it hides it.
        let wall = Hit {
            block: IVec3::new(0, 1, -1),
            normal: IVec3::Z,
            shape_box: 0,
            at: Vec3::new(0.5, 0.5, 1.0),
        };
        assert_eq!(
            targeted_item(fixture(), &eyes, Some(&wall), [("near", near)]),
            None
        );
        // Out of reach, nothing.
        let far = eyes_at(Vec3::new(0.5, 1.6, 20.0), Vec3::NEG_Z);
        assert_eq!(
            targeted_item(fixture(), &far, None, [("near", DVec3::new(0.5, 1.5, 0.0))]),
            None
        );
    }
}
