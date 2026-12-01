//! The 3D preview of a block: one of its states in a chunk of its own,
//! meshed and drawn by the client's own meshing and voxel material, from
//! the content of the loader's latest check (its images as they are in
//! the editor), seen by a camera that renders into an image the editor
//! shows and turns with the mouse.

use std::{f32::consts::FRAC_PI_2, sync::Arc};

use bevy::{
    camera::{ClearColorConfig, RenderTarget},
    prelude::*,
    render::render_resource::{TextureFormat, TextureUsages},
};
use defaria_client::{
    meshing::MeshingPlugin,
    voxel_material::{VoxelMaterialPlugin, reload_layers},
};
use defaria_core::{
    content::{BlockState, Content},
    light::{ChunkLight, Light, MAX_LIGHT},
    world::{Chunk, ChunkCoord, ChunkMap, spawn_chunk},
};

use crate::ui::EditorUi;

/// The preview image's size, in pixels.
pub const SIZE: u32 = 512;

/// How the block is laid out in the preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Alone,
    /// Three in a row, to see how it meets itself side by side.
    Row,
    /// A floor of three by three.
    Floor,
    /// A stack of three.
    Column,
}

impl Layout {
    pub const ALL: [Layout; 4] = [Layout::Alone, Layout::Row, Layout::Floor, Layout::Column];

    pub fn label(self) -> &'static str {
        match self {
            Layout::Alone => "alone",
            Layout::Row => "in a row",
            Layout::Floor => "a floor",
            Layout::Column => "a column",
        }
    }

    /// Where its blocks go, around the middle of the chunk.
    fn positions(self) -> Vec<IVec3> {
        let middle = IVec3::splat(8);
        let offsets: Vec<IVec3> = match self {
            Layout::Alone => vec![IVec3::ZERO],
            Layout::Row => (-1..=1).map(|x| IVec3::new(x, 0, 0)).collect(),
            Layout::Floor => (-1..=1)
                .flat_map(|x| (-1..=1).map(move |z| IVec3::new(x, 0, z)))
                .collect(),
            Layout::Column => (-1..=1).map(|y| IVec3::new(0, y, 0)).collect(),
        };
        offsets.into_iter().map(|offset| middle + offset).collect()
    }
}

/// What the preview shows and how it's seen. The UI sets it.
#[derive(Debug, Clone)]
pub struct PreviewState {
    /// The block state shown, if any.
    pub state: Option<BlockState>,
    pub layout: Layout,
    /// The camera's turn around the block and its angle down, in radians,
    /// and how far it is.
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    /// The image the camera draws into, and egui's id for it.
    pub image: Option<Handle<Image>>,
    pub texture: Option<bevy_egui::egui::TextureId>,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            state: None,
            layout: Layout::Alone,
            yaw: 0.6,
            pitch: 0.5,
            distance: 3.2,
            image: None,
            texture: None,
        }
    }
}

/// The preview's world: the client's meshing and voxel material, and the
/// camera. It starts with `content` (the mods as they are on disk), and
/// takes each check's after.
pub struct Preview3dPlugin {
    pub content: Content,
}

impl Plugin for Preview3dPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.content.clone())
            .init_resource::<ChunkMap>()
            .add_plugins((MeshingPlugin, VoxelMaterialPlugin))
            .add_systems(Startup, spawn_camera)
            .add_systems(Update, (take_content, build_scene, place_camera).chain());
    }
}

/// The camera that draws the preview.
#[derive(Component)]
pub struct PreviewCamera;

/// The blocks shown, and the content they were made with.
#[derive(Resource, Default)]
struct Shown {
    content: Option<Arc<Content>>,
    state: Option<BlockState>,
    layout: Layout,
    chunk: Option<Entity>,
}

fn spawn_camera(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut ui_state: ResMut<EditorUi>,
) {
    let mut image = Image::new_target_texture(SIZE, SIZE, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC;
    let handle = images.add(image);
    ui_state.preview.image = Some(handle.clone());
    commands.init_resource::<Shown>();
    commands.spawn((
        PreviewCamera,
        Camera3d::default(),
        Camera {
            // Before the editor's own camera, which shows it.
            order: -1,
            clear_color: ClearColorConfig::Custom(Color::srgb(0.16, 0.17, 0.19)),
            ..default()
        },
        RenderTarget::Image(handle.into()),
        Transform::default(),
    ));
}

/// Puts the latest check's content in place, with its images, when one
/// arrives, so the preview draws what's being edited.
fn take_content(world: &mut World) {
    let latest = world.resource::<EditorUi>().checker.content().cloned();
    let Some(latest) = latest else { return };
    let shown = world.resource::<Shown>();
    if shown
        .content
        .as_ref()
        .is_some_and(|content| Arc::ptr_eq(content, &latest))
    {
        return;
    }
    world.insert_resource((*latest).clone());
    reload_layers(world);
    world.resource_mut::<Shown>().content = Some(latest);
    // Rebuilt with the new content's numbering.
    world.resource_mut::<Shown>().state = None;
}

/// Spawns the chunk of blocks the preview shows, again whenever what it
/// should show changes.
fn build_scene(
    mut commands: Commands,
    mut map: ResMut<ChunkMap>,
    mut shown: ResMut<Shown>,
    ui_state: Res<EditorUi>,
    content: Res<Content>,
) {
    let wanted = ui_state
        .preview
        .state
        .filter(|state| (state.0 as usize) < content.states.len());
    let layout = ui_state.preview.layout;
    if shown.chunk.is_some()
        && shown.state == wanted
        && shown.layout == layout
        && !content.is_changed()
    {
        return;
    }
    if let Some(chunk) = shown.chunk.take() {
        commands.entity(chunk).despawn();
        map.remove(ChunkCoord(IVec3::ZERO));
    }
    shown.state = wanted;
    shown.layout = layout;
    let Some(state) = wanted else { return };
    let mut chunk = Chunk::default();
    for at in layout.positions() {
        chunk.set(at.x as usize, at.y as usize, at.z as usize, state);
    }
    let light = ChunkLight::uniform(Light::new(MAX_LIGHT, [0, 0, 0]));
    let entity = spawn_chunk(
        &mut commands,
        &mut map,
        ChunkCoord(IVec3::ZERO),
        chunk,
        light,
    );
    shown.chunk = Some(entity);
}

/// Puts the camera where the UI says, looking at the middle block, and
/// has it draw only while there's a block to show.
fn place_camera(
    ui_state: Res<EditorUi>,
    mut camera: Query<(&mut Transform, &mut Camera), With<PreviewCamera>>,
) {
    let preview = &ui_state.preview;
    let target = Vec3::splat(8.5);
    let pitch = preview.pitch.clamp(-FRAC_PI_2 + 0.05, FRAC_PI_2 - 0.05);
    let direction = Vec3::new(
        preview.yaw.sin() * pitch.cos(),
        pitch.sin(),
        preview.yaw.cos() * pitch.cos(),
    );
    let distance = preview.distance
        * if preview.layout == Layout::Alone {
            1.0
        } else {
            1.8
        };
    for (mut transform, mut camera) in &mut camera {
        camera.is_active = preview.state.is_some();
        *transform =
            Transform::from_translation(target + direction * distance).looking_at(target, Vec3::Y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_stay_in_the_chunk() {
        for layout in Layout::ALL {
            let positions = layout.positions();
            assert!(positions.contains(&IVec3::splat(8)), "{layout:?}");
            assert!(
                positions
                    .iter()
                    .all(|p| p.min_element() >= 0 && p.max_element() < 16)
            );
        }
        assert_eq!(Layout::Floor.positions().len(), 9);
    }
}
