//! Where players start, and putting them places.
//!
//! A new player, and one who respawns, starts at the start's column
//! (`player::start_pose`) on the ground: they're [`PlaceOnGround`] until
//! what they'd stand on there has loaded, then put on it: their body
//! dropped from where they are (or from the first place above with room,
//! out of a hill or the sea) onto whatever it covers, or onto the top of
//! the water on the way, so nobody starts in the air or inside a hill.
//! Until then their falls don't count. A player put somewhere else meanwhile (a
//! `tp`, a scenario's `camera`) stays there instead.
//!
//! [`put_player`] is how the server moves a player at once: their body,
//! eyes and fall start afresh there, and their client is told.

use bevy::{math::DVec3, prelude::*};

use crate::{
    server::{PlayerInputs, ReceiveSystems, TurnClient},
    stats::fall::Fall,
};
use defaria_core::{
    fluid::FluidView,
    physics::{Aabb, Body, Shapes, WorldShapes, collides, move_box},
    player::{EYE_HEIGHT, Look, Player, SIZE},
};

/// How far above where a player is the ground is looked for, in blocks.
pub const SEARCH_UP: i32 = 96;
/// How far below.
pub const SEARCH_DOWN: i32 = 160;

pub struct SpawnPlugin;

impl Plugin for SpawnPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<PlaceOnGround>().add_systems(
            PreUpdate,
            place_on_ground.in_set(SpawnSystems).after(ReceiveSystems),
        );
    }
}

/// Where players waiting for the ground are put on it, in `PreUpdate`,
/// after their inputs are stepped.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpawnSystems;

/// A player to put on the ground below (or above) where they are, once
/// it's loaded.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct PlaceOnGround;

/// Puts a player's feet at `feet` at once, standing (and `flying` or
/// not), facing `look` if one's given: their fall starts afresh, they
/// stop waiting for the ground, and their client is told where they are
/// (and which way they look) next.
pub fn put_player(entity: &mut EntityWorldMut, feet: DVec3, flying: bool, look: Option<Look>) {
    if let Some(mut body) = entity.get_mut::<Body>() {
        body.teleport(feet);
        body.velocity = DVec3::ZERO;
    }
    if let Some(mut transform) = entity.get_mut::<Transform>() {
        transform.translation = feet.as_vec3();
    }
    if let Some(mut player) = entity.get_mut::<Player>() {
        player.flying = flying;
        player.eye_height = EYE_HEIGHT;
        player.previous_eye_height = EYE_HEIGHT;
        player.drawn_eye_height = EYE_HEIGHT;
    }
    if let Some(mut fall) = entity.get_mut::<Fall>() {
        fall.reset();
    }
    if let Some(mut inputs) = entity.get_mut::<PlayerInputs>() {
        inputs.moved_now();
    }
    if let Some(look) = look {
        if let Some(mut turned) = entity.get_mut::<Look>() {
            *turned = look;
        }
        entity.insert(TurnClient(look));
    }
    entity.remove::<PlaceOnGround>();
}

/// What's below (or above) a place, for a player to stand on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ground {
    /// Feet here stand on it.
    At(DVec3),
    /// Some of what it stands on, or is in, isn't loaded yet.
    Loading,
    /// Nothing to stand on within reach.
    Nowhere,
}

/// The blocks a player's body with its feet at `feet` overlaps.
fn blocks_of(feet: DVec3) -> impl Iterator<Item = IVec3> {
    let body = Aabb::standing(feet, SIZE);
    let min = body.min.floor().as_ivec3();
    // A body exactly on a block's edge doesn't reach into the next.
    let max = (body.max - DVec3::splat(1e-9)).floor().as_ivec3();
    (min.x..=max.x).flat_map(move |x| {
        (min.y..=max.y).flat_map(move |y| (min.z..=max.z).map(move |z| IVec3::new(x, y, z)))
    })
}

/// The ground under (or over) a player with its feet at `feet`: where its
/// whole body, dropped from the first place at or above `feet` with room
/// for it (out of a hill, or the sea), comes to rest within
/// [`SEARCH_DOWN`] below, on whatever blocks it covers; or on the top of
/// a fluid on the way down.
pub fn find_ground(shapes: &impl Shapes, is_fluid: impl Fn(IVec3) -> bool, feet: DVec3) -> Ground {
    let loaded = |at: DVec3| blocks_of(at).all(|block| shapes.shape(block).is_some());
    let wet = |at: DVec3| blocks_of(at).any(&is_fluid);
    // Up out of whatever the feet are in, to where there's room.
    let mut top = DVec3::new(feet.x, feet.y.floor(), feet.z);
    loop {
        if top.y > feet.y + SEARCH_UP as f64 {
            return Ground::Nowhere;
        }
        if !loaded(top) {
            return Ground::Loading;
        }
        if !collides(Aabb::standing(top, SIZE), shapes) && !wet(top) {
            break;
        }
        top.y += 1.0;
    }
    // Then down until the body rests on something. The unloaded world
    // counts as solid, so what it rests on must be loaded to count.
    let drop = move_box(
        Aabb::standing(top, SIZE),
        DVec3::NEG_Y * SEARCH_DOWN as f64,
        0.0,
        false,
        shapes,
    );
    let rest = top + drop.offset;
    // A fluid on the way down: on its top.
    let mut y = top.y - 1.0;
    while y >= rest.y.floor() {
        let at = DVec3::new(feet.x, y, feet.z);
        if blocks_of(at)
            .filter(|block| block.y == y as i32)
            .any(&is_fluid)
        {
            return Ground::At(at + DVec3::Y);
        }
        y -= 1.0;
    }
    if !drop.landed {
        return Ground::Nowhere;
    }
    if !loaded(rest - DVec3::Y * 0.01) {
        return Ground::Loading;
    }
    Ground::At(rest)
}

/// Puts each player waiting for the ground on it once it's loaded; until
/// then, their falls don't count.
fn place_on_ground(
    mut commands: Commands,
    shapes: WorldShapes,
    fluids: FluidView,
    mut players: Query<(Entity, &Body, Option<&mut Fall>), With<PlaceOnGround>>,
) {
    for (entity, body, fall) in &mut players {
        if let Some(mut fall) = fall {
            fall.reset();
        }
        let is_fluid = |pos: IVec3| fluids.surface(pos).is_some();
        // With no ground within reach, they wait until there is (they
        // fall meanwhile, unhurt).
        if let Ground::At(feet) = find_ground(&shapes, is_fluid, body.position) {
            commands
                .entity(entity)
                .queue(move |mut entity: EntityWorldMut| {
                    put_player(&mut entity, feet, false, None);
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use bevy::platform::collections::HashSet;
    use defaria_core::{
        content::{BlockBox, block, fixture},
        testing::insert_chunk,
        world::{CHUNK_VOLUME, Chunk, ChunkCoord, ChunkMap},
    };

    use super::*;

    /// Blocks to look for the ground in: those solid (whole blocks, or
    /// slabs), those fluid, and from how high up it's loaded (`None`, all
    /// of it), and whether x below 0 is loaded.
    #[derive(Default)]
    struct Blocks {
        solid: HashSet<IVec3>,
        slabs: HashSet<IVec3>,
        fluid: HashSet<IVec3>,
        loaded_below: Option<i32>,
        unloaded_below: Option<i32>,
        west_unloaded: bool,
    }

    const SLAB: BlockBox = BlockBox {
        min: Vec3::ZERO,
        max: Vec3::new(1.0, 0.5, 1.0),
    };

    impl Shapes for Blocks {
        fn shape(&self, block: IVec3) -> Option<Cow<'_, [BlockBox]>> {
            if self.loaded_below.is_some_and(|top| block.y >= top)
                || self.unloaded_below.is_some_and(|bottom| block.y < bottom)
                || (self.west_unloaded && block.x < 0)
            {
                return None;
            }
            Some(if self.solid.contains(&block) {
                Cow::Borrowed(&[BlockBox::FULL])
            } else if self.slabs.contains(&block) {
                Cow::Borrowed(&[SLAB])
            } else {
                Cow::Borrowed(&[])
            })
        }
    }

    impl Blocks {
        /// Solid ground in the columns around the origin from `bottom` up
        /// to below `top`.
        fn ground(bottom: i32, top: i32) -> Self {
            let mut blocks = Self::default();
            blocks.fill(IVec3::new(-3, bottom, -3), IVec3::new(3, top - 1, 3));
            blocks
        }

        fn fill(&mut self, min: IVec3, max: IVec3) {
            for x in min.x..=max.x {
                for y in min.y..=max.y {
                    for z in min.z..=max.z {
                        self.solid.insert(IVec3::new(x, y, z));
                    }
                }
            }
        }

        /// The ground for feet at `x, y, z`.
        fn find(&self, x: f64, y: f64, z: f64) -> Ground {
            find_ground(self, |pos| self.fluid.contains(&pos), DVec3::new(x, y, z))
        }
    }

    fn at(x: f64, y: f64, z: f64) -> Ground {
        Ground::At(DVec3::new(x, y, z))
    }

    /// High in the air, the ground is the top of what's below.
    #[test]
    fn from_the_air_down_to_the_ground() {
        assert_eq!(
            Blocks::ground(0, 15).find(0.5, 54.4, 0.5),
            at(0.5, 15.0, 0.5)
        );
    }

    /// On a corner of four columns (as the start is), on the highest of
    /// them; and with a hole dug in one, on the others.
    #[test]
    fn on_whatever_the_body_covers() {
        let mut blocks = Blocks::ground(0, 15);
        blocks.solid.insert(IVec3::new(-1, 15, -1));
        assert_eq!(blocks.find(0.0, 54.4, 0.0), at(0.0, 16.0, 0.0));
        let mut blocks = Blocks::ground(0, 15);
        for y in 0..15 {
            blocks.solid.remove(&IVec3::new(0, y, 0));
        }
        assert_eq!(blocks.find(0.0, 54.4, 0.0), at(0.0, 15.0, 0.0));
    }

    /// A body whose side is on a block's edge doesn't reach into the
    /// block beyond: water there isn't under it.
    #[test]
    fn up_to_a_blocks_edge_but_not_beyond() {
        let mut blocks = Blocks::ground(0, 15);
        blocks.fluid.extend((15..20).map(|y| IVec3::new(1, y, 0)));
        assert_eq!(blocks.find(0.7, 54.4, 0.5), at(0.7, 15.0, 0.5));
    }

    /// Inside a hill, the ground is its top, not a cave below.
    #[test]
    fn from_inside_a_hill_up_to_its_top() {
        let mut blocks = Blocks::ground(0, 10);
        blocks.fill(IVec3::new(-3, 13, -3), IVec3::new(3, 39, 3));
        assert_eq!(blocks.find(0.0, 20.0, 0.0), at(0.0, 40.0, 0.0));
    }

    /// Over a slab, on the slab.
    #[test]
    fn on_a_slab() {
        let mut blocks = Blocks::ground(0, 10);
        blocks.slabs.insert(IVec3::new(0, 10, 0));
        assert_eq!(blocks.find(0.5, 30.0, 0.5), at(0.5, 10.5, 0.5));
    }

    /// Over the sea, on its top, whether the start is above it or in it.
    #[test]
    fn on_the_waters_top() {
        let mut blocks = Blocks::ground(0, 5);
        for x in -3..=3 {
            for z in -3..=3 {
                blocks.fluid.extend((5..20).map(|y| IVec3::new(x, y, z)));
            }
        }
        assert_eq!(blocks.find(0.0, 54.0, 0.0), at(0.0, 20.0, 0.0));
        assert_eq!(blocks.find(0.0, 10.0, 0.0), at(0.0, 20.0, 0.0));
    }

    /// What it would stand on, or the start, isn't loaded yet: wait.
    /// Nothing within reach: nowhere.
    #[test]
    fn waits_for_the_ground_to_load() {
        let blocks = Blocks {
            loaded_below: Some(100),
            ..Blocks::ground(0, 15)
        };
        assert_eq!(blocks.find(0.0, 54.4, 0.0), at(0.0, 15.0, 0.0), "loaded");
        let blocks = Blocks {
            loaded_below: Some(40),
            ..Blocks::ground(0, 15)
        };
        assert_eq!(blocks.find(0.0, 54.4, 0.0), Ground::Loading);
        // A neighbouring chunk the body reaches into.
        let blocks = Blocks {
            west_unloaded: true,
            ..Blocks::ground(0, 15)
        };
        assert_eq!(blocks.find(0.0, 54.4, 0.0), Ground::Loading);
        // Loaded where it is, but not below, where it'd come to rest.
        let blocks = Blocks {
            unloaded_below: Some(20),
            ..Blocks::ground(0, 15)
        };
        assert_eq!(blocks.find(0.0, 54.4, 0.0), Ground::Loading);
        assert_eq!(
            Blocks::ground(-500, -400).find(0.0, 54.4, 0.0),
            Ground::Nowhere
        );
    }

    /// A player waiting for the ground isn't hurt by falls (onto the
    /// unloaded world, which is solid), and is put on the ground once it
    /// loads, standing still, its fall afresh.
    #[test]
    fn a_player_waits_unhurt_then_stands_on_the_ground() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<ChunkMap>()
            .add_plugins(SpawnPlugin);
        let feet = DVec3::new(8.0, 40.0, 8.0);
        let mut fall = Fall::default();
        fall.land(30.0);
        let player = app
            .world_mut()
            .spawn((
                Player::default(),
                Body::new(feet, SIZE, 0.6),
                Transform::default(),
                fall,
                PlaceOnGround,
            ))
            .id();
        app.update();
        let world = app.world_mut();
        assert!(world.get::<PlaceOnGround>(player).is_some(), "waits");
        assert!(
            world
                .get_mut::<Fall>(player)
                .unwrap()
                .take_landed()
                .is_empty()
        );
        assert_eq!(world.get::<Body>(player).unwrap().position, feet);

        // Stone below y 20, air above, in the chunks around.
        for x in -1..=1 {
            for y in 0..=2 {
                for z in -1..=1 {
                    let mut chunk = Chunk::default();
                    let origin = ChunkCoord(IVec3::new(x, y, z)).origin();
                    for index in 0..CHUNK_VOLUME {
                        let local = Chunk::position_of(index);
                        if origin.y + local.y < 20 {
                            chunk.put(local, block("stone"));
                        }
                    }
                    insert_chunk(&mut app, IVec3::new(x, y, z), chunk);
                }
            }
        }
        app.world_mut().get_mut::<Fall>(player).unwrap().land(30.0);
        app.update();
        let world = app.world_mut();
        assert!(world.get::<PlaceOnGround>(player).is_none(), "placed");
        assert_eq!(
            world.get::<Body>(player).unwrap().position,
            DVec3::new(8.0, 20.0, 8.0)
        );
        assert!(
            world
                .get_mut::<Fall>(player)
                .unwrap()
                .take_landed()
                .is_empty()
        );
    }
}
