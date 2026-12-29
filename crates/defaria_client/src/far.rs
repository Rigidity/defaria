//! Drawing the distant land the server sends (see `defaria_core::far`),
//! as many levels of it as the player's settings ask for (none by
//! default, when it costs nothing), or `--far`'s ([`FarOverride`]):
//! each tile an entity, at its place and scaled by its cells' size, its
//! cells meshed on the async task pool.
//!
//! A tile is drawn whole until finer land (a drawn chunk under a level 1
//! tile, or a finer tile that's been meshed) covers any of its eighths;
//! then it's meshed again in eight pieces, one an eighth, and each piece
//! is hidden while what covers its eighth is drawn. So finer land
//! replaces coarser as it comes, an eighth at a time, with nothing drawn
//! twice (but for the frames the pieces take to mesh) and no gap. Each
//! piece's sides near the surface are drawn whatever is beside them
//! (`meshing::far_piece_meshes`), so where land beside it is at another
//! level of detail, its ground a little higher or lower, the step between
//! them is closed rather than open to the sky.

use std::sync::Arc;

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
    tasks::{Task, futures::check_ready},
};

pub mod fade;

use fade::{Fade, FadedIn};

use crate::{
    fly_camera::EyeView,
    fog::{ChunkFog, MIN_SCALE},
    meshing::{self, Meshed, ModelFaces, draw_order::LandCube},
    net::{FromServer, ServerConnection, ToServer},
    session::GameState,
    settings::PlayerSettings,
    voxel_material::{BlockMaterial, VoxelMaterial},
};
use defaria_core::{
    content::Content,
    far::{Child, FarTaskTimer, MAX_LEVELS, Tile, TileCells},
    light::MAX_LIGHT,
    net::{ClientMessage, ServerMessage},
    profile::{self, Area},
    streaming::{StreamingSettings, StreamingStatus, StreamingStatusSystems},
    world::{CHUNK_SIZE, ChunkCoord, ChunkMap},
};

pub struct FarLandPlugin;

impl Plugin for FarLandPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FarTiles>()
            .init_resource::<RetiringTiles>()
            .init_resource::<CoverageChanges>()
            .add_observer(chunk_undrawn)
            .init_resource::<FarLevels>()
            .init_resource::<AskedFor>()
            .register_type::<FarTile>()
            .register_type::<FarLevels>()
            .add_systems(
                Update,
                (
                    ask_for_distant_land,
                    receive_far_land,
                    expire_tiles,
                    remesh_on_new_content,
                    show_far_meshes,
                    show_whole_columns,
                    fade_in_chunks,
                    hide_covered_pieces,
                    fade::advance_fades,
                )
                    .chain()
                    .after(meshing::RemeshChunks)
                    .run_if(in_state(GameState::Playing)),
            )
            .add_systems(
                PostUpdate,
                unsettle_while_meshing.after(StreamingStatusSystems),
            )
            .add_systems(OnExit(GameState::Playing), forget_far_land);
    }
}

/// How many levels of distant land to draw, whatever the player's
/// settings say: `--far`'s, for headless runs and measurements.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FarOverride(pub u8);

/// How many levels of distant land the server sends: what the client
/// asked for, at most what the server allows. The fog reaches as far as
/// they do.
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Resource)]
pub struct FarLevels(pub u8);

/// The levels the client last asked the server for, on this connection.
#[derive(Resource, Debug, Default)]
struct AskedFor(Option<u8>);

/// The tiles of distant land the client has, by tile.
#[derive(Resource, Default)]
pub struct FarTiles(pub HashMap<Tile, Entity>);

/// Tiles the server has dropped, still drawn until finer land covers
/// them or fills the view up to the fog, or until the world around
/// the player has settled (what replaces them has come) and
/// [`RETIRE_SECONDS`] have passed, or [`MAX_RETIRE_SECONDS`]. Not on the
/// way to another planet: nothing there replaces them.
#[derive(Resource, Default)]
pub struct RetiringTiles(pub HashMap<Tile, (Entity, f32)>);

/// A piece can change coverage only if the land in its own volume
/// changed. Missing intermediate levels are allowed, so visit every
/// ancestor, even where there's no tile at the next level.
#[derive(Resource, Default)]
struct CoverageChanges(HashSet<Tile>);

impl CoverageChanges {
    fn include(&mut self, mut tile: Tile) {
        while tile.level <= MAX_LEVELS {
            self.0.insert(tile);
            tile.coord = tile.coord.div_euclid(IVec3::splat(2));
            tile.level += 1;
        }
    }
}

/// Remember the position before despawn takes the chunk coordinate with it.
fn chunk_undrawn(
    removed: On<Remove<Meshed>>,
    coords: Query<&ChunkCoord>,
    tiles: Res<FarTiles>,
    retiring: Res<RetiringTiles>,
    mut changes: ResMut<CoverageChanges>,
) {
    if (!tiles.0.is_empty() || !retiring.0.is_empty())
        && let Ok(coord) = coords.get(removed.entity)
    {
        changes.include(Tile::of_chunk(1, coord.0));
    }
}

/// How old a dropped tile must be for a settled world to discard it.
pub const RETIRE_SECONDS: f32 = 2.0;
/// The longest a dropped tile is still drawn, settled or not.
pub const MAX_RETIRE_SECONDS: f32 = 30.0;

/// A tile of distant land: its cells, as the server sent them.
#[derive(Component, Reflect)]
#[reflect(Component, from_reflect = false)]
pub struct FarTile {
    #[reflect(ignore)]
    pub tile: Tile,
    /// Its cells and what's beside it.
    #[reflect(ignore)]
    data: Arc<TileCells>,
}

/// A tile shown only once every tile of its column the server sent with
/// it has been meshed, so a column's land appears whole (not the sea
/// floor before the sea over it): the column's tiles.
#[derive(Component, Debug, Clone)]
pub struct FarWaiting(Vec<Entity>);

/// A tile the server sent again (made again after an edit), drawn until
/// the one sent in its place shows: a child of that one, at the same place,
/// and shown whether it is or not.
#[derive(Component, Debug, Clone, Copy)]
pub struct Replaced;

/// A tile's meshes being built: whole, or in eighths.
#[derive(Component)]
struct FarMeshTask {
    task: Task<Vec<[Mesh; 3]>>,
    split: bool,
}

/// A tile that's been meshed: the entities drawing it (their children
/// hold its meshes), whole or by eighth.
#[derive(Component, Debug, Clone)]
pub enum FarPieces {
    Whole(Entity),
    Eighths([Entity; 8]),
}

impl FarPieces {
    /// Every entity drawing it.
    pub fn entities(&self) -> &[Entity] {
        match self {
            Self::Whole(whole) => std::slice::from_ref(whole),
            Self::Eighths(eighths) => eighths,
        }
    }
}

/// The levels of distant land the player wants: `--far`'s, or the
/// settings'.
pub fn wanted_levels(settings: Option<&PlayerSettings>, over: Option<&FarOverride>) -> u8 {
    match (over, settings) {
        (Some(over), _) => over.0,
        (None, Some(settings)) => settings.0.distant_land,
        (None, None) => 0,
    }
}

/// Asks the server for the levels of distant land the player wants, on
/// a new connection and whenever that changes.
fn ask_for_distant_land(
    settings: Option<Res<PlayerSettings>>,
    over: Option<Res<FarOverride>>,
    connection: Option<Res<ServerConnection>>,
    mut asked: ResMut<AskedFor>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Some(connection) = connection else {
        return;
    };
    if connection.is_added() {
        asked.0 = None;
    }
    let wanted = wanted_levels(settings.as_deref(), over.as_deref());
    if asked.0 != Some(wanted) {
        asked.0 = Some(wanted);
        to_server.write(ToServer(ClientMessage::DistantLand(wanted)));
    }
}

/// Spawns, replaces and drops the tiles the server says, those of the
/// levels it no longer sends, and those of a planet left.
fn receive_far_land(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    mut tiles: ResMut<FarTiles>,
    mut retiring: ResMut<RetiringTiles>,
    mut levels: ResMut<FarLevels>,
    mut changes: ResMut<CoverageChanges>,
    timer: Option<Res<FarTaskTimer>>,
    time: Res<Time>,
    content: Res<Content>,
    faces: Res<ModelFaces>,
    mut shared: Local<Option<Arc<Content>>>,
) {
    if content.is_changed() {
        *shared = None;
    }
    for FromServer(message) in messages.read() {
        match message {
            ServerMessage::FarColumn(column) => {
                let content = shared.get_or_insert_with(|| Arc::new(content.clone()));
                let mut entities = Vec::new();
                for data in column {
                    let tile = data.tile;
                    // A waiting tile also changes the search through missing levels.
                    changes.include(tile);
                    let old: Vec<Entity> = (tiles.0.remove(&tile))
                        .into_iter()
                        .chain(retiring.0.remove(&tile).map(|(entity, _)| entity))
                        .collect();
                    let data = Arc::new(data.clone());
                    let entity = commands
                        .spawn((
                            Name::new("Far tile"),
                            crate::origin::Anchor(tile.origin().as_dvec3()),
                            Transform::from_translation(tile.origin().as_vec3())
                                .with_scale(Vec3::splat(tile.cell() as f32)),
                            Visibility::Hidden,
                            mesh_task(&data, content, &faces, false, timer.as_deref()),
                            FarTile { tile, data },
                            DespawnOnExit(GameState::Playing),
                        ))
                        .id();
                    // Sent again (made again after an edit): the old one draws
                    // until the new one shows, in its place, and goes with
                    // it (see `Replaced`).
                    for old in old {
                        commands.entity(old).insert((
                            Replaced,
                            ChildOf(entity),
                            Transform::IDENTITY,
                            Visibility::Visible,
                        ));
                    }
                    tiles.0.insert(tile, entity);
                    entities.push(entity);
                }
                for &entity in &entities {
                    commands.entity(entity).insert(FarWaiting(entities.clone()));
                }
            }
            ServerMessage::FarDrop(tile) => {
                if let Some(entity) = tiles.0.remove(tile) {
                    retiring.0.insert(*tile, (entity, time.elapsed_secs()));
                    // It may already be completely covered.
                    changes.0.insert(*tile);
                }
            }
            ServerMessage::FarLevels(now) => {
                levels.set_if_neq(FarLevels(*now));
                // The levels it no longer sends go at once.
                let finer = |tile: &Tile| tile.level <= *now;
                let gone = (tiles.0.extract_if(|tile, _| !finer(tile)).map(|(_, e)| e)).chain(
                    retiring
                        .0
                        .extract_if(|tile, _| !finer(tile))
                        .map(|(_, (e, _))| e),
                );
                for entity in gone.collect::<Vec<_>>() {
                    commands.entity(entity).despawn();
                }
            }
            // On another planet: the last one's land goes at once, rather
            // than stand in the new one's until that comes. The server has
            // dropped it all by now, and the new planet's comes after this,
            // on the same stream.
            ServerMessage::Planet { .. } => {
                let left = (tiles.0.drain().map(|(_, entity)| entity))
                    .chain(retiring.0.drain().map(|(_, (entity, _))| entity));
                for entity in left {
                    commands.entity(entity).despawn();
                }
            }
            _ => {}
        }
    }
}

/// Meshes `tile`'s `cells` on the async task pool: whole, or in eighths.
fn mesh_task(
    data: &Arc<TileCells>,
    content: &Arc<Content>,
    faces: &ModelFaces,
    split: bool,
    timer: Option<&FarTaskTimer>,
) -> FarMeshTask {
    let (data, content, faces) = (data.clone(), content.clone(), faces.index.clone());
    let task = FarTaskTimer::spawn(timer, move || {
        let _time = profile::task("meshing distant land", Area::DistantLand);
        let (tile, cells) = (data.tile, &data.cells);
        let size = CHUNK_SIZE as i32;
        let boxes: Vec<(IVec3, IVec3)> = match split {
            false => vec![(IVec3::ZERO, IVec3::splat(size))],
            true => (0..8)
                .map(|piece| {
                    let min = Tile::piece_min(piece);
                    (min, min + size / 2)
                })
                .collect(),
        };
        let sea = content.planet().map(|planet| planet.sea);
        let sky = |at: IVec3| match (sea, cells.fluid_at(at)) {
            (Some(sea), Some(_)) => {
                let filter = content.state(sea.fluid).light_filter;
                sea_light(tile, at.y, sea.level, filter)
            }
            _ => MAX_LIGHT,
        };
        (boxes.into_iter())
            .map(|(min, max)| {
                let beside = |pos| data.sides.solid(pos);
                meshing::far_piece_meshes(cells, min, max, sky, beside, &content, &faces)
            })
            .collect()
    });
    FarMeshTask { task, split }
}

/// The sky light in a sea cell of `tile` at height `y` (in its cells),
/// with the sea's surface at `level` and its fluid dimming light by
/// `filter` a block: what the voxel at the cell's bottom has, where the
/// sea bed it lights is. (Its middle would light a coarse cell's bed as
/// if it were half a cell nearer the surface, paler than the real one.)
fn sea_light(tile: Tile, y: i32, level: i32, filter: u8) -> u8 {
    let bottom = tile.origin().y + y * tile.cell();
    let depth = level - bottom;
    (MAX_LIGHT as i32 - filter as i32 * depth).clamp(0, MAX_LIGHT as i32) as u8
}

/// With other content (a server's mods), every tile is meshed again.
fn remesh_on_new_content(
    mut commands: Commands,
    content: Res<Content>,
    faces: Res<ModelFaces>,
    timer: Option<Res<FarTaskTimer>>,
    tiles: Query<(Entity, &FarTile, Option<&FarPieces>)>,
) {
    if !content.is_changed() || content.is_added() {
        return;
    }
    let content = Arc::new(content.clone());
    for (entity, tile, pieces) in &tiles {
        let split = matches!(pieces, Some(FarPieces::Eighths(_)));
        commands.entity(entity).insert(mesh_task(
            &tile.data,
            &content,
            &faces,
            split,
            timer.as_deref(),
        ));
    }
}

/// Shows each tile's meshes once they're built, in place of any before.
fn show_far_meshes(
    mut commands: Commands,
    mut tasks: Query<(Entity, &FarTile, &mut FarMeshTask, Option<&FarPieces>)>,
    mut meshes: ResMut<Assets<Mesh>>,
    material: Res<BlockMaterial>,
) {
    for (entity, tile, mut task, old) in &mut tasks {
        let Some(built) = check_ready(&mut task.task) else {
            continue;
        };
        let split = task.split;
        commands.entity(entity).remove::<FarMeshTask>();
        if let Some(old) = old {
            for &piece in old.entities() {
                commands.entity(piece).despawn();
            }
        }
        let pieces: Vec<Entity> = (built.into_iter().enumerate())
            .map(|(i, [opaque, cutout, translucent])| {
                let cube = match split {
                    false => LandCube::from(tile.tile),
                    true => tile.tile.child(i).into(),
                };
                let piece = commands
                    .spawn((
                        Name::new("Far piece"),
                        Transform::default(),
                        Visibility::default(),
                        ChildOf(entity),
                    ))
                    .id();
                for (mesh, material, cube) in [
                    (opaque, &material.material, None),
                    (cutout, &material.cutout, None),
                    (translucent, &material.translucent, Some(cube)),
                ] {
                    if mesh.count_vertices() > 0 {
                        let mut part = commands.spawn((
                            meshing::MeshSize::of(&mesh),
                            Mesh3d(meshes.add(mesh)),
                            MeshMaterial3d(material.clone()),
                            Transform::default(),
                            ChildOf(piece),
                        ));
                        if let Some(cube) = cube {
                            part.insert(cube);
                        }
                    }
                }
                piece
            })
            .collect();
        let pieces = match split {
            false => FarPieces::Whole(pieces[0]),
            true => FarPieces::Eighths(pieces.try_into().expect("eight pieces")),
        };
        commands.entity(entity).insert(pieces);
    }
}

/// Stop drawing dropped tiles before working out what they cover.
fn expire_tiles(
    origin: crate::origin::Origin,
    mut commands: Commands,
    mut retiring: ResMut<RetiringTiles>,
    mut changes: ResMut<CoverageChanges>,
    time: Res<Time>,
    status: Option<Res<StreamingStatus>>,
    fog: Option<Res<ChunkFog>>,
    camera: Query<&GlobalTransform, With<EyeView>>,
    fading: Query<(&ChunkCoord, &Fade)>,
    settings: Option<Res<StreamingSettings>>,
) {
    if retiring.0.is_empty() {
        return;
    }
    // After a jump a single coarse eighth can span more than the
    // entire band of loaded chunks, so it will never be fully covered.
    // Once the chunks fill the view, retire tiles reaching into it:
    // anything missing beyond is in the fog. At minimum scale the fog
    // can still reach past the chunks, and when open to distant land
    // (ordinary flight) the view still depends on those tiles.
    // Both fog and camera are from the last PostUpdate.
    let view = fog
        .filter(|fog| !fog.far && fog.target > MIN_SCALE)
        .and_then(|fog| {
            let eyes = origin.previous(camera.iter().next()?).xz();
            Some((eyes, fog.scale * fog.shape.sideways))
        });
    let now = time.elapsed_secs();
    // A long jump drops thousands of tiles together. While the fog
    // hides the rest, unload them a few at a time like chunks, before
    // they all time out on the same frame. Keep batching even if the
    // world settles. Those in view never wait for this budget.
    let clear_settled =
        (view.is_none() || settings.is_none()) && status.is_some_and(|status| status.settled);
    let mut budget = settings.map_or(0, |settings| settings.unloads_this_frame(retiring.0.len()));
    retiring.0.retain(|tile, &mut (entity, since)| {
        let waited = now - since;
        let expired = waited > MAX_RETIRE_SECONDS || clear_settled && waited > RETIRE_SECONDS;
        if expired
            || view.is_some_and(|(eyes, radius)| {
                if waited > RETIRE_SECONDS && budget > 0 {
                    budget -= 1;
                    return true;
                }
                let min = tile.origin().xz().as_dvec2();
                let max = min + (tile.chunks() * CHUNK_SIZE as i32) as f64;
                // Only fades already underway at the drop can need
                // this tile. New ones start over active tiles only.
                eyes.distance_squared(eyes.clamp(min, max)) <= f64::from(radius * radius)
                    && (waited >= fade::FADE_SECONDS
                        || !fading.iter().any(|(coord, fade)| {
                            fade.start < since && Tile::of_chunk(tile.level, coord.0) == *tile
                        }))
            })
        {
            changes.include(*tile);
            commands.entity(entity).despawn();
            return false;
        }
        true
    });
}

/// Hides what finer land draws: each eighth of a tile that's split
/// whose eighth is drawn finer, by a drawn chunk or a meshed finer tile;
/// a whole tile once all its eighths are, and splits a whole one when
/// any of them is.
fn hide_covered_pieces(
    mut commands: Commands,
    tiles: Res<FarTiles>,
    mut retiring: ResMut<RetiringTiles>,
    map: Res<ChunkMap>,
    drawn: Query<(), With<Meshed>>,
    meshed: Query<(), (With<FarPieces>, Without<FarWaiting>)>,
    // Not the tiles replaced, which only draw until their replacements
    // show.
    far: Query<(&FarTile, &FarPieces, Has<FarMeshTask>), Without<Replaced>>,
    mut visibility: Query<&mut Visibility>,
    content: Res<Content>,
    faces: Res<ModelFaces>,
    mut shared: Local<Option<Arc<Content>>>,
    mut changes: ResMut<CoverageChanges>,
    (newly_drawn, newly_meshed, mut shown): (
        Query<&ChunkCoord, Added<Meshed>>,
        Query<&FarTile, Changed<FarPieces>>,
        RemovedComponents<FarWaiting>,
    ),
    timer: Option<Res<FarTaskTimer>>,
    (fading, children, materials, material): (
        Query<&Fade>,
        Query<&Children>,
        Query<&MeshMaterial3d<VoxelMaterial>>,
        Res<BlockMaterial>,
    ),
) {
    if content.is_changed() {
        *shared = None;
    }
    if tiles.0.is_empty() && retiring.0.is_empty() {
        changes.0.clear();
        return;
    }
    for coord in &newly_drawn {
        changes.include(Tile::of_chunk(1, coord.0));
    }
    for tile in &newly_meshed {
        changes.include(tile.tile);
    }
    for entity in shown.read() {
        if let Ok((tile, ..)) = far.get(entity) {
            changes.include(tile.tile);
        }
    }
    let mut gone = Vec::new();
    let mut still_fading = Vec::new();
    // Each piece to show or not, and when what covers it started fading
    // in, if it's fading in.
    let mut shows: Vec<(Entity, bool, Option<f32>)> = Vec::new();
    let tile_at = |tile: Tile| {
        tiles
            .0
            .get(&tile)
            .copied()
            .or_else(|| retiring.0.get(&tile).map(|&(entity, _)| entity))
    };
    for changed in changes.0.drain() {
        let Some(entity) = tile_at(changed) else {
            continue;
        };
        let Ok((tile, pieces, meshing)) = far.get(entity) else {
            continue;
        };
        // Drawn finer: by a drawn chunk, a meshed finer tile, or where
        // there's no finer tile, by what's finer still under it all.
        fn drawn_finer(
            child: Child,
            map: &ChunkMap,
            drawn: &Query<(), With<Meshed>>,
            tile_at: &impl Fn(Tile) -> Option<Entity>,
            meshed: &Query<(), (With<FarPieces>, Without<FarWaiting>)>,
        ) -> bool {
            match child {
                Child::Chunk(coord) => map.get(coord).is_some_and(|chunk| drawn.contains(chunk)),
                Child::Tile(child) => match tile_at(child) {
                    Some(entity) => meshed.contains(entity),
                    // No level 1 tile: the chunks under it, each column
                    // drawn if any chunk of it there is. The chunks at the
                    // edges of the land's band are never drawn (they wait
                    // for neighbours that aren't loaded), and are open sky
                    // over the land or rock under it, with nothing to see.
                    None if child.level == 1 => {
                        let chunk_drawn = |piece: usize| {
                            drawn_finer(child.child(piece), map, drawn, tile_at, meshed)
                        };
                        // An eighth's second bit is its layer: 0, 1, 4 and
                        // 5 are the lower, each 2 under the upper.
                        [0, 1, 4, 5]
                            .into_iter()
                            .all(|column| chunk_drawn(column) || chunk_drawn(column + 2))
                    }
                    None => (0..8)
                        .all(|piece| drawn_finer(child.child(piece), map, drawn, tile_at, meshed)),
                },
            }
        }
        let covered: [bool; 8] = std::array::from_fn(|piece| {
            drawn_finer(tile.tile.child(piece), &map, &drawn, &tile_at, &meshed)
        });
        // When what covers each eighth started fading in, if it's fading
        // in.
        let fading_in = |entity: Option<Entity>| {
            let fade = fading.get(entity?).ok()?;
            (!fade.out).then_some(fade.start)
        };
        let cover_start: [Option<f32>; 8] =
            std::array::from_fn(|piece| match tile.tile.child(piece) {
                Child::Chunk(coord) => fading_in(map.get(coord)),
                Child::Tile(child) => fading_in(tile_at(child)),
            });
        // Even a fully covered tile may still be backing a fade that
        // began before the drop. Recheck it until the fade finishes.
        if let Some(&(_, since)) = retiring.0.get(&tile.tile)
            && covered.iter().all(|&c| c)
        {
            if cover_start.iter().flatten().any(|&start| start < since) {
                still_fading.push(tile.tile);
            } else {
                gone.push((tile.tile, entity));
                continue;
            }
        }
        match pieces {
            FarPieces::Eighths(eighths) => {
                for (piece, &eighth) in eighths.iter().enumerate() {
                    shows.push((eighth, !covered[piece], cover_start[piece]));
                }
            }
            FarPieces::Whole(whole) => {
                let start = cover_start.iter().flatten().copied().reduce(f32::min);
                shows.push((*whole, !covered.iter().all(|&c| c), start));
                if covered.iter().any(|&c| c) && !meshing {
                    let content = shared.get_or_insert_with(|| Arc::new(content.clone()));
                    commands.entity(entity).insert(mesh_task(
                        &tile.data,
                        content,
                        &faces,
                        true,
                        timer.as_deref(),
                    ));
                }
            }
        }
    }
    changes.0.extend(still_fading);
    // Covered: faded out as what covers it fades in, in step with it, so
    // between them every pixel's drawn (see `fade`); hidden at once if
    // what covers it is already whole. Uncovered: shown at once, whole.
    for (entity, shown, cover_start) in shows {
        let Ok(mut visible) = visibility.get_mut(entity) else {
            continue;
        };
        let fading_out = fading.get(entity).is_ok_and(|fade| fade.out);
        match (shown, *visible == Visibility::Hidden, cover_start) {
            (true, true, _) => {
                *visible = Visibility::Inherited;
            }
            (true, false, _) if fading_out => {
                fade::stop_fading(&mut commands, entity, &children, &materials, &material);
            }
            (false, false, _) if fading_out => {}
            (false, false, Some(start)) => {
                commands.entity(entity).insert(Fade {
                    start,
                    out: true,
                    despawn: false,
                });
            }
            (false, false, None) => *visible = Visibility::Hidden,
            _ => {}
        }
    }
    for (tile, entity) in gone {
        if retiring
            .0
            .get(&tile)
            .is_some_and(|&(retired, _)| retired == entity)
        {
            retiring.0.remove(&tile);
            // Its ancestors saw it this frame. Recheck them on the next.
            changes.include(tile);
            commands.entity(entity).despawn();
        }
    }
}

/// Fades in each chunk drawn for the first time over distant land that's
/// drawn there, which fades out as it does (see `hide_covered_pieces`).
/// One drawn where there's none (near the player, as the world loads)
/// shows at once: fading in, the sky would show through it.
fn fade_in_chunks(
    mut commands: Commands,
    levels: Res<FarLevels>,
    time: Res<Time>,
    drawn: Query<(Entity, &defaria_core::world::ChunkCoord), (Added<Meshed>, Without<FadedIn>)>,
    tiles: Res<FarTiles>,
    pieces: Query<&FarPieces, Without<FarWaiting>>,
    visibility: Query<&Visibility>,
) {
    if levels.0 == 0 {
        return;
    }
    for (chunk, coord) in &drawn {
        // The finest tile drawing land where the chunk is, if any.
        let under = (1..=levels.0).any(|level| {
            let tile = Tile::of_chunk(level, coord.0);
            let Some(pieces) = tiles.0.get(&tile).and_then(|&e| pieces.get(e).ok()) else {
                return false;
            };
            let entity = match pieces {
                FarPieces::Whole(whole) => *whole,
                FarPieces::Eighths(eighths) => {
                    let half = 1 << (level - 1);
                    let at = (coord.0 - tile.coord * (1 << level)) / half;
                    eighths[(at.x + at.y * 2 + at.z * 4) as usize]
                }
            };
            visibility
                .get(entity)
                .is_ok_and(|v| *v != Visibility::Hidden)
        });
        let mut entity = commands.entity(chunk);
        entity.insert(FadedIn);
        if under {
            entity.insert(Fade {
                start: time.elapsed_secs(),
                out: false,
                despawn: false,
            });
        }
    }
}

/// Shows a column's tiles once every one of them has been meshed (or
/// gone), and drops what they replace.
fn show_whole_columns(
    mut commands: Commands,
    waiting: Query<(Entity, &FarWaiting, Option<&Children>)>,
    meshed: Query<Has<FarPieces>>,
    replaced: Query<(), With<Replaced>>,
    mut visibility: Query<&mut Visibility>,
    time: Res<Time>,
) {
    for (entity, column, children) in &waiting {
        let ready = column
            .0
            .iter()
            .all(|&tile| meshed.get(tile).unwrap_or(true));
        if ready {
            commands.entity(entity).remove::<FarWaiting>();
            if let Ok(mut visibility) = visibility.get_mut(entity) {
                *visibility = Visibility::Inherited;
            }
            // Faded in, over what it replaces fading out.
            let start = time.elapsed_secs();
            commands.entity(entity).insert(Fade {
                start,
                out: false,
                despawn: false,
            });
            for &child in children.into_iter().flatten() {
                if replaced.contains(child) {
                    commands.entity(child).insert(Fade {
                        start,
                        out: true,
                        despawn: true,
                    });
                }
            }
        }
    }
}

/// Streaming isn't settled while a tile of distant land is being meshed.
fn unsettle_while_meshing(
    tasks: Query<(), With<FarMeshTask>>,
    status: Option<ResMut<StreamingStatus>>,
) {
    if let Some(mut status) = status
        && status.settled
        && !tasks.is_empty()
    {
        status.settled = false;
    }
}

/// Leaving the world, its distant land goes with it.
fn forget_far_land(
    mut tiles: ResMut<FarTiles>,
    mut retiring: ResMut<RetiringTiles>,
    mut levels: ResMut<FarLevels>,
    mut asked: ResMut<AskedFor>,
) {
    tiles.0.clear();
    retiring.0.clear();
    *levels = FarLevels(0);
    asked.0 = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    use bevy::{ecs::system::RunSystemOnce, state::app::StatesPlugin};
    use defaria_core::{
        content::{block, fixture},
        world::{AwaitingNeighbours, Chunk, WorldPlugin, spawn_chunk},
    };
    use defaria_server::worldgen::{Terrain, TerrainSettings};

    use crate::meshing::{MeshingPlugin, testing::positions};

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .insert_resource(fixture().clone())
            .add_plugins((AssetPlugin::default(), WorldPlugin, MeshingPlugin))
            .init_asset::<Mesh>()
            .insert_resource(BlockMaterial::unloaded(Handle::default()))
            .init_state::<GameState>()
            .add_message::<FromServer>()
            .add_message::<ToServer>()
            .add_plugins(FarLandPlugin)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(100),
            ));
        app.update();
        app
    }

    /// Steps until every fade under way is done.
    fn fades(app: &mut App) {
        for _ in 0..100_000 {
            let mut fading = app.world_mut().query::<&Fade>();
            if fading.iter(app.world()).next().is_none() {
                return;
            }
            app.update();
        }
        panic!("never done fading");
    }

    fn terrain() -> Terrain {
        Terrain::new(TerrainSettings::default().seed, fixture().planet().unwrap())
    }

    fn send(app: &mut App, message: ServerMessage) {
        app.world_mut().write_message(FromServer(message));
    }

    /// Steps until every tile's been meshed.
    /// Steps until every tile's been meshed, and a frame more for what
    /// that changes: however long the meshing takes on a busy machine (a
    /// count of frames ran out under load, failing tests now and then).
    fn mesh(app: &mut App) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while std::time::Instant::now() < deadline {
            app.update();
            let mut tasks = app.world_mut().query::<&FarMeshTask>();
            if tasks.iter(app.world()).next().is_none() {
                app.update();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("never meshed");
    }

    fn tile_entity(app: &App, tile: Tile) -> Option<Entity> {
        app.world().resource::<FarTiles>().0.get(&tile).copied()
    }

    /// The meshes drawing a piece, and their positions in the tile.
    fn piece_positions(app: &App, piece: Entity) -> Vec<Vec<Vec3>> {
        let children = (app.world().get::<Children>(piece))
            .map(|c| c.to_vec())
            .unwrap_or_default();
        children
            .into_iter()
            .map(|child| {
                let mesh = app.world().get::<Mesh3d>(child).unwrap();
                let mesh = app.world().resource::<Assets<Mesh>>().get(&mesh.0).unwrap();
                positions(app, mesh)
            })
            .collect()
    }

    /// The entity drawing a tile's eighth `piece`: its own, or the whole
    /// tile's.
    fn drawing(app: &App, tile: Tile, piece: usize) -> Entity {
        match app
            .world()
            .get::<FarPieces>(tile_entity(app, tile).unwrap())
            .unwrap()
        {
            FarPieces::Whole(whole) => *whole,
            FarPieces::Eighths(eighths) => eighths[piece],
        }
    }

    /// The cubes that a piece's see-through meshes are drawn by.
    fn cubes(app: &App, piece: Entity) -> Vec<LandCube> {
        (app.world().get::<Children>(piece).into_iter().flatten())
            .filter_map(|&child| app.world().get::<LandCube>(child).copied())
            .collect()
    }

    fn visible(app: &App, tile: Tile, piece: usize) -> bool {
        *app.world()
            .get::<Visibility>(drawing(app, tile, piece))
            .unwrap()
            != Visibility::Hidden
    }

    fn split(app: &App, tile: Tile) -> bool {
        let entity = tile_entity(app, tile).unwrap();
        matches!(
            app.world().get::<FarPieces>(entity),
            Some(FarPieces::Eighths(_))
        )
    }

    #[test]
    fn a_change_reaches_only_its_ancestors_even_across_missing_levels() {
        let mut changes = CoverageChanges::default();
        let chunk = IVec3::new(-33, -1, 17);
        for _ in 0..2 {
            changes.include(Tile::of_chunk(1, chunk));
        }
        assert_eq!(changes.0.len(), MAX_LEVELS as usize);
        for level in 1..=MAX_LEVELS {
            assert!(changes.0.contains(&Tile::of_chunk(level, chunk)));
        }
    }

    /// A tile's see-through faces are drawn in the tile's turn, and once
    /// it's in eighths, each eighth's in its own: a chunk's under a level 1
    /// tile, or a finer tile's.
    #[test]
    fn see_through_faces_are_drawn_by_the_cube_theyre_in() {
        let mut app = app();
        let mut cells = Chunk::default();
        let ponds = [(2, 0), (12, 7)];
        for (at, _) in ponds {
            cells.set(at, at, at, block("water"));
        }
        for level in [1, 3] {
            let tile = Tile {
                level,
                coord: IVec3::new(1, 0, -2),
            };
            let data = TileCells {
                tile,
                cells: cells.clone(),
                sides: default(),
            };
            send(&mut app, ServerMessage::FarColumn(vec![data]));
            mesh(&mut app);
            assert_eq!(cubes(&app, drawing(&app, tile, 0)), [tile.into()]);

            let entity = tile_entity(&app, tile).unwrap();
            let task = mesh_task(
                &app.world().get::<FarTile>(entity).unwrap().data.clone(),
                &Arc::new(fixture().clone()),
                app.world().resource::<ModelFaces>(),
                true,
                None,
            );
            app.world_mut().entity_mut(entity).insert(task);
            mesh(&mut app);
            assert!(split(&app, tile));
            for (_, piece) in ponds {
                assert_eq!(
                    cubes(&app, drawing(&app, tile, piece)),
                    [tile.child(piece).into()]
                );
            }
            assert!(cubes(&app, drawing(&app, tile, 1)).is_empty());
        }
    }

    /// A level 1 tile with land in it is drawn whole at the tile's place
    /// and scale, its faces in its box; split, each eighth's faces are in
    /// its eighth; a dropped tile goes.
    #[test]
    fn tiles_are_drawn_whole_or_in_eighths_at_their_scale() {
        let mut app = app();
        let tile = Tile {
            level: 1,
            coord: IVec3::new(1, 0, 2),
        };
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain().far_tile(tile)]),
        );
        mesh(&mut app);
        let entity = tile_entity(&app, tile).expect("the tile");
        let transform = app.world().get::<Transform>(entity).unwrap();
        assert_eq!(transform.translation, tile.origin().as_vec3());
        assert_eq!(transform.scale, Vec3::splat(2.0));
        assert!(!split(&app, tile));
        let whole = drawing(&app, tile, 0);
        let meshes = piece_positions(&app, whole);
        assert!(!meshes.is_empty());
        assert!(
            meshes
                .iter()
                .flatten()
                .all(|at| at.cmpge(Vec3::ZERO).all() && at.cmple(Vec3::splat(16.0)).all())
        );
        // Split, as finer land coming would have it.
        let data = app.world().get::<FarTile>(entity).unwrap().data.clone();
        let task = mesh_task(
            &data,
            &Arc::new(fixture().clone()),
            app.world().resource::<ModelFaces>(),
            true,
            None,
        );
        app.world_mut().entity_mut(entity).insert(task);
        mesh(&mut app);
        assert!(split(&app, tile));
        assert!(app.world().get_entity(whole).is_err(), "the whole one gone");
        let mut drawn = 0;
        for piece in 0..8 {
            let min = Tile::piece_min(piece).as_vec3();
            for at in piece_positions(&app, drawing(&app, tile, piece))
                .iter()
                .flatten()
            {
                assert!(
                    at.cmpge(min).all() && at.cmple(min + 8.0).all(),
                    "{at} in piece {piece}"
                );
            }
            drawn += !piece_positions(&app, drawing(&app, tile, piece)).is_empty() as u32;
        }
        assert!(drawn >= 4, "{drawn} eighths drawn");
        // Dropped: kept drawing until replaced (see below).
        send(&mut app, ServerMessage::FarDrop(tile));
        app.update();
        app.update();
        assert!(tile_entity(&app, tile).is_none());
        assert!(
            app.world()
                .resource::<RetiringTiles>()
                .0
                .contains_key(&tile)
        );
    }

    /// Going to another planet, none of the last one's land is drawn there,
    /// dropped or not, and the new one's comes as it would have.
    #[test]
    fn a_planet_left_takes_its_land_with_it() {
        let mut app = app();
        let terrain = terrain();
        let tile = |x: i32| Tile {
            level: 1,
            coord: IVec3::new(x, 0, 2),
        };
        let column = |x: i32| ServerMessage::FarColumn(vec![terrain.far_tile(tile(x))]);
        let planet = |id: &str, visit: u32| ServerMessage::Planet {
            id: id.into(),
            visit,
        };
        send(&mut app, planet("fixture:home", 0));
        send(&mut app, column(1));
        send(&mut app, column(2));
        mesh(&mut app);
        let old = [1, 2].map(|x| tile_entity(&app, tile(x)).expect("the tile"));
        send(&mut app, ServerMessage::FarDrop(tile(1)));
        app.update();
        assert!(app.world().get_entity(old[0]).is_ok(), "drawn a while yet");
        // All in one frame, as in single player.
        send(&mut app, ServerMessage::FarDrop(tile(2)));
        send(&mut app, planet("fixture:masses", 1));
        send(&mut app, column(1));
        app.update();
        for old in old {
            assert!(app.world().get_entity(old).is_err(), "gone at once");
        }
        assert!(app.world().resource::<RetiringTiles>().0.is_empty());
        let new = tile_entity(&app, tile(1)).expect("the new planet's");
        mesh(&mut app);
        assert!(app.world().get_entity(new).is_ok());
        let mut tiles = app.world_mut().query::<&FarTile>();
        assert_eq!(tiles.iter(app.world()).count(), 1);
    }

    /// A tile is split once finer land covers any of its eighths, and
    /// each piece is hidden where its eighth is drawn finer: a level 2
    /// tile's under a level 1 tile once it's meshed (not before), a level
    /// 1 tile's under a chunk once it's drawn (not just loaded); shown
    /// again when that goes.
    #[test]
    fn pieces_hide_where_finer_land_is_drawn() {
        let mut app = app();
        let terrain = terrain();
        let coarse = Tile {
            level: 2,
            coord: IVec3::new(0, 0, 0),
        };
        let fine = Tile {
            level: 1,
            coord: IVec3::new(1, 0, 0),
        };
        let tile_message = |tile: Tile| ServerMessage::FarColumn(vec![terrain.far_tile(tile)]);
        send(&mut app, tile_message(coarse));
        mesh(&mut app);
        // The fine tile arrives: until it's meshed, the coarse one draws
        // its eighth.
        send(&mut app, tile_message(fine));
        app.update();
        // (Unless it was meshed in that one frame, on a quick machine.)
        let fine_meshed = (app.world())
            .get::<FarPieces>(tile_entity(&app, fine).unwrap())
            .is_some();
        assert!(fine_meshed || visible(&app, coarse, 1));
        // Covered by the fine tile in its eighth 1, the coarse one splits.
        assert_eq!(coarse.child(1), Child::Tile(fine));
        mesh(&mut app);
        mesh(&mut app);
        assert!(split(&app, coarse) && !split(&app, fine));
        // Faded out as the fine tile fades in.
        fades(&mut app);
        assert!(!visible(&app, coarse, 1));
        assert!((0..8).filter(|&p| p != 1).all(|p| visible(&app, coarse, p)));
        assert!((0..8).all(|p| visible(&app, fine, p)));
        // A chunk under the fine tile's eighth 0: loaded, not yet drawn,
        // then drawn.
        let Child::Chunk(chunk) = fine.child(0) else {
            panic!("level 1's children are chunks");
        };
        let cells = terrain.chunk(chunk);
        let loaded = app
            .world_mut()
            .run_system_once(move |mut commands: Commands, mut map: ResMut<ChunkMap>| {
                // Not meshed until the test says.
                spawn_chunk(
                    &mut commands,
                    &mut map,
                    chunk,
                    cells.clone(),
                    AwaitingNeighbours,
                )
            })
            .unwrap();
        mesh(&mut app);
        assert!(
            !split(&app, fine) && visible(&app, fine, 0),
            "covered by an undrawn chunk"
        );
        app.world_mut()
            .entity_mut(loaded)
            .remove::<AwaitingNeighbours>()
            .insert(Meshed);
        mesh(&mut app);
        mesh(&mut app);
        assert!(split(&app, fine));
        assert!(!visible(&app, fine, 0));
        assert!((1..8).all(|p| visible(&app, fine, p)));
    }

    /// While only the chunks are in view after a jump, even a tile
    /// straddling their edge can go once they reach the fog. At the
    /// minimum fog distance there may still be gaps in them.
    #[test]
    fn retiring_land_in_view_goes_once_the_chunks_fill_the_view() {
        let mut app = app();
        // From 38 blocks beyond each edge of tile zero, the next
        // column to its south is 38 blocks away, its corner about 54.
        let eyes = Vec3::new(550.0, 0.0, 550.0);
        app.world_mut()
            .spawn((EyeView, GlobalTransform::from_translation(eyes)));
        let near = Tile {
            level: 5,
            coord: IVec3::Z,
        };
        let far = Tile {
            level: 5,
            coord: IVec3::ZERO,
        };
        let terrain = terrain();
        for tile in [near, far] {
            send(
                &mut app,
                ServerMessage::FarColumn(vec![terrain.far_tile(tile)]),
            );
        }
        mesh(&mut app);
        let entity = tile_entity(&app, near).unwrap();
        let beyond = tile_entity(&app, far).unwrap();
        for tile in [near, far] {
            send(&mut app, ServerMessage::FarDrop(tile));
        }
        app.insert_resource(ChunkFog {
            far: true,
            target: 1.0,
            ..default()
        });
        app.update();
        assert!(
            app.world().get_entity(entity).is_ok(),
            "still relying on distant land"
        );
        app.insert_resource(ChunkFog::default());
        app.update();
        assert!(app.world().get_entity(entity).is_ok(), "still loading");
        // A fade begun after the drop has its own backing.
        let start = app.world().resource::<Time>().elapsed_secs();
        app.world_mut().spawn((
            ChunkCoord(IVec3::Z * near.chunks()),
            Fade {
                start,
                out: false,
                despawn: false,
            },
        ));
        let mut fog = app.world_mut().resource_mut::<ChunkFog>();
        fog.target = 1.0;
        fog.scale = 50.0 / fog.shape.sideways;
        app.update();
        assert!(
            app.world().get_entity(entity).is_err(),
            "coarse land over drawn chunks"
        );
        assert!(app.world().get_entity(beyond).is_ok(), "outside the view");
        let mut fog = app.world_mut().resource_mut::<ChunkFog>();
        fog.scale = 60.0 / fog.shape.sideways;
        app.update();
        assert!(app.world().get_entity(beyond).is_err(), "now in view");
    }

    /// Behind the fog, a jump's drops go over several frames even
    /// before the world settles. With the horizon open we need them all.
    #[test]
    fn a_jump_unloads_old_tiles_behind_the_fog_in_batches() {
        let mut app = app();
        app.insert_resource(StreamingSettings {
            unloads_per_frame: 1,
            ..default()
        });
        app.world_mut().spawn(EyeView);
        app.insert_resource(ChunkFog {
            far: true,
            target: 1.0,
            ..default()
        });
        for x in 2..5 {
            let tile = Tile {
                level: 5,
                coord: IVec3::X * x,
            };
            let entity = app.world_mut().spawn_empty().id();
            app.world_mut()
                .resource_mut::<RetiringTiles>()
                .0
                .insert(tile, (entity, 0.0));
        }
        for _ in 0..25 {
            app.update();
        }
        let left = |app: &App| app.world().resource::<RetiringTiles>().0.len();
        assert_eq!(left(&app), 3);
        app.world_mut().resource_mut::<ChunkFog>().far = false;
        app.update();
        assert_eq!(left(&app), 2);
        app.insert_resource(StreamingStatus {
            settled: true,
            ..default()
        });
        for remaining in [1, 0] {
            app.update();
            assert_eq!(left(&app), remaining);
        }
    }

    #[test]
    fn all_eight_chunks_still_need_their_backing_while_fading_in() {
        let mut app = app();
        app.insert_resource(FarLevels(1));
        let tile = Tile {
            level: 1,
            coord: IVec3::ZERO,
        };
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain().far_tile(tile)]),
        );
        mesh(&mut app);
        fades(&mut app);
        let backing = tile_entity(&app, tile).unwrap();
        for piece in 0..8 {
            let Child::Chunk(coord) = tile.child(piece) else {
                unreachable!()
            };
            defaria_core::testing::insert_chunk(&mut app, coord.0, Meshed);
        }
        app.update();
        send(&mut app, ServerMessage::FarDrop(tile));
        app.update();
        assert!(app.world().get_entity(backing).is_ok());
        fades(&mut app);
        app.update();
        assert!(app.world().get_entity(backing).is_err());
    }

    /// A dropped tile is still drawn while what replaces it comes, and
    /// goes once covered or after [`RETIRE_SECONDS`].
    #[test]
    fn dropped_tiles_wait_for_what_replaces_them() {
        let mut app = app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        let terrain = terrain();
        let coarse = Tile {
            level: 2,
            coord: IVec3::new(0, 0, 0),
        };
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(coarse)]),
        );
        mesh(&mut app);
        let entity = tile_entity(&app, coarse).unwrap();
        send(&mut app, ServerMessage::FarDrop(coarse));
        app.update();
        app.update();
        assert!(tile_entity(&app, coarse).is_none());
        assert!(app.world().get_entity(entity).is_ok(), "gone at once");
        assert!(
            app.world()
                .resource::<RetiringTiles>()
                .0
                .contains_key(&coarse)
        );
        // Still there while the rest of the world comes.
        for _ in 0..30 {
            app.update();
        }
        assert!(
            app.world().get_entity(entity).is_ok(),
            "gone before settling"
        );
        app.world_mut().insert_resource(StreamingStatus {
            settled: true,
            ..default()
        });
        app.update();
        app.update();
        assert!(app.world().get_entity(entity).is_err(), "never gone");
        assert!(app.world().resource::<RetiringTiles>().0.is_empty());
    }

    /// A column's tiles show together, once all are meshed: not the sea
    /// floor before the sea over it.
    #[test]
    fn a_column_shows_whole() {
        let mut app = app();
        let terrain = terrain();
        let column: Vec<TileCells> = (-1..=1)
            .map(|y| {
                terrain.far_tile(Tile {
                    level: 1,
                    coord: IVec3::new(0, y, 0),
                })
            })
            .collect();
        let tiles: Vec<Tile> = column.iter().map(|tile| tile.tile).collect();
        send(&mut app, ServerMessage::FarColumn(column));
        app.update();
        let shown = |app: &App, tile: Tile| {
            *app.world()
                .get::<Visibility>(tile_entity(app, tile).unwrap())
                .unwrap()
                != Visibility::Hidden
        };
        let meshed = tiles
            .iter()
            .filter(|&&t| {
                app.world()
                    .get::<FarPieces>(tile_entity(&app, t).unwrap())
                    .is_some()
            })
            .count();
        if meshed < tiles.len() {
            assert!(
                tiles.iter().all(|&t| !shown(&app, t)),
                "shown before the column's meshed"
            );
        }
        mesh(&mut app);
        assert!(tiles.iter().all(|&t| shown(&app, t)));
    }

    /// The fine tile has its mesh, but another in the column isn't
    /// ready yet. Showing the column alone must change coverage.
    #[test]
    fn a_waiting_tile_covers_its_parent_only_when_shown() {
        let mut app = app();
        let terrain = terrain();
        let coarse = Tile {
            level: 2,
            coord: IVec3::ZERO,
        };
        let Child::Tile(fine) = coarse.child(0) else {
            unreachable!()
        };
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(fine)]),
        );
        mesh(&mut app);
        fades(&mut app);
        let entity = tile_entity(&app, fine).unwrap();
        let waiting = app.world_mut().spawn_empty().id();
        app.world_mut()
            .entity_mut(entity)
            .insert((FarWaiting(vec![waiting, entity]), Visibility::Hidden));
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(coarse)]),
        );
        mesh(&mut app);
        fades(&mut app);
        assert!(visible(&app, coarse, 0));
        app.world_mut().despawn(waiting);
        mesh(&mut app);
        fades(&mut app);
        assert!(!visible(&app, coarse, 0));
    }

    /// A dropped tile still covers its coarser parent's eighth while it
    /// retires; once it's gone (timed out), the parent draws that eighth
    /// again; and a dropped tile that finer land covers goes at once.
    #[test]
    fn retiring_tiles_hand_back_to_coarser_land() {
        let mut app = app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        let terrain = terrain();
        let coarse = Tile {
            level: 2,
            coord: IVec3::new(0, 0, 0),
        };
        let fine = Tile {
            level: 1,
            coord: IVec3::new(1, 0, 0),
        };
        for tile in [coarse, fine] {
            send(
                &mut app,
                ServerMessage::FarColumn(vec![terrain.far_tile(tile)]),
            );
            mesh(&mut app);
        }
        mesh(&mut app);
        fades(&mut app);
        assert!(!visible(&app, coarse, 1));
        send(&mut app, ServerMessage::FarDrop(fine));
        app.update();
        app.update();
        assert!(!visible(&app, coarse, 1), "a hole while it retires");
        for _ in 0..(MAX_RETIRE_SECONDS as usize * 10 + 5) {
            app.update();
        }
        assert!(app.world().resource::<RetiringTiles>().0.is_empty());
        assert!(visible(&app, coarse, 1), "a hole once it's gone");

        // Covered by finer land: gone at once.
        send(&mut app, ServerMessage::FarDrop(coarse));
        app.update();
        let entity = app.world().resource::<RetiringTiles>().0[&coarse].0;
        for piece in 0..8 {
            if let Child::Tile(child) = coarse.child(piece) {
                send(
                    &mut app,
                    ServerMessage::FarColumn(vec![terrain.far_tile(child)]),
                );
            }
        }
        mesh(&mut app);
        mesh(&mut app);
        assert!(app.world().get_entity(entity).is_err(), "kept once covered");
    }

    /// A column whose tile is sent again before it's meshed still shows.
    #[test]
    fn a_column_with_a_tile_sent_again_shows() {
        let mut app = app();
        let terrain = terrain();
        let tiles: Vec<Tile> = (-1..=1)
            .map(|y| Tile {
                level: 1,
                coord: IVec3::new(0, y, 0),
            })
            .collect();
        send(
            &mut app,
            ServerMessage::FarColumn(tiles.iter().map(|&t| terrain.far_tile(t)).collect()),
        );
        app.update();
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(tiles[1])]),
        );
        mesh(&mut app);
        for &tile in &tiles {
            let entity = tile_entity(&app, tile).unwrap();
            assert_ne!(
                *app.world().get::<Visibility>(entity).unwrap(),
                Visibility::Hidden
            );
        }
    }

    /// Where no finer tile is wanted (inside the loaded chunks), a coarse
    /// tile's eighth is covered by the chunks under it, each column drawn
    /// if any chunk of it there is (the band's edges never are): after a
    /// jump, old coarse land there doesn't draw over the real land.
    #[test]
    fn coverage_reaches_down_to_the_chunks() {
        let mut app = app();
        let terrain = terrain();
        let coarse = Tile {
            level: 2,
            coord: IVec3::new(0, 0, 0),
        };
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(coarse)]),
        );
        mesh(&mut app);
        // Every chunk under its eighth 0 (a level 1 tile's eight), drawn.
        let Child::Tile(fine) = coarse.child(0) else {
            panic!("level 2's children are tiles");
        };
        let chunks: Vec<_> = (0..8)
            .map(|piece| match fine.child(piece) {
                Child::Chunk(chunk) => chunk,
                Child::Tile(_) => panic!("level 1's children are chunks"),
            })
            .collect();
        // Only the lower layer drawn: the upper is a band's edge.
        let chunks: Vec<_> = chunks.into_iter().filter(|c| c.0.y == 0).collect();
        assert_eq!(chunks.len(), 4);
        let cells: Vec<_> = chunks.iter().map(|&c| terrain.chunk(c)).collect();
        app.world_mut()
            .run_system_once(move |mut commands: Commands, mut map: ResMut<ChunkMap>| {
                for (&chunk, cells) in chunks.iter().zip(&cells) {
                    spawn_chunk(&mut commands, &mut map, chunk, cells.clone(), Meshed);
                }
            })
            .unwrap();
        mesh(&mut app);
        mesh(&mut app);
        assert!(split(&app, coarse) && !visible(&app, coarse, 0));
        assert!((1..8).all(|p| visible(&app, coarse, p)));
        // Despawning one of the four chunks uncovers the level 2 tile,
        // even with no level 1 tile and no other changes that frame.
        defaria_core::testing::unload_chunk(&mut app, IVec3::ZERO);
        assert!(visible(&app, coarse, 0));
    }

    /// A sea cell is lit as the voxel at its bottom is, whatever its size:
    /// the bed under a coarse cell is no paler than the real one.
    #[test]
    fn sea_cells_are_lit_as_deep_as_their_bed() {
        let (level, filter) = (12, 2);
        // The voxel just over a bed at `y` has the sky light the sea
        // leaves after `level - y` blocks of it.
        let voxel = |y: i32| (MAX_LIGHT as i32 - filter as i32 * (level - y)).clamp(0, 15) as u8;
        for tile_level in 1..=3u8 {
            let tile = Tile {
                level: tile_level,
                coord: IVec3::ZERO,
            };
            for y in 0..4 {
                let bottom = y * tile.cell();
                assert_eq!(sea_light(tile, y, level, filter), voxel(bottom));
            }
        }
        // Over the sea's level (a cell part above it): full.
        let tile = Tile {
            level: 3,
            coord: IVec3::new(0, 1, 0),
        };
        assert_eq!(sea_light(tile, 1, level, filter), MAX_LIGHT);
    }

    /// Far water is flat at the sea's level at every level of detail,
    /// cells part above it included, as the loaded sea is: nothing of it
    /// above the level, and its surface at it.
    #[test]
    fn far_water_is_flat_at_the_seas_level() {
        let app = app();
        let terrain = terrain();
        let content = Arc::new(fixture().clone());
        let sea = content.planet().unwrap().sea.level as f32;
        let faces = app.world().resource::<ModelFaces>().index.clone();
        for level in 1..=3u8 {
            let mut surface = 0;
            for x in -3..3 {
                for z in -3..3 {
                    for y in -1..=1 {
                        let tile = Tile {
                            level,
                            coord: IVec3::new(x, y, z),
                        };
                        let data = terrain.far_tile(tile);
                        let [_, _, water] = meshing::far_piece_meshes(
                            &data.cells,
                            IVec3::ZERO,
                            IVec3::splat(16),
                            |_| MAX_LIGHT,
                            |pos| data.sides.solid(pos),
                            &content,
                            &faces,
                        );
                        if water.count_vertices() == 0 {
                            continue;
                        }
                        for at in positions(&app, &water) {
                            let y = tile.origin().y as f32 + at.y * tile.cell() as f32;
                            assert!(y <= sea + 1e-3, "level {level}: water at {y}");
                            surface += ((y - sea).abs() < 1e-3) as u32;
                        }
                    }
                }
            }
            assert!(surface > 0, "level {level}: no surface at the sea's level");
        }
    }

    /// A tile sent again (made again after an edit) replaces the old one
    /// only once it's meshed: until then the old one still draws, and then
    /// it fades out as the new one fades in.
    #[test]
    fn a_tile_sent_again_replaces_the_old_once_meshed() {
        let mut app = app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        let terrain = terrain();
        let tile = Tile {
            level: 1,
            coord: IVec3::new(1, 0, 2),
        };
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(tile)]),
        );
        mesh(&mut app);
        let old = tile_entity(&app, tile).unwrap();
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(tile)]),
        );
        app.update();
        let new = tile_entity(&app, tile).unwrap();
        assert_ne!(old, new);
        if app.world().get::<FarWaiting>(new).is_some() {
            assert!(
                app.world().get_entity(old).is_ok(),
                "gone before its replacement shows"
            );
            assert_eq!(
                *app.world().get::<Visibility>(old).unwrap(),
                Visibility::Visible
            );
        }
        mesh(&mut app);
        let fade = app.world().get::<Fade>(old).copied();
        assert!(
            fade.is_some_and(|fade| fade.out && fade.despawn),
            "not fading out"
        );
        assert!(app.world().get::<Fade>(new).is_some_and(|fade| !fade.out));
        for _ in 0..(fade::FADE_SECONDS * 10.0) as usize + 2 {
            app.update();
        }
        assert!(app.world().get_entity(old).is_err(), "kept once replaced");
        assert_ne!(
            *app.world().get::<Visibility>(new).unwrap(),
            Visibility::Hidden
        );
    }

    /// A tile sent again and then dropped before its replacement shows
    /// leaves nothing behind once it's gone.
    #[test]
    fn a_tile_dropped_while_replaced_goes_whole() {
        let mut app = app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        let terrain = terrain();
        let tile = Tile {
            level: 1,
            coord: IVec3::new(1, 0, 2),
        };
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(tile)]),
        );
        mesh(&mut app);
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(tile)]),
        );
        send(&mut app, ServerMessage::FarDrop(tile));
        mesh(&mut app);
        app.world_mut().insert_resource(StreamingStatus {
            settled: true,
            ..default()
        });
        for _ in 0..(RETIRE_SECONDS * 10.0) as usize + 5 {
            app.update();
        }
        let mut tiles = app.world_mut().query::<&FarTile>();
        assert_eq!(tiles.iter(app.world()).count(), 0, "a tile left drawing");
        assert!(app.world().resource::<RetiringTiles>().0.is_empty());
    }

    /// An eighth of a tile already drawn by eighths fades out as finer land
    /// comes in over it, which fades in, and is hidden once it has; a chunk
    /// drawn for the first time fades in while there's distant land.
    #[test]
    fn covered_eighths_fade_out_as_finer_land_fades_in() {
        let mut app = app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        app.insert_resource(FarLevels(2));
        let terrain = terrain();
        let coarse = Tile {
            level: 2,
            coord: IVec3::new(0, 0, 0),
        };
        let fine = |piece: usize| match coarse.child(piece) {
            Child::Tile(tile) => tile,
            Child::Chunk(_) => panic!("level 2's children are tiles"),
        };
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(coarse)]),
        );
        mesh(&mut app);
        fades(&mut app);
        // A finer tile over the coarse one drawn whole: the coarse one is
        // drawn by eighths again, and the new eighth under the finer tile
        // fades out in step with it, so there's no hole to the sky. (Time
        // slowed, so the fades outlast the meshing.)
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_micros(100),
        ));
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(fine(1))]),
        );
        mesh(&mut app);
        mesh(&mut app);
        assert!(split(&app, coarse));
        let finer = app
            .world()
            .get::<Fade>(tile_entity(&app, fine(1)).unwrap())
            .copied();
        let under = app.world().get::<Fade>(drawing(&app, coarse, 1)).copied();
        assert!(finer.is_some_and(|fade| !fade.out), "{finer:?}");
        assert!(under.is_some_and(|fade| fade.out), "{under:?}");
        assert_eq!(finer.unwrap().start, under.unwrap().start, "out of step");
        // Its meshes are tagged fading out, not in with their tile.
        let piece = drawing(&app, coarse, 1);
        let meshes = app.world().get::<Children>(piece).unwrap().to_vec();
        assert!(!meshes.is_empty());
        for mesh in meshes {
            let tag = app
                .world()
                .get::<bevy::mesh::MeshTag>(mesh)
                .map(|t| t.value);
            assert!(
                tag.is_some_and(|tag| tag & fade::FADING_OUT != 0),
                "{tag:?}"
            );
        }
        fades(&mut app);
        assert!(!visible(&app, coarse, 1));
        // Another finer tile over an eighth already drawn on its own.
        let eighth = drawing(&app, coarse, 3);
        assert!(visible(&app, coarse, 3));
        send(
            &mut app,
            ServerMessage::FarColumn(vec![terrain.far_tile(fine(3))]),
        );
        mesh(&mut app);
        let fading = app.world().get::<Fade>(eighth).copied();
        assert!(
            fading.is_some_and(|fade| fade.out),
            "not fading out: {fading:?}"
        );
        assert!(
            visible(&app, coarse, 3),
            "gone before the finer land faded in"
        );
        let finer = tile_entity(&app, fine(3)).unwrap();
        assert!(app.world().get::<Fade>(finer).is_some_and(|fade| !fade.out));
        fades(&mut app);
        assert!(!visible(&app, coarse, 3));
        assert!(app.world().get::<Fade>(eighth).is_none());
        // A chunk drawn under a tile's eighth that's drawn: faded in, once;
        // one where no distant land is drawn: at once.
        let Child::Chunk(under) = fine(5).child(0) else {
            panic!("level 1's children are chunks");
        };
        assert!(visible(&app, coarse, 5));
        let spawn = |app: &mut App, coord: IVec3| {
            app.world_mut()
                .spawn((meshing::Meshed, defaria_core::world::ChunkCoord(coord)))
                .id()
        };
        let chunk = spawn(&mut app, under.0);
        let alone = spawn(&mut app, IVec3::new(500, 0, 500));
        app.update();
        assert!(app.world().get::<Fade>(chunk).is_some_and(|fade| !fade.out));
        assert!(app.world().get::<fade::FadedIn>(chunk).is_some());
        assert!(app.world().get::<Fade>(alone).is_none());
        assert!(app.world().get::<fade::FadedIn>(alone).is_some());

        // A jump during the fade mustn't leave sky in the dither.
        let backing = tile_entity(&app, coarse).unwrap();
        app.world_mut().spawn(EyeView);
        app.insert_resource(ChunkFog {
            target: 1.0,
            ..default()
        });
        send(&mut app, ServerMessage::FarDrop(coarse));
        app.update();
        assert!(app.world().get::<Fade>(chunk).is_some());
        assert!(app.world().get_entity(backing).is_ok());
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(100),
        ));
        fades(&mut app);
        app.update();
        assert!(app.world().get_entity(backing).is_err());
    }
}
