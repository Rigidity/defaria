//! Item icons: one image per item, drawn on the CPU (see [`raster`]) from
//! the block texture's tiles, and an [`ItemIcon`] component that shows one
//! in an [`ImageNode`].
//!
//! The images are drawn again whenever the tiles are rebuilt, so icons hot
//! reload with the textures. Each item keeps the same image handle the whole
//! time, so nodes showing it never need touching.

pub mod raster;

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    tasks::{ComputeTaskPool, ParallelSlice},
};

use crate::{
    block_texture::{TILE_SIZE, placeholder},
    voxel_material::BlockTiles,
};
use defaria_core::content::{Content, ItemState};

pub struct IconPlugin;

impl Plugin for IconPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ItemIcons>()
            .init_resource::<BlockTiles>()
            .add_systems(Update, draw_icons)
            .add_systems(PostUpdate, show_icons.in_set(super::UiWidgetSystems));
    }
}

/// Every item's icon image, by [`ItemState`], and that of
/// [`ItemState::MISSING`]. Empty images until the block texture's tiles
/// have been built.
#[derive(Resource, Debug, Clone)]
pub struct ItemIcons(pub Vec<Handle<Image>>, Handle<Image>);

impl ItemIcons {
    pub fn get(&self, item: ItemState) -> Option<&Handle<Image>> {
        if item == ItemState::MISSING {
            return Some(&self.1);
        }
        self.0.get(item.0 as usize)
    }
}

impl FromWorld for ItemIcons {
    fn from_world(world: &mut World) -> Self {
        let count = world.resource::<Content>().item_states.len();
        let images = world.resource::<Assets<Image>>();
        Self(
            (0..count).map(|_| images.reserve_handle()).collect(),
            images.reserve_handle(),
        )
    }
}

/// Shows an item's icon in the entity's [`ImageNode`], or nothing for
/// `None`.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component)]
#[require(ImageNode)]
pub struct ItemIcon(pub Option<ItemState>);

/// Draws every item's icon into its image, whenever the tiles change.
fn draw_icons(
    tiles: Res<BlockTiles>,
    content: Res<Content>,
    icons: Res<ItemIcons>,
    mut images: ResMut<Assets<Image>>,
) {
    if !tiles.is_changed() || tiles.0.is_empty() {
        return;
    }
    // Block icons take much longer than flat tiles. Small batches spread
    // them across workers even when similar items are grouped together.
    // par_chunk_map preserves item order, so handles stay paired on reload.
    let batches = content
        .item_states
        .par_chunk_map(ComputeTaskPool::get(), 8, |_, items| {
            items
                .iter()
                .map(|item| raster::item_icon(&content, item, &tiles.0))
                .collect::<Vec<_>>()
        });
    for ((item, handle), pixels) in content
        .item_states
        .iter()
        .zip(&icons.0)
        .zip(batches.into_iter().flatten())
    {
        if let Err(error) = images.insert(handle, icon_image(pixels)) {
            error!("can't store the icon of {}: {error}", item.name);
        }
    }
    let missing = raster::IconPixels {
        size: TILE_SIZE,
        data: placeholder(),
        flat: true,
    };
    if let Err(error) = images.insert(&icons.1, icon_image(missing)) {
        error!("can't store the icon of missing items: {error}");
    }
}

fn icon_image(pixels: raster::IconPixels) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: pixels.size,
            height: pixels.size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels.data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = if pixels.flat {
        ImageSampler::nearest()
    } else {
        ImageSampler::Descriptor(ImageSamplerDescriptor::linear())
    };
    image
}

/// Points each changed [`ItemIcon`]'s image node at its icon.
pub fn show_icons(
    icons: Res<ItemIcons>,
    mut nodes: Query<(&ItemIcon, &mut ImageNode), Changed<ItemIcon>>,
) {
    for (icon, mut node) in &mut nodes {
        match icon.0.and_then(|item| icons.get(item)) {
            Some(handle) => {
                node.image = handle.clone();
                node.color = Color::WHITE;
            }
            // An image node with no image draws a white box; hide it.
            None => {
                node.image = Handle::default();
                node.color = Color::NONE;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .insert_resource(fixture().clone())
            .add_plugins(IconPlugin);
        app
    }

    #[test]
    fn icons_are_drawn_once_the_tiles_exist_and_shown_by_item_icon() {
        let mut app = app();
        let stone = fixture().default_item("fixture:stone").unwrap();
        let shown = app.world_mut().spawn(ItemIcon(Some(stone))).id();
        let empty = app.world_mut().spawn(ItemIcon(None)).id();
        app.update();

        let handle = app
            .world()
            .resource::<ItemIcons>()
            .get(stone)
            .unwrap()
            .clone();
        assert!(
            app.world()
                .resource::<Assets<Image>>()
                .get(&handle)
                .is_none()
        );
        let node = app.world().get::<ImageNode>(shown).unwrap();
        assert_eq!(node.image, handle);
        assert_eq!(
            app.world().get::<ImageNode>(empty).unwrap().color,
            Color::NONE
        );

        // The tiles arrive: every icon is drawn, one per item state.
        let tiles = (0..fixture().textures.len())
            .map(|i| [i as u8, (i >> 8) as u8, 50, 255].repeat(256))
            .collect();
        app.insert_resource(BlockTiles(tiles));
        app.update();
        let images = app.world().resource::<Assets<Image>>();
        let icons = app.world().resource::<ItemIcons>();
        assert_eq!(icons.0.len(), fixture().item_states.len());
        let tiles = app.world().resource::<BlockTiles>();
        for (item, handle) in fixture().item_states.iter().zip(&icons.0) {
            let expected = raster::item_icon(fixture(), item, &tiles.0);
            assert!(
                images.get(handle).unwrap().data.as_ref() == Some(&expected.data),
                "{}",
                item.name
            );
        }
        let last = ItemState(fixture().item_states.len() as u32 - 1);
        assert!(images.get(icons.get(last).unwrap()).is_some());
        let size = images.get(&handle).unwrap().size();
        assert_eq!(size, UVec2::splat(raster::BLOCK_ICON_SIZE));
    }
}
