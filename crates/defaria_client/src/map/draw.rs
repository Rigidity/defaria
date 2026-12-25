//! Drawing the map: each tile an image, painted as it changes and shown by
//! any number of [`MapView`]s, which only move and scale the images, so a
//! map that's panned or followed costs next to nothing.

use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    math::DVec2,
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use super::{
    store::WorldMap,
    tile::{TILE_SIZE, paint},
};

/// The most tiles painted a frame.
const PAINTED_A_FRAME: usize = 2;
/// How many frames a tile painted waits before it's painted again, so
/// one that changes all the time (water flowing) isn't uploaded every
/// frame.
const REPAINT_FRAMES: u32 = 15;
/// How long the image of a tile no view shows is kept, in frames.
const KEPT_FRAMES: u32 = 600;

/// A node that shows the map: `center` in its middle, north up. It needs
/// `Overflow::clip()`, and a size of its own.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct MapView {
    /// The block in the middle: east, then south.
    pub center: DVec2,
    /// Logical pixels a block.
    pub zoom: f32,
}

/// The node in a [`MapView`] its tiles are children of, which moves and
/// scales them: a block a pixel, from the corner of the tile `origin`.
#[derive(Component, Default)]
pub struct MapSheet {
    origin: IVec2,
    tiles: HashMap<IVec2, Entity>,
    /// Which map's tiles these are ([`MapImages::map`]).
    map: u32,
}

/// The images of the tiles, as last painted.
#[derive(Resource, Default)]
pub struct MapImages {
    images: HashMap<IVec2, Painted>,
    frame: u32,
    /// Counts the maps there've been, so a sheet knows its tiles are
    /// another's.
    map: u32,
}

struct Painted {
    image: Handle<Image>,
    /// The versions of the tile and those north and west of it, which its
    /// edges are shaded by.
    of: [Option<u32>; 3],
    painted: u32,
    shown: u32,
}

impl MapImages {
    /// Another map: these are the last one's.
    pub fn forget(&mut self) {
        self.images.clear();
        self.map = self.map.wrapping_add(1);
    }
}

fn new_image(pixels: Vec<u8>) -> Image {
    let size = Extent3d {
        width: TILE_SIZE as u32,
        height: TILE_SIZE as u32,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new(
        size,
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// The tiles a view of `size` logical pixels shows, from the first corner
/// to the last.
pub fn tiles_shown(view: &MapView, size: Vec2) -> (IVec2, IVec2) {
    let half = size.as_dvec2() / 2.0 / f64::from(view.zoom);
    let tile = |block: DVec2| (block / f64::from(TILE_SIZE)).floor().as_ivec2();
    (tile(view.center - half), tile(view.center + half))
}

/// Where `block` (east, then south) is in a view of `size`, in logical
/// pixels from its top left.
pub fn place_in_view(view: &MapView, size: Vec2, block: DVec2) -> Vec2 {
    size / 2.0 + ((block - view.center) * f64::from(view.zoom)).as_vec2()
}

/// Gives each new view its sheet, under whatever else is in it.
pub fn add_sheets(mut commands: Commands, views: Query<Entity, Added<MapView>>) {
    for view in &views {
        let sheet = commands
            .spawn((
                MapSheet::default(),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0),
                    top: px(0),
                    // Scaled about its middle: with no size, its corner.
                    width: px(0),
                    height: px(0),
                    ..default()
                },
                UiTransform::IDENTITY,
                Pickable::IGNORE,
            ))
            .id();
        commands.entity(view).insert_children(0, &[sheet]);
    }
}

/// Paints the tiles the views show that have changed, a few a frame, and
/// puts them where they go.
pub fn show_maps(
    mut commands: Commands,
    mut map: ResMut<WorldMap>,
    mut images: ResMut<MapImages>,
    mut assets: ResMut<Assets<Image>>,
    views: Query<(&MapView, &ComputedNode, &Children, &InheritedVisibility)>,
    mut sheets: Query<(&mut MapSheet, &mut UiTransform)>,
) {
    let images = &mut *images;
    images.frame = images.frame.wrapping_add(1);
    let frame = images.frame;
    let mut paints = PAINTED_A_FRAME;
    for (view, node, children, visible) in &views {
        let size = node.size() * node.inverse_scale_factor();
        if !visible.get() || size.min_element() <= 0.0 {
            continue;
        }
        let Some(sheet_entity) = children.iter().find(|&child| sheets.contains(child)) else {
            continue;
        };
        let Ok((mut sheet, mut transform)) = sheets.get_mut(sheet_entity) else {
            continue;
        };
        let (first, last) = tiles_shown(view, size);
        let reached = first.cmpge(sheet.origin).all() && last.cmple(sheet.origin + 64).all();
        if !reached || sheet.map != images.map {
            // Started again, from a new corner, so its places stay small.
            sheet.origin = first - 32;
            sheet.map = images.map;
            for (_, tile) in sheet.tiles.drain() {
                commands.entity(tile).despawn();
            }
        }
        let origin = sheet.origin;
        let corner = (origin * TILE_SIZE).as_dvec2();
        // On whole pixels of the screen, as every tile's edges are at any
        // zoom: between them, what's behind shows through where they meet.
        let pixel = node.inverse_scale_factor();
        let at = (place_in_view(view, size, corner) / pixel).round() * pixel;
        let moved = UiTransform {
            translation: Val2::px(at.x, at.y),
            scale: Vec2::splat(view.zoom),
            ..UiTransform::IDENTITY
        };
        transform.set_if_neq(moved);

        let shown = |tile: IVec2| tile.cmpge(first).all() && tile.cmple(last).all();
        sheet.tiles.retain(|&tile, &mut entity| {
            let keep = shown(tile);
            if !keep {
                commands.entity(entity).despawn();
            }
            keep
        });
        for z in first.y..=last.y {
            for x in first.x..=last.x {
                let tile = IVec2::new(x, z);
                map.want(tile);
                let Some(image) = images.painted(tile, &map, &mut assets, &mut paints, frame)
                else {
                    continue;
                };
                sheet.tiles.entry(tile).or_insert_with(|| {
                    let at = ((tile - origin) * TILE_SIZE).as_vec2();
                    let node = Node {
                        position_type: PositionType::Absolute,
                        left: px(at.x),
                        top: px(at.y),
                        width: px(TILE_SIZE),
                        height: px(TILE_SIZE),
                        ..default()
                    };
                    commands
                        .spawn((
                            ImageNode::new(image),
                            node,
                            Pickable::IGNORE,
                            ChildOf(sheet_entity),
                        ))
                        .id()
                });
            }
        }
    }
    images
        .images
        .retain(|_, painted| frame.wrapping_sub(painted.shown) < KEPT_FRAMES);
}

impl MapImages {
    /// The image of `tile`, painted again if it's changed and there's room
    /// this frame; `None` for one nothing's known of, or not painted yet.
    fn painted(
        &mut self,
        tile: IVec2,
        map: &WorldMap,
        assets: &mut Assets<Image>,
        paints: &mut usize,
        frame: u32,
    ) -> Option<Handle<Image>> {
        let neighbours = [tile, tile - IVec2::Y, tile - IVec2::X].map(|tile| map.get(tile));
        let [Some((data, _)), north, west] = neighbours else {
            return None;
        };
        let of = neighbours.map(|known| known.map(|(_, version)| version));
        let before = self.images.get_mut(&tile);
        let due = match &before {
            Some(painted) => {
                painted.of != of && frame.wrapping_sub(painted.painted) >= REPAINT_FRAMES
            }
            None => true,
        };
        if !due || *paints == 0 {
            return before.map(|painted| {
                painted.shown = frame;
                painted.image.clone()
            });
        }
        *paints -= 1;
        let pixels = paint(
            data,
            north.map(|(tile, _)| tile),
            west.map(|(tile, _)| tile),
        );
        let image = match before {
            Some(painted) => {
                let image = painted.image.clone();
                if let Some(mut asset) = assets.get_mut(&image) {
                    asset.data = Some(pixels);
                }
                image
            }
            None => assets.add(new_image(pixels)),
        };
        let painted = Painted {
            image: image.clone(),
            of,
            painted: frame,
            shown: frame,
        };
        self.images.insert(tile, painted);
        Some(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_view_shows_the_tiles_it_reaches() {
        let view = MapView {
            center: DVec2::new(0.5, -200.0),
            zoom: 1.0,
        };
        let size = Vec2::new(100.0, 80.0);
        assert_eq!(
            tiles_shown(&view, size),
            (IVec2::new(-1, -2), IVec2::new(0, -2))
        );
        let near = MapView { zoom: 0.25, ..view };
        assert_eq!(
            tiles_shown(&near, size),
            (IVec2::new(-2, -3), IVec2::new(1, -1))
        );
        assert_eq!(place_in_view(&view, size, view.center), size / 2.0);
        let east = view.center + DVec2::X * 40.0;
        assert_eq!(place_in_view(&near, size, east), Vec2::new(60.0, 40.0));
    }
    /// A view shows nothing of the last map once there's another.
    #[test]
    fn a_new_map_shows_none_of_the_last() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_resource::<WorldMap>()
            .init_resource::<MapImages>()
            .add_systems(Update, (add_sheets, show_maps).chain());
        let view = MapView {
            center: DVec2::splat(10.0),
            zoom: 1.0,
        };
        let node = ComputedNode {
            size: Vec2::splat(20.0),
            inverse_scale_factor: 1.0,
            ..ComputedNode::DEFAULT
        };
        (app.world_mut()).spawn((view, node, InheritedVisibility::VISIBLE));
        let mut map = app.world_mut().resource_mut::<WorldMap>();
        map.change(IVec2::ZERO, |_| true);
        app.update();
        app.update();
        let tiles = |app: &mut App| {
            let mut tiles = app.world_mut().query::<&ImageNode>();
            tiles.iter(app.world()).count()
        };
        assert_eq!(tiles(&mut app), 1);
        *app.world_mut().resource_mut::<WorldMap>() = WorldMap::default();
        app.world_mut().resource_mut::<MapImages>().forget();
        app.update();
        assert_eq!(tiles(&mut app), 0);
    }
}
