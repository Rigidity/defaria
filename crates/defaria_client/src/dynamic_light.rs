//! Lights that move: anything with a [`DynamicLight`] and a transform.
//!
//! Dynamic lights aren't baked into the chunks' light like block light
//! (that would remesh the chunks around a light every time it crossed a
//! block). The shader lights each pixel from them directly, with the same
//! falloff as block light: a light's level minus the distance to it, per
//! colour channel, combined with block light by taking the brighter, so
//! they move smoothly. Each is also spread through the voxels around it
//! by block light's rules, a box of [`Reach`] the shader reads, so it
//! stops at walls (and the covered sides of blocks that aren't whole, such
//! as slabs), is dimmed by water and goes around corners. That's spread
//! again only when the light moves into another voxel, its levels change
//! or the chunks around it do. Faces turned away from a light don't get
//! it.
//!
//! Only the [`MAX_DYNAMIC_LIGHTS`] nearest the camera are drawn.
//!
//! The item in the local player's hand gives off the light its block
//! does (a torch, a lamp: a block's `light`), while they have one or play
//! in creative ([`light_the_held_item`], a [`HeldItemLight`] at the
//! eyes). [`held_light`] is a light of any levels in the hand, as the
//! headless runner's `player-light` puts there, apart from the item's.

mod reach;

use bevy::{
    asset::RenderAssetUsages, platform::collections::HashMap, prelude::*,
    render::storage::ShaderBuffer,
};

pub use reach::{REACH_BYTES, REACH_CENTRE, REACH_SIZE, Reach, UNREACHED, spread};

use crate::{
    fly_camera::EyeView,
    voxel_material::{
        BlockMaterial, GpuDynamicLight, LightingUniform, MAX_DYNAMIC_LIGHTS, VoxelMaterial,
    },
};
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    light::{LightTable, Lit, SkyLight},
    player::{EYE_HEIGHT, LocalPlayer},
    world::{Chunk, ChunkCoord, ChunkMap},
};

pub struct DynamicLightPlugin;

impl Plugin for DynamicLightPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SkyLight>()
            .add_systems(Update, light_the_held_item)
            .add_systems(
                PostUpdate,
                // After transforms propagate, so lights are drawn where
                // they are this frame.
                update_lighting.after(TransformSystems::Propagate),
            );
    }
}

/// A light that moves with its entity.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct DynamicLight {
    /// Red, green and blue levels, 0 to 15, as for a block's `light`: each
    /// channel reaches that many blocks, fading as it goes.
    pub levels: Vec3,
    pub on: bool,
}

/// Marks a light a player holds.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct HeldLight;

/// Marks the light the item in the local player's hand gives off.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct HeldItemLight;

/// The light the local player's hand gives off: its item's block's
/// `light`, if it has any of the item (or plays in creative, where
/// there's always more), as a [`HeldItemLight`] at the eyes. Changed, or
/// taken away, as the item in hand does.
fn light_the_held_item(
    mut commands: Commands,
    content: Res<Content>,
    player: Option<
        Single<
            (
                Entity,
                &Hotbar,
                &ActiveSlot,
                Option<&Inventory>,
                Option<&GameMode>,
            ),
            With<LocalPlayer>,
        >,
    >,
    mut lights: Query<(Entity, &mut DynamicLight), With<HeldItemLight>>,
) {
    let levels = player.as_ref().and_then(|player| {
        let (_, hotbar, active, inventory, mode) = **player;
        let item = hotbar.item(*active)?;
        let mode = mode.copied().unwrap_or_default();
        if !defaria_core::game_mode::has_one(mode, inventory, item) {
            return None;
        }
        let state = hotbar.block(*active, &content)?;
        let light = content.state(state).light;
        (light != [0; 3]).then(|| Vec3::from_array(light.map(f32::from)))
    });
    let mut current = lights.iter_mut();
    match (levels, current.next()) {
        (Some(levels), Some((_, mut light))) => {
            if light.levels != levels {
                light.levels = levels;
            }
        }
        (Some(levels), None) => {
            let (player, ..) = **player.as_ref().expect("a light needs a player");
            commands.spawn((
                Name::new("Held Item Light"),
                HeldItemLight,
                DynamicLight { levels, on: true },
                Transform::from_xyz(0.0, EYE_HEIGHT as f32, 0.0),
                ChildOf(player),
            ));
        }
        (None, Some((entity, _))) => commands.entity(entity).despawn(),
        (None, None) => {}
    }
}

/// A light of `levels` held at eye height: spawn it as a child of a
/// player.
pub fn held_light(levels: Vec3) -> impl Bundle {
    (
        Name::new("Held Light"),
        HeldLight,
        DynamicLight { levels, on: true },
        Transform::from_xyz(0.0, EYE_HEIGHT as f32, 0.0),
    )
}

/// A light's [`Reach`] as last spread, and what it was spread from, so
/// it's spread again only when one of those changes.
#[derive(Debug)]
struct Spread {
    voxel: IVec3,
    /// Its brightest channel's level, rounded up.
    levels: u8,
    /// The chunk entities its box covers, in order (none for one not
    /// loaded).
    chunks: Vec<Option<Entity>>,
    reach: Reach,
    /// Counts each spread, so the buffer is rebuilt when one is new.
    generation: u64,
}

/// What's kept between frames: each drawn light's spread, the light rules
/// for the content they were built from, and which spreads the buffer
/// holds.
#[derive(Default)]
struct Kept {
    table: Option<LightTable>,
    spreads: HashMap<Entity, Spread>,
    generation: u64,
    in_buffer: Vec<(Entity, u64)>,
}

/// Puts the sky colour and the dynamic lights nearest the camera into the
/// chunk material, with where each reaches, when they've changed.
fn update_lighting(
    sky: Res<SkyLight>,
    content: Res<Content>,
    lights: Query<(Entity, &DynamicLight, &GlobalTransform)>,
    camera: Query<&GlobalTransform, With<EyeView>>,
    map: Res<ChunkMap>,
    chunks: Query<Ref<Chunk>>,
    block: Res<BlockMaterial>,
    mut kept: Local<Kept>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VoxelMaterial>>,
) {
    let viewer = camera.iter().next().map_or(Vec3::ZERO, |t| t.translation());
    let drawn = nearest(
        viewer,
        lights
            .iter()
            .map(|(entity, light, transform)| (entity, *light, transform.translation())),
    );
    let kept = &mut *kept;
    if content.is_changed() || kept.table.is_none() {
        kept.table = Some(LightTable::new(&content));
        kept.spreads.clear();
    }
    let table = kept.table.as_ref().unwrap();
    kept.spreads
        .retain(|entity, _| drawn.iter().any(|(e, ..)| e == entity));
    for (entity, light, position) in &drawn {
        let voxel = position.floor().as_ivec3();
        let levels = light.levels.max_element().clamp(0.0, 255.0).ceil() as u8;
        let covered = box_chunks(&map, voxel);
        let current = kept.spreads.get(entity).is_some_and(|spread| {
            spread.voxel == voxel
                && spread.levels == levels
                && spread.chunks == covered
                && covered
                    .iter()
                    .flatten()
                    .all(|&chunk| chunks.get(chunk).is_ok_and(|chunk| !chunk.is_changed()))
        });
        if current {
            continue;
        }
        let reach = spread(table, voxel, f32::from(levels), voxel_reader(&map, &chunks));
        kept.generation += 1;
        kept.spreads.insert(
            *entity,
            Spread {
                voxel,
                levels,
                chunks: covered,
                reach,
                generation: kept.generation,
            },
        );
    }
    let spreads: Vec<&Spread> = drawn
        .iter()
        .map(|(entity, ..)| &kept.spreads[entity])
        .collect();
    let uniform = lighting_uniform(
        sky.0,
        drawn
            .iter()
            .zip(&spreads)
            .map(|((_, light, position), spread)| (*light, *position, spread.reach.origin)),
    );
    // The detours, rebuilt only when the lights drawn or their spreads
    // change: uploading them is half a megabyte with every light drawn.
    let in_buffer: Vec<(Entity, u64)> = drawn
        .iter()
        .zip(&spreads)
        .map(|((entity, ..), spread)| (*entity, spread.generation))
        .collect();
    let reach = (in_buffer != kept.in_buffer).then(|| {
        let mut bytes: Vec<u8> = spreads
            .iter()
            .flat_map(|spread| spread.reach.detours.iter().copied())
            .collect();
        if bytes.is_empty() {
            // A binding can't be empty.
            bytes = vec![0; 4];
        }
        buffers.add(ShaderBuffer::new(bytes, RenderAssetUsages::RENDER_WORLD))
    });
    kept.in_buffer = in_buffer;
    // Only touch a material when something changed: modifying it makes
    // the renderer prepare it again, along with every chunk that uses it.
    // That's cheap with a few hundred chunks (a moving light costs ~0.2 ms a
    // frame); with many more, move the lights to a buffer of their own.
    // All three chunk materials (opaque, cut-out, translucent) get it.
    for handle in block.all() {
        let stale = materials.get(handle).is_some_and(|material| {
            material.lighting != uniform || reach.as_ref().is_some_and(|r| material.reach != *r)
        });
        if stale && let Some(mut material) = materials.get_mut(handle) {
            material.lighting = uniform;
            if let Some(reach) = &reach {
                material.reach = reach.clone();
            }
        }
    }
}

/// The chunks a light's box around `voxel` covers, in order.
fn box_chunks(map: &ChunkMap, voxel: IVec3) -> Vec<Option<Entity>> {
    let origin = voxel - IVec3::splat(REACH_CENTRE);
    let low = ChunkCoord::split(origin).0.0;
    let high = ChunkCoord::split(origin + IVec3::splat(REACH_SIZE as i32 - 1))
        .0
        .0;
    let mut covered = Vec::new();
    for z in low.z..=high.z {
        for y in low.y..=high.y {
            for x in low.x..=high.x {
                covered.push(map.get(ChunkCoord(IVec3::new(x, y, z))));
            }
        }
    }
    covered
}

/// Reads what light sees in a voxel of the client's chunks: `None` in one
/// that isn't loaded. Keeps the last chunk it found, as a light's voxels
/// are read near one another.
fn voxel_reader<'a>(
    map: &'a ChunkMap,
    chunks: &'a Query<Ref<Chunk>>,
) -> impl FnMut(IVec3) -> Option<Lit> + 'a {
    let mut last: Option<(ChunkCoord, Option<&'a Chunk>)> = None;
    move |pos| {
        let (coord, local) = ChunkCoord::split(pos);
        let chunk = match last {
            Some((at, chunk)) if at == coord => chunk,
            _ => {
                let chunk = map
                    .get(coord)
                    .and_then(|entity| chunks.get(entity).ok())
                    .map(Ref::into_inner);
                last = Some((coord, chunk));
                chunk
            }
        };
        Some(Lit::at(chunk?, Chunk::index_of(local)))
    }
}

/// The lights that are on, nearest `viewer` first (by how close their
/// reach comes), as many as the shader draws.
fn nearest<K>(
    viewer: Vec3,
    lights: impl Iterator<Item = (K, DynamicLight, Vec3)>,
) -> Vec<(K, DynamicLight, Vec3)> {
    let mut lit: Vec<(f32, (K, DynamicLight, Vec3))> = lights
        .filter(|(_, light, _)| light.on && light.levels.max_element() > 0.0)
        .map(|(key, light, position)| {
            let gap = position.distance(viewer) - light.levels.max_element();
            (gap, (key, light, position))
        })
        .collect();
    lit.sort_by(|a, b| a.0.total_cmp(&b.0));
    lit.truncate(MAX_DYNAMIC_LIGHTS);
    lit.into_iter().map(|(_, light)| light).collect()
}

/// The lighting the shader gets: the sky colour, and the lights drawn,
/// each with the corner of its box of detours.
pub fn lighting_uniform(
    sky: Color,
    lights: impl Iterator<Item = (DynamicLight, Vec3, IVec3)>,
) -> LightingUniform {
    let mut uniform = LightingUniform {
        sky: Vec4::from_array(sky.to_linear().to_f32_array()).with_w(0.0),
        ..default()
    };
    let mut count = 0;
    for (slot, (light, position, origin)) in uniform.dynamic.iter_mut().zip(lights) {
        *slot = GpuDynamicLight {
            position: position.extend(0.0),
            levels: light.levels.extend(0.0),
            origin: origin.extend(0),
        };
        count += 1;
    }
    uniform.dynamic_count = count;
    uniform
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(levels: f32) -> DynamicLight {
        DynamicLight {
            levels: Vec3::splat(levels),
            on: true,
        }
    }

    #[test]
    fn the_uniform_holds_the_sky_and_the_lights_that_are_on() {
        let off = DynamicLight {
            on: false,
            ..light(10.0)
        };
        let lights = [
            ((), light(10.0), Vec3::X),
            ((), off, Vec3::Y),
            ((), light(0.0), Vec3::Z),
        ];
        let drawn = nearest(Vec3::ZERO, lights.into_iter());
        let uniform = lighting_uniform(
            Color::WHITE,
            drawn
                .into_iter()
                .map(|(_, light, at)| (light, at, IVec3::new(-16, -16, -16))),
        );
        assert_eq!(uniform.sky, Vec4::new(1.0, 1.0, 1.0, 0.0));
        assert_eq!(uniform.dynamic_count, 1);
        assert_eq!(uniform.dynamic[0].position, Vec4::new(1.0, 0.0, 0.0, 0.0));
        assert_eq!(uniform.dynamic[0].levels, Vec4::new(10.0, 10.0, 10.0, 0.0));
        assert_eq!(uniform.dynamic[0].origin, IVec4::new(-16, -16, -16, 0));
    }

    /// With more lights than the shader draws, it gets the ones whose reach
    /// comes nearest the camera.
    #[test]
    fn only_the_nearest_lights_are_drawn() {
        let far = (0..MAX_DYNAMIC_LIGHTS).map(|i| ((), light(5.0), Vec3::X * (100.0 + i as f32)));
        // Farther away, but bright enough to reach the camera.
        let bright = ((), light(15.0), Vec3::X * 20.0);
        let near = ((), light(5.0), Vec3::X * 2.0);
        let drawn = nearest(Vec3::ZERO, far.chain([bright, near]));
        let uniform = lighting_uniform(
            Color::WHITE,
            drawn
                .into_iter()
                .map(|(_, light, at)| (light, at, IVec3::ZERO)),
        );
        assert_eq!(uniform.dynamic_count, MAX_DYNAMIC_LIGHTS as u32);
        // The near light's reach covers the camera by 3, the bright one's
        // misses by 5.
        assert_eq!(uniform.dynamic[0].position.x, 2.0);
        assert_eq!(uniform.dynamic[1].position.x, 20.0);
        assert!(uniform.dynamic.iter().all(|l| l.position.x < 100.0 + 14.0));
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            TransformPlugin,
            DynamicLightPlugin,
        ))
        .init_resource::<SkyLight>()
        .init_resource::<ChunkMap>()
        .insert_resource(defaria_core::content::fixture().clone())
        .init_asset::<VoxelMaterial>()
        .init_asset::<ShaderBuffer>();
        let mut materials = app.world_mut().resource_mut::<Assets<VoxelMaterial>>();
        let mut add = |alpha_mode| {
            materials.add(VoxelMaterial {
                blocks: Handle::default(),
                lighting: default(),
                animations: Handle::default(),
                faces: Handle::default(),
                reach: Handle::default(),
                alpha_mode,
            })
        };
        let block = BlockMaterial {
            cutout: add(AlphaMode::AlphaToCoverage),
            translucent: add(AlphaMode::Blend),
            ..BlockMaterial::unloaded(add(AlphaMode::Opaque))
        };
        app.insert_resource(block);
        app
    }

    /// The chunk materials' lighting: the same in all three (opaque,
    /// cut-out and translucent), so see-through blocks are lit alike.
    fn lighting(app: &App) -> LightingUniform {
        let block = app.world().resource::<BlockMaterial>();
        let materials = app.world().resource::<Assets<VoxelMaterial>>();
        let [opaque, rest @ ..] = block.all().map(|h| materials.get(h).unwrap().lighting);
        assert!(
            rest.iter().all(|l| *l == opaque),
            "the materials' lighting differs"
        );
        opaque
    }

    /// A held light reaches the chunk material where the player is, at
    /// the eyes, and goes when it's taken away.
    #[test]
    fn a_held_light_lights_the_chunks_from_the_eyes() {
        let mut app = app();
        // The player's eyes.
        let at = Vec3::new(3.0, 40.0, -7.0);
        let player = app
            .world_mut()
            .spawn(defaria_core::player::tests::local_player_at(
                Transform::from_translation(at),
            ))
            .id();
        app.update();
        assert_eq!(lighting(&app).dynamic_count, 0, "no light of its own");
        let levels = Vec3::new(15.0, 14.0, 12.0);
        let light = app
            .world_mut()
            .spawn((held_light(levels), ChildOf(player)))
            .id();
        app.update();
        let lit = lighting(&app);
        assert_eq!(lit.dynamic_count, 1);
        let position = lit.dynamic[0].position;
        assert!(position.distance(at.extend(0.0)) < 1e-4, "{position}");
        assert_eq!(lit.dynamic[0].levels, levels.extend(0.0));
        app.world_mut().despawn(light);
        app.update();
        assert_eq!(lighting(&app).dynamic_count, 0);
    }

    /// The detours the chunk materials have for their first light, and
    /// its box's corner.
    fn first_reach(app: &App) -> Reach {
        let block = app.world().resource::<BlockMaterial>();
        let material = app
            .world()
            .resource::<Assets<VoxelMaterial>>()
            .get(&block.material)
            .unwrap();
        let buffer = app
            .world()
            .resource::<Assets<ShaderBuffer>>()
            .get(&material.reach)
            .expect("a reach buffer");
        let bevy::render::storage::ShaderBufferData::Initialized { data, .. } = &buffer.data else {
            panic!("an empty reach buffer");
        };
        Reach {
            origin: material.lighting.dynamic[0].origin.truncate(),
            detours: data[..REACH_BYTES].to_vec(),
        }
    }

    /// A light's reach goes to the shader, and is spread again when the
    /// voxels around it change: a wall put up beside it shuts out what's
    /// behind it.
    #[test]
    fn a_wall_put_up_shuts_the_light_out() {
        let mut app = app();
        app.add_plugins(defaria_core::testing::ChunkMapPlugin);
        let chunk = defaria_core::testing::insert_chunk(
            &mut app,
            IVec3::ZERO,
            Chunk::filled(defaria_core::content::BlockState::AIR),
        );
        app.world_mut().spawn((
            DynamicLight {
                levels: Vec3::splat(14.0),
                on: true,
            },
            Transform::from_xyz(8.5, 8.5, 8.5),
        ));
        app.update();
        let reach = first_reach(&app);
        assert_eq!(reach.origin, IVec3::splat(8 - REACH_CENTRE));
        let behind = IVec3::new(12, 8, 8);
        assert_eq!(reach.at(behind), 0);
        // Nothing beyond the chunk is loaded, so a wall across it at x = 10
        // closes the light in.
        let stone = defaria_core::content::block("stone");
        let mut voxels = app.world_mut().get_mut::<Chunk>(chunk).unwrap();
        for y in 0..16 {
            for z in 0..16 {
                voxels.set(10, y, z, stone);
            }
        }
        app.update();
        let reach = first_reach(&app);
        assert_eq!(reach.at(behind), UNREACHED);
        assert_eq!(reach.at(IVec3::new(9, 8, 8)), 0);
    }

    /// The levels of the local player's item light, if it has one.
    fn item_light(app: &mut App) -> Option<Vec3> {
        let mut lights = app
            .world_mut()
            .query_filtered::<&DynamicLight, With<HeldItemLight>>();
        let found: Vec<Vec3> = lights.iter(app.world()).map(|l| l.levels).collect();
        assert!(found.len() <= 1, "{found:?}");
        found.first().copied()
    }

    /// Holding an item whose block gives off light (the test mods'
    /// lamp) lights the hand with its levels, in creative or with one in
    /// the inventory; holding something else, or none of it in survival,
    /// puts it out.
    #[test]
    fn a_held_item_gives_off_its_blocks_light() {
        use defaria_core::{content::fixture, inventory::ItemStack};
        let mut app = app();
        let lamp = fixture().default_item("fixture:lamp").unwrap();
        let stone = fixture().default_item("fixture:stone").unwrap();
        let mut hotbar = Hotbar::default();
        hotbar.0[0] = Some(lamp);
        hotbar.0[1] = Some(stone);
        let player = app
            .world_mut()
            .spawn((
                defaria_core::player::tests::local_player_at(Transform::default()),
                hotbar,
                ActiveSlot(0),
                Inventory::new(),
                GameMode::Creative,
            ))
            .id();
        app.update();
        app.update();
        assert_eq!(item_light(&mut app), Some(Vec3::new(15.0, 14.0, 12.0)));

        app.world_mut().entity_mut(player).insert(ActiveSlot(1));
        app.update();
        app.update();
        assert_eq!(item_light(&mut app), None, "stone gives no light");

        // In survival, only with one to hold.
        app.world_mut()
            .entity_mut(player)
            .insert((ActiveSlot(0), GameMode::Survival));
        app.update();
        app.update();
        assert_eq!(item_light(&mut app), None, "none in the inventory");
        app.world_mut()
            .get_mut::<Inventory>(player)
            .unwrap()
            .add(fixture(), ItemStack::new(lamp, 1));
        app.update();
        app.update();
        assert!(item_light(&mut app).is_some());
    }
}
