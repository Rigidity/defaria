//! Where players start, and putting them places.
//!
//! A new player, and one who respawns, starts at the [`Start`] on the
//! ground: they're [`PlaceOnGround`] until
//! what they'd stand on there has loaded, then put on it: their body
//! dropped from where they are (or from the first place above with room,
//! out of a hill or the sea) onto whatever it covers, or onto the top of
//! the water on the way, so nobody starts in the air or inside a hill.
//! Where the generator's land is higher than they are (a floating mass
//! over the start), they're dropped from its top instead, so they start
//! on the highest land rather than under it.
//! The start is `player::start_pose`, but where its column is under the
//! planet's sea, the nearest dry column ([`Terrain::nearest_dry`]), so
//! nobody starts on the seabed or swimming; with no dry land within
//! [`DRY_REACH`], on the top of the water. It's worked out once for the
//! planet, as its world opens.
//! Until then their falls don't count. A player put somewhere else meanwhile (a
//! `tp`, a scenario's `camera`) stays there instead.
//!
//! [`put_player`] is how the server moves a player at once: their body,
//! eyes and fall start afresh there, and their client is told.

use bevy::{math::DVec3, prelude::*};

use crate::{
    server::{PlayerInputs, ReceiveSystems, TurnClient},
    stats::fall::Fall,
    streaming::WorldSource,
    worldgen::Terrain,
};
use defaria_core::{
    fluid::FluidView,
    physics::{Aabb, Body, Shapes, WorldShapes, collides, move_box},
    player::{EYE_HEIGHT, Look, Player, SIZE, start_pose},
};

/// How far above where a player is the ground is looked for, in blocks.
pub const SEARCH_UP: i32 = 96;
/// How far below.
pub const SEARCH_DOWN: i32 = 160;
/// How far from the start's column, along each axis, dry land is looked
/// for when the start is under the sea, in columns.
pub const DRY_REACH: i32 = 256;

pub struct SpawnPlugin;

impl Plugin for SpawnPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<PlaceOnGround>()
            .init_resource::<Start>()
            .add_systems(
                PreUpdate,
                (
                    find_start
                        .run_if(resource_exists_and_changed::<WorldSource>)
                        .before(ReceiveSystems),
                    place_on_ground.in_set(SpawnSystems).after(ReceiveSystems),
                ),
            );
    }
}

/// Where new players, and those who respawn with no respawn point, start
/// on this planet, before they're put on the ground: see the module's
/// docs.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct Start {
    pub feet: DVec3,
    pub look: Look,
}

impl Default for Start {
    fn default() -> Self {
        let (feet, look) = start_pose();
        Self { feet, look }
    }
}

impl Start {
    /// The start on `terrain`: [`start_pose`]'s, or, where its column is
    /// under the sea, the middle of the nearest dry column at its height.
    pub fn on(terrain: &Terrain) -> Self {
        if let Some(pos) = terrain.start_feet {
            return Self {
                feet: pos.as_dvec3() + DVec3::new(0.5, 0., 0.5),
                look: Look {
                    yaw: 0.,
                    pitch: -0.18,
                },
            };
        }
        let start = Self::default();
        let column = start.feet.floor().as_ivec3().xz();
        if terrain.dry(column.x, column.y) {
            return start;
        }
        let Some(dry) = terrain.nearest_dry(column, DRY_REACH) else {
            return start;
        };
        Self {
            feet: DVec3::new(f64::from(dry.x) + 0.5, start.feet.y, f64::from(dry.y) + 0.5),
            ..start
        }
    }
}

/// Works out the [`Start`] as the world opens.
fn find_start(source: Res<WorldSource>, mut start: ResMut<Start>) {
    *start = source
        .terrain
        .as_deref()
        .map_or_else(Start::default, Start::on);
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
        body.size = SIZE;
    }
    if let Some(mut transform) = entity.get_mut::<Transform>() {
        transform.translation = feet.as_vec3();
    }
    if let Some(mut player) = entity.get_mut::<Player>() {
        player.flying = flying;
        player.noclip &= flying;
        player.swimming = false;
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

/// Where a player with its feet at `feet` is dropped onto the ground
/// from: there, or the generator's `top` of its column if that's higher.
fn dropped_from(feet: DVec3, top: Option<i32>) -> DVec3 {
    top.map_or(feet, |top| {
        DVec3::new(feet.x, feet.y.max(top as f64), feet.z)
    })
}

/// Puts each player waiting for the ground on it once it's loaded; until
/// then, their falls don't count.
fn place_on_ground(
    mut commands: Commands,
    shapes: WorldShapes,
    fluids: FluidView,
    mut players: Query<(Entity, &Body, Option<&mut Fall>), With<PlaceOnGround>>,
    source: Option<Res<WorldSource>>,
) {
    let terrain = source.as_ref().and_then(|source| source.terrain.as_ref());
    for (entity, body, fall) in &mut players {
        if let Some(mut fall) = fall {
            fall.reset();
        }
        let is_fluid = |pos: IVec3| fluids.surface(pos).is_some();
        // With no ground within reach, they wait until there is (they
        // fall meanwhile, unhurt).
        let at = body.position.floor().as_ivec3();
        let from = dropped_from(
            body.position,
            terrain
                .filter(|t| t.start_feet.is_none_or(|feet| feet.xz() != at.xz()))
                .map(|t| t.top(at.x, at.z)),
        );
        // Client inputs during loading carry the default surface look.
        // Send the site orientation when the room is actually ready.
        let site_look = terrain
            .filter(|t| t.start_feet.is_some_and(|p| p.xz() == at.xz()))
            .map(|t| Start::on(t).look);
        if let Ground::At(feet) = find_ground(&shapes, is_fluid, from) {
            commands
                .entity(entity)
                .queue(move |mut entity: EntityWorldMut| {
                    put_player(&mut entity, feet, false, site_look);
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use bevy::{ecs::system::RunSystemOnce, platform::collections::HashSet};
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

    /// Players are dropped from the generator's top of their column where
    /// it's over them, and from where they are where it's under them.
    #[test]
    fn dropped_from_the_highest_land() {
        let feet = DVec3::new(8.5, 40.0, 8.5);
        assert_eq!(dropped_from(feet, None), feet);
        assert_eq!(dropped_from(feet, Some(12)), feet);
        assert_eq!(dropped_from(feet, Some(90)), DVec3::new(8.5, 90.0, 8.5));
    }

    /// On a planet of floating masses, a new player under a mass is put on
    /// the top of the highest one, not on the floor below it.
    #[test]
    fn a_new_player_starts_on_the_highest_mass() {
        use crate::testing::world_app;
        let mut content = fixture().clone();
        content.set_planet("fixture:masses").unwrap();
        let terrain = Terrain::new(
            crate::worldgen::TerrainSettings::default().seed,
            content.planet().unwrap(),
        );
        // A column with a mass over air over the floor.
        let (x, z) = (0..64)
            .flat_map(|x| (0..64).map(move |z| (x, z)))
            .find(|&(x, z)| {
                let top = terrain.top(x, z);
                (1..20).any(|below| {
                    terrain
                        .ground_voxel(IVec3::new(x, top - 1 - below, z))
                        .is_air()
                }) && top > 60
            })
            .expect("a mass over air near the start");
        let top = terrain.top(x, z);
        let mut app = world_app(content)
            .resource(defaria_core::save::NewWorldPlanet("fixture:masses".into()))
            .plugins(SpawnPlugin)
            .home(Vec3::new(x as f32, top as f32, z as f32))
            .build();
        let player = app
            .world_mut()
            .spawn((
                Player::default(),
                Body::new(DVec3::new(x as f64 + 0.5, 30.0, z as f64 + 0.5), SIZE, 0.6),
                Transform::default(),
                PlaceOnGround,
            ))
            .id();
        app.update();
        let world = app.world_mut();
        let feet = world.get::<Body>(player).unwrap().position;
        assert!(
            world.get::<PlaceOnGround>(player).is_none(),
            "placed: {feet}, top {top}"
        );
        assert!(feet.y >= top as f64, "at {feet}, under the top at {top}");
    }

    #[test]
    fn placement_keeps_the_player_inside_the_start_room_and_turns_the_client() {
        use defaria_core::content::{StartSite, StructureFeature};
        let mut content = fixture().clone();
        let hut = StructureFeature {
            id: "fixture:hut".into(),
            structure: std::sync::Arc::new(content.structure("fixture:hut").unwrap().clone()),
            sink: 0,
            turn: false,
        };
        let site = StartSite {
            feet: IVec3::new(0, -8, 0),
            rooms: vec![(IVec3::new(-2, -9, -1), vec![hut])],
        };
        for planet in &mut content.planets {
            planet.start_site = Some(site.clone());
        }
        let terrain = Terrain::new(
            crate::worldgen::TerrainSettings::default().seed,
            content.planet().unwrap(),
        );
        let start = Start::on(&terrain);
        let mut app = crate::testing::world_app(content)
            .plugins(SpawnPlugin)
            .home(start.feet.as_vec3())
            .build();
        let id = app
            .world_mut()
            .spawn((
                defaria_core::player::player(start.feet, Look::default()),
                PlaceOnGround,
            ))
            .id();
        app.update();
        let world = app.world();
        assert!(world.get::<PlaceOnGround>(id).is_none());
        assert_eq!(world.get::<Look>(id), Some(&start.look));
        assert_eq!(world.get::<Body>(id).unwrap().position, start.feet);
        assert!(world.get::<TurnClient>(id).is_some());
    }

    /// The fixture's `planet` and its terrain, and a world of it loaded
    /// around `column`, from the start's height down to the land.
    fn planet_app(planet: &str, column: impl Fn(&Terrain) -> IVec2) -> (App, Terrain) {
        use crate::testing::world_app;
        let mut content = fixture().clone();
        content.set_planet(planet).unwrap();
        let terrain = Terrain::new(
            crate::worldgen::TerrainSettings::default().seed,
            content.planet().unwrap(),
        );
        let at = column(&terrain);
        let app = world_app(content)
            .resource(defaria_core::save::NewWorldPlanet(planet.into()))
            .plugins(SpawnPlugin)
            .resource(defaria_core::streaming::StreamingSettings {
                radius: 2,
                above: 2,
                below: 4,
                surface: 0,
                ..default()
            })
            .home(Vec3::new(at.x as f32, start_pose().0.y as f32, at.y as f32))
            .build();
        (app, terrain)
    }

    /// Puts a player waiting for the ground at `feet` on it, and returns
    /// where they stand and whether they're in a fluid.
    fn land(app: &mut App, feet: DVec3) -> (DVec3, bool) {
        let look = Look::default();
        let player = app
            .world_mut()
            .spawn((defaria_core::player::player(feet, look), PlaceOnGround))
            .id();
        for _ in 0..3 {
            app.update();
        }
        let world = app.world_mut();
        let feet = world.get::<Body>(player).unwrap().position;
        assert!(
            world.get::<PlaceOnGround>(player).is_none(),
            "still waiting at {feet}"
        );
        let wet = world
            .run_system_once(move |fluids: FluidView| {
                blocks_of(feet).any(|block| fluids.surface(block).is_some())
            })
            .unwrap();
        (feet, wet)
    }

    /// On every one of the test mods' planets, a new player starts on dry
    /// land: where the start is under the sea (`fixture:rugged`'s), in
    /// the nearest dry column, not on the seabed.
    #[test]
    fn new_players_start_on_dry_land() {
        let start = start_pose().0;
        let column = start.floor().as_ivec3().xz();
        let mut moved = 0;
        for planet in &fixture().planets {
            let id = &planet.id;
            let dry = |terrain: &Terrain| terrain.nearest_dry(column, DRY_REACH).unwrap();
            let (mut app, terrain) = planet_app(id, dry);
            let dry = dry(&terrain);
            let found = *app.world().resource::<Start>();
            assert_eq!(found, Start::on(&terrain), "{id}");
            assert_eq!(found.feet.floor().as_ivec3().xz(), dry, "{id}");
            moved += usize::from(dry != column);
            let (feet, wet) = land(&mut app, found.feet);
            assert_eq!(feet.floor().as_ivec3().xz(), dry, "{id}: at {feet}");
            let top = terrain.top(dry.x, dry.y);
            assert!(feet.y >= top as f64, "{id}: at {feet}, under the top {top}");
            assert!(!wet, "{id}: in the water at {feet}");
        }
        assert!(moved >= 1, "a planet whose start is under the sea");
    }

    /// Only the start moves off the sea: a player waiting for the ground
    /// anywhere else over it (a respawn point on a raft), even in the
    /// start's own column, is put on the water's top where they are.
    #[test]
    fn only_the_start_moves_off_the_sea() {
        let start = start_pose().0;
        let (mut app, _) = planet_app("fixture:rugged", |_| start.floor().as_ivec3().xz());
        assert_ne!(app.world().resource::<Start>().feet, start);
        let (feet, _) = land(&mut app, start);
        assert_eq!((feet.x, feet.z), (start.x, start.z), "at {feet}");
        assert_eq!(feet.y, 12.0, "on the sea's top: {feet}");
    }

    /// The dry column nearest a place is the nearest there is: none nearer
    /// is dry, and a dry one is its own.
    #[test]
    fn the_nearest_dry_column_is_the_nearest() {
        let mut content = fixture().clone();
        content.set_planet("fixture:rugged").unwrap();
        let terrain = Terrain::new(
            crate::worldgen::TerrainSettings::default().seed,
            content.planet().unwrap(),
        );
        let start = start_pose().0.floor().as_ivec3().xz();
        assert!(!terrain.dry(start.x, start.y), "rugged's start is at sea");
        let found = terrain.nearest_dry(start, 64).unwrap();
        assert!(terrain.dry(found.x, found.y));
        let distance = |c: IVec2| (c - start).length_squared();
        for x in -64..=64 {
            for z in -64..=64 {
                let column = start + IVec2::new(x, z);
                if terrain.dry(column.x, column.y) {
                    assert!(distance(column) >= distance(found), "{column} is nearer");
                }
            }
        }
        assert_eq!(terrain.nearest_dry(found, 64), Some(found));
        // Nothing dry within reach.
        assert_eq!(terrain.nearest_dry(start, 0), None);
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
        assert_eq!(blocks.find(0.65, 54.4, 0.5), at(0.65, 15.0, 0.5));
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
