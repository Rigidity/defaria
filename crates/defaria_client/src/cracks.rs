//! Cracks drawn over damaged blocks, worse the nearer they are to
//! breaking.
//!
//! Every damaged block near the local player has an overlay entity of its
//! own ([`Cracks`]), and each damaged half of a voxel of two its own. Its
//! mesh is the block state's own faces (so it fits a slab as well as a full
//! block), pushed out a hair so it isn't hidden in them, minus faces a
//! neighbour covers, as the chunk mesh leaves them out. Its material is one
//! of the crack images, picked by the damage.
//!
//! The crack images are those the world's planet names (`cracks/` in a mod,
//! [`Content::cracks`]), loaded again when the content changes. They're
//! layer images (the base mod's are `images/cracks/stage_<n>.png`; see its
//! `SOURCES.md`): transparent where there's no crack, and multiplied into
//! the block under them where there is, so a gray level is how much of the
//! block's color is left. They load as linear values, so level 1 keeps 1/7
//! of the color and level 5 keeps 5/7.

use std::sync::LazyLock;

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageLoaderSettings, ImageSampler},
    light::{NotShadowCaster, NotShadowReceiver},
    mesh::{Indices, PrimitiveTopology},
    platform::collections::HashMap,
    prelude::*,
};

use crate::{session::GameState, voxel_material::image_from_memory};
use defaria_core::{
    block_edit::around,
    content::{Around, BlockState, Content, Direction},
    mining::{FULL_DAMAGE, MiningSystems},
    player::{Eyes, LocalPlayer},
    world::{ChunkCoord, Voxels},
};

/// How far the overlay sits out from the faces it covers, in blocks.
const LIFT: f32 = 0.002;

/// How many chunks away from the local player's damaged blocks show their
/// cracks: further off, they'd be too fine to see.
const CHUNKS: i32 = 3;

/// The most overlays at once. Past that, damaged blocks show none.
const MAX_OVERLAYS: usize = 512;

/// The crack stage, of `stages` (at least one), for `damage` (0 to 1): an
/// even share each, the last until the block breaks.
pub fn stage(damage: f32, stages: usize) -> usize {
    ((damage.max(0.0) * stages as f32) as usize).min(stages - 1)
}

pub struct CracksPlugin;

impl Plugin for CracksPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Cracks>()
            .init_resource::<CrackStages>()
            .add_systems(
                Update,
                (
                    load_cracks.run_if(resource_exists_and_changed::<Content>),
                    show_cracks,
                )
                    .chain()
                    .after(MiningSystems),
            );
    }
}

/// A material for each of the content's crack images, the least cracked
/// first.
#[derive(Resource, Debug, Default)]
pub struct CrackStages(pub Vec<Handle<StandardMaterial>>);

/// The cracks over one damaged block, or half of a voxel of two.
#[derive(Component, Reflect, Debug)]
#[reflect(Component)]
pub struct Cracks {
    pub pos: IVec3,
    /// Which of the voxel's parts it's over: 0 for a whole block.
    pub part: usize,
    /// The crack stage it shows.
    pub stage: usize,
    /// The state, the hidden sides and the blocks around it that its mesh
    /// was built for.
    #[reflect(ignore)]
    drawn: Option<Drawn>,
}

/// What an overlay's mesh depends on.
type Drawn = (BlockState, u8, Around);

/// Loads the content's crack images: through the asset
/// server (so they hot reload), or, for a mod a server sent, from the
/// bytes in memory ([`image_from_memory`]). One whose bytes aren't an
/// image shows no cracks at its stage.
fn load_cracks(
    content: Res<Content>,
    server: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut stages: ResMut<CrackStages>,
) {
    stages.0 = content
        .cracks
        .iter()
        .map(|path| {
            let image = match content.image_bytes(path) {
                Some(bytes) => {
                    let (sampler, usage) = (ImageSampler::nearest(), RenderAssetUsages::default());
                    let image = image_from_memory(path, bytes, false, sampler, usage);
                    images.add(image.unwrap_or_default())
                }
                None => server
                    .load_builder()
                    .with_settings(|settings: &mut ImageLoaderSettings| {
                        // The gray is a multiplier, not a color.
                        settings.is_srgb = false;
                        settings.sampler = ImageSampler::nearest();
                    })
                    .load(path.clone()),
            };
            materials.add(StandardMaterial {
                base_color_texture: Some(image),
                alpha_mode: AlphaMode::Multiply,
                unlit: true,
                // The block under it is fogged already.
                fog_enabled: false,
                ..default()
            })
        })
        .collect();
}

/// The chunks looked in, from the one the eyes are in, nearest first, so
/// the blocks drawn are the nearest ones if there are too many.
static NEARBY: LazyLock<Vec<IVec3>> = LazyLock::new(|| {
    let reach = CHUNKS * 2 + 1;
    let mut offsets: Vec<IVec3> = (0..reach.pow(3))
        .map(|i| IVec3::new(i % reach, i / reach % reach, i / reach / reach) - CHUNKS)
        .collect();
    offsets.sort_by_key(|offset| offset.length_squared());
    offsets
});

/// Every damaged block near `eyes`, by its position and which part of the
/// voxel it is: its state and its damage.
fn damaged(eyes: bevy::math::DVec3, voxels: &Voxels) -> HashMap<(IVec3, usize), (BlockState, u16)> {
    let center = ChunkCoord::split(eyes.floor().as_ivec3()).0.0;
    NEARBY
        .iter()
        .flat_map(|&offset| voxels.damaged_in(ChunkCoord(center + offset)))
        .take(MAX_OVERLAYS)
        .map(|(pos, part, state, damage)| ((pos, part), (state, damage)))
        .collect()
}

/// Keeps an overlay on every damaged block nearby, at its stage.
fn show_cracks(
    mut commands: Commands,
    content: Res<Content>,
    stages: Res<CrackStages>,
    players: Query<Eyes, With<LocalPlayer>>,
    voxels: Voxels,
    mut meshes: ResMut<Assets<Mesh>>,
    mut overlays: Query<(Entity, &mut Cracks, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    let mut damaged = (players.iter().next())
        .filter(|_| !stages.0.is_empty())
        .map(|eyes| damaged(eyes.transform().translation, &voxels))
        .unwrap_or_default();
    for (entity, mut cracks, mut material) in &mut overlays {
        let wanted = damaged.remove(&(cracks.pos, cracks.part));
        let Some((state, damage)) = wanted else {
            commands.entity(entity).despawn();
            continue;
        };
        let drawn = drawn(&content, &voxels, cracks.pos, state);
        if cracks.drawn != Some(drawn) {
            cracks.drawn = Some(drawn);
            // A block with every face covered shows nothing.
            match build(&content, &drawn) {
                Some(mesh) => commands.entity(entity).insert(Mesh3d(meshes.add(mesh))),
                None => commands.entity(entity).remove::<Mesh3d>(),
            };
        }
        let now = stage(share(damage), stages.0.len());
        if cracks.stage != now {
            cracks.stage = now;
        }
        if material.0 != stages.0[now] {
            material.0 = stages.0[now].clone();
        }
    }
    // Those damaged since.
    for ((pos, part), (state, damage)) in damaged {
        let drawn = drawn(&content, &voxels, pos, state);
        let stage = stage(share(damage), stages.0.len());
        let mut overlay = commands.spawn((
            Name::new("Cracks"),
            Cracks {
                pos,
                part,
                stage,
                drawn: Some(drawn),
            },
            MeshMaterial3d(stages.0[stage].clone()),
            crate::origin::Anchor(pos.as_dvec3()),
            Transform::from_translation(pos.as_vec3()),
            Visibility::default(),
            NotShadowCaster,
            NotShadowReceiver,
            DespawnOnExit(GameState::Playing),
        ));
        if let Some(mesh) = build(&content, &drawn) {
            overlay.insert(Mesh3d(meshes.add(mesh)));
        }
    }
}

/// `damage` from 0 to 1.
fn share(damage: u16) -> f32 {
    f32::from(damage) / f32::from(FULL_DAMAGE)
}

/// What the mesh over `state` at `pos` depends on now.
fn drawn(content: &Content, voxels: &Voxels, pos: IVec3, state: BlockState) -> Drawn {
    let hidden = Direction::ALL
        .into_iter()
        .filter(|&side| {
            let neighbour = voxels.get(pos + side.normal()).unwrap_or(BlockState::AIR);
            content.hides(state, neighbour, side)
        })
        .fold(0, |bits, side| bits | side.bit());
    (state, hidden, around(voxels, pos))
}

/// The mesh for what [`drawn`] says.
fn build(content: &Content, (state, hidden, around): &Drawn) -> Option<Mesh> {
    crack_mesh(content, *state, around, |side| hidden & side.bit() == 0)
}

/// The faces of `state` with the blocks `around` it (its own, and its
/// parts' drawn by the neighbours), in its block's coordinates, lifted off
/// them by [`LIFT`], keeping faces that can be hidden only on sides
/// `shown` allows, or `None` if that leaves no faces.
pub fn crack_mesh(
    content: &Content,
    state: BlockState,
    around: &Around,
    shown: impl Fn(Direction) -> bool,
) -> Option<Mesh> {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    let by_next = content.next_faces(state, around).map(|(_, face)| face);
    for face in content.state(state).faces.iter().chain(by_next) {
        if face.hidden_by(|side| !shown(side)) {
            continue;
        }
        let base = positions.len() as u32;
        for vertex in &face.vertices {
            positions.push((vertex.pos + face.normal * LIFT).to_array());
            normals.push(face.normal.to_array());
            uvs.push(vertex.uv.to_array());
        }
        indices.extend(face.indices().iter().map(|i| base + i));
    }
    if positions.is_empty() {
        return None;
    }
    let mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices));
    Some(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{
        content::{block, fixture},
        day::WorldTime,
        mending::{MendClock, PartDamage},
        testing::{ChunkMapPlugin, insert_chunk},
        world::Chunk,
    };

    #[test]
    fn stages_split_the_damage_evenly() {
        assert_eq!(stage(0.0, 10), 0);
        assert_eq!(stage(0.09, 10), 0);
        assert_eq!(stage(0.1, 10), 1);
        assert_eq!(stage(0.55, 10), 5);
        assert_eq!(stage(0.99, 10), 9);
        assert_eq!(stage(1.0, 10), 9);
        assert_eq!(stage(0.3, 4), 1);
        assert_eq!(stage(0.7, 1), 0);
    }

    /// Every stage has its image, and each has every crack the one before
    /// had (the cracks only spread).
    #[test]
    fn every_stage_has_an_image_and_the_cracks_only_spread() {
        // The base game's, and the test mods' copy of them.
        let base = Content::load(defaria_core::content::MODS_DIR).cracks;
        assert_eq!(base.len(), 10);
        let copies = fixture()
            .cracks
            .iter()
            .map(|path| path.replace("test-mods/fixture", "mods/defaria"));
        assert!(copies.eq(base.iter().cloned()));
        let cracks = base;
        let opaque = |stage: usize| {
            let path = defaria_core::content::assets_dir().join(&cracks[stage]);
            let image = Image::from_buffer(
                &std::fs::read(&path).unwrap(),
                bevy::image::ImageType::Extension("png"),
                default(),
                true,
                ImageSampler::Default,
                RenderAssetUsages::MAIN_WORLD,
            )
            .unwrap();
            let pixels = image.data.unwrap();
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3] > 0)
                .collect::<Vec<_>>()
        };
        let mut before = opaque(0);
        assert!(before.iter().any(|&p| p), "stage 0 has no crack");
        for stage in 1..cracks.len() {
            let now = opaque(stage);
            assert!(
                before.iter().zip(&now).all(|(&b, &n)| !b || n),
                "stage {stage} lost a crack"
            );
            assert!(now.iter().filter(|&&p| p).count() > before.iter().filter(|&&p| p).count());
            before = now;
        }
    }

    fn positions(mesh: &Mesh) -> Vec<Vec3> {
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()
            .iter()
            .map(|&p| Vec3::from(p))
            .collect()
    }

    /// The overlay fits the block's shape: a slab's is half as tall, just
    /// outside its faces.
    #[test]
    fn the_mesh_fits_the_shape_of_the_block() {
        let content = fixture();
        let full = positions(&crack_mesh(content, block("stone"), &Around::AIR, |_| true).unwrap());
        let slab =
            positions(&crack_mesh(content, block("slab(stone)"), &Around::AIR, |_| true).unwrap());
        assert_eq!(full.len(), 6 * 4);
        assert_eq!(slab.len(), 6 * 4);
        let top = |points: &[Vec3]| points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!((top(&full) - (1.0 + LIFT)).abs() < 1e-6);
        assert!((top(&slab) - (0.5 + LIFT)).abs() < 1e-6);
        // Outside the block on every side.
        for p in full {
            assert!(p.cmple(Vec3::splat(1.0 + LIFT) + 1e-6).all());
            assert!(p.cmpge(Vec3::splat(-LIFT) - 1e-6).all());
            assert!(p.min_element() < 0.0 || p.max_element() > 1.0);
        }
    }

    /// Sides a neighbour covers get no cracks; a slab's top, which nothing
    /// covers, always does.
    #[test]
    fn covered_sides_are_left_out() {
        let content = fixture();
        let only_up = |side| side == Direction::Up;
        assert_eq!(
            positions(&crack_mesh(content, block("stone"), &Around::AIR, only_up).unwrap()).len(),
            4
        );
        assert_eq!(
            positions(&crack_mesh(content, block("slab(stone)"), &Around::AIR, |_| false).unwrap())
                .len(),
            4
        );
    }

    /// The parts the neighbours draw crack too: a vine with a tall post
    /// east of it has its own quad and that part's two faces.
    #[test]
    fn parts_drawn_by_neighbours_crack() {
        let mut content = defaria_core::content::vines();
        content.cracks = fixture().cracks.clone();
        let vine = content.default_state("test:vine").unwrap();
        let post = content.default_state("test:post").unwrap();
        let tall = content
            .block_state("test:post", &[("tall", "yes")])
            .unwrap();
        let faces = |east: BlockState| {
            let around = Around::read(|side| match side {
                Direction::East => east,
                Direction::West => post,
                _ => BlockState::AIR,
            });
            positions(&crack_mesh(&content, vine, &around, |_| true).unwrap()).len() / 4
        };
        assert_eq!(faces(BlockState::AIR), 1);
        assert_eq!(faces(tall), 3);
    }

    const SLAB: IVec3 = IVec3::new(5, 1, 5);
    const STONE: IVec3 = IVec3::new(5, 0, 5);

    /// A chunk with a slab on a stone, a player by them, and the overlays;
    /// no rendering.
    fn app() -> App {
        app_with(fixture().clone())
    }

    fn app_with(content: Content) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .insert_resource(content)
            .add_plugins((ChunkMapPlugin, CracksPlugin));
        let mut chunk = Chunk::default();
        chunk.set_at(SLAB, block("slab(stone)"));
        chunk.set_at(STONE, block("stone"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        app.world_mut()
            .spawn(defaria_core::player::tests::local_player_at(
                Transform::from_xyz(2.5, 1.5, 5.5),
            ));
        app
    }

    fn set(app: &mut App, pos: IVec3, state: BlockState) {
        let mut chunks = app.world_mut().query::<&mut Chunk>();
        let mut chunk = chunks.single_mut(app.world_mut()).unwrap();
        chunk.set_at(pos, state);
    }

    /// Damages the parts of the block at `pos` by these shares, and runs a
    /// frame.
    fn damage(app: &mut App, pos: IVec3, shares: [f32; 2]) {
        let clock = MendClock::new(app.world().resource(), app.world().resource());
        let damage = shares.map(|share| PartDamage {
            share: (share * 65535.0) as u16,
            mends_from: clock.after_damage(),
        });
        let mut chunks = app.world_mut().query::<&mut Chunk>();
        let mut chunk = chunks.single_mut(app.world_mut()).unwrap();
        chunk.set_damage_at(pos, damage);
        app.update();
    }

    /// Every overlay: what it's over, its stage, its mesh's positions, and
    /// whether it's drawn where that is with its stage's material.
    fn overlays(app: &mut App) -> Vec<((IVec3, usize), usize, Vec<Vec3>, bool)> {
        let mut query = app.world_mut().query::<(
            &Cracks,
            &Transform,
            Option<&Mesh3d>,
            &MeshMaterial3d<StandardMaterial>,
        )>();
        let stages = &app.world().resource::<CrackStages>().0;
        let mut overlays: Vec<_> = query
            .iter(app.world())
            .map(|(cracks, transform, mesh, material)| {
                let points = mesh.map_or(Vec::new(), |mesh| {
                    positions(app.world().resource::<Assets<Mesh>>().get(&mesh.0).unwrap())
                });
                let drawn = transform.translation == cracks.pos.as_vec3()
                    && material.0 == stages[cracks.stage];
                ((cracks.pos, cracks.part), cracks.stage, points, drawn)
            })
            .collect();
        overlays.sort_by_key(|&((pos, part), ..)| (pos.to_array(), part));
        overlays
    }

    /// The only overlay's stage and mesh.
    fn overlay(app: &mut App) -> (usize, Vec<Vec3>) {
        let [(_, stage, points, true)] = &overlays(app)[..] else {
            panic!("{:?}", overlays(app));
        };
        (*stage, points.clone())
    }

    /// Content with no crack images shows no cracks; content with fewer
    /// stages splits the damage among them, and replacing the content
    /// brings its own.
    #[test]
    fn the_stages_are_the_contents_crack_images() {
        let mut content = fixture().clone();
        content.cracks.clear();
        let mut app = app_with(content.clone());
        damage(&mut app, SLAB, [0.5, 0.0]);
        assert!(overlays(&mut app).is_empty());

        content.cracks = fixture().cracks[..4].to_vec();
        app.insert_resource(content);
        app.update();
        app.update();
        assert_eq!(app.world().resource::<CrackStages>().0.len(), 4);
        assert_eq!(overlay(&mut app).0, 1);
    }

    /// Crack images held in memory (a mod a server sent) load from their
    /// bytes, as multipliers (not sRGB), sampled nearest.
    #[test]
    fn cracks_load_from_images_in_memory() {
        use bevy::{image::ImageSamplerDescriptor, render::render_resource::TextureFormat};
        use defaria_core::content::{TEST_MODS_DIR, assets_dir, load::read_mods};
        let (mut mods, errors) = read_mods(&assets_dir().join(TEST_MODS_DIR), TEST_MODS_DIR);
        assert!(errors.is_empty(), "{errors:?}");
        for files in &mut mods {
            let folder = files.folder.take().unwrap();
            for path in &files.images {
                let bytes = std::fs::read(folder.join(path)).unwrap();
                files.image_bytes.insert(path.clone(), bytes.into());
            }
        }
        let content = Content::from_mods(mods);
        assert!(content.image_bytes(&content.cracks[0]).is_some());
        let mut app = app_with(content);
        app.update();
        let stages = &app.world().resource::<CrackStages>().0;
        assert_eq!(stages.len(), 10);
        let materials = app.world().resource::<Assets<StandardMaterial>>();
        let image = materials
            .get(&stages[3])
            .unwrap()
            .base_color_texture
            .clone()
            .unwrap();
        assert!(image.path().is_none(), "not loaded from a file");
        let image = app.world().resource::<Assets<Image>>().get(&image).unwrap();
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(
            image.sampler,
            ImageSampler::Descriptor(ImageSamplerDescriptor::nearest())
        );
        assert_eq!(image.width(), 16);
    }

    /// The overlay follows the parts a block's neighbours draw: a tall
    /// post put east of a vine adds that part's faces, and taking it away
    /// takes them off.
    #[test]
    fn the_overlay_follows_the_neighbours() {
        let mut content = defaria_core::content::vines();
        content.cracks = fixture().cracks.clone();
        let vine = content.default_state("test:vine").unwrap();
        let post = content.default_state("test:post").unwrap();
        let tall = content
            .block_state("test:post", &[("tall", "yes")])
            .unwrap();
        let mut app = app_with(content);
        let pos = IVec3::new(2, 2, 2);
        set(&mut app, pos, vine);
        set(&mut app, pos - IVec3::X, post);
        damage(&mut app, pos, [0.5, 0.0]);
        assert_eq!(overlay(&mut app).1.len(), 4);
        set(&mut app, pos + IVec3::X, tall);
        app.update();
        assert_eq!(overlay(&mut app).1.len(), 3 * 4);
        set(&mut app, pos + IVec3::X, BlockState::AIR);
        app.update();
        assert_eq!(overlay(&mut app).1.len(), 4);
    }

    /// Every damaged block has cracks of its own, at its own stage, until
    /// it's mended or gone.
    #[test]
    fn every_damaged_block_shows_its_cracks() {
        let mut app = app();
        app.update();
        assert!(overlays(&mut app).is_empty());

        damage(&mut app, SLAB, [0.55, 0.0]);
        let (stage, points) = overlay(&mut app);
        assert_eq!(stage, 5);
        // The slab's faces but its bottom, which the stone under it covers.
        assert_eq!(points.len(), 5 * 4);
        assert!(points.iter().all(|p| p.y >= 0.0));

        // The stone under it: every face but its top, under the slab, and
        // its bottom, which is open.
        damage(&mut app, STONE, [0.01, 0.0]);
        damage(&mut app, SLAB, [0.95, 0.0]);
        let both = overlays(&mut app);
        assert_eq!(both.len(), 2);
        assert_eq!((both[0].0, both[0].1), ((STONE, 0), 0));
        assert_eq!(both[0].2.len(), 5 * 4);
        assert!(both[0].2.iter().all(|p| p.y <= 1.0));
        assert_eq!((both[1].0, both[1].1), ((SLAB, 0), 9));
        assert!(both.iter().all(|&(.., drawn)| drawn));

        damage(&mut app, SLAB, [0.0; 2]);
        assert_eq!(overlays(&mut app).len(), 1);
        damage(&mut app, STONE, [0.0; 2]);
        assert!(overlays(&mut app).is_empty());
    }

    /// The cracks draw back as the block mends, with nothing said by the
    /// server, and go once it's whole.
    #[test]
    fn cracks_fade_as_a_block_mends() {
        let mut app = app();
        damage(&mut app, SLAB, [0.95, 0.0]);
        let mut stages = vec![overlay(&mut app).0];
        for _ in 0..70 {
            app.world_mut().resource_mut::<WorldTime>().ticks += 20;
            app.update();
            stages.extend(overlays(&mut app).first().map(|cracks| cracks.1));
        }
        assert!(overlays(&mut app).is_empty());
        assert_eq!(stages[..10], [9; 10], "not for ten seconds");
        stages.dedup();
        assert_eq!(stages, [9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
    }

    /// Each half of a voxel of two cracks by its own damage.
    #[test]
    fn halves_crack_apart() {
        let content = fixture();
        let half = |half| {
            let id = "fixture:slab(fixture:stone)";
            content.block_state(id, &[("half", half)]).unwrap()
        };
        let both = content.combine(half("bottom"), half("top")).unwrap();
        let defaria_core::world::VoxelBlock::Halves(halves) = both else {
            panic!("not two halves");
        };
        let mut app = app();
        let pos = IVec3::new(8, 1, 5);
        let mut chunks = app.world_mut().query::<&mut Chunk>();
        let mut chunk = chunks.single_mut(app.world_mut()).unwrap();
        chunk.set_halves_at(pos, content.voxel_state(both).unwrap(), halves);
        damage(&mut app, pos, [0.0, 0.55]);
        let (stage, points) = overlay(&mut app);
        assert_eq!(stage, 5);
        assert!(points.iter().all(|p| p.y >= 0.5 - 2.0 * LIFT), "{points:?}");
        damage(&mut app, pos, [0.25, 0.55]);
        let both = overlays(&mut app);
        let shown: Vec<_> = both.iter().map(|&(at, stage, ..)| (at, stage)).collect();
        assert_eq!(shown, [((pos, 0), 2), ((pos, 1), 5)]);
    }

    /// Damaged blocks far from the player, too small to see the cracks in,
    /// show none.
    #[test]
    fn far_blocks_show_no_cracks() {
        let mut app = app();
        damage(&mut app, SLAB, [0.5, 0.0]);
        assert_eq!(overlays(&mut app).len(), 1);
        defaria_core::player::tests::put_local_eyes(
            &mut app,
            Transform::from_xyz(40.0 * 32.0, 1.5, 5.5),
        );
        app.update();
        assert!(overlays(&mut app).is_empty());
    }

    /// A block with every side covered has nothing to crack: its overlay
    /// has no mesh.
    #[test]
    fn a_fully_covered_block_shows_nothing() {
        let mut app = app();
        // A stone with stone on all six sides.
        let enclosed = IVec3::new(10, 10, 10);
        set(&mut app, enclosed, block("stone"));
        for side in Direction::ALL {
            set(&mut app, enclosed + side.normal(), block("stone"));
        }
        damage(&mut app, enclosed, [0.55, 0.0]);
        assert!(overlay(&mut app).1.is_empty());
    }

    /// Faces next to see-through blocks show, so they crack: a stone with
    /// leaves, glass, water and a tuft on its four sides, the slab on top
    /// and nothing under it has five faces to crack.
    #[test]
    fn faces_beside_see_through_blocks_crack() {
        let mut app = app();
        for (side, name) in [
            (IVec3::X, "leaves"),
            (IVec3::NEG_X, "glass"),
            (IVec3::Z, "water"),
            (IVec3::NEG_Z, "tuft"),
        ] {
            set(&mut app, STONE + side, block(name));
        }
        // The chunk ends below, so the bottom reads as air.
        damage(&mut app, STONE, [0.3, 0.0]);
        assert_eq!(overlay(&mut app).1.len(), 5 * 4);
    }

    /// The mesh is rebuilt when a neighbour changes: taking the slab off
    /// the stone uncovers its top.
    #[test]
    fn uncovering_a_side_adds_its_face() {
        let mut app = app();
        damage(&mut app, STONE, [0.3, 0.0]);
        assert_eq!(overlay(&mut app).1.len(), 5 * 4);
        set(&mut app, SLAB, BlockState::AIR);
        app.update();
        let points = overlay(&mut app).1;
        assert_eq!(points.len(), 6 * 4);
        let top = points
            .iter()
            .filter(|p| (p.y - (1.0 + LIFT)).abs() < 1e-6)
            .count();
        assert_eq!(top, 4);
    }
}
