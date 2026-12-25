//! The minimap: the land around the player, at the top of the HUD's
//! corner over the readouts, with north up and an arrow in the middle
//! that turns the way the player faces. A setting turns it off.

use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    math::DVec2,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use super::draw::{MapView, OnMap};
use crate::{
    readouts::{HudCorner, show_line},
    settings::PlayerSettings,
    ui::UiTheme,
};
use defaria_core::player::{LocalPlayer, Look};

/// How wide and tall the minimap is, in logical pixels: a pixel a block.
const SIZE: f32 = 160.0;

/// The minimap's root.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Minimap;

/// An arrow on a map that turns the way the player faces.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct PlayerArrow;

/// An arrowhead pointing up, white, for a map to colour and turn.
fn arrow_image() -> Image {
    // Each row's pixels, its first at the left.
    const ROWS: [&str; 9] = [
        "    #    ",
        "    #    ",
        "   ###   ",
        "   ###   ",
        "  #####  ",
        "  #####  ",
        " ####### ",
        " ##   ## ",
        " #     # ",
    ];
    let pixels = (ROWS.iter().flat_map(|row| row.bytes()))
        .flat_map(|pixel| [255, 255, 255, if pixel == b'#' { 255 } else { 0 }])
        .collect();
    let side = ROWS.len() as u32;
    let size = Extent3d {
        width: side,
        height: side,
        depth_or_array_layers: 1,
    };
    let mut image = Image::new(
        size,
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    // Smooth, as it's seldom turned to a quarter.
    image.sampler = ImageSampler::linear();
    image
}

/// How the arrow turns, clockwise from north, for a look's `yaw` (which
/// goes the other way).
pub fn arrow_turn(yaw: f32) -> Rot2 {
    Rot2::radians(-yaw)
}

/// The image of the player's arrow.
#[derive(Resource)]
pub struct ArrowImage(Handle<Image>);

/// The player's arrow, at its map's top left until it's put somewhere.
pub fn player_arrow(theme: &UiTheme, image: &ArrowImage) -> impl Bundle {
    (
        PlayerArrow,
        ImageNode::new(image.0.clone()).with_color(theme.text),
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            top: px(0),
            width: px(9),
            height: px(9),
            ..default()
        },
        UiTransform::IDENTITY,
        Pickable::IGNORE,
    )
}

pub fn spawn_minimap(
    mut commands: Commands,
    theme: Res<UiTheme>,
    mut images: ResMut<Assets<Image>>,
    corner: Single<Entity, With<HudCorner>>,
) {
    let arrow = ArrowImage(images.add(arrow_image()));
    let center = DVec2::ZERO;
    let minimap = commands
        .spawn((
            Name::new("Minimap"),
            Minimap,
            MapView { center, zoom: 1.0 },
            Node {
                width: px(SIZE),
                height: px(SIZE),
                border: UiRect::all(px(1)),
                overflow: Overflow::clip(),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            BackgroundColor(theme.panel),
            BorderColor::all(theme.panel_border),
            Pickable::IGNORE,
            children![
                (player_arrow(&theme, &arrow), OnMap(center)),
                (
                    Text::new("N"),
                    theme.text_font(),
                    TextColor(theme.text),
                    TextShadow {
                        offset: Vec2::splat(1.0),
                        ..default()
                    },
                    Node {
                        position_type: PositionType::Absolute,
                        top: px(0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ),
            ],
        ))
        .id();
    commands.entity(*corner).insert_children(0, &[minimap]);
    commands.insert_resource(arrow);
}

/// The minimap follows the player, while its setting's on.
pub fn follow_the_player(
    settings: Res<PlayerSettings>,
    player: Option<Single<&Transform, With<LocalPlayer>>>,
    mut minimaps: Query<(&mut MapView, &mut Node), With<Minimap>>,
) {
    let shown = player.filter(|_| settings.0.show_minimap);
    for (mut view, mut node) in &mut minimaps {
        show_line(&mut node, shown.is_some());
        if let Some(player) = &shown {
            let center = player.translation.xz().as_dvec2();
            view.set_if_neq(MapView { center, ..*view });
        }
    }
}

/// Keeps the player's arrow on every map where they are, facing as they
/// do.
pub fn point_the_arrows(
    player: Option<Single<(&Transform, &Look), With<LocalPlayer>>>,
    mut arrows: Query<(&mut OnMap, &mut UiTransform), With<PlayerArrow>>,
) {
    let Some(player) = player else {
        return;
    };
    let (at, look) = *player;
    for (mut on_map, mut transform) in &mut arrows {
        on_map.set_if_neq(OnMap(at.translation.xz().as_dvec2()));
        let turn = arrow_turn(look.yaw);
        if transform.rotation != turn {
            transform.rotation = turn;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    /// On screen, right is east and down is south, as on the map.
    #[test]
    fn the_arrow_points_the_way_the_player_faces() {
        for (yaw, towards) in [
            (0.0, Vec2::NEG_Y),
            (-FRAC_PI_2, Vec2::X),
            (FRAC_PI_2, Vec2::NEG_X),
            (2.0 * FRAC_PI_2, Vec2::Y),
        ] {
            let ahead = Look { yaw, pitch: 0.0 }.rotation() * Vec3::NEG_Z;
            assert!(ahead.xz().abs_diff_eq(towards, 1e-5));
            // Rotations are clockwise on screen, where y points down.
            let points = arrow_turn(yaw) * Vec2::NEG_Y;
            assert!(points.abs_diff_eq(towards, 1e-5), "{yaw}: {points}");
        }
    }
}
