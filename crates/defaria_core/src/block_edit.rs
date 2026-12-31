//! The crosshair, its target, and placing blocks. Breaking them is in
//! `mining`.
//!
//! - While the cursor is locked, holding left click breaks the block under
//!   the crosshair (see `mining`) and right click places the active block
//!   against the face you're looking at, into air or a fluid. The crosshair
//!   passes through fluids, except with a fluid container or an item that
//!   places on fluid ([`fluid_target`]). A property the block sets on
//!   placement (a log's axis) comes from that face or your view. The click
//!   that locks the cursor doesn't edit anything. The active block is the
//!   active hotbar slot's (see `hotbar`); an item that places no block
//!   places nothing. A block that needs support (a plant, see `support`)
//!   is only placed on a block that supports it. Nothing solid goes where
//!   a body or your eyes are, but a block you walk through (a torch) does.
//! - A `replaceable` block (a plant) is replaced as air is: the crosshair
//!   still picks it (by its model's smaller `target` box), so you can
//!   break it, but a block placed against it goes into its voxel, and
//!   one placed beside another block can go where it stands. In survival
//!   its item goes into the inventory, if it fits. The same plant placed
//!   against one goes beside it, as against any other block.
//! - The crosshair and the outline of the targeted block are drawn by
//!   `crosshair`.
//! - Nothing is edited while a screen (the inventory) is open: no use
//!   happens then (see `use_action`).
//! - Right click is a use (see `use_action`), and placing is its last
//!   step ([`UseStep::Place`](crate::use_action::UseStep::Place)): a block that does something when used (a
//!   machine opens its screen, a script's `on_use` runs) or an item that
//!   does (the wrench, a script's `on_use`) claims the use first, so
//!   nothing is placed.
//!
//! Placing itself runs on the server (`defaria_server::block_edit`), by
//! [`placing_for`], which a client predicts by too. Edits go through
//! [`Voxels`], and the terrain remeshes the changed chunks on the same
//! frame.

use std::borrow::Cow;

use crate::player::EyePose;
use bevy::{math::DVec3, prelude::*};

/// Keep the origin precise until the ray is inside a single voxel.
#[derive(Debug, Clone, Copy)]
pub struct WorldRay {
    pub origin: DVec3,
    pub direction: Dir3,
}

impl WorldRay {
    pub fn new(origin: impl Into<DVec3>, direction: Dir3) -> Self {
        Self {
            origin: origin.into(),
            direction,
        }
    }
}

use crate::{
    content::{Around, BlockBox, BlockState, Content, Direction, ItemState, Target},
    game_mode::GameMode,
    physics::Aabb,
    use_action::Use,
    world::{FLUID_STEPS, VoxelBlock, VoxelFluid, Voxels, filled, fluid_step, fluid_surface},
};

/// A block a ray ran into.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hit {
    pub block: IVec3,
    /// The face the ray entered through, pointing back toward the ray's
    /// origin. Zero if the ray started inside the block.
    pub normal: IVec3,
    /// Which of the block's boxes it hit, in the order its shape lists
    /// them: in a combined state, which half (see [`Content::half_at`]).
    pub shape_box: usize,
    /// Where the ray met it, in the block's own coordinates (a full block
    /// runs from `(0, 0, 0)` to `(1, 1, 1)`): on the face it entered
    /// through, or the ray's origin if it started inside.
    pub at: Vec3,
}

impl Hit {
    /// Where a block placed against the hit face goes, and which side of
    /// the hit block that face is. `None` if the ray started inside the
    /// block, so there's no face to place against.
    pub fn place_at(self) -> Option<(IVec3, Direction)> {
        let face = Direction::from_normal(self.normal)?;
        Some((self.block + self.normal, face))
    }
}

/// The first block within `reach` along `ray` whose shape the ray hits,
/// where `shape` gives each block's boxes (empty for nothing to hit).
/// Steps through every block the ray touches, in order (Amanatides & Woo),
/// so it can't skip through corners, and tries the ray against the boxes
/// of each, so it passes over a slab's top half to the block behind it.
pub fn raycast<S: AsRef<[BlockBox]>>(
    ray: WorldRay,
    reach: f32,
    shape: impl Fn(IVec3) -> S,
) -> Option<Hit> {
    let (origin, dir) = (ray.origin, *ray.direction);
    let mut block = origin.floor().as_ivec3();
    // Boxes lie inside their block, so the first block the ray hits a box
    // in holds the nearest hit.
    let hit_in = |block: IVec3| {
        let local = (origin - block.as_dvec3()).as_vec3();
        shape(block)
            .as_ref()
            .iter()
            .enumerate()
            .filter_map(|(i, b)| Some((ray_box(local, dir, b)?, i)))
            .filter(|&((t, _), _)| t <= reach)
            .min_by(|a, b| a.0.0.total_cmp(&b.0.0))
            .map(|((t, normal), shape_box)| Hit {
                block,
                normal,
                shape_box,
                at: local + dir * t,
            })
    };
    if let Some(hit) = hit_in(block) {
        return Some(hit);
    }
    // An axis the ray doesn't move along is never stepped: its `next` is
    // infinite.
    let step = dir.signum().as_ivec3();
    // Ray distance to cross one whole block along each axis, and to the
    // next block boundary along each axis.
    let delta = dir.as_dvec3().recip().abs();
    let mut next = DVec3::from_array(std::array::from_fn(|axis| {
        let (o, d) = (origin[axis], f64::from(dir[axis]));
        if d > 0.0 {
            (o.floor() + 1.0 - o) / d
        } else if d < 0.0 {
            (o - o.floor()) / -d
        } else {
            f64::INFINITY
        }
    }));
    loop {
        let axis = if next.x <= next.y && next.x <= next.z {
            0
        } else if next.y <= next.z {
            1
        } else {
            2
        };
        if next[axis] > f64::from(reach) {
            return None;
        }
        block[axis] += step[axis];
        next[axis] += delta[axis];
        if let Some(hit) = hit_in(block) {
            return Some(hit);
        }
    }
}

/// Where a ray from `origin` along `dir` first meets a box, as the
/// distance along it and the normal of the face it goes in through (zero
/// if it starts inside). Both in the box's block's coordinates.
pub fn ray_box(origin: Vec3, dir: Vec3, b: &BlockBox) -> Option<(f32, IVec3)> {
    let (mut enter, mut exit) = (f32::NEG_INFINITY, f32::INFINITY);
    let mut normal = IVec3::ZERO;
    for axis in 0..3 {
        let (o, d) = (origin[axis], dir[axis]);
        if d == 0.0 {
            if o < b.min[axis] || o > b.max[axis] {
                return None;
            }
            continue;
        }
        let (t0, t1) = ((b.min[axis] - o) / d, (b.max[axis] - o) / d);
        let (near, far) = (t0.min(t1), t0.max(t1));
        if near > enter {
            enter = near;
            normal = IVec3::ZERO;
            normal[axis] = -(d.signum() as i32);
        }
        exit = exit.min(far);
    }
    if enter > exit || exit < 0.0 {
        return None;
    }
    if enter < 0.0 {
        return Some((0.0, IVec3::ZERO));
    }
    Some((enter, normal))
}

/// What the crosshair picks in a block of `state` with the blocks
/// `around` it: its target boxes (its model's `target`, or its collision
/// boxes, or the whole block for one you walk through), with those of its
/// parts drawn by its neighbours ([`Content::target`]). Nothing for air
/// or a fluid, or a block with `targetable: false`.
pub fn target_shape<'c>(
    content: &'c Content,
    state: BlockState,
    around: &Around,
) -> Cow<'c, [BlockBox]> {
    content.target(state, around).boxes
}

/// The blocks around the voxel at `pos` (unloaded ones count as air).
pub fn around(voxels: &Voxels, pos: IVec3) -> Around {
    Around::read(|side| voxels.get(pos + side.normal()).unwrap_or(BlockState::AIR))
}

/// What the crosshair picks in the voxel at `pos` ([`Content::target`]),
/// with the voxels around it.
pub fn target_at<'c>(content: &'c Content, voxels: &Voxels, pos: IVec3) -> Target<'c> {
    let state = voxels.get(pos).unwrap_or(BlockState::AIR);
    if !content.reads_around(state) {
        return content.target(state, &Around::AIR);
    }
    content.target(state, &around(voxels, pos))
}

/// Fluid as the crosshair picks it while aiming at fluid (with a fluid
/// container in hand): a box as
/// high as the fluid is drawn, at one of the [`FLUID_STEPS`] (at least
/// one, so a thin film is still something to aim at), the `n`th `n + 1`
/// steps high.
const FLUID_BOXES: [BlockBox; FLUID_STEPS as usize] = {
    let mut boxes = [BlockBox::FULL; FLUID_STEPS as usize];
    let mut n = 0;
    while n < boxes.len() {
        boxes[n] = BlockBox {
            min: Vec3::ZERO,
            max: Vec3::new(1.0, (n + 1) as f32 / FLUID_STEPS as f32, 1.0),
        };
        n += 1;
    }
    boxes
};

/// What the crosshair picks in a voxel of `state` holding `fluid` while
/// aiming at fluid: the fluid there, as high as it stands up the room the
/// block leaves it ([`FLUID_BOXES`]), or what it always picks
/// ([`target_shape`], with the blocks `around` it).
pub fn fluid_shape<'c>(
    content: &'c Content,
    state: BlockState,
    fluid: Option<VoxelFluid>,
    around: &Around,
) -> Cow<'c, [BlockBox]> {
    let Some(fluid) = fluid else {
        return target_shape(content, state, around);
    };
    let room = content.state(state).fluid_room;
    let step = fluid_step(filled(fluid.amount, room));
    let height = fluid_surface(step, room);
    let sixteenths = (height * FLUID_STEPS as f32).round() as u16;
    Cow::Borrowed(std::slice::from_ref(
        &FLUID_BOXES[sixteenths.clamp(1, FLUID_STEPS) as usize - 1],
    ))
}

/// The block or fluid under the crosshair of a camera at `transform`,
/// within the player's reach, aiming at fluid.
pub fn fluid_target(transform: &EyePose, content: &Content, voxels: &Voxels) -> Option<Hit> {
    let ray = WorldRay::new(transform.translation, transform.forward());
    let reach = content.player_rules().reach;
    raycast(ray, reach, |pos| match voxels.get_with_fluid(pos) {
        Some((state, partial)) => fluid_shape(content, state, partial, &around(voxels, pos)),
        None => Cow::Borrowed(&[][..]),
    })
}

/// Whether `item`, in hand, aims at fluid rather than through it: a fluid
/// container or an item that places on the surface.
pub fn aims_at_fluid(content: &Content, item: Option<ItemState>) -> bool {
    item.and_then(|item| content.item_of(item))
        .is_some_and(|item| item.place_on_fluid || item.fluid_capacity.is_some())
}

/// What's under the crosshair of a camera at `transform` with `held` in
/// hand: the block, or with what [`aims_at_fluid`], the block or fluid.
pub fn target_with(
    held: Option<ItemState>,
    transform: &EyePose,
    content: &Content,
    voxels: &Voxels,
) -> Option<Hit> {
    if aims_at_fluid(content, held) {
        fluid_target(transform, content, voxels)
    } else {
        crosshair_target(transform, content, voxels)
    }
}

/// The ray from the camera through the crosshair.
fn camera_ray(transform: &EyePose) -> WorldRay {
    WorldRay::new(transform.translation, transform.forward())
}

/// The block under the crosshair of a camera at `transform`, within the
/// player's reach ([`Content::player_rules`]).
pub fn crosshair_target(transform: &EyePose, content: &Content, voxels: &Voxels) -> Option<Hit> {
    let reach = content.player_rules().reach;
    raycast(camera_ray(transform), reach, |pos| {
        target_at(content, voxels, pos).boxes
    })
}

/// The first block under the crosshair of a camera at `transform`, within
/// the player's reach, that a thing lying in the world could be behind:
/// the first box the ray meets that collides (`Content::collision`), so a
/// plant or a tuft, which it passes through, doesn't hide what lies in
/// it.
pub fn solid_target(transform: &EyePose, content: &Content, voxels: &Voxels) -> Option<Hit> {
    let reach = content.player_rules().reach;
    solid_along(camera_ray(transform), reach, content, voxels)
}

/// Whether nothing solid (as [`solid_target`] has it) is on the straight
/// line between two points.
pub fn clear_between(from: DVec3, to: DVec3, content: &Content, voxels: &Voxels) -> bool {
    let Ok((direction, length)) = Dir3::new_and_length((to - from).as_vec3()) else {
        return true;
    };
    solid_along(WorldRay::new(from, direction), length, content, voxels).is_none()
}

/// The first block within `reach` along `ray` with a box it meets that
/// collides.
fn solid_along(ray: WorldRay, reach: f32, content: &Content, voxels: &Voxels) -> Option<Hit> {
    raycast(ray, reach, |pos| {
        voxels.get(pos).map_or(Cow::Borrowed(&[][..]), |state| {
            if content.reads_around(state) {
                content.collision(state, &around(voxels, pos))
            } else {
                content.collision(state, &Around::AIR)
            }
        })
    })
}

/// What placing `item`, the one in hand, does for `using`, if it can: where it
/// goes, the voxel's new state and what it replaces. Not into the eyes
/// (but for a block with no collision, such as a torch, which goes on the
/// wall of the space the player's in), outside the world, over another
/// block (but over one placing replaces: air, which may hold fluid, or a
/// plant), where what it adds would overlap one of `bodies`, or where it
/// can't stand (a flower off the grass); and a fluid block only in
/// creative, since placing one makes fluid from nothing. Whether a
/// survival player has one to place is the caller's to check. The server
/// places by it, and a client predicts by it.
pub fn placing_for(
    content: &Content,
    voxels: &Voxels,
    using: &Use,
    item: ItemState,
    mode: GameMode,
    bodies: impl Iterator<Item = Aabb>,
) -> Option<Placing> {
    let item_block = content.item_state(item)?.block?;
    placing_block_for(
        content,
        voxels,
        using,
        item_block,
        aims_at_fluid(content, Some(item)),
        mode,
        bodies,
    )
}

/// [`placing_for`], of the block `item_block`, whatever's in hand: what an
/// item put down lies there as ([`Content::lays`]) goes where it could be
/// placed.
pub fn placing_block_for(
    content: &Content,
    voxels: &Voxels,
    using: &Use,
    item_block: BlockState,
    targets_fluid: bool,
    mode: GameMode,
    mut bodies: impl Iterator<Item = Aabb>,
) -> Option<Placing> {
    let hit = using.target?;
    let mut placing = placing(content, voxels, hit, item_block, targets_fluid, &using.eyes)?;
    let rests = |pos: IVec3, block: BlockState| {
        content.support_side(block).is_none_or(|side| {
            voxels
                .get(pos + side.normal())
                .is_some_and(|on| content.supports(block, on))
        })
    };
    // Into a plant, from its side: as though placed on what it stands on,
    // if it can't rest on the side the plant's face gave it.
    if placing.pos == hit.block && !rests(placing.pos, placing.added) {
        let on_top = content.placed(item_block, Direction::Up, *using.eyes.forward());
        if rests(placing.pos, on_top) {
            placing.block = VoxelBlock::One(on_top);
            placing.added = on_top;
        }
    }
    let Placing { pos, added, .. } = placing;
    let state = content.state(added);
    let boxes: Vec<Aabb> = state
        .collision
        .iter()
        .map(|b| Aabb::of_block(pos, b))
        .collect();
    let overlaps = bodies.any(|body| boxes.iter().any(|b| body.intersects(b)));
    let supported = rests(pos, added);
    let fluid_in_survival = !mode.is_creative() && state.is_fluid();
    // Its neighbours may draw parts that collide, so those count too.
    let walked_through =
        state.collision.is_empty() && state.next_collision.is_empty() && !state.is_fluid();
    let into_eyes = !walked_through && pos == using.eyes.translation.floor().as_ivec3();
    (!into_eyes && !overlaps && supported && !fluid_in_survival).then_some(placing)
}

/// Whether a step of a use before placing may claim `using` with `item`
/// in hand, so that nothing's placed: an item that does something (the
/// wrench, a fluid container, one with a script), a block with a script
/// (unless sneaking with something in hand, which passes it by), a
/// machine with a screen or a block holding a clue to read (unless
/// sneaking), or food in survival (unless sneaking). A client predicting
/// placing goes by it: it doesn't know which hooks scripts have, so any
/// script counts, and its copy of the player's stats can be behind the
/// server's, so food counts even if they look full.
pub fn claimed_before_placing(
    content: &Content,
    voxels: &Voxels,
    using: &Use,
    item: Option<ItemState>,
    mode: GameMode,
) -> bool {
    let item = item
        .and_then(|item| content.item_state(item))
        .map(|info| &content.items[info.item]);
    if item.is_some_and(|item| {
        let eaten = item.food.is_some() && !mode.is_creative() && !using.sneak;
        item.action.is_some() || item.fluid_capacity.is_some() || item.script.is_some() || eaten
    }) {
        return true;
    }
    let Some(target) = using.target.and_then(|hit| voxels.get(hit.block)) else {
        return false;
    };
    let scripted = content.blocks[content.state(target).block].script.is_some();
    let screen = content.opens_on_use(target) || content.clues_read.contains_key(&target);
    (scripted && !(using.sneak && item.is_some())) || (screen && !using.sneak)
}

/// Whether placing `placed` where `replaced` is replaces it: air (which
/// may hold fluid) or a `replaceable` block (a plant), but not another
/// state of the same block, which would change nothing worth a block.
fn replaces(content: &Content, replaced: BlockState, placed: BlockState) -> bool {
    let replaced = content.state(replaced);
    replaced.replaceable && replaced.block != content.state(placed).block
}

/// Where `block` placed at `hit` goes, and the side of the block hit
/// that it's placed against: into the block hit if placing replaces it
/// (a plant), or else against the face hit (beside a plant of the same
/// kind, so a row of them can be planted). `None` for a ray that
/// started inside a block it doesn't replace.
fn placement(
    content: &Content,
    voxels: &Voxels,
    hit: Hit,
    block: BlockState,
    targets_fluid: bool,
) -> Option<(IVec3, Direction)> {
    // A fluid hit picks the surface even when a plant shares the voxel.
    let (replaced, fluid) = voxels.get_with_fluid(hit.block)?;
    let into = (!targets_fluid || fluid.is_none()) && replaces(content, replaced, block);
    if !into {
        return hit.place_at();
    }
    // As though placed against the face hit; from inside, the block
    // below.
    let face = Direction::from_normal(hit.normal).unwrap_or(Direction::Up);
    Some((hit.block, face))
}

/// Where a right click places a block, and what it puts there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placing {
    pub pos: IVec3,
    /// The voxel's new block.
    pub block: VoxelBlock,
    /// What's new in it: `block`, or the half it adds to the one there.
    pub added: BlockState,
    /// What it replaces, which a survival player gets: a plant, or air
    /// (which may hold fluid). Air too when it fills a half.
    pub replaced: BlockState,
}

/// What placing `item_block` (the state the item places) at `hit` from a
/// camera at `camera` does, if anything. It goes where [`placement`] says,
/// with properties such as a log's axis from the face clicked, the view
/// or where on the face the click is, and then:
///
/// - placed against a face (not into a plant), it fills the other half of
///   a half: the one clicked, if the click is on its open side (the top
///   of a bottom slab), or else one in the voxel it goes into, if the
///   item's block has a half that fits;
/// - otherwise it goes over what's there if placing replaces it (air, or
///   a plant).
fn placing(
    content: &Content,
    voxels: &Voxels,
    hit: Hit,
    item_block: BlockState,
    targets_fluid: bool,
    camera: &EyePose,
) -> Option<Placing> {
    let (pos, face) = placement(content, voxels, hit, item_block, targets_fluid)?;
    // Where the click is, in the placed block's voxel. Into a plant, it's
    // as though on the middle of the face hit, since the click is on the
    // plant, not the side of the voxel.
    let placed = if pos == hit.block {
        content.placed(item_block, face, *camera.forward())
    } else {
        let at = (hit.at + (hit.block - pos).as_vec3()).clamp(Vec3::ZERO, Vec3::ONE);
        content.placed_at(item_block, face, *camera.forward(), at)
    };
    if pos != hit.block {
        let fill = |pos: IVec3| {
            let (block, added) = content.fill_half(voxels.block(pos)?, placed)?;
            Some(Placing {
                pos,
                block,
                added,
                replaced: BlockState::AIR,
            })
        };
        let clicked = voxels.get(hit.block).unwrap_or(BlockState::AIR);
        let open_side = content.half(clicked) == Some(face.opposite());
        if let Some(filled) = open_side
            .then(|| fill(hit.block))
            .flatten()
            .or_else(|| fill(pos))
        {
            return Some(filled);
        }
    }
    let replaced = voxels.get(pos)?;
    replaces(content, replaced, placed).then_some(Placing {
        pos,
        block: VoxelBlock::One(placed),
        added: placed,
        replaced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::content::{block, fixture, test_mod};

    fn solid_at(blocks: &[IVec3]) -> impl Fn(IVec3) -> &'static [BlockBox] + '_ {
        move |pos| {
            if blocks.contains(&pos) {
                std::slice::from_ref(&BlockBox::FULL)
            } else {
                &[]
            }
        }
    }

    #[test]
    fn a_ray_keeps_the_fraction_on_either_side_of_a_far_face() {
        for x in [-9999999, -1000000, -100000, 0, 100000, 1000000, 9999999] {
            for shift in [-0.001, 0.001] {
                let origin = DVec3::new(f64::from(x) + shift, 0.5, 0.25);
                let hit = raycast(WorldRay::new(origin, Dir3::NEG_Z), 6.0, |pos| {
                    if pos.z == -3 {
                        &[BlockBox::FULL][..]
                    } else {
                        &[]
                    }
                })
                .unwrap();
                assert_eq!(hit.block, IVec3::new(x - i32::from(shift < 0.0), 0, -3));
                assert_eq!(hit.normal, IVec3::Z);
                assert!((hit.at.x - shift.rem_euclid(1.0) as f32).abs() < 1e-6);
            }
        }
    }

    fn ray(origin: Vec3, dir: Vec3) -> WorldRay {
        WorldRay::new(origin, Dir3::new(dir).unwrap())
    }

    #[test]
    fn ray_hits_the_first_block_and_the_face_it_entered() {
        let blocks = [IVec3::new(3, 0, 0), IVec3::new(5, 0, 0)];
        let hit = raycast(ray(Vec3::splat(0.5), Vec3::X), 8.0, solid_at(&blocks));
        assert_eq!(
            hit,
            Some(Hit {
                block: IVec3::new(3, 0, 0),
                normal: IVec3::NEG_X,
                shape_box: 0,
                at: Vec3::new(0.0, 0.5, 0.5),
            })
        );
        assert_eq!(
            hit.unwrap().place_at(),
            Some((IVec3::new(2, 0, 0), Direction::West))
        );
    }

    #[test]
    fn ray_looking_down_hits_the_top_face() {
        let blocks = [IVec3::new(2, 1, 2)];
        let hit = raycast(
            ray(Vec3::new(2.5, 5.2, 2.5), Vec3::NEG_Y),
            8.0,
            solid_at(&blocks),
        )
        .unwrap();
        assert_eq!(hit.normal, IVec3::Y);
        assert_eq!(hit.place_at(), Some((IVec3::new(2, 2, 2), Direction::Up)));
    }

    /// From x = 0.5, block 8's near face is 7.5 away and block 9's is 8.5.
    #[test]
    fn ray_stops_at_its_reach() {
        let origin = Vec3::splat(0.5);
        let near = [IVec3::new(8, 0, 0)];
        let far = [IVec3::new(9, 0, 0)];
        assert!(raycast(ray(origin, Vec3::X), 8.0, solid_at(&near)).is_some());
        assert_eq!(raycast(ray(origin, Vec3::X), 8.0, solid_at(&far)), None);
    }

    #[test]
    fn ray_works_at_negative_coordinates() {
        let blocks = [IVec3::new(-3, -1, 0)];
        let hit = raycast(
            ray(Vec3::new(-0.5, -0.5, 0.5), Vec3::NEG_X),
            8.0,
            solid_at(&blocks),
        )
        .unwrap();
        assert_eq!(hit.block, IVec3::new(-3, -1, 0));
        assert_eq!(hit.normal, IVec3::X);
    }

    /// A diagonal ray steps through every block it touches, so it can't
    /// slip between two blocks that only meet at an edge.
    #[test]
    fn diagonal_ray_visits_every_block_it_crosses() {
        let visited = std::cell::RefCell::new(Vec::new());
        raycast(
            ray(Vec3::new(0.2, 0.5, 0.7), Vec3::new(1.0, 0.0, -1.0)),
            3.0,
            |pos| {
                visited.borrow_mut().push(pos);
                &[]
            },
        );
        let visited = visited.into_inner();
        for pair in visited.windows(2) {
            let step = (pair[1] - pair[0]).abs();
            assert_eq!(step.x + step.y + step.z, 1, "{pair:?}");
        }
        assert!(visited.len() >= 4);
    }

    /// A ray passes over a slab's empty top half to the block behind, and
    /// hits its top face from above, at y = 0.5.
    #[test]
    fn rays_hit_the_shape_of_the_block() {
        let content = fixture();
        let slab = block("slab(stone)");
        let stone = block("stone");
        let at = |pos: IVec3| match pos.to_array() {
            [2, 0, 0] => slab,
            [4, 0, 0] => stone,
            _ => BlockState::AIR,
        };
        let shape = |pos| target_shape(content, at(pos), &Around::AIR);
        // Over the slab, at y = 0.75.
        let hit = raycast(ray(Vec3::new(0.5, 0.75, 0.5), Vec3::X), 8.0, shape).unwrap();
        assert_eq!(hit.block, IVec3::new(4, 0, 0));
        // Into its side, at y = 0.25.
        let hit = raycast(ray(Vec3::new(0.5, 0.25, 0.5), Vec3::X), 8.0, shape).unwrap();
        assert_eq!((hit.block, hit.normal), (IVec3::new(2, 0, 0), IVec3::NEG_X));
        // Straight down onto its top, which places on the block above.
        let hit = raycast(ray(Vec3::new(2.5, 3.0, 0.5), Vec3::NEG_Y), 8.0, shape).unwrap();
        assert_eq!((hit.block, hit.normal), (IVec3::new(2, 0, 0), IVec3::Y));
        assert_eq!(hit.place_at(), Some((IVec3::new(2, 1, 0), Direction::Up)));
        // The top is 2.5 below, so a reach of 2.4 doesn't get there, though
        // the slab's block starts 2 below.
        assert_eq!(
            raycast(ray(Vec3::new(2.5, 3.0, 0.5), Vec3::NEG_Y), 2.4, shape),
            None
        );
        // From inside the slab's empty half, the ray still finds the slab
        // below it.
        let hit = raycast(ray(Vec3::new(2.5, 0.75, 0.5), Vec3::NEG_Y), 8.0, shape).unwrap();
        assert_eq!((hit.block, hit.normal), (IVec3::new(2, 0, 0), IVec3::Y));
    }

    /// A block you walk through is still picked, as a whole block; air
    /// isn't picked at all.
    #[test]
    fn blocks_with_no_collision_are_picked_whole() {
        let content = test_mod(&[
            ("models/ghost.json5", r#"{ collision: [], faces: [] }"#),
            ("blocks/ghost.json5", r#"{ model: "ghost" }"#),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let ghost = content.default_state("test:ghost").unwrap();
        assert!(content.state(ghost).collision.is_empty());
        assert_eq!(
            *target_shape(&content, ghost, &Around::AIR),
            [BlockBox::FULL]
        );
        assert_eq!(*target_shape(&content, BlockState::AIR, &Around::AIR), []);
        let at = |pos: IVec3| {
            if pos == IVec3::new(3, 0, 0) {
                ghost
            } else {
                BlockState::AIR
            }
        };
        let hit = raycast(ray(Vec3::splat(0.5), Vec3::X), 8.0, |pos| {
            target_shape(&content, at(pos), &Around::AIR)
        })
        .unwrap();
        assert_eq!((hit.block, hit.normal), (IVec3::new(3, 0, 0), IVec3::NEG_X));
    }

    #[test]
    fn ray_starting_inside_a_block_hits_it_with_no_face() {
        let blocks = [IVec3::ZERO];
        let hit = raycast(ray(Vec3::splat(0.5), Vec3::X), 8.0, solid_at(&blocks)).unwrap();
        assert_eq!(hit.block, IVec3::ZERO);
        assert_eq!(hit.place_at(), None);
    }

    /// The crosshair picks a plant by its small box: a ray through the
    /// top of its voxel, or past its corner, goes on to the block behind.
    #[test]
    fn plants_are_picked_by_a_smaller_box() {
        let content = fixture();
        let tuft = block("tuft");
        let at = |pos: IVec3| match pos.to_array() {
            [2, 0, 0] => tuft,
            [4, 0, 0] => block("stone"),
            _ => BlockState::AIR,
        };
        let shape = |pos| target_shape(content, at(pos), &Around::AIR);
        let hit = |origin: Vec3| raycast(ray(origin, Vec3::X), 8.0, shape).unwrap();
        // Through its middle, it's hit on the face of its box.
        let middle = hit(Vec3::new(0.5, 0.5, 0.5));
        assert_eq!(
            (middle.block, middle.normal),
            (IVec3::new(2, 0, 0), IVec3::NEG_X)
        );
        // Over its top, and past its side, the stone behind.
        assert_eq!(hit(Vec3::new(0.5, 0.95, 0.5)).block, IVec3::new(4, 0, 0));
        assert_eq!(hit(Vec3::new(0.5, 0.5, 0.05)).block, IVec3::new(4, 0, 0));
    }

    /// The crosshair picks a block's parts drawn by the blocks really next
    /// to it, and the whole block where none is there.
    #[test]
    fn the_crosshair_reads_the_neighbours() {
        use crate::{
            testing::{chunk_app, insert_chunk},
            world::Chunk,
        };
        use bevy::ecs::system::RunSystemOnce;
        // A peg, the lower half of the middle of a block, drawn where a
        // post is north of it, reaching up.
        let content = test_mod(&[
            (
                "models/peg.json5",
                r#"{ faces: [], collision: [{ from: [0.25, 0, 0.25], to: [0.75, 0.5, 0.75] }] }"#,
            ),
            (
                "blocks/post.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            (
                "blocks/peg.json5",
                r#"{ properties: { up: ["false", "true"] }, model: "quad", textures: { all: "a" },
                     parts: [{ when: { up: "true" }, model: "peg", next: { north: { block: "post" } } }] }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let peg = content.block_state("test:peg", &[("up", "true")]).unwrap();
        let post = content.default_state("test:post").unwrap();
        let mut app = chunk_app(content, std::time::Duration::from_millis(10));
        let mut chunk = Chunk::default();
        chunk.set(1, 1, 1, peg);
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        let aimed = |app: &mut App| {
            app.world_mut()
                .run_system_once(|content: Res<Content>, voxels: Voxels| {
                    let target = target_at(&content, &voxels, IVec3::new(1, 1, 1));
                    (target.boxes.into_owned(), target.reaches.into_owned())
                })
                .unwrap()
        };
        assert_eq!(aimed(&mut app), (vec![BlockBox::FULL], vec![None]));
        let mut chunks = app.world_mut().query::<&mut Chunk>();
        chunks
            .single_mut(app.world_mut())
            .unwrap()
            .set(1, 1, 0, post);
        let (boxes, reaches) = aimed(&mut app);
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].max, Vec3::new(0.75, 0.5, 0.75));
        assert_eq!(reaches, [Some(Direction::Up)]);
    }

    /// Using a gravestone takes from it, so the client doesn't predict a
    /// block placed against it, unless the player sneaks.
    #[test]
    fn a_gravestone_is_used_not_placed_against() {
        use bevy::ecs::system::RunSystemOnce;
        let content = fixture().clone();
        let grave = content.grave().unwrap();
        let mut app = crate::testing::chunk_app(content.clone(), std::time::Duration::ZERO);
        let mut chunk = crate::world::Chunk::filled(BlockState::AIR);
        chunk.set(1, 1, 1, grave);
        chunk.set(3, 1, 1, block("stone"));
        crate::testing::insert_chunk(&mut app, IVec3::ZERO, chunk);
        let stone = content.default_item("fixture:stone");
        let claimed = |app: &mut App, at: IVec3, sneak: bool| {
            let content = content.clone();
            app.world_mut()
                .run_system_once(move |voxels: Voxels| {
                    let using = Use {
                        eyes: Transform::default().into(),
                        target: Some(Hit {
                            block: at,
                            normal: IVec3::Y,
                            shape_box: 0,
                            at: Vec3::ZERO,
                        }),
                        sneak,
                        on_item: false,
                    };
                    claimed_before_placing(&content, &voxels, &using, stone, GameMode::Creative)
                })
                .unwrap()
        };
        assert!(claimed(&mut app, IVec3::ONE, false));
        assert!(!claimed(&mut app, IVec3::ONE, true));
        assert!(!claimed(&mut app, IVec3::new(3, 1, 1), false));
    }

    /// Reading a block that holds a clue claims the use, so the client
    /// doesn't predict a block placed against it, unless the player
    /// sneaks.
    #[test]
    fn a_clue_is_read_not_placed_against() {
        use bevy::ecs::system::RunSystemOnce;
        let content = fixture().clone();
        let plaque = content.default_state("fixture:plaque").unwrap();
        let mut app = crate::testing::chunk_app(content.clone(), std::time::Duration::ZERO);
        let mut chunk = crate::world::Chunk::filled(BlockState::AIR);
        chunk.set(1, 1, 1, plaque);
        crate::testing::insert_chunk(&mut app, IVec3::ZERO, chunk);
        let stone = content.default_item("fixture:stone");
        let claimed = |app: &mut App, sneak: bool| {
            let content = content.clone();
            app.world_mut()
                .run_system_once(move |voxels: Voxels| {
                    let using = Use {
                        eyes: Transform::default().into(),
                        target: Some(Hit {
                            block: IVec3::ONE,
                            normal: IVec3::Y,
                            shape_box: 0,
                            at: Vec3::ZERO,
                        }),
                        sneak,
                        on_item: false,
                    };
                    claimed_before_placing(&content, &voxels, &using, stone, GameMode::Creative)
                })
                .unwrap()
        };
        assert!(claimed(&mut app, false));
        assert!(!claimed(&mut app, true));
    }

    /// Using a launch pad's controls shows the ship, so the client doesn't
    /// predict a block placed against them, unless the player sneaks. The
    /// pad and the seat are built on like any block.
    #[test]
    fn a_ship_is_shown_not_placed_against() {
        use bevy::ecs::system::RunSystemOnce;
        let content = fixture().clone();
        let mut app = crate::testing::chunk_app(content.clone(), std::time::Duration::ZERO);
        let mut chunk = crate::world::Chunk::filled(BlockState::AIR);
        chunk.set(1, 1, 1, block("launch_pad"));
        chunk.set(3, 1, 1, block("ship_seat"));
        chunk.set(5, 1, 1, block("launch_controller"));
        crate::testing::insert_chunk(&mut app, IVec3::ZERO, chunk);
        let stone = content.default_item("fixture:stone");
        let claimed = |app: &mut App, at: IVec3, sneak: bool| {
            let content = content.clone();
            app.world_mut()
                .run_system_once(move |voxels: Voxels| {
                    let using = Use {
                        eyes: Transform::default().into(),
                        target: Some(Hit {
                            block: at,
                            normal: IVec3::Y,
                            shape_box: 0,
                            at: Vec3::ZERO,
                        }),
                        sneak,
                        on_item: false,
                    };
                    claimed_before_placing(&content, &voxels, &using, stone, GameMode::Creative)
                })
                .unwrap()
        };
        for (x, shows) in [(1, false), (3, false), (5, true)] {
            let at = IVec3::new(x, 1, 1);
            assert_eq!(claimed(&mut app, at, false), shows);
            assert!(!claimed(&mut app, at, true));
        }
    }

    /// Food may be eaten in survival, so the client doesn't predict a block
    /// that's food too placed, unless the player sneaks. In creative nothing's
    /// eaten. What isn't food is placed either way.
    #[test]
    fn food_may_be_eaten_not_placed() {
        use bevy::ecs::system::RunSystemOnce;
        let content = fixture().clone();
        let mut app = crate::testing::chunk_app(content.clone(), std::time::Duration::ZERO);
        let claimed = |app: &mut App, item: &str, mode: GameMode, sneak: bool| {
            let content = content.clone();
            let item = content.default_item(item);
            app.world_mut()
                .run_system_once(move |voxels: Voxels| {
                    let using = Use {
                        eyes: Transform::default().into(),
                        target: None,
                        sneak,
                        on_item: false,
                    };
                    claimed_before_placing(&content, &voxels, &using, item, mode)
                })
                .unwrap()
        };
        let (ration, stone) = ("fixture:ration", "fixture:stone");
        assert!(claimed(&mut app, ration, GameMode::Survival, false));
        assert!(!claimed(&mut app, ration, GameMode::Survival, true));
        assert!(!claimed(&mut app, ration, GameMode::Creative, false));
        assert!(!claimed(&mut app, stone, GameMode::Survival, false));
    }
}
