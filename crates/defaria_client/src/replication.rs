//! The entities the server shows the client (`defaria_core::replication`):
//! other players now. Each is spawned as a [`Replica`] when the server
//! says it came into range, and despawned when it says it left.
//!
//! The server sends where they are in snapshots, twenty a second, which
//! may be lost or late. The client draws every replica a little behind
//! the server's clock ([`Playback`]), between the two snapshots around
//! that moment, so they move smoothly through lost snapshots. How far
//! behind follows how late snapshots have been arriving lately
//! (`Arrivals`): just over a snapshot's time on a good connection, up to
//! [`MAX_DELAY`] on a bad one. The playback clock runs a few percent
//! slower or faster to change it, so the change doesn't show. Past the
//! newest snapshot it holds them there rather than guess, and the clock
//! waits there too.
//!
//! Each planet's server has a clock of its own, so playback starts afresh
//! on arriving on another, and snapshots of the planet left, which may
//! come late, are ignored ([`Playback::visit`]).
//!
//! A player is drawn as a box as tall and wide as its body, turned the way
//! it looks, lower while it sneaks and lying flat, head first, while it
//! swims fast: placeholder art. A dropped item lies on the ground, each
//! turned its own way: a block as a small copy of its model, an item as
//! its tile extruded a pixel deep, lying flat, as the hand holds them
//! (`hand::mesh`); until the block texture's tiles are built, its icon
//! lies there flat instead. An item put down lies as an item does, but a
//! block across. An item in a tube is its icon, small and turning.

use std::{collections::VecDeque, f32::consts::FRAC_PI_2};

use bevy::{platform::collections::HashMap, prelude::*};
use defaria_core::{
    content::{Content, ItemState},
    light::Light,
    net::ServerMessage,
    player::{EYE_HEIGHT, SIZE, SNEAK_EYE_HEIGHT, SWIM},
    replication::{HandLight, Kind, Pose, Rig, SNAPSHOT_INTERVAL},
};

use crate::{
    hand::mesh, lighting::lit_color, net::FromServer, session::GameState, ui::icon::ItemIcons,
    voxel_material::BlockTiles,
};

/// The least replicas are drawn behind the server's clock: a snapshot's
/// time and half again, so on a steady connection the next snapshot is
/// always there before it's needed, with room for a frame's rounding.
pub const MIN_DELAY: f64 = 1.5 * SNAPSHOT_INTERVAL;
/// The most replicas are drawn behind the server's clock: a run of lost
/// snapshots longer than this holds them each time.
pub const MAX_DELAY: f64 = 0.4;
/// How much more than the latest a snapshot arrived lately the delay is,
/// for frames and jitter.
const MARGIN: f64 = 0.02;
/// How far back, in seconds, [`Arrivals`] looks at how late snapshots
/// arrived.
const WINDOW: f64 = 10.0;
/// A gap between snapshots longer than this is the server having had
/// nothing to send (nobody in range), not snapshots lost.
const BREAK: f64 = 1.0;
/// How much faster or slower than time passes the playback clock may run
/// to reach the delay it should be at.
const MAX_RATE: f64 = 0.05;
/// How quickly the playback clock closes on where it should be: the
/// change in its rate, per second it's off.
const GAIN: f64 = 1.0;
/// How much earlier than any lately a snapshot can arrive before it means
/// the clocks moved apart (the client's lost time in a long frame, say)
/// rather than the connection getting quicker.
const EARLIER: f64 = 0.1;
/// How quickly the typical frame time follows each frame's: the share of
/// the difference taken a frame.
const FRAME_EASING: f64 = 0.1;

pub struct ReplicationPlugin;

impl Plugin for ReplicationPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Replica>()
            .init_resource::<Playback>()
            .init_resource::<Replicas>()
            .init_resource::<Looks>()
            .add_systems(OnExit(GameState::Playing), forget)
            .add_systems(
                Update,
                (
                    take_entities,
                    shape_items,
                    shape_rigs,
                    play_back,
                    animate_parts,
                    light_items,
                )
                    .chain(),
            );
    }
}

/// An entity the server shows: which (its id while it's in range) and
/// what kind.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct Replica {
    pub id: u64,
    pub kind: Kind,
}

/// Each replica's entity, by its id: kept as messages are taken, so a
/// replica spawned and despawned in one frame (in and out of range) goes,
/// though its entity isn't there yet.
#[derive(Resource, Debug, Default)]
struct Replicas(HashMap<u64, Entity>);

/// A replica's poses from the snapshots still to be drawn, by the server's
/// time, oldest first.
#[derive(Component, Debug, Default)]
struct Snapshots(VecDeque<(f64, Pose)>);

/// The server time replicas are drawn at, and when snapshots arrived.
#[derive(Resource, Debug, Default)]
pub struct Playback {
    pub time: Option<f64>,
    /// Which planet's clock it is, by the player's visit to it
    /// ([`ServerMessage::Planet`]).
    pub visit: u32,
    arrivals: Arrivals,
}

impl Playback {
    /// Whether the clock has reached the newest snapshot, so replicas hold
    /// where it put them until the next comes (after a run of lost ones).
    pub fn holding(&self) -> bool {
        self.time
            .zip(self.arrivals.newest)
            .is_some_and(|(time, newest)| time >= newest)
    }

    /// How far behind the server's clock replicas should be drawn now.
    pub fn delay(&self) -> f64 {
        self.arrivals.delay()
    }

    /// The newest snapshot's time, on the server's clock.
    pub fn newest(&self) -> Option<f64> {
        self.arrivals.newest
    }

    /// Notes that the snapshot of server time `time` arrived at `now` on
    /// the client's clock, in a frame `elapsed` seconds long.
    fn arrived(&mut self, time: f64, now: f64, elapsed: f64) {
        self.arrivals.arrived(time, now, elapsed);
    }

    /// The server's clock now, as far as the snapshots lately say: when a
    /// message sent now on the server's clock would have arrived.
    fn server_now(&self, now: f64) -> Option<f64> {
        Some(now - self.arrivals.base()?)
    }

    /// Moves the clock on by `elapsed` seconds, to `now` on the client's
    /// clock: toward the delay behind the server's clock it should be,
    /// a few percent faster or slower than time passes, and never past
    /// the newest snapshot. It's put where it should be only when it
    /// starts, and when snapshots are timed afresh (the clocks moved
    /// apart, or snapshots start again after a break) and that's ahead
    /// of it: so a delay coming down, however far, comes down a few
    /// percent of the time passing, and replicas never jump.
    fn advance(&mut self, now: f64, elapsed: f64) {
        self.arrivals.forget(now);
        self.arrivals.frame(elapsed);
        let Some(newest) = self.arrivals.newest else {
            return;
        };
        let retimed = std::mem::take(&mut self.arrivals.retimed);
        let target = self.arrivals.target(now);
        let time = match (self.time, target) {
            (Some(time), Some(target)) => {
                let time = time + elapsed;
                if retimed && target > time {
                    target
                } else {
                    time + elapsed * (GAIN * (target - time)).clamp(-MAX_RATE, MAX_RATE)
                }
            }
            (Some(time), None) => time + elapsed,
            (None, Some(target)) => target,
            (None, None) => return,
        };
        self.time = Some(time.min(newest));
    }
}

/// When snapshots arrived lately, which says how far behind the server's
/// clock to draw replicas so the next snapshot is there before it's
/// needed.
///
/// Each snapshot's offset is when it arrived, on the client's clock, less
/// its time on the server's. The earliest of the last [`WINDOW`] seconds
/// is the server's clock as seen from here, at its quickest: snapshots
/// arriving evenly all have it, and one that arrives late has a bigger
/// one. How stale the newest snapshot was just before one arrived is that
/// one's offset over the earliest (how late it was) plus the time since
/// the one before (how many were lost before it). The delay covers the
/// stalest of the window, with a [`MARGIN`], between [`MIN_DELAY`] and
/// [`MAX_DELAY`]: so a run of lost snapshots holds replicas once, the
/// first time it's that long, and not again while it's remembered.
///
/// The client's own frames aren't the network's lateness: snapshots that
/// arrived during a long frame are all taken at its end, so each counts
/// as arriving as much earlier as the frame was longer than usual (but
/// not earlier than the earliest lately).
#[derive(Debug, Default, Clone)]
struct Arrivals {
    /// The snapshots of the last [`WINDOW`] seconds that were the newest
    /// when they arrived, oldest first.
    recent: VecDeque<Arrival>,
    /// The newest snapshot's time, on the server's clock.
    newest: Option<f64>,
    /// How long the client's frames usually are, in seconds.
    usual_frame: Option<f64>,
    /// Whether the snapshots were timed afresh since the clock last moved
    /// on: the first, the window cleared, or the first after a break.
    retimed: bool,
}

/// A snapshot's arrival: when, on the client's clock; its offset; and the
/// time since the newest before it, on the server's clock.
#[derive(Debug, Clone, Copy)]
struct Arrival {
    at: f64,
    offset: f64,
    gap: f64,
}

impl Arrivals {
    /// Notes that the snapshot of server time `time` arrived at `now` on
    /// the client's clock, in a frame `elapsed` seconds long; whether it's
    /// the newest yet (one behind a newer one is too late to draw, and
    /// doesn't count).
    fn arrived(&mut self, time: f64, now: f64, elapsed: f64) -> bool {
        if self.newest.is_some_and(|newest| time <= newest) {
            return false;
        }
        let gap = match self.newest {
            Some(newest) if time - newest <= BREAK => time - newest,
            _ => {
                self.retimed = true;
                0.0
            }
        };
        self.newest = Some(time);
        self.forget(now);
        let mut offset = now - time;
        // Much earlier than any lately, or later by more than the cap:
        // the clocks have moved apart (a hitch on one side, or a pause),
        // so what arrived before says nothing of what's to come.
        if let Some(base) = self.base()
            && (offset < base - EARLIER || offset > base + MAX_DELAY)
        {
            self.recent.clear();
            self.retimed = true;
        }
        // Taken at the end of a long frame, it may have come any time in
        // it.
        let long = self
            .usual_frame
            .map_or(0.0, |usual| (elapsed - usual).max(0.0));
        if long > 0.0 {
            offset = self
                .base()
                .map_or(offset, |base| (offset - long).max(base).min(offset));
        }
        self.recent.push_back(Arrival {
            at: now,
            offset,
            gap,
        });
        true
    }

    /// Notes a frame `elapsed` seconds long, for how long they usually are.
    fn frame(&mut self, elapsed: f64) {
        let usual = self.usual_frame.get_or_insert(elapsed);
        *usual += (elapsed - *usual) * FRAME_EASING;
    }

    /// The earliest offset lately: the client's clock less the server's,
    /// as the quickest snapshots saw it.
    fn base(&self) -> Option<f64> {
        self.recent
            .iter()
            .map(|arrival| arrival.offset)
            .reduce(f64::min)
    }

    /// How far behind the server's clock replicas should be drawn.
    fn delay(&self) -> f64 {
        let Some(base) = self.base() else {
            return MIN_DELAY;
        };
        let stalest = (self.recent.iter())
            .map(|arrival| arrival.offset - base + arrival.gap)
            .fold(0.0, f64::max);
        (stalest + MARGIN).clamp(MIN_DELAY, MAX_DELAY)
    }

    /// The server time replicas should be drawn at, at `now` on the
    /// client's clock; `None` with no snapshots lately.
    fn target(&self, now: f64) -> Option<f64> {
        Some(now - self.base()? - self.delay())
    }

    /// Forgets the arrivals more than [`WINDOW`] before `now`.
    fn forget(&mut self, now: f64) {
        while self
            .recent
            .front()
            .is_some_and(|arrival| now - arrival.at > WINDOW)
        {
            self.recent.pop_front();
        }
    }
}

/// A world left: the next starts afresh.
fn forget(
    mut playback: ResMut<Playback>,
    mut replicas: ResMut<Replicas>,
    mut looks: ResMut<Looks>,
) {
    *playback = Playback::default();
    replicas.0.clear();
    *looks = Looks::default();
}

/// Spawns and despawns replicas, and adds snapshots' poses to them.
fn take_entities(
    origin: crate::origin::Origin,
    mut commands: Commands,
    time: Res<Time>,
    mut messages: MessageReader<FromServer>,
    mut playback: ResMut<Playback>,
    mut ids: ResMut<Replicas>,
    mut replicas: Query<&mut Snapshots>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut looks: ResMut<Looks>,
    icons: Option<Res<ItemIcons>>,
    content: Option<Res<Content>>,
) {
    let (now, elapsed) = (time.elapsed_secs_f64(), time.delta_secs_f64());
    for FromServer(message) in messages.read() {
        match message {
            ServerMessage::Spawn {
                id,
                kind,
                pose,
                rig,
            } => {
                // Where it was when it came into range: on the server's
                // clock, about when the message was sent (or, before any
                // snapshot, from the start).
                let since = playback.server_now(now).unwrap_or(f64::NEG_INFINITY);
                if let Some(old) = ids.0.remove(id) {
                    commands.entity(old).despawn();
                }
                let mut replica = commands.spawn((
                    Name::new(format!("{kind:?}")),
                    Replica {
                        id: *id,
                        kind: *kind,
                    },
                    Snapshots(VecDeque::from([(since, *pose)])),
                    DrawnPose(*pose),
                    figure(*kind, pose, now, *id, origin.offset()),
                    Visibility::default(),
                    DespawnOnExit(GameState::Playing),
                ));
                if let (Some(meshes), Some(materials)) = (&mut meshes, &mut materials)
                    && let Some((mesh, mut material)) = looks.of(
                        *kind,
                        meshes,
                        materials,
                        icons.as_deref(),
                        content.as_deref(),
                    )
                {
                    // Each item its own, lit by where it lies.
                    if *kind != Kind::Player
                        && let Some(own) = materials.get(&material).cloned()
                    {
                        material = materials.add(own);
                    }
                    replica.insert((Mesh3d(mesh), MeshMaterial3d(material)));
                }
                if let (Kind::Wanderer(_), Some(rig)) = (kind, rig) {
                    replica.insert(rig.clone());
                }
                ids.0.insert(*id, replica.id());
            }
            ServerMessage::Despawn(id) => {
                if let Some(entity) = ids.0.remove(id) {
                    commands.entity(entity).despawn();
                }
            }
            ServerMessage::HandLight { id, light } => {
                if let Some(&entity) = ids.0.get(id) {
                    commands.entity(entity).insert(HandLight(*light));
                }
            }
            ServerMessage::Planet { visit, .. } if *visit != playback.visit => {
                *playback = Playback {
                    visit: *visit,
                    ..default()
                };
            }
            // (The guard is for one of the planet left, come late, or of
            // the one arrived on, come before word of it.)
            ServerMessage::Snapshot {
                visit,
                time,
                entities,
            } if *visit == playback.visit => {
                playback.arrived(*time, now, elapsed);
                for entity in entities {
                    // (One spawned this frame isn't there yet: it starts
                    // from where it came into range.)
                    let Some(mut snapshots) = ids
                        .0
                        .get(&entity.id)
                        .and_then(|replica| replicas.get_mut(*replica).ok())
                    else {
                        continue;
                    };
                    // One late behind a newer one is too late.
                    if snapshots.0.back().is_none_or(|(last, _)| *last < *time) {
                        snapshots.0.push_back((*time, entity.pose));
                    }
                }
            }
            _ => {}
        }
    }
}

/// The meshes and materials replicas are drawn with, made the first
/// time each is needed (where there's drawing: not in tests without it),
/// and forgotten with the world, since another world's items may differ.
#[derive(Resource, Debug, Default)]
struct Looks {
    /// Every player's figure: a box, placeholder art.
    player: Option<(Handle<Mesh>, Handle<StandardMaterial>)>,
    /// The square every item in a tube is drawn on.
    item: Option<Handle<Mesh>>,
    /// The square a dropped item's icon lies on, until it has a model
    /// ([`shape_items`]).
    flat: Option<Handle<Mesh>>,
    /// Each dropped item's icon, as a material, by item state.
    items: HashMap<ItemState, Handle<StandardMaterial>>,
}

impl Looks {
    /// How a replica of `kind` is drawn.
    fn of(
        &mut self,
        kind: Kind,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        icons: Option<&ItemIcons>,
        content: Option<&Content>,
    ) -> Option<(Handle<Mesh>, Handle<StandardMaterial>)> {
        match kind {
            Kind::Wanderer(_) => None,
            Kind::Player => Some(
                self.player
                    .get_or_insert_with(|| {
                        let size = SIZE.as_vec3();
                        (
                            meshes.add(Cuboid::new(size.x, size.y, size.z)),
                            materials.add(Color::srgb(0.85, 0.55, 0.35)),
                        )
                    })
                    .clone(),
            ),
            // A placed item goes straight to its solid model in shape_items.
            Kind::Laid(_) => None,
            Kind::Item(item) | Kind::Carried(item) => {
                let icon = icons?.get(item)?.clone();
                let alpha_mode = content.map_or(AlphaMode::Mask(0.5), |content| {
                    mesh::alpha_mode(content, item)
                });
                let mesh = match kind {
                    Kind::Item(_) => self.flat.get_or_insert_with(|| {
                        meshes.add(
                            Mesh::from(Rectangle::new(DROPPED_SIZE, DROPPED_SIZE))
                                .rotated_by(Quat::from_rotation_x(-FRAC_PI_2))
                                .translated_by(Vec3::Y * 0.01),
                        )
                    }),
                    _ => (self.item)
                        .get_or_insert_with(|| meshes.add(Rectangle::new(ITEM_SIZE, ITEM_SIZE))),
                }
                .clone();
                let material = self
                    .items
                    .entry(item)
                    .or_insert_with(|| {
                        materials.add(StandardMaterial {
                            base_color_texture: Some(icon),
                            alpha_mode,
                            unlit: true,
                            // The fog's StandardMaterial falloff tints
                            // them red up close; they're small, and
                            // gone in the fog with their chunk anyway.
                            fog_enabled: false,
                            double_sided: true,
                            cull_mode: None,
                            ..default()
                        })
                    })
                    .clone();
                Some((mesh, material))
            }
        }
    }
}

/// The model an item lies as, made to stand on its feet: a block
/// [`DROPPED_BLOCK_SIZE`] across, its bottom on the ground; an item
/// `across`, lying flat, and `true` for flat. `None`
/// until there are tiles, or for an item with nothing to draw.
fn lying_model(
    content: &Content,
    tiles: &[Vec<u8>],
    item: ItemState,
    across: f32,
    placed_sideways: Option<bool>,
) -> Option<(Mesh, Image, bool)> {
    let (built, is_block) = match placed_sideways {
        Some(sideways) => mesh::item_with(content, tiles, item, |tile| mesh::lying(tile, sideways)),
        None => mesh::item(content, tiles, item),
    }?;
    let image = built.image();
    let mesh = if is_block {
        built
            .mesh
            .scaled_by(Vec3::splat(DROPPED_BLOCK_SIZE))
            .translated_by(Vec3::Y * DROPPED_BLOCK_SIZE / 2.0)
    } else {
        // Its face up, a pixel thick, resting on the ground.
        let flat = match placed_sideways {
            Some(_) => built.mesh,
            None => built.mesh.rotated_by(Quat::from_rotation_x(-FRAC_PI_2)),
        };
        flat.scaled_by(Vec3::splat(across))
            .translated_by(Vec3::Y * across / (2.0 * crate::block_texture::TILE_SIZE as f32))
    };
    Some((mesh, image, !is_block))
}

/// Gives each replica of an item lying in the world its model
/// ([`lying_model`]) once
/// the block texture's tiles are built, and again when they're built
/// anew (other content, or images reloaded). A dropped item without a
/// model keeps its flat icon. Each gets a material of its own, which
/// [`light_items`] tints.
fn shape_items(
    mut commands: Commands,
    content: Option<Res<Content>>,
    tiles: Option<Res<BlockTiles>>,
    items: Query<(Entity, &Replica, &Transform, Has<ItemModel>)>,
    mut models: Local<HashMap<(Kind, bool), Option<(Handle<Mesh>, Handle<Image>, bool)>>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let (Some(content), Some(tiles)) = (content, tiles.filter(|tiles| !tiles.0.is_empty())) else {
        return;
    };
    let anew = tiles.is_changed() || content.is_changed();
    if anew {
        models.clear();
    }
    let (Some(meshes), Some(materials), Some(images)) = (&mut meshes, &mut materials, &mut images)
    else {
        return;
    };
    for (entity, replica, transform, shaped) in &items {
        let (item, across) = match replica.kind {
            Kind::Item(item) => (item, DROPPED_SIZE),
            Kind::Laid(item) => (item, LAID_SIZE),
            Kind::Player | Kind::Carried(_) | Kind::Wanderer(_) => continue,
        };
        if shaped && !anew {
            continue;
        }
        // Opposite turns have identical shading. The transform already
        // carries the quarter turn from the spawn, fixed for its lifetime.
        let laid = matches!(replica.kind, Kind::Laid(_));
        let sideways = laid && (transform.rotation * Vec3::X).z.abs() > 0.5;
        let model = models.entry((replica.kind, sideways)).or_insert_with(|| {
            lying_model(&content, &tiles.0, item, across, laid.then_some(sideways))
                .map(|(mesh, image, flat)| (meshes.add(mesh), images.add(image), flat))
        });
        let mut replica = commands.entity(entity);
        // A fully clear replacement tile has no geometry left.
        if laid && model.is_none() {
            replica.remove::<(Mesh3d, MeshMaterial3d<StandardMaterial>)>();
        }
        let flat = model.as_ref().is_none_or(|(.., flat)| *flat);
        replica.insert(ItemModel { flat });
        if let Some((mesh, image, _)) = model {
            replica.insert((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color_texture: Some(image.clone()),
                    alpha_mode: mesh::alpha_mode(&content, item),
                    unlit: true,
                    // As the icons': the fog tints StandardMaterial red
                    // up close.
                    fog_enabled: false,
                    ..default()
                })),
            ));
        }
    }
}

/// Each moving part uses the same item mesh and light. Keep the material
/// handle on the root too, so light_items samples the world once per body.
fn shape_rigs(
    mut commands: Commands,
    content: Option<Res<Content>>,
    tiles: Option<Res<BlockTiles>>,
    rigs: Query<(Entity, &Replica, Ref<Rig>)>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let (Some(content), Some(tiles), Some(meshes), Some(materials), Some(images)) = (
        content,
        tiles.filter(|tiles| !tiles.0.is_empty()),
        meshes.as_deref_mut(),
        materials.as_deref_mut(),
        images.as_deref_mut(),
    ) else {
        return;
    };
    for (entity, replica, rig) in &rigs {
        let Kind::Wanderer(item) = replica.kind else {
            continue;
        };
        if !rig.is_changed() && !tiles.is_changed() && !content.is_changed() {
            continue;
        }
        let mut root = commands.entity(entity);
        root.despawn_children();
        let Some((built, _)) = mesh::item(&content, &tiles.0, item) else {
            root.remove::<MeshMaterial3d<StandardMaterial>>();
            continue;
        };
        let material = MeshMaterial3d(materials.add(StandardMaterial {
            base_color_texture: Some(images.add(built.image())),
            alpha_mode: mesh::alpha_mode(&content, item),
            unlit: true,
            fog_enabled: false,
            ..default()
        }));
        let mesh = Mesh3d(meshes.add(built.mesh));
        root.insert(material.clone()).with_children(|parent| {
            for &part in &rig.0 {
                parent.spawn((MovingPart(part), mesh.clone(), material.clone()));
            }
        });
    }
}

#[derive(Component)]
struct MovingPart(defaria_core::replication::Part);

fn animate_parts(
    roots: Query<&DrawnPose>,
    mut parts: Query<(&ChildOf, &MovingPart, &mut Transform)>,
) {
    for (parent, MovingPart(part), mut transform) in &mut parts {
        let Ok(pose) = roots.get(parent.parent()) else {
            continue;
        };
        let t = pose.0.extension as f32 / 255.;
        let t = t * t * (3. - 2. * t);
        *transform = Transform {
            translation: part.rest.lerp(part.moving, t),
            rotation: part.rotation.slerp(part.turn, t),
            scale: part.size,
        };
    }
}

/// A dropped item replica that's been given its model, if it has one,
/// and whether it lies flat (an item's tile) rather than standing as a
/// block (`item_target` outlines it so).
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ItemModel {
    pub flat: bool,
}

/// Lights each item by the light where it lies, as the chunk
/// shader lights blocks: the brighter of the sky light, coloured by the
/// time of day, and the block light, per channel, never quite black. One
/// that gives off light is lit at least by that, as it is in hand.
fn light_items(
    origin: crate::origin::Origin,
    sky: Option<Res<defaria_core::light::SkyLight>>,
    map: Option<Res<defaria_core::world::ChunkMap>>,
    chunks: Query<&defaria_core::light::ChunkLight>,
    items: Query<(
        &Replica,
        &Transform,
        Option<&HandLight>,
        &MeshMaterial3d<StandardMaterial>,
    )>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(map), Some(mut materials)) = (map, materials) else {
        return;
    };
    let sky = sky.map_or(Color::WHITE, |sky| sky.0).to_linear();
    for (replica, transform, own, material) in &items {
        if replica.kind == Kind::Player {
            continue;
        }
        let voxel = origin.voxel(transform.translation);
        let (coord, local) = defaria_core::world::ChunkCoord::split(voxel);
        let light = map
            .get(coord)
            .and_then(|chunk| chunks.get(chunk).ok())
            .map_or(Light::DARK, |light| light.at(local));
        let color = lit_color(sky, light.at_least(own.map_or([0; 3], |own| own.0)));
        let handle = &material.0;
        if materials.get(handle).is_some_and(|m| m.base_color != color)
            && let Some(mut material) = materials.get_mut(handle)
        {
            material.base_color = color;
        }
    }
}

/// How big an item in a tube is drawn, in blocks, before
/// [`CARRIED_SCALE`].
const ITEM_SIZE: f32 = 0.4;
/// How big a dropped item lying flat is across, in blocks: as wide as
/// the box the crosshair finds it in. A dropped block is as wide and tall
/// as the item's box.
const DROPPED_SIZE: f32 =
    (defaria_core::dropped_item::SIZE + 2.0 * defaria_core::dropped_item::TARGET_MARGIN) as f32;
const DROPPED_BLOCK_SIZE: f32 = defaria_core::dropped_item::SIZE as f32;
/// How big an item put down is across, in blocks: as its picture is as a
/// block's side, a pixel of it a block's pixel.
const LAID_SIZE: f32 = 1.0;
/// How big an item in a tube is drawn, against a dropped one.
const CARRIED_SCALE: f32 = 0.7;
/// How fast a dropped item turns, in radians a second.
const ITEM_TURN: f64 = 1.5;

/// The pose a replica is drawn in this frame, between its snapshots:
/// where its feet are, and whether it's crouched or swimming, for what
/// follows it (its footsteps).
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct DrawnPose(pub Pose);

/// Moves the playback clock on and draws each replica at it.
fn play_back(
    origin: crate::origin::Origin,
    time: Res<Time>,
    mut playback: ResMut<Playback>,
    mut replicas: Query<(&Replica, &mut Snapshots, &mut DrawnPose, &mut Transform)>,
) {
    playback.advance(time.elapsed_secs_f64(), time.delta_secs_f64());
    let Some(now) = playback.time else {
        if origin.shifted() {
            for (replica, _, drawn, mut transform) in &mut replicas {
                *transform = figure(
                    replica.kind,
                    &drawn.0,
                    time.elapsed_secs_f64(),
                    replica.id,
                    origin.offset(),
                );
            }
        }
        return;
    };
    for (replica, mut snapshots, mut drawn, mut transform) in &mut replicas {
        let snapshots = &mut snapshots.0;
        // Only the last before now is needed of those already past.
        while snapshots.len() > 2 && snapshots[1].0 <= now {
            snapshots.pop_front();
        }
        let pose = match (snapshots.front(), snapshots.get(1)) {
            (Some(&(from, a)), Some(&(to, b))) if from <= now => {
                if from.is_finite() {
                    a.lerp(&b, ((now - from) / (to - from)).clamp(0.0, 1.0))
                } else if now >= to {
                    b
                } else {
                    a
                }
            }
            (Some(&(_, a)), _) => a,
            (None, _) => continue,
        };
        *transform = figure(replica.kind, &pose, now, replica.id, origin.offset());
        drawn.0 = pose;
    }
}

/// Where a replica's figure is drawn at `time`: for a player, its body's
/// middle, turned with its look and lowered as much as its eyes are while
/// it sneaks, or lying flat along its look while it swims fast; for a
/// dropped item, where it lies, turned its own way; for an item put down,
/// where it lies, turned as it was put; for an item in a tube, where it
/// is, smaller.
fn figure(kind: Kind, pose: &Pose, time: f64, id: u64, offset: IVec3) -> Transform {
    let feet = pose.feet - offset.as_dvec3();
    match kind {
        Kind::Item(_) => {
            // Lying where it is, each a quarter turn its own way, so a
            // floor of them doesn't look alike, and a flat one stays
            // inside the box the crosshair finds it in.
            let turn = (id % 4) as f32 * FRAC_PI_2;
            Transform::from_translation(feet.as_vec3()).with_rotation(Quat::from_rotation_y(turn))
        }
        Kind::Laid(_) => {
            Transform::from_translation(feet.as_vec3()).with_rotation(pose.look.yaw_rotation())
        }
        Kind::Carried(_) => {
            // At the middle of the tube, turning slowly, each its own way
            // round.
            let time = time + (id % 997) as f64 * 0.37;
            Transform::from_translation(feet.as_vec3())
                .with_rotation(Quat::from_rotation_y((time * ITEM_TURN / 2.0) as f32))
                .with_scale(Vec3::splat(CARRIED_SCALE))
        }
        Kind::Wanderer(_) => Transform::from_translation(feet.as_vec3()),
        Kind::Player if pose.swimming => {
            // The standing box tipped forward onto its front, its middle
            // as high as the swimming body's.
            let middle = feet + bevy::math::DVec3::Y * (SWIM.pose_height / 2.0);
            Transform::from_translation(middle.as_vec3()).with_rotation(
                pose.look.yaw_rotation() * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            )
        }
        Kind::Player => {
            let sink = if pose.crouched {
                EYE_HEIGHT - SNEAK_EYE_HEIGHT
            } else {
                0.0
            };
            let middle = feet + bevy::math::DVec3::Y * (SIZE.y / 2.0 - sink);
            Transform::from_translation(middle.as_vec3()).with_rotation(pose.look.yaw_rotation())
        }
    }
}

#[cfg(test)]
mod tests {
    use defaria_core::{player::Look, replication::EntityPose};

    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .init_state::<GameState>()
            .add_message::<FromServer>()
            .add_plugins(ReplicationPlugin);
        app
    }

    fn pose(x: f64) -> Pose {
        Pose {
            feet: bevy::math::DVec3::new(x, 0.0, 0.0),
            look: Look::default(),
            crouched: false,
            swimming: false,
            extension: 0,
        }
    }

    /// A player swimming fast is drawn lying flat: its box's long side
    /// along the way it faces, as high as the swimming body.
    #[test]
    fn a_swimming_player_lies_flat() {
        let swimming = Pose {
            swimming: true,
            look: Look {
                yaw: std::f32::consts::FRAC_PI_2,
                pitch: 0.0,
            },
            ..pose(0.0)
        };
        let figure = figure(Kind::Player, &swimming, 0.0, 1, IVec3::ZERO);
        let long = figure.rotation * Vec3::Y;
        let facing = swimming.look.yaw_rotation() * Vec3::NEG_Z;
        assert!(
            long.abs().distance(facing.abs()) < 1e-5,
            "{long} along {facing}"
        );
        assert!((figure.translation.y - SWIM.pose_height as f32 / 2.0).abs() < 1e-5);
        // Standing, it's upright, its middle half its height up.
        let standing = super::figure(Kind::Player, &pose(0.0), 0.0, 1, IVec3::ZERO);
        assert!((standing.rotation * Vec3::Y).distance(Vec3::Y) < 1e-5);
        assert!((standing.translation.y - SIZE.y as f32 / 2.0).abs() < 1e-5);
    }

    fn send(app: &mut App, messages: impl IntoIterator<Item = ServerMessage>) {
        for message in messages {
            app.world_mut().write_message(FromServer(message));
        }
        app.update();
    }

    fn replicas(app: &mut App) -> usize {
        let world = app.world_mut();
        world.query::<&Replica>().iter(world).count()
    }

    /// A replica comes and goes as the server says, even both in one
    /// frame (in and out of range at once), and comes again with the same
    /// id.
    #[test]
    fn replicas_come_and_go() {
        let mut app = app();
        let spawn = ServerMessage::Spawn {
            rig: None,
            id: 7,
            kind: Kind::Player,
            pose: pose(0.0),
        };
        send(&mut app, [spawn.clone(), ServerMessage::Despawn(7)]);
        assert_eq!(replicas(&mut app), 0);
        send(&mut app, [spawn.clone()]);
        assert_eq!(replicas(&mut app), 1);
        send(&mut app, [spawn]);
        assert_eq!(replicas(&mut app), 1, "once, however often it's said");
        send(
            &mut app,
            [ServerMessage::Snapshot {
                visit: 0,
                time: 1.0,
                entities: vec![EntityPose {
                    id: 7,
                    pose: pose(4.0),
                }],
            }],
        );
        send(&mut app, [ServerMessage::Despawn(7)]);
        assert_eq!(replicas(&mut app), 0);
    }

    #[test]
    fn moving_parts_interpolate_and_leave_with_their_parent() {
        use defaria_core::{content::fixture, replication::Part};
        let content = fixture().clone();
        let item = content.default_item("fixture:pickaxe").unwrap();
        let layers = content.textures.len();
        let tiles = |alpha| BlockTiles(vec![[0, 0, 0, alpha].repeat(256); layers]);
        let mut app = app();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .insert_resource(content)
            .insert_resource(tiles(255));
        let mut open = pose(0.);
        open.extension = 255;
        let halfway = pose(0.).lerp(&open, 0.5);
        send(
            &mut app,
            [ServerMessage::Spawn {
                id: 7,
                kind: Kind::Wanderer(item),
                pose: halfway,
                rig: Some(Rig(vec![Part {
                    size: Vec3::ONE,
                    rest: Vec3::ZERO,
                    moving: Vec3::Y,
                    rotation: Quat::IDENTITY,
                    turn: Quat::from_rotation_y(1.),
                }])),
            }],
        );
        let mut parts = app
            .world_mut()
            .query_filtered::<&Transform, With<MovingPart>>();
        let part = parts.single(app.world()).unwrap();
        assert!((part.translation.y - 0.5).abs() < 0.01);
        assert!(part.rotation.angle_between(Quat::from_rotation_y(0.5)) < 0.01);
        // A reloaded tile can lose all its pixels, then gain them back.
        app.insert_resource(tiles(0));
        send(&mut app, []);
        assert_eq!(parts.iter(app.world()).count(), 0);
        app.insert_resource(tiles(255));
        send(&mut app, []);
        assert_eq!(parts.iter(app.world()).count(), 1);
        send(&mut app, [ServerMessage::Despawn(7)]);
        assert_eq!(parts.iter(app.world()).count(), 0);
    }

    /// See-through blocks lying in the world, and in tubes, are drawn
    /// see-through; solid ones aren't.
    #[test]
    fn see_through_items_are() {
        use defaria_core::content::fixture;
        let content = fixture().clone();
        let tile = [200u8, 100, 50, 255].repeat(256);
        let tiles = BlockTiles(vec![tile; content.textures.len()]);
        let mut app = app();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .insert_resource(content)
            .insert_resource(tiles)
            .init_resource::<ItemIcons>();
        let item = |id: &str| fixture().default_item(id).unwrap();
        let (glass, planks) = (item("fixture:glass"), item("fixture:planks"));
        for (id, (kind, mode)) in [
            (Kind::Item(glass), AlphaMode::Blend),
            (Kind::Carried(glass), AlphaMode::Blend),
            (Kind::Item(planks), AlphaMode::Mask(0.5)),
            (Kind::Carried(planks), AlphaMode::Mask(0.5)),
        ]
        .into_iter()
        .enumerate()
        {
            let id = id as u64;
            let spawn = ServerMessage::Spawn {
                rig: None,
                id,
                kind,
                pose: pose(0.0),
            };
            send(&mut app, [spawn]);
            let mut replicas =
                (app.world_mut()).query::<(&Replica, &MeshMaterial3d<StandardMaterial>)>();
            let drawn = replicas.iter(app.world()).find(|(r, _)| r.id == id);
            let materials = app.world().resource::<Assets<StandardMaterial>>();
            let material = materials.get(&drawn.unwrap().1.0).unwrap();
            assert_eq!(material.alpha_mode, mode, "{kind:?}");
        }
    }

    /// No sheet while waiting for a texture. Once loaded, opposite
    /// turns share one model and keep it until the tile changes.
    #[test]
    fn placed_models_follow_the_tiles_and_share_their_mesh() {
        let content = defaria_core::content::fixture();
        let item = content.default_item("fixture:pickaxe").unwrap();
        let mut app = app();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .insert_resource(content.clone())
            .init_resource::<BlockTiles>()
            .init_resource::<ItemIcons>();
        send(
            &mut app,
            (0..4).map(|id| {
                let mut at = pose(id as f64);
                at.look.yaw = id as f32 * FRAC_PI_2;
                ServerMessage::Spawn {
                    rig: None,
                    id,
                    kind: Kind::Laid(item),
                    pose: at,
                }
            }),
        );
        let models = |app: &mut App| {
            let mut handles = [None; 4];
            let mut query = app.world_mut().query::<(&Replica, &Mesh3d)>();
            for (replica, mesh) in query.iter(app.world()) {
                handles[replica.id as usize] = Some(mesh.0.id());
            }
            handles
        };
        assert_eq!(models(&mut app), [None; 4]);
        let tiles = |alpha| BlockTiles(vec![[0, 0, 0, alpha].repeat(256); content.textures.len()]);
        app.insert_resource(tiles(255));
        send(&mut app, []);
        let first = models(&mut app);
        assert!(first.iter().all(Option::is_some));
        assert_eq!(first[0], first[2]);
        assert_eq!(first[1], first[3]);
        assert_ne!(first[0], first[1]);
        send(&mut app, []);
        assert_eq!(models(&mut app), first);
        app.insert_resource(tiles(0));
        send(&mut app, []);
        assert_eq!(models(&mut app), [None; 4]);
    }

    /// A ring seen from each side. Every wall, even in the hole, uses
    /// its solid pixel and the brightness of its direction in the world.
    #[test]
    fn placed_item_walls_are_shaded_after_laying_and_turning() {
        use bevy::mesh::VertexAttributeValues;
        use defaria_core::content::fixture;
        let content = fixture();
        let item = content.default_item("fixture:pickaxe").unwrap();
        let mut tile = vec![0; 16 * 16 * 4];
        for i in [0, 1, 2, 16, 18, 32, 33, 34] {
            tile[i * 4 + 3] = 255;
        }
        let tiles = vec![tile; content.textures.len()];
        for turn in 0..4 {
            let rotation = Quat::from_rotation_y(turn as f32 * FRAC_PI_2);
            let (mesh, _, _) =
                lying_model(content, &tiles, item, LAID_SIZE, Some(turn % 2 == 1)).unwrap();
            let Some(VertexAttributeValues::Float32x3(normals)) =
                mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
            else {
                panic!()
            };
            let Some(VertexAttributeValues::Float32x4(colors)) =
                mesh.attribute(Mesh::ATTRIBUTE_COLOR)
            else {
                panic!()
            };
            let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
            else {
                panic!()
            };
            let Some(VertexAttributeValues::Float32x3(positions)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!()
            };
            let mut walls = 0;
            for (((normal, color), &[u, v]), &[x, y, z]) in
                normals.iter().zip(colors).zip(uvs).zip(positions)
            {
                // Rows run south. Every corner belongs to the exact
                // texel it samples, at floor level or one pixel up.
                assert_eq!((x + 0.5 - u).abs(), 1. / 32.);
                assert_eq!((z + 0.5 - v).abs(), 1. / 32.);
                assert!(y == 0. || y == 1. / 16.);
                let normal = rotation * Vec3::from(*normal);
                if normal.y.abs() < 0.5 {
                    walls += 1;
                }
                let expected = crate::ui::icon::raster::shade(normal);
                assert!((color[0] - expected).abs() < 1e-5, "{normal} {color:?}");
                let pixel = (v * 16.) as usize * 16 + (u * 16.) as usize;
                assert_eq!(tiles[0][pixel * 4 + 3], 255);
            }
            assert_eq!(walls, (12 + 4) * 4);
        }
    }

    /// An item put down lies on the ground a block across, its top the way
    /// its look has it, and stays there with no snapshots, whatever others
    /// come.
    #[test]
    fn an_item_put_down_lies_still_and_flat() {
        use bevy::camera::primitives::MeshAabb;
        use defaria_core::content::fixture;
        let content = fixture().clone();
        let tile = [200u8, 100, 50, 255].repeat(256);
        let tiles = vec![tile; content.textures.len()];
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let (mesh, _, flat) =
            lying_model(&content, &tiles, pickaxe, LAID_SIZE, Some(false)).unwrap();
        assert!(flat);
        let bounds = mesh.get_aabb().unwrap();
        let (min, max) = (Vec3::from(bounds.min()), Vec3::from(bounds.max()));
        let sixteenth = 1.0 / 16.0;
        assert!(min.abs_diff_eq(Vec3::new(-0.5, 0.0, -0.5), 1e-4), "{min}");
        assert!(
            max.abs_diff_eq(Vec3::new(0.5, sixteenth, 0.5), 1e-4),
            "{max}"
        );

        let mut app = app();
        let laid = Pose {
            feet: bevy::math::DVec3::new(3.5, 50.0, -4.5),
            look: Look {
                yaw: FRAC_PI_2,
                pitch: 0.0,
            },
            ..pose(0.0)
        };
        send(
            &mut app,
            [ServerMessage::Spawn {
                rig: None,
                id: 3,
                kind: Kind::Laid(pickaxe),
                pose: laid,
            }],
        );
        for time in 1..20 {
            send(
                &mut app,
                [ServerMessage::Snapshot {
                    visit: 0,
                    time: f64::from(time) * 0.05,
                    entities: Vec::new(),
                }],
            );
        }
        let mut replicas = app.world_mut().query::<(&Replica, &Transform)>();
        let (_, at) = replicas.single(app.world()).unwrap();
        assert_eq!(at.translation, laid.feet.as_vec3());
        // A quarter turn to the left of north is west.
        assert!((at.rotation * Vec3::NEG_Z).abs_diff_eq(Vec3::NEG_X, 1e-5));
    }

    /// A lamp put down in the dark is as bright as its light, and anything
    /// else there as dark as the place.
    #[test]
    fn a_lamp_put_down_is_lit_by_its_own_light() {
        use defaria_core::content::fixture;
        let content = fixture().clone();
        let tile = [200u8, 100, 50, 255].repeat(256);
        let tiles = BlockTiles(vec![tile; content.textures.len()]);
        let mut app = app();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<defaria_core::world::ChunkMap>()
            .insert_resource(content)
            .insert_resource(tiles)
            .init_resource::<ItemIcons>();
        for (id, item, light) in [
            (0, "fixture:hand_lamp", [15, 14, 12]),
            (1, "fixture:pickaxe", [0; 3]),
        ] {
            let kind = Kind::Laid(fixture().default_item(item).unwrap());
            let spawn = ServerMessage::Spawn {
                rig: None,
                id,
                kind,
                pose: pose(0.0),
            };
            send(&mut app, [spawn, ServerMessage::HandLight { id, light }]);
            send(&mut app, []);
            let mut replicas =
                (app.world_mut()).query::<(&Replica, &MeshMaterial3d<StandardMaterial>)>();
            let drawn = replicas.iter(app.world()).find(|(r, _)| r.id == id);
            let materials = app.world().resource::<Assets<StandardMaterial>>();
            let color = materials.get(&drawn.unwrap().1.0).unwrap().base_color;
            let lit = lit_color(LinearRgba::WHITE, Light::new(0, light));
            assert_eq!(color, lit, "{item}");
        }
    }

    /// On another planet, whose clock is far behind the last one's, an
    /// entity follows that planet's snapshots, and none of the last one's
    /// that come late, though one there had the same id.
    #[test]
    fn a_planets_entities_go_by_its_own_clock() {
        let mut app = app();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(50),
        ));
        let spawn = |x| ServerMessage::Spawn {
            rig: None,
            id: 7,
            kind: Kind::Player,
            pose: pose(x),
        };
        let snapshot = |visit, time, x| ServerMessage::Snapshot {
            visit,
            time,
            entities: vec![EntityPose {
                id: 7,
                pose: pose(x),
            }],
        };
        let drawn = |app: &mut App| {
            let world = app.world_mut();
            let mut drawn = world.query::<&DrawnPose>();
            drawn.single(world).unwrap().0.feet.x
        };
        send(&mut app, [spawn(100.0)]);
        for i in 0..20 {
            send(&mut app, [snapshot(0, 1000.0 + i as f64 * 0.05, 100.0)]);
        }
        let planet = ServerMessage::Planet {
            id: "test:other".into(),
            visit: 1,
        };
        // One of the new planet's before word of it does no harm.
        send(&mut app, [snapshot(1, 0.95, 0.0)]);
        send(&mut app, [ServerMessage::Despawn(7), planet, spawn(0.0)]);
        for i in 0..20 {
            // A block a second, with one of the last planet's after each.
            let time = 1.0 + i as f64 * 0.05;
            let late = snapshot(0, 1001.0 + i as f64 * 0.05, 100.0);
            send(&mut app, [snapshot(1, time, time - 1.0), late]);
        }
        let x = drawn(&mut app);
        assert!((0.8..0.95).contains(&x), "a little behind 0.95: {x}");
        let playback = app.world().resource::<Playback>();
        assert_eq!(playback.visit, 1);
        assert!(close(playback.newest().unwrap(), 1.95));
    }

    /// Plays `seconds` of snapshots into `playback` at 60 frames a second
    /// from frame `start`: one every third frame, the server's clock 100
    /// seconds (and `skew`) ahead of the client's, arriving six frames
    /// later and `late(index)` more, unless `lost(index)`. Gives each
    /// frame's playback clock and whether it held.
    fn feed(
        playback: &mut Playback,
        start: u32,
        skew: f64,
        seconds: u32,
        lost: impl Fn(u32) -> bool,
        late: impl Fn(u32) -> u32,
    ) -> Vec<(f64, bool)> {
        let mut coming: Vec<(u32, f64)> = Vec::new();
        let mut played = Vec::new();
        for frame in start..start + seconds * 60 {
            let now = frame as f64 / 60.0;
            if frame % 3 == 0 && !lost(frame / 3) {
                coming.push((frame + 6 + late(frame / 3), 100.0 + skew + now));
            }
            coming.sort_by_key(|(due, _)| *due);
            while coming.first().is_some_and(|(due, _)| *due <= frame) {
                let (_, time) = coming.remove(0);
                playback.arrived(time, now, 1.0 / 60.0);
            }
            playback.advance(now, 1.0 / 60.0);
            played.push((playback.time.unwrap_or(f64::NAN), playback.holding()));
        }
        played
    }

    /// How fast the playback clock ran each frame, over how fast time
    /// passed.
    fn rates(played: &[(f64, bool)]) -> Vec<f64> {
        (played.windows(2))
            .map(|pair| (pair[1].0 - pair[0].0) * 60.0)
            .filter(|rate| !rate.is_nan())
            .collect()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// Snapshots arriving evenly are drawn at the least delay, a snapshot
    /// and a half behind, and the clock runs as time does.
    #[test]
    fn a_steady_connection_plays_at_the_floor() {
        let mut playback = Playback::default();
        let played = feed(&mut playback, 0, 0.0, 20, |_| false, |_| 0);
        assert!(close(playback.delay(), MIN_DELAY), "{}", playback.delay());
        assert!(played[1..].iter().all(|(_, held)| !held));
        let last = rates(&played[600..]);
        assert!(last.iter().all(|rate| close(*rate, 1.0)), "{last:?}");
        // As far behind the newest snapshot as the delay says, less the
        // frames since it arrived (two at most).
        let behind = playback.newest().unwrap() - playback.time.unwrap();
        assert!(
            behind > MIN_DELAY - 2.0 / 60.0 - 1e-6 && behind < MIN_DELAY + 1e-6,
            "{behind}"
        );
    }

    /// A run of three lost snapshots holds the replicas once, the first
    /// time; the delay then covers it, so the runs after it don't, and the
    /// clock changes speed by at most 5% to get there.
    #[test]
    fn runs_of_losses_are_covered() {
        let mut playback = Playback::default();
        // Three lost every two seconds, from the fourth second.
        let lost = |index: u32| index >= 80 && (10..13).contains(&(index % 40));
        let played = feed(&mut playback, 0, 0.0, 20, lost, |_| 0);
        // Four snapshots' time since the one before, and the margin.
        assert!(
            close(playback.delay(), 0.2 + MARGIN),
            "{}",
            playback.delay()
        );
        let holds: Vec<usize> = (0..played.len()).filter(|frame| played[*frame].1).collect();
        assert!(!holds.is_empty() && holds.iter().all(|frame| (240..300).contains(frame)));
        // Within 5% of time but where it holds.
        let unheld: Vec<(f64, bool)> = played[7..].to_vec();
        for (frame, pair) in unheld.windows(2).enumerate() {
            let rate = (pair[1].0 - pair[0].0) * 60.0;
            if !pair[0].1 && !pair[1].1 {
                assert!((rate - 1.0).abs() < MAX_RATE + 1e-9, "{rate} at {frame}");
            }
        }
    }

    /// Snapshots arriving late (some two frames later than the rest) are
    /// covered too.
    #[test]
    fn late_arrivals_are_covered() {
        let mut playback = Playback::default();
        let late = |index: u32| if index % 7 == 3 { 2 } else { 0 };
        let played = feed(&mut playback, 0, 0.0, 10, |_| false, late);
        let expected = SNAPSHOT_INTERVAL + 2.0 / 60.0 + MARGIN;
        assert!(close(playback.delay(), expected), "{}", playback.delay());
        assert!(played[300..].iter().all(|(_, held)| !held));
    }

    /// Once the losses stop, the delay comes back down to the floor a
    /// window later, and the clock catches up a few percent faster than
    /// time passes, no faster.
    #[test]
    fn the_delay_recovers() {
        let mut playback = Playback::default();
        feed(&mut playback, 0, 0.0, 5, |index| index % 20 < 3, |_| 0);
        assert!(playback.delay() > 0.15, "{}", playback.delay());
        let played = feed(&mut playback, 300, 0.0, 20, |_| false, |_| 0);
        assert!(close(playback.delay(), MIN_DELAY), "{}", playback.delay());
        assert!(played.iter().all(|(_, held)| !held));
        let rates = rates(&played);
        assert!(
            (rates.iter()).all(|rate| (rate - 1.0).abs() < MAX_RATE + 1e-9),
            "{:?}",
            (rates.iter()).find(|rate| (*rate - 1.0).abs() >= MAX_RATE + 1e-9)
        );
        assert!(rates.iter().any(|rate| *rate > 1.0 + MAX_RATE / 2.0));
        // Caught up, but for the last of its easing.
        let last = &rates[rates.len() - 60..];
        assert!(
            last.iter().all(|rate| (rate - 1.0).abs() < 1e-3),
            "{last:?}"
        );
    }

    /// However long a run of losses, the delay stays under the cap; and a
    /// gap of more than a second is nothing to send, not losses, so it
    /// leaves the delay alone.
    #[test]
    fn the_delay_is_capped() {
        let mut playback = Playback::default();
        feed(
            &mut playback,
            0,
            0.0,
            4,
            |index| (40..52).contains(&index),
            |_| 0,
        );
        assert!(close(playback.delay(), MAX_DELAY), "{}", playback.delay());

        let mut playback = Playback::default();
        let played = feed(
            &mut playback,
            0,
            0.0,
            6,
            |index| (40..70).contains(&index),
            |_| 0,
        );
        assert!(close(playback.delay(), MIN_DELAY), "{}", playback.delay());
        // The clock is put where it should be when they start again.
        assert!(played[300..].iter().all(|(_, held)| !held));
    }

    /// When the clocks move apart (here, the client's loses a second, as
    /// in a hitch longer than a frame can be), snapshots are timed afresh,
    /// rather than all seeming a second early (or late) for a window.
    #[test]
    fn a_hitch_times_snapshots_afresh() {
        let mut playback = Playback::default();
        feed(&mut playback, 0, 0.0, 5, |_| false, |_| 0);
        // The client loses a second: the server is a second further ahead.
        let played = feed(&mut playback, 300, 1.0, 5, |_| false, |_| 0);
        assert!(close(playback.delay(), MIN_DELAY), "{}", playback.delay());
        // (Held only until the first after it arrives: those on the way
        // were lost.)
        assert!(played[10..].iter().all(|(_, held)| !held));
        let rates = rates(&played[60..]);
        assert!(rates.iter().all(|rate| close(*rate, 1.0)), "{rates:?}");
    }

    /// A run of losses long enough to put the delay at the cap: once the
    /// window forgets it, the delay comes down to the floor, the clock
    /// running at most 5% fast to get there, so replicas never move much
    /// faster than they did.
    #[test]
    fn the_delay_comes_down_from_the_cap_smoothly() {
        let mut playback = Playback::default();
        // Twelve lost at the second second.
        let played = feed(
            &mut playback,
            0,
            0.0,
            30,
            |index| (40..52).contains(&index),
            |_| 0,
        );
        assert!(close(playback.delay(), MIN_DELAY), "{}", playback.delay());
        let after_the_hold = (0..played.len()).rfind(|frame| played[*frame].1).unwrap() + 1;
        let rates = rates(&played[after_the_hold..]);
        let fastest = rates.iter().copied().fold(0.0, f64::max);
        assert!(fastest < 1.0 + MAX_RATE + 1e-9, "{fastest}");
        assert!(fastest > 1.0 + MAX_RATE / 2.0, "it caught up: {fastest}");
        let last = &rates[rates.len() - 60..];
        assert!(
            last.iter().all(|rate| (rate - 1.0).abs() < 1e-3),
            "{last:?}"
        );
    }

    /// The client's own long frame (a quarter of a second, the longest
    /// that loses no time) isn't the network's lateness: the five
    /// snapshots it takes at once don't raise the delay.
    #[test]
    fn a_long_frame_isnt_lateness() {
        let mut playback = Playback::default();
        let mut last: i32 = -1;
        let mut played = Vec::new();
        // Frames 301 to 314 never happen: 315 comes a quarter of a second
        // after 300.
        for frame in (0..900i32).filter(|frame| !(301..315).contains(frame)) {
            let (now, elapsed) = (frame as f64 / 60.0, (frame - last) as f64 / 60.0);
            // Each sent every third frame, arriving six frames later: those
            // due since the last frame.
            for sent in (last + 1 - 6..=frame - 6).filter(|sent| *sent >= 0 && sent % 3 == 0) {
                playback.arrived(100.0 + sent as f64 / 60.0, now, elapsed);
            }
            last = frame;
            playback.advance(now, elapsed);
            played.push(playback.holding());
        }
        assert!(close(playback.delay(), MIN_DELAY), "{}", playback.delay());
        // (It holds for that frame: the snapshots ran out a little into
        // it.)
        assert!(played[302..].iter().all(|held| !held));
    }

    /// The server's clock now, as the snapshots say, is the time of a
    /// snapshot arriving now: what a replica spawned now is stamped with,
    /// so the snapshots after it carry on from it rather than back.
    #[test]
    fn the_servers_clock_now() {
        let mut playback = Playback::default();
        feed(&mut playback, 0, 0.0, 5, |_| false, |_| 0);
        // The last frame was 299: a snapshot arriving then was sent in
        // 293, six frames before.
        let now = 299.0 / 60.0;
        let server_now = playback.server_now(now).unwrap();
        assert!(close(server_now, 100.0 + 293.0 / 60.0), "{server_now}");
    }

    /// A snapshot behind a newer one is too late to draw, and doesn't
    /// count as arriving.
    #[test]
    fn a_snapshot_out_of_order_is_ignored() {
        let mut arrivals = Arrivals::default();
        let frame = 1.0 / 60.0;
        assert!(arrivals.arrived(10.0, 0.0, frame));
        assert!(arrivals.arrived(10.05, 0.05, frame));
        assert!(!arrivals.arrived(10.02, 0.5, frame));
        assert!(close(arrivals.delay(), MIN_DELAY));
    }
}
