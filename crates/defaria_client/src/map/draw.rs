//! Drawing the map: each tile an image, painted as it changes and shown by
//! any number of [`MapView`]s, which only move the images' nodes, so a
//! map that's panned or followed costs next to nothing.

use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    math::DVec2,
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat},
    shader::ShaderRef,
};

use super::{
    distant::DistantMap,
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

/// A [`MapView`] that's a circle, as wide as its node: what's held at its
/// edge stays in it too ([`HeldAtEdge`]).
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct RoundMap;

/// A tile of a [`RoundMap`], cut off outside its circle, which the UI
/// can't do itself: `assets/shaders/round_map.wesl`.
#[derive(AsBindGroup, Asset, TypePath, Debug, Clone)]
pub struct RoundTile {
    /// Its middle, then its radius, in the window's pixels.
    #[uniform(0)]
    circle: Vec4,
    #[texture(1)]
    #[sampler(2)]
    image: Handle<Image>,
}

impl UiMaterial for RoundTile {
    fn fragment_shader() -> ShaderRef {
        "shaders/round_map.wesl".into()
    }
}

/// The node in a [`MapView`] its tiles are children of, which moves them,
/// from the corner of the tile `origin`. The tiles are as big as its zoom
/// has them, rather than scaled: the UI softens a node's edges before it's
/// scaled, so what's behind would show in lines between them.
#[derive(Component, Default)]
pub struct MapSheet {
    origin: IVec2,
    /// Each tile's node, and the image it shows.
    tiles: HashMap<IVec2, (Entity, Handle<Image>)>,
    /// Which map's tiles these are ([`MapImages::map`]).
    map: u32,
    /// How many of the screen's pixels a tile is across, for its zoom.
    across: f32,
    /// The circle they're cut off outside, on a [`RoundMap`].
    circle: Option<Vec4>,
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
    /// The versions of the tile, those north and west of it, which its
    /// edges are shaded by, and the distant land there.
    of: [Option<u32>; 4],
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

/// The size of the inside of a view's border, in logical pixels: what's in
/// it is placed from there, and the map's middle is its middle.
pub fn inner_size(node: &ComputedNode) -> Vec2 {
    inner_pixels(node) * node.inverse_scale_factor()
}

/// [`inner_size`] in the window's pixels.
fn inner_pixels(node: &ComputedNode) -> Vec2 {
    let border = node.border.min_inset + node.border.max_inset;
    (node.size() - border).max(Vec2::ZERO)
}

/// Where `block` (east, then south) is in a view of `size`, in logical
/// pixels from its top left.
pub fn place_in_view(view: &MapView, size: Vec2, block: DVec2) -> Vec2 {
    size / 2.0 + ((block - view.center) * f64::from(view.zoom)).as_vec2()
}

/// The block `offset` logical pixels from the middle of `view`: the other
/// way round from [`place_in_view`].
pub fn block_at(view: &MapView, offset: Vec2) -> DVec2 {
    view.center + offset.as_dvec2() / f64::from(view.zoom)
}

/// A child of a [`MapView`] that stays over a place on the map, with its
/// middle there: put at the view's top left, and moved from there.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
#[require(UiTransform, Visibility)]
pub struct OnMap(pub DVec2);

/// Something [`OnMap`] whose place may be off the view: it stays at the
/// edge then, this many logical pixels inside it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct HeldAtEdge(pub f32);

/// `at`, in a view of `size`, or the nearest place to it `inside` the
/// view's edge: towards it from the middle, on a `round` one.
fn held_at_edge(at: Vec2, size: Vec2, inside: f32, round: bool) -> Vec2 {
    if round {
        let middle = size / 2.0;
        let reach = (middle.min_element() - inside).max(0.0);
        return middle + (at - middle).clamp_length_max(reach);
    }
    at.clamp(
        Vec2::splat(inside),
        (size - inside).max(Vec2::splat(inside)),
    )
}

/// Puts what's [`OnMap`] where its view has it, hidden until the view has
/// a size.
pub fn place_on_maps(
    views: Query<(&MapView, &ComputedNode, &Children, Has<RoundMap>)>,
    mut placed: Query<(
        &OnMap,
        Option<&HeldAtEdge>,
        &ComputedNode,
        &mut UiTransform,
        &mut Visibility,
    )>,
) {
    for (view, node, children, round) in &views {
        let size = inner_size(node);
        let mut placed = placed.iter_many_mut(children);
        while let Some(child) = placed.fetch_next() {
            // Its other children go where they like.
            let Ok((on_map, held, own, mut transform, mut visibility)) = child else {
                continue;
            };
            if size.min_element() <= 0.0 {
                visibility.set_if_neq(Visibility::Hidden);
                continue;
            }
            visibility.set_if_neq(Visibility::Inherited);
            let half = own.size() * own.inverse_scale_factor() / 2.0;
            let mut at = place_in_view(view, size, on_map.0);
            if let Some(&HeldAtEdge(inside)) = held {
                at = held_at_edge(at, size, inside, round);
            }
            let at = at - half;
            let translation = Val2::px(at.x, at.y);
            if transform.translation != translation {
                transform.translation = translation;
            }
        }
    }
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
                    // What's in it goes from its corner.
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
    distant: Res<DistantMap>,
    mut images: ResMut<MapImages>,
    mut assets: ResMut<Assets<Image>>,
    mut round_tiles: Option<ResMut<Assets<RoundTile>>>,
    views: Query<(
        &MapView,
        &ComputedNode,
        &Children,
        &InheritedVisibility,
        Option<&UiGlobalTransform>,
        Has<RoundMap>,
    )>,
    mut sheets: Query<(&mut MapSheet, &mut UiTransform)>,
) {
    let images = &mut *images;
    images.frame = images.frame.wrapping_add(1);
    let frame = images.frame;
    let mut paints = PAINTED_A_FRAME;
    for (view, node, children, visible, at, round) in &views {
        let size = inner_size(node);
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
        // Room to move before it's started again, each way.
        let margin = (last - first).max(IVec2::splat(32));
        let corners =
            first.cmpge(sheet.origin).all() && last.cmple(sheet.origin + margin * 3).all();
        // How many of the screen's pixels there are to a logical one, and a
        // tile across.
        let pixel = node.inverse_scale_factor();
        let across = TILE_SIZE as f32 * view.zoom / pixel;
        let circle = at.filter(|_| round).map(|at| {
            let radius = inner_pixels(node).min_element() / 2.0;
            at.translation.extend(radius).extend(0.0)
        });
        let same = sheet.map == images.map && sheet.across == across && sheet.circle == circle;
        if !corners || !same {
            // Started again, from a new corner, so its places stay small.
            sheet.origin = first - margin;
            sheet.map = images.map;
            sheet.across = across;
            sheet.circle = circle;
            for (_, (tile, _)) in sheet.tiles.drain() {
                commands.entity(tile).despawn();
            }
        }
        let origin = sheet.origin;
        let corner = (origin * TILE_SIZE).as_dvec2();
        // On whole pixels of the screen, as every tile's edges are at any
        // zoom: between them, what's behind shows through where they meet.
        let at = (place_in_view(view, size, corner) / pixel).round() * pixel;
        let moved = UiTransform {
            translation: Val2::px(at.x, at.y),
            ..UiTransform::IDENTITY
        };
        transform.set_if_neq(moved);

        let shown = |tile: IVec2| tile.cmpge(first).all() && tile.cmple(last).all();
        sheet.tiles.retain(|&tile, (entity, _)| {
            let keep = shown(tile);
            if !keep {
                commands.entity(*entity).despawn();
            }
            keep
        });
        for z in first.y..=last.y {
            for x in first.x..=last.x {
                let tile = IVec2::new(x, z);
                map.want(tile);
                let Some(image) =
                    images.painted(tile, (&map, &distant), &mut assets, &mut paints, frame)
                else {
                    if let Some((node, _)) = sheet.tiles.remove(&tile) {
                        commands.entity(node).despawn();
                    }
                    continue;
                };
                if let Some((node, shows)) = sheet.tiles.get_mut(&tile) {
                    // Painted into another image, once it's been out of
                    // sight long enough to be dropped.
                    if *shows != image {
                        let mut node = commands.entity(*node);
                        show_tile(&mut node, image.clone(), circle, &mut round_tiles);
                        *shows = image;
                    }
                    continue;
                }
                let node = {
                    // Each edge on a whole pixel, so the next tile's is the same.
                    let edge = |tile: IVec2| ((tile - origin).as_vec2() * across).round() * pixel;
                    let at = edge(tile);
                    let size = edge(tile + 1) - at;
                    let node = Node {
                        position_type: PositionType::Absolute,
                        left: px(at.x),
                        top: px(at.y),
                        width: px(size.x),
                        height: px(size.y),
                        ..default()
                    };
                    let mut tile = commands.spawn((node, Pickable::IGNORE, ChildOf(sheet_entity)));
                    show_tile(&mut tile, image.clone(), circle, &mut round_tiles);
                    tile.id()
                };
                sheet.tiles.insert(tile, (node, image));
            }
        }
    }
    images
        .images
        .retain(|_, painted| frame.wrapping_sub(painted.shown) < KEPT_FRAMES);
}

/// Has a tile's node show `image`, only within `circle` if there is one.
fn show_tile(
    tile: &mut EntityCommands,
    image: Handle<Image>,
    circle: Option<Vec4>,
    round_tiles: &mut Option<ResMut<Assets<RoundTile>>>,
) {
    match (circle, round_tiles) {
        (Some(circle), Some(tiles)) => {
            tile.insert(MaterialNode(tiles.add(RoundTile { circle, image })));
        }
        _ => {
            tile.insert(ImageNode::new(image));
        }
    }
}

impl MapImages {
    /// The image of `tile`, painted again if it's changed and there's room
    /// this frame; `None` for one nothing's known of, or not painted yet.
    fn painted(
        &mut self,
        tile: IVec2,
        (map, distant): (&WorldMap, &DistantMap),
        assets: &mut Assets<Image>,
        paints: &mut usize,
        frame: u32,
    ) -> Option<Handle<Image>> {
        let known = [tile, tile - IVec2::Y, tile - IVec2::X].map(|tile| map.get(tile));
        let far = distant.get(tile);
        if known[0].is_none() && far.is_none() {
            return None;
        }
        let [here, north, west] = known.map(|known| known.map(|(_, version)| version));
        let of = [here, north, west, far.map(|(_, version)| version)];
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
        let [here, north, west] = known.map(|known| known.map(|(tile, _)| tile));
        let pixels = paint(here, north, west, |x, z| far?.0.color(x, z));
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
        assert_eq!(block_at(&near, Vec2::new(10.0, 0.0)), east);
    }

    /// What's off a map stays at its edge: along the sides of a square
    /// one, and on a circle inside a round one's, the way it is.
    #[test]
    fn a_round_maps_edge_is_its_circle() {
        let size = Vec2::splat(100.0);
        let held = |at: Vec2, round| held_at_edge(at, size, 10.0, round);
        let near = Vec2::new(60.0, 40.0);
        let corner = Vec2::new(250.0, 250.0);
        for round in [false, true] {
            assert_eq!(held(near, round), near);
            let east = held(Vec2::new(500.0, 50.0), round);
            assert!(east.abs_diff_eq(Vec2::new(90.0, 50.0), 1e-4), "{east}");
        }
        assert_eq!(held(corner, false), Vec2::splat(90.0));
        let at = held(corner, true) - size / 2.0;
        assert!((at.length() - 40.0).abs() < 1e-4 && at.x == at.y, "{at}");
    }

    /// A map with a view of its first tile, and nothing on it.
    fn viewing() -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_resource::<WorldMap>()
            .init_resource::<MapImages>()
            .init_resource::<DistantMap>()
            .add_systems(Update, (add_sheets, show_maps).chain());
        let view = MapView {
            center: DVec2::splat(10.0),
            zoom: 1.0,
        };
        let view = app
            .world_mut()
            .spawn((view, node(20.0), InheritedVisibility::VISIBLE))
            .id();
        (app, view)
    }

    fn node(size: f32) -> ComputedNode {
        ComputedNode {
            size: Vec2::splat(size),
            inverse_scale_factor: 1.0,
            ..ComputedNode::DEFAULT
        }
    }

    fn change_the_first_tile(app: &mut App) {
        let mut map = app.world_mut().resource_mut::<WorldMap>();
        map.change(IVec2::ZERO, |_| true);
    }

    fn images_shown(app: &mut App) -> Vec<Handle<Image>> {
        let mut tiles = app.world_mut().query::<&ImageNode>();
        tiles
            .iter(app.world())
            .map(|tile| tile.image.clone())
            .collect()
    }

    /// Zoomed, the tiles are bigger rather than scaled, and meet.
    #[test]
    fn zoomed_tiles_meet() {
        let (mut app, view) = viewing();
        change_the_first_tile(&mut app);
        (app.world_mut().resource_mut::<WorldMap>()).change(IVec2::X, |_| true);
        // At a scale that makes a tile no whole number of pixels too.
        for (zoom, scale) in [(1.0, 1.0), (2.0, 1.0), (0.5, 1.0), (1.0, 1.2)] {
            let center = DVec2::splat(10.0);
            let node = ComputedNode {
                inverse_scale_factor: 1.0 / scale,
                ..node(4000.0)
            };
            app.world_mut()
                .entity_mut(view)
                .insert((node, MapView { center, zoom }));
            app.update();
            app.update();
            let mut tiles = app.world_mut().query_filtered::<&Node, With<ImageNode>>();
            // Their edges, in pixels of the screen.
            let mut edges: Vec<(f32, f32)> = (tiles.iter(app.world()))
                .map(|node| match (node.left, node.width) {
                    (Val::Px(left), Val::Px(width)) => (left * scale, (left + width) * scale),
                    other => panic!("{other:?}"),
                })
                .collect();
            edges.sort_by(|a, b| a.0.total_cmp(&b.0));
            let [(left, right), (next, _)] = edges[..] else {
                panic!("{edges:?}");
            };
            assert!((right - next).abs() < 0.01, "{edges:?}");
            assert!((right - right.round()).abs() < 0.01, "{edges:?}");
            assert!(((right - left) - 128.0 * zoom * scale).abs() < 1.0);
        }
        let mut sheets = app
            .world_mut()
            .query_filtered::<&UiTransform, With<MapSheet>>();
        assert_eq!(sheets.single(app.world()).unwrap().scale, Vec2::ONE);
    }

    /// A view shows nothing of the last map once there's another.
    #[test]
    fn a_new_map_shows_none_of_the_last() {
        let (mut app, _) = viewing();
        change_the_first_tile(&mut app);
        app.update();
        app.update();
        assert_eq!(images_shown(&mut app).len(), 1);
        *app.world_mut().resource_mut::<WorldMap>() = WorldMap::default();
        app.world_mut().resource_mut::<MapImages>().forget();
        app.update();
        assert!(images_shown(&mut app).is_empty());
    }

    /// A view hidden for long enough that its images were dropped shows the
    /// new ones, which go on changing.
    #[test]
    fn a_view_hidden_a_while_shows_the_map_as_it_is() {
        let (mut app, view) = viewing();
        change_the_first_tile(&mut app);
        app.update();
        app.update();
        let first = images_shown(&mut app);
        app.world_mut().entity_mut(view).insert(node(0.0));
        for _ in 0..KEPT_FRAMES + 2 {
            app.update();
        }
        app.world_mut().entity_mut(view).insert(node(20.0));
        change_the_first_tile(&mut app);
        app.update();
        app.update();
        let painted = &app.world().resource::<MapImages>().images[&IVec2::ZERO];
        let image = painted.image.clone();
        assert!(!first.contains(&image));
        assert_eq!(images_shown(&mut app), [image]);
    }

    /// However many tiles a view shows, their nodes stay as it moves.
    #[test]
    fn a_wide_view_keeps_its_tiles() {
        let (mut app, view) = viewing();
        change_the_first_tile(&mut app);
        let wide = MapView {
            center: DVec2::splat(10.0),
            zoom: 0.25,
        };
        // 125 tiles across.
        app.world_mut()
            .entity_mut(view)
            .insert((node(4000.0), wide));
        app.update();
        app.update();
        let nodes = |app: &mut App| {
            let mut tiles = app.world_mut().query_filtered::<Entity, With<ImageNode>>();
            tiles.iter(app.world()).collect::<Vec<_>>()
        };
        let before = nodes(&mut app);
        assert_eq!(before.len(), 1);
        for x in 0..5 {
            let center = wide.center + DVec2::X * f64::from(x * 100);
            app.world_mut()
                .entity_mut(view)
                .insert(MapView { center, ..wide });
            app.update();
            assert_eq!(nodes(&mut app), before);
        }
    }

    /// What's on the map goes over its place, once the map has a size.
    #[test]
    fn whats_on_the_map_goes_over_its_place() {
        let mut app = App::new();
        app.add_systems(Update, place_on_maps);
        let view = MapView {
            center: DVec2::new(100.0, -50.0),
            zoom: 2.0,
        };
        let view = app.world_mut().spawn((view, node(0.0))).id();
        let on_map = OnMap(DVec2::new(110.0, -45.0));
        let marker = (app.world_mut())
            .spawn((on_map, node(8.0), ChildOf(view)))
            .id();
        app.update();
        let hidden = |app: &App| app.world().get::<Visibility>(marker) == Some(&Visibility::Hidden);
        assert!(hidden(&app));
        app.world_mut().entity_mut(view).insert(node(200.0));
        app.update();
        assert!(!hidden(&app));
        // 10 blocks east and 5 south of the middle, less half its size.
        let at = app.world().get::<UiTransform>(marker).unwrap().translation;
        assert_eq!(at, Val2::px(100.0 + 20.0 - 4.0, 100.0 + 10.0 - 4.0));
    }

    /// What's held stays inside the map's edges, whichever it's past, and
    /// goes over its place otherwise.
    #[test]
    fn whats_off_the_map_is_held_at_its_edge() {
        let mut app = App::new();
        app.add_systems(Update, place_on_maps);
        let view = MapView {
            center: DVec2::ZERO,
            zoom: 1.0,
        };
        let view = app.world_mut().spawn((view, node(200.0))).id();
        for (place, held, free) in [
            ((10.0, -20.0), (110.0, 80.0), (110.0, 80.0)),
            ((-500.0, 0.0), (8.0, 100.0), (-400.0, 100.0)),
            ((500.0, 30.0), (192.0, 130.0), (600.0, 130.0)),
            ((0.0, -500.0), (100.0, 8.0), (100.0, -400.0)),
            ((700.0, 500.0), (192.0, 192.0), (800.0, 600.0)),
        ] {
            let on_map = OnMap(DVec2::from(place));
            let mut spawn = |held: Option<HeldAtEdge>| {
                let mut child = app.world_mut().spawn((on_map, node(0.0), ChildOf(view)));
                if let Some(held) = held {
                    child.insert(held);
                }
                child.id()
            };
            let children = [spawn(Some(HeldAtEdge(8.0))), spawn(None)];
            app.update();
            for (child, at) in children.into_iter().zip([held, free]) {
                let transform = app.world().get::<UiTransform>(child).unwrap();
                assert_eq!(transform.translation, Val2::px(at.0, at.1), "{place:?}");
            }
        }
    }

    /// The map's middle is the middle of what's inside its border.
    #[test]
    fn a_border_is_left_out() {
        let mut bordered = node(20.0);
        bordered.border.min_inset = Vec2::splat(1.0);
        bordered.border.max_inset = Vec2::splat(1.0);
        assert_eq!(inner_size(&bordered), Vec2::splat(18.0));
        assert_eq!(inner_size(&node(0.0)), Vec2::ZERO);
    }
}
