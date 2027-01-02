//! Our own material and shader for chunk meshes, replacing Bevy's PBR
//! `StandardMaterial`.
//!
//! Bevy's lights don't touch it. The shader lights the block texture's pixels
//! with the light baked into the mesh (sky and block light, and ambient
//! occlusion; see `meshing` and `light`) and with the sky's colour and the
//! dynamic lights in [`Lighting`]. That's a buffer of its own, as is all
//! that changes as the game's played: changing a material has Bevy prepare
//! every mesh drawn with it again, thousands of them. The shader is
//! `assets/shaders/voxel.wesl` and hot reloads in dev builds. Its vertex
//! stage is our own too, since chunk meshes carry their light in custom
//! vertex attributes.
//!
//! The material doesn't sample the layer PNGs directly. Once every image
//! the mods' textures use has loaded, and again whenever one hot reloads,
//! [`block_texture::build`] colorizes and stacks them into a mipmapped array
//! texture, one layer per [`Content`] texture, and the material samples
//! that.
//!
//! Chunk meshes' vertices are packed and name their faces in the model
//! face table ([`ModelFaces`]), which the material hands the shader as a
//! storage buffer, uploaded again whenever the table is built again (other
//! content).

use bevy::{
    asset::{AssetLoadFailedEvent, RenderAssetUsages},
    image::{CompressedImageFormats, ImageLoaderSettings, ImageSampler, ImageType},
    mesh::{MeshVertexAttribute, MeshVertexBufferLayoutRef},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    platform::collections::{HashMap, HashSet},
    prelude::*,
    render::{
        render_resource::{
            AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
            encase::StorageBuffer,
        },
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};

use crate::{
    block_texture,
    meshing::{ATTRIBUTE_FLOW, ATTRIBUTE_PACKED, ModelFaces},
};
use defaria_core::content::{BakedFace, Content};

/// The most dynamic lights drawn at once: the ones nearest the camera.
/// Must match `MAX_DYNAMIC_LIGHTS` in the shader.
pub const MAX_DYNAMIC_LIGHTS: usize = 16;

/// The chunk shader, relative to `assets/`.
pub const SHADER_PATH: &str = "shaders/voxel.wesl";

pub struct VoxelMaterialPlugin;

impl Plugin for VoxelMaterialPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MaterialPlugin::<VoxelMaterial>::default())
            .init_resource::<BlockMaterial>()
            .init_resource::<BlockTiles>()
            .add_systems(
                Update,
                (
                    build_block_texture,
                    // The table built this frame, before chunks drawn with it.
                    upload_model_faces.after(crate::meshing::RemeshChunks),
                ),
            );
    }
}

/// The block texture's tiles as last built, kept on the CPU for whatever
/// else draws with them (item icons): tile `i` is [`Content`] texture `i`,
/// [`block_texture::TILE_SIZE`]-square sRGB RGBA8 pixels. Empty until the
/// layers have loaded, and replaced on every rebuild, so `is_changed` means
/// the tiles changed.
#[derive(Resource, Debug, Clone, Default)]
pub struct BlockTiles(pub Vec<Vec<u8>>);

/// The average colour of `tiles` on `faces`. None before they've loaded, or
/// with no faces.
pub fn mean_color<'a>(
    tiles: &[Vec<u8>],
    faces: impl Iterator<Item = &'a BakedFace>,
) -> Option<LinearRgba> {
    let mut sum = Vec4::ZERO;
    for tile in faces.filter_map(|face| tiles.get(face.layer as usize)) {
        for &[r, g, b, a] in tile.as_chunks::<4>().0 {
            let color = Color::srgb_u8(r, g, b).to_linear().to_vec3();
            sum += color.extend(1.0) * (f32::from(a) / 255.0);
        }
    }
    (sum.w > 0.0).then(|| LinearRgba::from_vec3(sum.truncate() / sum.w))
}

/// The chunk material: samples the block texture (an array with one layer
/// per [`Content`] texture) and lights it. Bindings must match
/// `assets/shaders/voxel.wesl`.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
#[bind_group_data(VoxelMaterialKey)]
pub struct VoxelMaterial {
    #[texture(0, dimension = "2d_array")]
    #[sampler(1)]
    pub blocks: Handle<Image>,
    /// The [`Lighting`], as [`BlockMaterial::lighting`].
    #[storage(2, read_only, visibility(fragment))]
    pub lighting: Handle<ShaderBuffer>,
    /// Each texture's frames and how it moves
    /// ([`block_texture::Animations::words`]).
    #[storage(3, read_only, visibility(fragment))]
    pub animations: Handle<ShaderBuffer>,
    /// The model face table ([`ModelFaces::words`]).
    #[storage(4, read_only, visibility(vertex))]
    pub faces: Handle<ShaderBuffer>,
    /// Where each of `lighting`'s dynamic lights reaches, in order: a box
    /// of detours each (`dynamic_light::Reach`, see `dynamic_light`).
    #[storage(5, read_only, visibility(fragment))]
    pub reach: Handle<ShaderBuffer>,
    /// Opaque, cut out (alpha to coverage, with holes where the texture is
    /// transparent) or blended.
    pub alpha_mode: AlphaMode,
    /// Drawn by meshes fading in or out over other land (`far::fade`):
    /// the shader dithers them by their tag (its `FADING`), which costs
    /// a `discard` other meshes shouldn't pay for.
    pub fading: bool,
}

/// What a [`VoxelMaterial`]'s pipeline differs by beyond its alpha mode.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct VoxelMaterialKey {
    fading: bool,
}

impl From<&VoxelMaterial> for VoxelMaterialKey {
    fn from(material: &VoxelMaterial) -> Self {
        Self {
            fading: material.fading,
        }
    }
}

/// The light that isn't baked into chunk meshes. Kept up to date by
/// `dynamic_light`.
#[derive(ShaderType, Debug, Clone, PartialEq)]
pub struct Lighting {
    /// Sky light's linear colour at full strength; `w` is how far out the
    /// loaded land reaches, in blocks, past which distant land's water
    /// turns opaque (0: it never does).
    pub sky: Vec4,
    /// How many of `dynamic` are in use.
    pub dynamic_count: u32,
    pub dynamic: [GpuDynamicLight; MAX_DYNAMIC_LIGHTS],
    /// Linear tints and signed peaks (negative for extended lights), grouped by light position.
    #[shader(size(runtime))]
    pub sources: Vec<Vec4>,
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            sky: Vec4::ONE,
            dynamic_count: 0,
            dynamic: [GpuDynamicLight::default(); MAX_DYNAMIC_LIGHTS],
            sources: Vec::new(),
        }
    }
}

impl Lighting {
    /// The buffer the shader reads it from.
    pub fn buffer(&self) -> ShaderBuffer {
        let mut bytes = StorageBuffer::new(Vec::<u8>::new());
        bytes.write(self).expect("a buffer grows to fit");
        ShaderBuffer::new(bytes.into_inner(), RenderAssetUsages::RENDER_WORLD)
    }
}

/// A dynamic light as the shader sees it.
#[derive(ShaderType, Debug, Clone, Copy, PartialEq, Default)]
pub struct GpuDynamicLight {
    /// World position and the longest reach at this position.
    pub position: Vec4,
    /// The voxel at the corner of its box in the material's `reach`, the
    /// box after the one before it. `w` counts its sources.
    pub origin: IVec4,
}

impl Material for VoxelMaterial {
    fn alpha_mode(&self) -> AlphaMode {
        self.alpha_mode
    }

    fn vertex_shader() -> ShaderRef {
        SHADER_PATH.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER_PATH.into()
    }

    /// Bevy's lights don't reach this material, so there's nothing to cast
    /// shadows onto.
    fn enable_shadows() -> bool {
        false
    }

    /// The prepass would use Bevy's vertex shader, which doesn't know our
    /// vertex layout, and nothing needs one.
    fn enable_prepass() -> bool {
        false
    }

    /// Feeds the shader our vertex attributes, at the locations it reads
    /// them from.
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if key.bind_group_data.fading
            && let Some(fragment) = descriptor.fragment.as_mut()
        {
            fragment.shader_defs.push("FADING".into());
        }
        let inputs: Vec<_> = VERTEX_INPUTS
            .iter()
            .enumerate()
            .map(|(location, (attribute, _))| attribute.at_shader_location(location as u32))
            .collect();
        descriptor.vertex.buffers = vec![layout.0.get_layout(&inputs)?];
        Ok(())
    }
}

/// The shader's vertex inputs, at locations 0, 1, 2, ... in this order:
/// each mesh attribute and how the shader declares it.
const VERTEX_INPUTS: [(MeshVertexAttribute, &str); 2] = [
    (ATTRIBUTE_PACKED, "packed: vec4<u32>"),
    (ATTRIBUTE_FLOW, "flow: vec2<f32>"),
];

/// The materials chunk meshes are drawn with, one per
/// [`Render`](defaria_core::content::Render), each with a copy for meshes
/// fading (see [`VoxelMaterial::fading`]), and the images behind them.
/// They differ only in how they blend: whatever changes one's texture
/// changes all six (see [`BlockMaterial::all`]), and they share the
/// buffers they're lit from.
#[derive(Resource, Debug, Clone)]
pub struct BlockMaterial {
    pub material: Handle<VoxelMaterial>,
    pub cutout: Handle<VoxelMaterial>,
    pub translucent: Handle<VoxelMaterial>,
    /// The fading copies of `material`, `cutout` and `translucent`.
    pub fading: [Handle<VoxelMaterial>; 3],
    /// The [`Lighting`] they all have, and where its lights reach (see
    /// [`VoxelMaterial::reach`]). To change either, put another buffer in
    /// its place: the materials, and so the meshes, are left as they are.
    pub lighting: Handle<ShaderBuffer>,
    pub reach: Handle<ShaderBuffer>,
    /// The grayscale layer images as loaded, by asset path. The material's
    /// texture is built from them.
    pub layers: HashMap<String, Handle<Image>>,
}

/// Loads every layer image the content's textures use: through the asset
/// server (so they hot reload), or, for a mod a server sent, from the
/// bytes in memory, once their header says they're no bigger than a
/// layer may be (`check_png`). One whose bytes aren't such an image is
/// left out, so its textures show the placeholder.
fn load_layers(world: &mut World) -> HashMap<String, Handle<Image>> {
    let content = world.resource::<Content>();
    let mut on_disk = Vec::new();
    let mut in_memory = Vec::new();
    for path in content.image_paths() {
        match content.image_bytes(&path) {
            Some(bytes) => in_memory.push((path, bytes.clone())),
            None => on_disk.push(path),
        }
    }
    let server = world.resource::<AssetServer>();
    let mut layers: HashMap<String, Handle<Image>> = on_disk
        .into_iter()
        .map(|path| {
            // The GPU only needs the built texture, so keep the layers
            // on the CPU. Hot reloads reapply these settings.
            let handle = server
                .load_builder()
                .with_settings(|settings: &mut ImageLoaderSettings| {
                    settings.asset_usage = RenderAssetUsages::MAIN_WORLD;
                })
                .load(path.clone());
            (path, handle)
        })
        .collect();
    let mut images = world.resource_mut::<Assets<Image>>();
    for (path, bytes) in in_memory {
        // As the asset server's loader would (its default settings), kept
        // on the CPU: the GPU only needs the built texture.
        let usage = RenderAssetUsages::MAIN_WORLD;
        let image = image_from_memory(&path, &bytes, true, ImageSampler::Default, usage);
        if let Some(image) = image {
            layers.insert(path, images.add(image));
        }
    }
    layers
}

/// The image at `path` of a mod held in memory (one a server sent),
/// decoded from its `bytes` with these settings, once its header says
/// it's no bigger than a mod's image may be; or `None`, reported, if it
/// isn't such an image. For images on disk, load them through the asset
/// server instead, so they hot reload.
pub fn image_from_memory(
    path: &str,
    bytes: &[u8],
    is_srgb: bool,
    sampler: ImageSampler,
    usage: RenderAssetUsages,
) -> Option<Image> {
    // The header first: a mod a server sent is untrusted, and a small file
    // can claim a huge image, which decoding would allocate.
    if let Err(error) = defaria_core::content::load::check_png(bytes) {
        error!("{path}: {error}; leaving it out");
        return None;
    }
    Image::from_buffer(
        bytes,
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        is_srgb,
        sampler,
        usage,
    )
    .inspect_err(|error| error!("{path} isn't an image ({error}); leaving it out"))
    .ok()
}

/// Loads the layer images of the [`Content`] now in `world` (which
/// replaced the one before: a server's mods, or single player's again),
/// so the block texture is built again from them. The materials stay the
/// same.
pub fn reload_layers(world: &mut World) {
    if !world.contains_resource::<BlockMaterial>() {
        return;
    }
    let layers = load_layers(world);
    world.resource_mut::<BlockMaterial>().layers = layers;
}

impl FromWorld for BlockMaterial {
    fn from_world(world: &mut World) -> Self {
        let layers = load_layers(world);
        // A handle with no image behind it yet: chunks don't draw until the
        // layers have loaded and the real texture replaces it.
        let blocks = world.resource::<Assets<Image>>().reserve_handle();
        let animations = world.resource::<Assets<ShaderBuffer>>().reserve_handle();
        // Until the table's first built.
        let faces = world.resource::<Assets<ShaderBuffer>>().reserve_handle();
        let mut buffers = world.resource_mut::<Assets<ShaderBuffer>>();
        let lighting = buffers.add(Lighting::default().buffer());
        // No lights yet: a word, as a binding can't be empty.
        let reach = buffers.add(ShaderBuffer::new(
            vec![0u32],
            RenderAssetUsages::RENDER_WORLD,
        ));
        let mut materials = world.resource_mut::<Assets<VoxelMaterial>>();
        let mut add = |alpha_mode, fading| {
            materials.add(VoxelMaterial {
                blocks: blocks.clone(),
                lighting: lighting.clone(),
                animations: animations.clone(),
                faces: faces.clone(),
                reach: reach.clone(),
                alpha_mode,
                fading,
            })
        };
        let modes = [
            AlphaMode::Opaque,
            AlphaMode::AlphaToCoverage,
            AlphaMode::Blend,
        ];
        Self {
            material: add(modes[0], false),
            cutout: add(modes[1], false),
            translucent: add(modes[2], false),
            fading: modes.map(|mode| add(mode, true)),
            lighting,
            reach,
            layers,
        }
    }
}

impl BlockMaterial {
    /// Every material: opaque, cut-out and translucent, then their fading
    /// copies.
    pub fn all(&self) -> [&Handle<VoxelMaterial>; 6] {
        let [a, b, c] = &self.fading;
        [&self.material, &self.cutout, &self.translucent, a, b, c]
    }

    /// The fading copy of `material`, or the material a fading copy is
    /// of: the other of the pair; None if it isn't one of them.
    pub fn swapped(
        &self,
        material: &Handle<VoxelMaterial>,
        fading: bool,
    ) -> Option<Handle<VoxelMaterial>> {
        let plain = [&self.material, &self.cutout, &self.translucent];
        match fading {
            true => (plain.iter().position(|m| *m == material)).map(|i| self.fading[i].clone()),
            false => (self.fading.iter().position(|m| m == material)).map(|i| plain[i].clone()),
        }
    }

    /// Materials with nothing behind them, for tests that don't draw.
    #[cfg(test)]
    pub fn unloaded(material: Handle<VoxelMaterial>) -> Self {
        Self {
            material,
            cutout: Handle::default(),
            translucent: Handle::default(),
            fading: default(),
            lighting: default(),
            reach: default(),
            layers: default(),
        }
    }
}

/// Rebuilds the block texture once every layer image has loaded, and again
/// whenever one changes, or the layers do (other content: see
/// [`reload_layers`]).
///
/// Reacts to `Added` (first load) and `Modified` (hot reload, or a change
/// through `get_mut`). Not `LoadedWithDependencies`: a hot reload sends it
/// as well as `Modified`, often a frame apart, which would build twice.
/// Images have no dependencies, so `Added` already means loaded.
///
/// An image that fails to load counts as arrived, and its textures show the
/// placeholder tile, so the rest of the world still draws. That includes a
/// hot reload that fails: Bevy keeps the old image in `Assets`, but it's
/// treated as missing until a reload succeeds.
///
/// The first build waits until an event has arrived for every layer, not
/// just until every image is present: an image lands in `Assets` a frame
/// before its event can be read, so building on presence alone would build
/// once early and again when the last event arrives.
///
/// The animation table is rebuilt with it, since how many frames an image
/// holds can change in a reload too.
///
/// Each rebuild is a new image asset, not an overwrite of the old one: when
/// an image's size and format don't change, Bevy updates the existing GPU
/// texture by copying in mip 0 only, which would leave stale mips and read
/// our layer-major data in the wrong order. A new asset is uploaded whole.
fn build_block_texture(
    mut events: MessageReader<AssetEvent<Image>>,
    mut failures: MessageReader<AssetLoadFailedEvent<Image>>,
    block: Res<BlockMaterial>,
    content: Res<Content>,
    // Layers an `Added`, `Modified` or failure event has arrived for.
    mut seen: Local<HashSet<AssetId<Image>>>,
    // Layers whose latest load failed.
    mut failed: Local<HashSet<AssetId<Image>>>,
    mut images: ResMut<Assets<Image>>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VoxelMaterial>>,
    mut tiles: ResMut<BlockTiles>,
) {
    // New layers: those already loaded have been seen, and the rest will
    // be.
    let mut changed = block.is_changed();
    // Read every event, not just up to the first match: unread events stay
    // queued and would trigger another build next frame.
    for event in events.read() {
        if let AssetEvent::Added { id } | AssetEvent::Modified { id } = event
            && block.layers.values().any(|layer| layer.id() == *id)
        {
            seen.insert(*id);
            failed.remove(id);
            changed = true;
        }
    }
    for failure in failures.read() {
        if block.layers.values().any(|layer| layer.id() == failure.id) {
            seen.insert(failure.id);
            failed.insert(failure.id);
            changed = true;
        }
    }
    // Until the last layer arrives; its own event brings us back.
    let ready = block
        .layers
        .values()
        .all(|layer| seen.contains(&layer.id()));
    if !changed || !ready {
        return;
    }
    let built = block_texture::build(&content.textures, |path| {
        let layer = block.layers.get(path)?;
        if failed.contains(&layer.id()) {
            return None;
        }
        images.get(layer)
    });
    for error in built.errors {
        error!("can't build texture {error}; showing a placeholder");
    }
    let texture = images.add(built.image);
    let table = buffers.add(ShaderBuffer::new(
        built.animations.words(),
        RenderAssetUsages::RENDER_WORLD,
    ));
    tiles.0 = built.tiles;
    // Assigning through `get_mut` marks each material modified, so its
    // bind group is rebuilt with the new texture. The old texture is
    // dropped.
    for handle in block.all() {
        if let Some(mut material) = materials.get_mut(handle) {
            material.blocks = texture.clone();
            material.animations = table.clone();
        }
    }
}

/// Hands every material the model face table, each time it's built
/// (once there's any content, and whenever it changes). A new buffer
/// each time, so it's uploaded whole and the bind groups pick it up.
fn upload_model_faces(
    faces: Res<ModelFaces>,
    block: Res<BlockMaterial>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
    mut materials: ResMut<Assets<VoxelMaterial>>,
) {
    if !faces.is_changed() || faces.words.is_empty() {
        return;
    }
    let table = buffers.add(ShaderBuffer::new(
        faces.words.to_vec(),
        RenderAssetUsages::RENDER_WORLD,
    ));
    for handle in block.all() {
        if let Some(mut material) = materials.get_mut(handle) {
            material.faces = table.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_texture::{
        TILE_SIZE,
        layer::test_images::{flat_gray, strip},
        mip_levels,
    };
    use bevy::color::ColorToPacked;
    use defaria_core::content::{fixture, fixture_texture};

    /// The shader declares the bindings the material provides, at the same
    /// indices, and the fragment entry point Bevy looks for.
    #[test]
    fn shader_matches_material_bindings() {
        let shader =
            std::fs::read_to_string(defaria_core::content::assets_dir().join(SHADER_PATH)).unwrap();
        assert!(shader.contains("@binding(0) var blocks: texture_2d_array<f32>"));
        assert!(shader.contains("@binding(1) var blocks_sampler: sampler"));
        assert!(shader.contains("@binding(2) var<storage, read> lighting: Lighting"));
        assert!(shader.contains("@binding(3) var<storage, read> animations: array<Animation>"));
        assert!(shader.contains("@binding(4) var<storage, read> faces: array<ModelFace>"));
        assert!(shader.contains("@binding(5) var<storage, read> reach: array<u32>"));
        // The packed vertex's fields, where the mesher puts them.
        use crate::meshing::{model_faces, packed};
        let constants = packed::FIELDS
            .iter()
            .chain(&[
                ("AIR_SIDES", packed::AIR_SIDES),
                ("AIR_ABOVE", packed::AIR_ABOVE),
            ])
            .map(|(name, field)| {
                format!(
                    "const {name}: vec3<u32> = vec3<u32>({}u, {}u, {}u);",
                    field.word, field.offset, field.bits
                )
            });
        for constant in constants {
            assert!(
                shader.contains(&constant),
                "the shader doesn't declare {constant}"
            );
        }
        assert!(shader.contains(&format!(
            "side < {}u;",
            defaria_core::world::fluid_fall::SIDES.len() + 1
        )));
        let mut offsets = shader.split_once("const SIDES =").unwrap().1;
        for side in defaria_core::world::fluid_fall::SIDES
            .into_iter()
            .chain([IVec3::Y])
        {
            let at = format!("vec3<i32>({}, {}, {})", side.x, side.y, side.z);
            offsets = offsets.split_once(&at).expect("same side order").1;
        }
        // The fluid's height, in steps of a block.
        assert!(shader.contains(&format!(
            "const HEIGHT_STEPS: f32 = {}.0;",
            packed::HEIGHT_STEPS
        )));
        // And where a fall's corner is, as `packed::place_of`.
        use defaria_core::world::fluid_fall::{ACROSS_STEPS, UP_STEPS};
        for line in [
            format!("const ACROSS: u32 = {}u;", ACROSS_STEPS + 1),
            format!("const UP_STEPS: f32 = {UP_STEPS}.0;"),
            "let height = field(words, HEIGHT);".into(),
            "if height > u32(HEIGHT_STEPS) {".into(),
            "local = fall_corner(height - u32(HEIGHT_STEPS) - 1u);".into(),
            "let across = vec2<f32>(vec2<u32>(steps % ACROSS, (steps / ACROSS) % ACROSS)) / f32(ACROSS - 1u);".into(),
            "return vec3<f32>(across.x, f32(steps / (ACROSS * ACROSS)) / UP_STEPS, across.y);".into(),
        ] {
            assert!(shader.contains(&line), "the shader doesn't say {line}");
        }
        // The model face table's entries, as `ModelFace::words` writes
        // them: four corners' position and u, their v, the normal and
        // the layer.
        let start = shader.find("struct ModelFace {").unwrap();
        let body = &shader[start..start + shader[start..].find("};").unwrap()];
        let fields: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|l| l.ends_with(','))
            .collect();
        assert_eq!(
            fields,
            [
                "corners: array<vec4<f32>, 4>,",
                "v: vec4<f32>,",
                "normal: vec3<f32>,",
                "texture: u32,",
            ]
        );
        assert_eq!(model_faces::FACE_WORDS, 4 * 4 + 4 + 3 + 1);
        // What the shader works out as the mesh tests' decoder does
        // (`meshing::build::decoded`): the bilinear blend as
        // `packed::untwist`, corners as `packed::corner_position`, a
        // fluid's texture coordinates as `scroll::uv_at` (at a chunk's
        // scale, 1: distant land's are bigger), a back's normal, and light
        // and its twist in the same levels.
        for line in [
            "return interpolated - min(corner.x, corner.y) * (1.0 - max(corner.x, corner.y)) * twist;",
            "return vec2<f32>(select(0.0, 1.0, corner == 1u || corner == 2u), select(0.0, 1.0, corner >= 2u));",
            "return vec3<f32>(-round(normal.z), 0.0, round(normal.x));",
            "return position.xz;",
            "return vec2<f32>(dot(position, across(normal)), -position.y);",
            "local.y = local.y * f32(height) / HEIGHT_STEPS;",
            "let position = voxel + local;",
            // A block's signed heights over opaque fluid and the air
            // where the shader samples dynamic lights.
            "let openings = field(words, AIR_SIDES) | (field(words, AIR_ABOVE) << 4u);",
            "let sides = select(openings, 0u, wrapped);",
            "flags | (pieces << PIECES_SHIFT) | (sides << SIDES_SHIFT)",
            "dynamic_light(in.world_position, normal, in.lit_voxel, in.face.y >> SIDES_SHIFT)",
            "around = detour_at(base, size, light.origin.xyz, voxel);",
            "if (sides & (1u << side)) != 0u {",
            "around = min(around, detour_at(base, size, light.origin.xyz, voxel + SIDES[side]));",
            "out.flow = vec3<f32>(vertex.flow, local.x + local.z - 1.0);",
            "let gap = select(in.flow.x, in.flow.y, in.flow.z > 0.0);",
            "let width = fwidth(gap);",
            "let bias = FLUID_DEPTH_GAP + FLUID_DEPTH_BIAS / in.position.w;",
            "let cutoff = select(0.0, width + bias, below && normal.y == 0.0 && width > 0.0);",
            "let submerged = (in.face.y & WRAPS) == 0u && gap < cutoff;",
            // Keep the shader's correction in step with the curve
            // exercised by lighting.rs even on CI without a GPU.
            "let peak = max(block.x, max(block.y, block.z));",
            "let y = dot(block, vec3<f32>(0.2126, 0.7152, 0.0722));",
            "let gain = max(0.75 * peak - y, 0.0) / max(peak + 2.0 * y, 3.0 * AMBIENT);",
            "let lift = (peak + 2.0 * block) * gain;",
            "let lit = block + lift * (1.0 - sky);",
            "return max(max(sky, lit), vec3<f32>(AMBIENT));",
            "let block = max(brightness(baked.yzw), dynamic_light(",
            "let light = select(surface_light(sky, block), vec3<f32>(AMBIENT), submerged);",
            // Backs and fluids a hair farther than they are, so what's in
            // the same plane wins. (Reversed depth: smaller is farther.)
            "const BACK_DEPTH_BIAS: f32 = 2e-5;",
            "const FLUID_DEPTH_BIAS: f32 = 1e-4;",
            "const FLUID_DEPTH_GAP: f32 = 2e-3;",
            "let fluid = FLUID_DEPTH_BIAS + FLUID_DEPTH_GAP / max(out.position.w, 0.1);",
            "let bias = select(0.0, BACK_DEPTH_BIAS, back) + select(0.0, fluid, wrapped);",
            "out.position.z = out.position.z * (1.0 - bias);",
            "out.world_normal = mesh_normal_local_to_world(select(normal, -normal, back), vertex.instance_index);",
            "out.uv = select(vec2<f32>(model.w, faces[face].v[corner]), uv_at(normal, position * scale), wrapped);",
            "out.light = unpack4x8unorm(field(words, LIGHT)) * MAX_LIGHT;",
            ") / 255.0 * MAX_LIGHT;",
            "let model = faces[face].corners[corner];",
        ] {
            assert!(shader.contains(line), "the shader doesn't say {line}");
        }
        // The animation table's entries, word by word as `words` writes
        // them: the struct's fields in order, each 32 bits.
        let start = shader.find("struct Animation {").unwrap();
        let body = &shader[start..start + shader[start..].find("};").unwrap()];
        let fields: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|l| l.ends_with(','))
            .collect();
        assert_eq!(
            fields,
            [
                "frames: u32,",
                "rest: u32,",
                "frame_time: f32,",
                "scroll: f32,",
                "blend: u32,",
                "pieces: u32,",
                "rows: u32,",
                "glow: f32,",
                "rate: f32,",
                "foliage: f32,",
            ]
        );
        assert_eq!(fields.len(), block_texture::ANIMATION_WORDS);
        // A connected face's pieces, where the mesher packs them, and the
        // quarter and piece each fragment takes, as `meshing::connect`
        // works them out.
        let pieces = packed::PIECES;
        for line in [
            format!(
                "const PIECES: vec3<u32> = vec3<u32>({}u, {}u, {}u);",
                pieces.word, pieces.offset, pieces.bits
            ),
            "let pieces = select(field(words, PIECES), 0u, wrapped);".into(),
            "let quarter = select(0u, 1u, uv.x >= 0.5) + select(0u, 2u, uv.y >= 0.5);".into(),
            "let piece = (pieces >> (3u * quarter)) & 7u;".into(),
            "out.layer = animation.pieces + piece - 1u;".into(),
        ] {
            assert!(shader.contains(&line), "the shader doesn't say {line}");
        }
        // The frame math `Animations::frame_at` spells out for the tests,
        // and the flow map: a shift of `scroll` blocks a second along the
        // vertex flow, two phases half a cycle apart, cross-faded by a
        // triangle weight.
        for line in [
            "return select(animation.rest + frame - 1u, texture, frame == 0u);",
            "let frame = u32(floor(steps)) % animation.frames;",
            "out.fade = select(0.0, fract(steps), animation.blend != 0u);",
            "let shift = in.flow.xy * animation.scroll * FLOW_CYCLE;",
            "let first = fract(pixel_art_uv(in.uv - shift * phase, size, texels_per_pixel));",
            "let second = fract(pixel_art_uv(in.uv - shift * fract(phase + 0.5), size, texels_per_pixel));",
            "texel = mix(a, b, abs(1.0 - 2.0 * phase));",
        ] {
            assert!(shader.contains(line), "the shader doesn't say {line}");
        }
        assert!(shader.contains(&format!(
            "const MAX_DYNAMIC_LIGHTS: u32 = {MAX_DYNAMIC_LIGHTS}u;"
        )));
        // The dynamic lights' boxes of detours, as `dynamic_light::reach`
        // lays them out, and where each light's box is.
        use crate::dynamic_light::reach::{PARTS, REACH_SIZE, UNREACHED};
        for line in [
            format!("const REACH_SIZE: i32 = {REACH_SIZE};"),
            format!("if packed == {UNREACHED}.0 {{ return UNREACHED; }}"),
            format!("const REACH_PARTS: f32 = {PARTS}.0;"),
            "if size == LONG_SIZE { return max(packed, 2.0 * (packed - 64.0)); }".into(),
            "sources: array<vec4<f32>>,".into(),
            "let cost = away + around / REACH_PARTS;".into(),
            "let source = lighting.sources[first + j];".into(),
            format!(
                "let budget = peak + min(peak, {}.0) - cost;",
                crate::lighting::EXTRA
            ),
            format!(
                "level = max(budget - {}.0, budget * 0.5);",
                crate::lighting::EXTRA
            ),
            format!(
                "const LONG_SIZE: i32 = {};",
                crate::dynamic_light::reach::LONG_SIZE
            ),
            "result = max(result, source.rgb * brightness(vec3<f32>(level)));".into(),
            "origin: vec4<i32>,".into(),
        ] {
            assert!(shader.contains(&line), "the shader doesn't say {line}");
        }
        assert!(shader.contains("fn vertex("));
        // The vertex inputs at the locations `specialize` feeds them to.
        for (location, (_, declaration)) in VERTEX_INPUTS.iter().enumerate() {
            let input = format!("@location({location}) {declaration}");
            assert!(shader.contains(&input), "the shader doesn't read {input}");
        }
        assert!(shader.contains("fn fragment("));
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_asset::<VoxelMaterial>()
            .init_asset::<ShaderBuffer>()
            .insert_resource(fixture().clone())
            .register_asset_loader(bevy::image::ImageLoader::new(
                bevy::image::CompressedImageFormats::NONE,
            ))
            .init_resource::<BlockMaterial>()
            .init_resource::<BlockTiles>()
            .add_systems(Update, build_block_texture);
        app
    }

    /// The material's texture: runs the app until the layers have loaded
    /// and a texture has been built from them.
    fn built_texture(app: &mut App) -> Handle<Image> {
        for _ in 0..400 {
            app.update();
            let blocks = material_texture(app);
            if app.world().resource::<Assets<Image>>().contains(&blocks) {
                return blocks;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("block texture never built");
    }

    /// The animation table the material hands the shader right now.
    fn table(app: &App) -> Vec<u32> {
        let block = app.world().resource::<BlockMaterial>();
        let materials = app.world().resource::<Assets<VoxelMaterial>>();
        let handle = &materials.get(&block.material).unwrap().animations;
        let buffers = app.world().resource::<Assets<ShaderBuffer>>();
        buffers.get(handle).unwrap().cast_slice().unwrap().to_vec()
    }

    /// The texture the material samples right now.
    fn material_texture(app: &App) -> Handle<Image> {
        let block = app.world().resource::<BlockMaterial>();
        let materials = app.world().resource::<Assets<VoxelMaterial>>();
        materials.get(&block.material).unwrap().blocks.clone()
    }

    fn layer(app: &App, name: &str) -> Handle<Image> {
        let block = app.world().resource::<BlockMaterial>();
        block.layers[&format!("test-mods/fixture/images/{name}.png")].clone()
    }

    /// Fills a loaded layer with one RGBA color, through `get_mut` like a
    /// hot reload.
    fn paint(app: &mut App, layer: &Handle<Image>, rgba: [u8; 4]) {
        app.world_mut()
            .resource_mut::<Assets<Image>>()
            .get_mut(layer)
            .unwrap()
            .data
            .as_mut()
            .unwrap()
            .chunks_mut(4)
            .for_each(|pixel| pixel.copy_from_slice(&rgba));
    }

    /// Count builds over the next frames, reading each frame before Bevy
    /// can drop earlier material changes.
    fn material_builds(app: &mut App, frames: usize) -> usize {
        let material = app.world().resource::<BlockMaterial>().material.id();
        let mut events = app
            .world()
            .resource::<Messages<AssetEvent<VoxelMaterial>>>()
            .get_cursor_current();
        let mut builds = 0;
        for _ in 0..frames {
            app.update();
            let messages = app
                .world()
                .resource::<Messages<AssetEvent<VoxelMaterial>>>();
            builds += events
                .read(messages)
                .filter(|event| event.is_modified(material))
                .count();
        }
        builds
    }

    /// Other content in place (a server's mods, whose images are in
    /// memory rather than on disk): the texture is built again from its
    /// images, with the materials it had, and comes out the same as from
    /// the files.
    #[test]
    fn other_content_builds_from_images_in_memory() {
        use defaria_core::content::load::read_mods;
        let mut app = app();
        let old = built_texture(&mut app);
        let from_disk = app.world().resource::<BlockTiles>().0.clone();
        let material = app.world().resource::<BlockMaterial>().material.clone();

        let (mut mods, errors) = read_mods(
            &defaria_core::content::assets_dir().join(defaria_core::content::TEST_MODS_DIR),
            defaria_core::content::TEST_MODS_DIR,
        );
        assert!(errors.is_empty(), "{errors:?}");
        for files in &mut mods {
            let folder = files.folder.take().unwrap();
            for path in &files.images {
                let bytes = std::fs::read(folder.join(path)).unwrap();
                files.image_bytes.insert(path.clone(), bytes.into());
            }
            files.dir = files.dir.replace("test-mods/", "received/");
        }
        let received = Content::from_mods(mods);
        assert!(received.errors.is_empty(), "{:#?}", received.errors);
        app.world_mut().insert_resource(received);
        reload_layers(app.world_mut());

        let block = app.world().resource::<BlockMaterial>();
        assert_eq!(block.material, material, "the materials stay");
        let stone = &block.layers["received/fixture/images/stone.png"];
        assert!(stone.path().is_none(), "not loaded from a file");
        for _ in 0..10 {
            app.update();
        }
        assert_ne!(material_texture(&app), old, "built again");
        assert_eq!(app.world().resource::<BlockTiles>().0, from_disk);
    }

    /// An image in memory whose header claims more than a layer may be
    /// (16 wide, at most 64 frames tall) is never decoded: its textures
    /// show the placeholder, and the rest build.
    #[test]
    fn an_oversized_image_in_memory_is_not_decoded() {
        use defaria_core::content::load::read_mods;
        let mut app = app();
        let old = built_texture(&mut app);
        let (mut mods, _) = read_mods(
            &defaria_core::content::assets_dir().join(defaria_core::content::TEST_MODS_DIR),
            defaria_core::content::TEST_MODS_DIR,
        );
        for files in &mut mods {
            let folder = files.folder.take().unwrap();
            for path in &files.images {
                let mut bytes = std::fs::read(folder.join(path)).unwrap();
                if path == "images/stone.png" {
                    // The header's height: 16 × 2^20, a gigabyte decoded.
                    bytes[20..24].copy_from_slice(&(16u32 << 20).to_be_bytes());
                }
                files.image_bytes.insert(path.clone(), bytes.into());
            }
            files.dir = files.dir.replace("test-mods/", "received/");
        }
        app.world_mut().insert_resource(Content::from_mods(mods));
        reload_layers(app.world_mut());
        let block = app.world().resource::<BlockMaterial>();
        assert!(
            !block
                .layers
                .contains_key("received/fixture/images/stone.png")
        );
        assert!(
            block
                .layers
                .contains_key("received/fixture/images/dirt.png")
        );
        for _ in 0..10 {
            app.update();
        }
        assert_ne!(material_texture(&app), old, "the rest built");
    }

    #[test]
    fn block_texture_is_built_once_the_layers_load() {
        let mut app = app();
        let blocks = built_texture(&mut app);
        let texture = app
            .world()
            .resource::<Assets<Image>>()
            .get(&blocks)
            .unwrap();
        let size = texture.texture_descriptor.size;
        // A layer per texture, one per extra frame of animated ones and
        // four per connected one.
        let extra: u32 = table(&app)
            .chunks(block_texture::ANIMATION_WORDS)
            .map(|entry| entry[0] - 1 + if entry[5] != 0 { 4 } else { 0 })
            .sum();
        assert!(extra > 0, "nothing is animated");
        assert_eq!(
            size.depth_or_array_layers,
            fixture().textures.len() as u32 + extra
        );
        assert_eq!(texture.texture_descriptor.mip_level_count, 5);
        // The same tiles are kept for the CPU.
        let tiles = &app.world().resource::<BlockTiles>().0;
        assert_eq!(tiles.len(), fixture().textures.len());
        let size = (TILE_SIZE * TILE_SIZE * 4) as usize;
        assert!(tiles.iter().all(|tile| tile.len() == size));
    }

    /// Changing a layer (as hot reload does) builds a fresh texture asset,
    /// so it's uploaded whole, and marks the material modified, so its bind
    /// group picks the new texture up.
    #[test]
    fn changing_a_layer_rebuilds_the_texture_and_updates_the_material() {
        let mut app = app();
        let old = built_texture(&mut app);

        // Repaint stone solid black, through `get_mut` like a reload.
        let stone = layer(&app, "stone");
        paint(&mut app, &stone, [0, 0, 0, 255]);
        assert!(
            material_builds(&mut app, 2) > 0,
            "material wasn't marked modified"
        );

        let new = material_texture(&app);
        assert_ne!(new.id(), old.id(), "rebuilt texture must be a new asset");
        // The cut-out and translucent materials use the new texture too.
        let block = app.world().resource::<BlockMaterial>();
        let materials = app.world().resource::<Assets<VoxelMaterial>>();
        for handle in block.all() {
            assert_eq!(materials.get(handle).unwrap().blocks, new);
        }
        let texture = app.world().resource::<Assets<Image>>().get(&new).unwrap();
        // The stone tile's first pixel is the darkest stone color now.
        let darkest = fixture().materials["fixture:stone"].palette.color(0);
        let tile = fixture()
            .texture("fixture:stone(rock=fixture:stone)")
            .unwrap() as usize;
        let per_layer: u32 = (0..mip_levels(TILE_SIZE))
            .map(|mip| (TILE_SIZE >> mip).pow(2) * 4)
            .sum();
        let at = tile * per_layer as usize;
        let data = texture.data.as_ref().unwrap();
        assert_eq!(data[at..at + 4], darkest.to_u8_array());
    }

    #[test]
    fn flicker_reaches_the_shader_on_a_single_frame_tile() {
        let mut app = app();
        built_texture(&mut app);
        let index = fixture_texture("fern") as usize;
        let start = index * block_texture::ANIMATION_WORDS;
        let words = table(&app);
        assert_eq!(words[start], 1);
        assert_eq!(
            &words[start + 6..start + block_texture::ANIMATION_WORDS],
            &[7, 0.1_f32.to_bits(), 0.5_f32.to_bits(), 0]
        );
    }

    #[test]
    fn foliage_shading_only_reaches_opted_in_textures() {
        let mut app = app();
        built_texture(&mut app);
        let words = table(&app);
        let strength = |name| {
            f32::from_bits(
                words[fixture_texture(name) as usize * block_texture::ANIMATION_WORDS + 9],
            )
        };
        assert_eq!(strength("leaves"), 0.85);
        assert_eq!(strength("fern"), 0.0);
    }

    /// Hot reloading an animated image with a different number of frames
    /// rebuilds the animation table with the texture, and every material
    /// gets the new table.
    #[test]
    fn reloading_frames_rebuilds_the_animation_table() {
        let mut app = app();
        built_texture(&mut app);
        let water = fixture_texture("water") as usize;
        let frames = |app: &App| table(app)[water * block_texture::ANIMATION_WORDS];
        let before = frames(&app);
        assert!(before > 2, "water has {before} frames");

        let image = layer(&app, "water");
        *app.world_mut()
            .resource_mut::<Assets<Image>>()
            .get_mut(&image)
            .unwrap() = strip(&[2, 3]);
        app.update();
        app.update();

        assert_eq!(frames(&app), 2);
        let block = app.world().resource::<BlockMaterial>();
        let materials = app.world().resource::<Assets<VoxelMaterial>>();
        let table = materials.get(&block.material).unwrap().animations.clone();
        for handle in block.all() {
            assert_eq!(materials.get(handle).unwrap().animations, table);
        }
        // Water's first frame is what item icons show: the strip's first.
        let tiles = &app.world().resource::<BlockTiles>().0;
        let water_palette = fixture().materials["fixture:water"].palette;
        assert_eq!(tiles[water][..4], water_palette.color(2).to_u8_array());
    }

    /// The model face table reaches every material once it's built, and
    /// a new one when other content comes in (a server's mods).
    #[test]
    fn the_model_face_table_is_uploaded_and_replaced_with_the_content() {
        use crate::meshing::model_faces::update_model_faces;
        let mut app = app();
        app.init_resource::<ModelFaces>()
            .add_systems(Update, (update_model_faces, upload_model_faces).chain());
        app.update();
        let uploaded = |app: &App| -> Vec<Handle<ShaderBuffer>> {
            let block = app.world().resource::<BlockMaterial>();
            let materials = app.world().resource::<Assets<VoxelMaterial>>();
            block
                .all()
                .map(|h| materials.get(h).unwrap().faces.clone())
                .to_vec()
        };
        let words = |app: &App, handle: &Handle<ShaderBuffer>| -> Vec<u32> {
            let buffers = app.world().resource::<Assets<ShaderBuffer>>();
            buffers.get(handle).unwrap().cast_slice().unwrap().to_vec()
        };
        let first = uploaded(&app);
        assert!(first.iter().all(|h| *h == first[0]));
        assert_eq!(
            words(&app, &first[0]),
            *ModelFaces::new(fixture()).words,
            "the base game's table"
        );
        app.update();
        assert_eq!(uploaded(&app), first, "nothing changed, nothing uploaded");

        // A mod with a model of its own: a face no base block has.
        let other = defaria_core::content::test_mod(&[
            (
                "models/tri.json5",
                r#"{ slots: { all: null }, faces: [{ texture: "all", vertices: [
                    { pos: [0, 0.3, 1], uv: [0, 1] }, { pos: [1, 0.3, 1], uv: [1, 1] }, { pos: [1, 0.3, 0], uv: [1, 0] },
                ] }] }"#,
            ),
            (
                "blocks/tri.json5",
                r#"{ model: "tri", textures: { all: "a" } }"#,
            ),
        ]);
        app.world_mut().insert_resource(other.clone());
        app.update();
        let second = uploaded(&app);
        assert_ne!(second[0], first[0]);
        assert!(second.iter().all(|h| *h == second[0]));
        assert_eq!(words(&app, &second[0]), *ModelFaces::new(&other).words);
    }

    /// The three chunk materials blend as their names say: opaque, cut out
    /// with alpha to coverage, and blended.
    #[test]
    fn each_material_draws_its_way() {
        let app = app();
        let block = app.world().resource::<BlockMaterial>();
        let materials = app.world().resource::<Assets<VoxelMaterial>>();
        let modes = block
            .all()
            .map(|h| materials.get(h).map(|m| (m.alpha_mode, m.fading)).unwrap());
        let plain = [
            AlphaMode::Opaque,
            AlphaMode::AlphaToCoverage,
            AlphaMode::Blend,
        ];
        let expected: Vec<_> = (plain.iter().map(|&m| (m, false)))
            .chain(plain.iter().map(|&m| (m, true)))
            .collect();
        assert_eq!(modes.to_vec(), expected);
        // Each fading copy pairs with its plain one, both ways.
        for (plain, fading) in [&block.material, &block.cutout, &block.translucent]
            .into_iter()
            .zip(&block.fading)
        {
            assert_eq!(block.swapped(plain, true).as_ref(), Some(fading));
            assert_eq!(block.swapped(fading, false).as_ref(), Some(plain));
            assert_eq!(block.swapped(fading, true), None);
        }
    }

    /// Once built, nothing is rebuilt until a layer changes.
    #[test]
    fn the_texture_is_left_alone_while_no_layer_changes() {
        let mut app = app();
        let built = built_texture(&mut app);
        assert_eq!(material_builds(&mut app, 10), 0, "material was rebuilt");
        assert_eq!(material_texture(&app), built);
    }

    /// The full-size pixels of fixture texture `fixture:<name>` in the
    /// built block texture.
    fn tile(app: &App, texture: &Handle<Image>, name: &str) -> Vec<u8> {
        let image = app
            .world()
            .resource::<Assets<Image>>()
            .get(texture)
            .unwrap();
        let layer = defaria_core::content::fixture_texture(name) as usize;
        let size = |mip: u32| ((TILE_SIZE >> mip).pow(2) * 4) as usize;
        let per_layer: usize = (0..mip_levels(TILE_SIZE)).map(size).sum();
        let at = layer * per_layer;
        image.data.as_ref().unwrap()[at..at + size(0)].to_vec()
    }

    /// A layer that breaks the rules (here, a gray that isn't one of the
    /// levels) shows the placeholder in its own tiles and leaves the rest
    /// alone, and fixing it builds the real tile again.
    #[test]
    fn a_bad_layer_shows_the_placeholder_until_fixed() {
        let mut app = app();
        let good = built_texture(&mut app);
        let dirt = tile(&app, &good, "soil");
        let stone = layer(&app, "stone");

        paint(&mut app, &stone, [100, 100, 100, 255]);
        app.update();
        app.update();
        let broken = material_texture(&app);
        assert_ne!(broken, good);
        assert_eq!(tile(&app, &broken, "stone"), block_texture::placeholder());
        assert_eq!(tile(&app, &broken, "soil"), dirt);

        paint(&mut app, &stone, [0, 0, 0, 255]);
        app.update();
        app.update();
        let fixed = material_texture(&app);
        assert_ne!(tile(&app, &fixed, "stone"), block_texture::placeholder());
    }

    /// An image that fails to load doesn't hold the texture back: it's built
    /// with the placeholder in the tiles that use the image.
    #[test]
    fn an_image_that_fails_to_load_still_builds() {
        let mut app = app();
        let missing = app
            .world()
            .resource::<AssetServer>()
            .load::<Image>("test-mods/fixture/images/there-is-no-such-image.png");
        app.world_mut()
            .resource_mut::<BlockMaterial>()
            .layers
            .insert("test-mods/fixture/images/stone.png".into(), missing);
        let texture = built_texture(&mut app);
        assert_eq!(tile(&app, &texture, "stone"), block_texture::placeholder());
        assert_ne!(tile(&app, &texture, "soil"), block_texture::placeholder());
    }

    /// Sends the failure event Bevy sends when `layer` fails to load. The
    /// system only reads the event's id.
    fn fail(app: &mut App, layer: &Handle<Image>) {
        let path = bevy::asset::AssetPath::from("failed.png");
        app.world_mut()
            .write_message(AssetLoadFailedEvent::<Image> {
                id: layer.id(),
                path: path.clone(),
                error: bevy::asset::AssetLoadError::EmptyPath(path),
            });
    }

    /// A hot reload that fails leaves the old image in `Assets`, but its
    /// tiles show the placeholder until a reload succeeds.
    #[test]
    fn a_failed_reload_shows_the_placeholder_until_it_loads() {
        let mut app = app();
        let good = built_texture(&mut app);
        let stone = layer(&app, "stone");
        let before = tile(&app, &good, "stone");

        fail(&mut app, &stone);
        app.update();
        let broken = material_texture(&app);
        assert_eq!(tile(&app, &broken, "stone"), block_texture::placeholder());
        assert_ne!(tile(&app, &broken, "soil"), block_texture::placeholder());

        // Reloaded successfully: the same image, marked modified.
        paint(&mut app, &stone, [0, 0, 0, 255]);
        app.update();
        app.update();
        let fixed = material_texture(&app);
        assert_ne!(tile(&app, &fixed, "stone"), block_texture::placeholder());
        assert_ne!(tile(&app, &fixed, "stone"), before);
    }

    /// Changes to two layers in the same frame build once, not once each.
    #[test]
    fn two_layers_changing_together_build_once() {
        let mut app = app();
        built_texture(&mut app);
        for name in ["stone", "dirt"] {
            let layer = layer(&app, name);
            paint(&mut app, &layer, [0, 0, 0, 255]);
        }
        assert_eq!(material_builds(&mut app, 6), 1);
    }

    /// Swaps every layer's handle for one with no image behind it, so a test
    /// can insert the images itself, in its own order.
    fn reserve_layers(app: &mut App) -> Vec<Handle<Image>> {
        let paths: Vec<String> = app
            .world()
            .resource::<BlockMaterial>()
            .layers
            .keys()
            .cloned()
            .collect();
        paths
            .into_iter()
            .map(|path| {
                let handle = app.world().resource::<Assets<Image>>().reserve_handle();
                app.world_mut()
                    .resource_mut::<BlockMaterial>()
                    .layers
                    .insert(path, handle.clone());
                handle
            })
            .collect()
    }

    /// Nothing is built while any layer is missing, and layers arriving on
    /// different frames build once, when the last arrives. Inserted by hand
    /// rather than loaded from disk, so the timing is exact: an image lands
    /// in `Assets` a frame before its `Added` event can be read.
    #[test]
    fn layers_arriving_one_per_frame_build_once_after_the_last() {
        let mut app = app();
        let missing = reserve_layers(&mut app);
        let reserved = material_texture(&app);
        let black = flat_gray(0);

        let (last, first) = missing.split_last().unwrap();
        for handle in first {
            app.world_mut()
                .resource_mut::<Assets<Image>>()
                .insert(handle, black.clone())
                .unwrap();
            // One frame per layer: each frame reads the previous layer's
            // event while the current layer is already present.
            assert_eq!(
                material_builds(&mut app, 1),
                0,
                "built with a layer missing"
            );
            assert_eq!(
                material_texture(&app),
                reserved,
                "built with a layer missing"
            );
        }
        app.world_mut()
            .resource_mut::<Assets<Image>>()
            .insert(last, black)
            .unwrap();
        assert_eq!(material_builds(&mut app, 6), 1);
        assert_ne!(material_texture(&app), reserved);
    }

    /// A load failure that arrives after every other layer still triggers
    /// the one build.
    #[test]
    fn a_failure_arriving_last_still_builds_once() {
        let mut app = app();
        let missing = reserve_layers(&mut app);
        let reserved = material_texture(&app);
        let (last, first) = missing.split_last().unwrap();
        for handle in first {
            app.world_mut()
                .resource_mut::<Assets<Image>>()
                .insert(handle, flat_gray(0))
                .unwrap();
        }
        assert_eq!(
            material_builds(&mut app, 2),
            0,
            "built with a layer missing"
        );
        assert_eq!(
            material_texture(&app),
            reserved,
            "built with a layer missing"
        );
        fail(&mut app, last);
        assert_eq!(material_builds(&mut app, 6), 1);
        assert_ne!(material_texture(&app), reserved);
    }
}
