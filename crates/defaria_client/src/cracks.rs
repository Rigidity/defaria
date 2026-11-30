//! Cracks drawn over the block being mined, worse as it nears breaking.
//!
//! One overlay entity follows [`Mining`]'s target. Its mesh is the target
//! state's own faces (so it fits a slab as well as a full block), pushed out
//! a hair so it isn't hidden in them, minus faces a neighbour covers, as the
//! chunk mesh leaves them out. Its material is one of the crack images,
//! picked by the mining progress.
//!
//! The crack images are the first mod's that names any (`cracks` in its
//! `mod.json5`, [`Content::cracks`]), loaded again when the content
//! changes. They're layer images (the base mod's are
//! `images/cracks/stage_<n>.png`; see its `SOURCES.md`): transparent where there's
//! no crack, and multiplied into the block under them where there is, so a
//! gray level is how much of the block's color is left. They load as linear
//! values, so level 1 keeps 1/7 of the color and level 5 keeps 5/7.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageLoaderSettings, ImageSampler},
    light::{NotShadowCaster, NotShadowReceiver},
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

use crate::voxel_material::image_from_memory;
use defaria_core::{
    block_edit::around,
    content::{Around, BlockState, Content, Direction},
    mining::{Mining, MiningSystems},
    world::Voxels,
};

/// How far the overlay sits out from the faces it covers, in blocks.
const LIFT: f32 = 0.002;

/// The crack stage, of `stages` (at least one), for mining `progress` (0
/// to 1): an even share of the time each, the last until the block
/// breaks.
pub fn stage(progress: f32, stages: usize) -> usize {
    ((progress.max(0.0) * stages as f32) as usize).min(stages - 1)
}

pub struct CracksPlugin;

impl Plugin for CracksPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Cracks>()
            .add_systems(Startup, spawn_cracks)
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

/// The crack overlay. `stage` is the crack stage it shows, or `None` while
/// it's hidden. `drawn` is the state, the hidden sides and the blocks
/// around it that its mesh was built for, and whether that left any faces
/// to draw. It has no mesh
/// until the first block with faces to crack.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
pub struct Cracks {
    pub stage: Option<usize>,
    #[reflect(ignore)]
    drawn: Option<(BlockState, u8, Around)>,
    #[reflect(ignore)]
    empty: bool,
    #[reflect(ignore)]
    pub stages: Vec<Handle<StandardMaterial>>,
}

fn spawn_cracks(mut commands: Commands) {
    commands.spawn((
        Name::new("Cracks"),
        MeshMaterial3d::<StandardMaterial>(Handle::default()),
        Cracks::default(),
        Transform::default(),
        Visibility::Hidden,
        NotShadowCaster,
        NotShadowReceiver,
    ));
}

/// A material for each of the content's crack images: through the asset
/// server (so they hot reload), or, for a mod a server sent, from the
/// bytes in memory ([`image_from_memory`]). One whose bytes aren't an
/// image shows no cracks at its stage.
fn load_cracks(
    content: Res<Content>,
    server: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut overlay: Single<&mut Cracks>,
) {
    let stages = content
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
    overlay.stages = stages;
    // Drawn again with the new images.
    overlay.stage = None;
}

/// Puts the overlay on the block being mined, at its stage, or hides it.
fn show_cracks(
    mut commands: Commands,
    content: Res<Content>,
    miners: Query<&Mining>,
    voxels: Voxels,
    mut meshes: ResMut<Assets<Mesh>>,
    overlay: Single<(
        Entity,
        &mut Cracks,
        &mut Transform,
        &mut Visibility,
        Option<&Mesh3d>,
        &mut MeshMaterial3d<StandardMaterial>,
    )>,
) {
    let (entity, mut cracks, mut transform, mut visibility, mesh, mut material) =
        overlay.into_inner();
    let Some((mining, (pos, state))) = miners
        .iter()
        .find_map(|mining| Some((mining, mining.target?)))
        .filter(|_| !cracks.stages.is_empty())
    else {
        hide(&mut cracks, &mut visibility);
        return;
    };
    let hidden = Direction::ALL
        .into_iter()
        .filter(|&side| {
            let neighbour = voxels.get(pos + side.normal()).unwrap_or(BlockState::AIR);
            content.hides(state, neighbour, side)
        })
        .fold(0, |bits, side| bits | side.bit());
    let around = around(&voxels, pos);
    if cracks.drawn != Some((state, hidden, around)) {
        cracks.drawn = Some((state, hidden, around));
        // A block with every face covered keeps its last mesh, hidden.
        let built = crack_mesh(&content, state, &around, |side| hidden & side.bit() == 0);
        cracks.empty = built.is_none();
        if let Some(built) = built {
            if let Some(mut mesh) = mesh.and_then(|mesh| meshes.get_mut(&mesh.0)) {
                *mesh = built;
            } else {
                commands.entity(entity).insert(Mesh3d(meshes.add(built)));
            }
        }
    }
    if cracks.empty {
        hide(&mut cracks, &mut visibility);
        return;
    }
    let now = stage(mining.progress, cracks.stages.len());
    cracks.stage = Some(now);
    let wanted = cracks.stages[now].clone();
    if material.0 != wanted {
        material.0 = wanted;
    }
    transform.translation = pos.as_vec3();
    visibility.set_if_neq(Visibility::Inherited);
}

/// Hides the overlay, which then shows no stage.
fn hide(cracks: &mut Mut<Cracks>, visibility: &mut Mut<Visibility>) {
    if cracks.stage.is_some() {
        cracks.stage = None;
    }
    visibility.set_if_neq(Visibility::Hidden);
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
        testing::{ChunkMapPlugin, insert_chunk},
        world::Chunk,
    };

    #[test]
    fn stages_split_the_progress_evenly() {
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

    /// A chunk with a slab on a stone, a camera with [`Mining`], and the
    /// overlay; no rendering.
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
            .add_plugins(ChunkMapPlugin)
            .add_systems(Startup, spawn_cracks)
            .add_systems(
                Update,
                (
                    load_cracks.run_if(resource_exists_and_changed::<Content>),
                    show_cracks,
                )
                    .chain(),
            );
        let mut chunk = Chunk::default();
        chunk.set(5, 1, 5, block("slab(stone)"));
        chunk.set(5, 0, 5, block("stone"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        app.world_mut().spawn(Mining::default());
        app
    }

    /// Content with no crack images shows no cracks; content with fewer
    /// stages splits the time among them, and replacing the content
    /// brings its own.
    #[test]
    fn the_stages_are_the_contents_crack_images() {
        let mut content = fixture().clone();
        content.cracks.clear();
        let mut app = app_with(content.clone());
        app.update();
        let slab = Some((IVec3::new(5, 1, 5), block("slab(stone)")));
        mine(&mut app, slab, 0.5);
        let (stage, _, visibility, _, _) = overlay(&mut app);
        assert_eq!((stage, visibility), (None, Visibility::Hidden));

        content.cracks = fixture().cracks[..4].to_vec();
        app.insert_resource(content);
        mine(&mut app, slab, 0.5);
        let (stage, _, visibility, _, shows) = overlay(&mut app);
        assert_eq!(
            (stage, visibility, shows),
            (Some(2), Visibility::Inherited, true)
        );
        let stages = app
            .world_mut()
            .query::<&Cracks>()
            .single(app.world())
            .unwrap()
            .stages
            .len();
        assert_eq!(stages, 4);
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
        let cracks = app
            .world_mut()
            .query::<&Cracks>()
            .single(app.world())
            .unwrap();
        assert_eq!(cracks.stages.len(), 10);
        let material = cracks.stages[3].clone();
        let materials = app.world().resource::<Assets<StandardMaterial>>();
        let image = materials
            .get(&material)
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

    fn mine(app: &mut App, target: Option<(IVec3, BlockState)>, progress: f32) {
        let mut miners = app.world_mut().query::<&mut Mining>();
        let mut mining = miners.single_mut(app.world_mut()).unwrap();
        mining.target = target;
        mining.progress = progress;
        app.update();
    }

    fn overlay(app: &mut App) -> (Option<usize>, Vec3, Visibility, Vec<Vec3>, bool) {
        let mut query = app.world_mut().query::<(
            &Cracks,
            &Transform,
            &Visibility,
            Option<&Mesh3d>,
            &MeshMaterial3d<StandardMaterial>,
        )>();
        let (cracks, transform, visibility, mesh, material) = query.single(app.world()).unwrap();
        let points = mesh.map_or(Vec::new(), |mesh| {
            positions(app.world().resource::<Assets<Mesh>>().get(&mesh.0).unwrap())
        });
        (
            cracks.stage,
            transform.translation,
            *visibility,
            points,
            cracks
                .stage
                .is_some_and(|stage| material.0 == cracks.stages[stage]),
        )
    }

    /// While a block is mined, the overlay follows the parts its
    /// neighbours draw: a tall post put east of a vine adds that part's
    /// faces, and taking it away takes them off.
    #[test]
    fn the_overlay_follows_the_neighbours() {
        let mut content = defaria_core::content::vines();
        content.cracks = fixture().cracks.clone();
        let vine = content.default_state("test:vine").unwrap();
        let post = content.default_state("test:post").unwrap();
        let tall = content
            .block_state("test:post", &[("tall", "yes")])
            .unwrap();
        let mut app = app();
        app.insert_resource(content);
        let pos = IVec3::new(2, 2, 2);
        let set = |app: &mut App, pos: IVec3, state| {
            let mut chunks = app.world_mut().query::<&mut Chunk>();
            let mut chunk = chunks.single_mut(app.world_mut()).unwrap();
            chunk.set(pos.x as usize, pos.y as usize, pos.z as usize, state);
        };
        set(&mut app, pos, vine);
        set(&mut app, pos - IVec3::X, post);
        mine(&mut app, Some((pos, vine)), 0.5);
        assert_eq!(overlay(&mut app).3.len(), 4);
        set(&mut app, pos + IVec3::X, tall);
        mine(&mut app, Some((pos, vine)), 0.6);
        assert_eq!(overlay(&mut app).3.len(), 3 * 4);
        set(&mut app, pos + IVec3::X, BlockState::AIR);
        mine(&mut app, Some((pos, vine)), 0.7);
        assert_eq!(overlay(&mut app).3.len(), 4);
    }

    #[test]
    fn the_overlay_follows_the_block_being_mined() {
        let mut app = app();
        mine(&mut app, None, 0.0);
        let (stage, _, visibility, points, _) = overlay(&mut app);
        assert_eq!((stage, visibility), (None, Visibility::Hidden));
        // No mesh until there's something to crack.
        assert!(points.is_empty());

        let slab = IVec3::new(5, 1, 5);
        mine(&mut app, Some((slab, block("slab(stone)"))), 0.55);
        let (stage, at, visibility, points, material) = overlay(&mut app);
        assert_eq!(
            (stage, at, visibility),
            (Some(5), slab.as_vec3(), Visibility::Inherited)
        );
        assert!(material);
        // The slab's faces but its bottom, which the stone under it covers.
        assert_eq!(points.len(), 5 * 4);
        assert!(points.iter().all(|p| p.y >= 0.0));

        mine(&mut app, Some((slab, block("slab(stone)"))), 0.95);
        assert_eq!(overlay(&mut app).0, Some(9));
        mine(&mut app, None, 0.0);
        let (stage, _, visibility, _, _) = overlay(&mut app);
        assert_eq!((stage, visibility), (None, Visibility::Hidden));

        // The stone under it: every face but its top, under the slab, and
        // its bottom, which is open.
        let stone = IVec3::new(5, 0, 5);
        mine(&mut app, Some((stone, block("stone"))), 0.0);
        let (stage, at, visibility, points, _) = overlay(&mut app);
        assert_eq!(
            (stage, at, visibility),
            (Some(0), stone.as_vec3(), Visibility::Inherited)
        );
        assert_eq!(points.len(), 5 * 4);
        assert!(points.iter().all(|p| p.y <= 1.0));
    }

    /// A block with every side covered has nothing to crack: the overlay
    /// hides rather than showing the last block's cracks.
    #[test]
    fn a_fully_covered_block_hides_the_overlay() {
        let mut app = app();
        let slab = IVec3::new(5, 1, 5);
        mine(&mut app, Some((slab, block("slab(stone)"))), 0.55);
        let (stage, _, visibility, points, _) = overlay(&mut app);
        assert_eq!((stage, visibility), (Some(5), Visibility::Inherited));
        assert!(!points.is_empty());

        // A stone with stone on all six sides.
        let enclosed = IVec3::new(10, 10, 10);
        let mut chunks = app.world_mut().query::<&mut Chunk>();
        let mut chunk = chunks.single_mut(app.world_mut()).unwrap();
        chunk.set_at(enclosed, block("stone"));
        for side in Direction::ALL {
            chunk.set_at(enclosed + side.normal(), block("stone"));
        }
        mine(&mut app, Some((enclosed, block("stone"))), 0.55);
        let (stage, _, visibility, _, _) = overlay(&mut app);
        assert_eq!((stage, visibility), (None, Visibility::Hidden));
    }

    /// Faces next to see-through blocks show, so they crack: a stone with
    /// leaves, glass, water and a tuft on its four sides, the slab on top
    /// and nothing under it has five faces to crack.
    #[test]
    fn faces_beside_see_through_blocks_crack() {
        let mut app = app();
        let stone = IVec3::new(5, 0, 5);
        let mut chunks = app.world_mut().query::<&mut Chunk>();
        let mut chunk = chunks.single_mut(app.world_mut()).unwrap();
        for (side, name) in [
            (IVec3::X, "leaves"),
            (IVec3::NEG_X, "glass"),
            (IVec3::Z, "water"),
            (IVec3::NEG_Z, "tuft"),
        ] {
            chunk.set_at(stone + side, block(name));
        }
        // The chunk ends below, so the bottom reads as air.
        mine(&mut app, Some((stone, block("stone"))), 0.3);
        assert_eq!(overlay(&mut app).3.len(), 5 * 4);
    }

    /// The mesh is rebuilt when a neighbour changes under the same target:
    /// taking the slab off the stone uncovers its top.
    #[test]
    fn uncovering_a_side_adds_its_face() {
        let mut app = app();
        let stone = IVec3::new(5, 0, 5);
        mine(&mut app, Some((stone, block("stone"))), 0.3);
        assert_eq!(overlay(&mut app).3.len(), 5 * 4);

        let mut chunks = app.world_mut().query::<&mut Chunk>();
        chunks
            .single_mut(app.world_mut())
            .unwrap()
            .set(5, 1, 5, BlockState::AIR);
        mine(&mut app, Some((stone, block("stone"))), 0.3);
        let points = overlay(&mut app).3;
        assert_eq!(points.len(), 6 * 4);
        let top = points
            .iter()
            .filter(|p| (p.y - (1.0 + LIFT)).abs() < 1e-6)
            .count();
        assert_eq!(top, 4);
    }
}
