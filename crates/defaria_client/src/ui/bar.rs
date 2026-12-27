//! Bars: a round-ended, framed track filled part of the way, for how full
//! something is (a machine's tank or energy buffer) or how far along (a
//! recipe).
//! Vertical bars fill from the bottom, horizontal ones from the left.
//! A [`line_bar`] is a thin line with a dot as far along it as it's full.
//!
//! Whoever spawns one sets its [`Bar`] as what it shows changes; the fill
//! follows. Give it a [`Tooltip`](super::Tooltip) to say the numbers.

use bevy::prelude::*;

use super::{UiTheme, UiWidgetSystems};

pub struct BarPlugin;

impl Plugin for BarPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Bar>()
            .add_systems(PostUpdate, fill_bars.in_set(UiWidgetSystems));
    }
}

/// How full a bar is, and in what color.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct Bar {
    /// From 0 (empty) to 1 (full); anything outside is clamped.
    pub fraction: f32,
    pub color: Color,
    /// Filling upward rather than rightward.
    pub vertical: bool,
}

/// The filled part of a [`Bar`].
#[derive(Component, Debug, Clone, Copy)]
struct BarFill;

/// The dot at the end of a [`line_bar`]'s fill.
#[derive(Component, Debug, Clone, Copy)]
struct BarDot;

/// How tall a [`line_bar`] is, which is how big its dot is; and how thick
/// its line is where it's filled, and where it isn't.
pub const DOT: f32 = 12.0;
const FILLED: f32 = 4.0;
const UNFILLED: f32 = 2.0;

/// A line `width` wide, filled from the left as far as `bar` says, with a
/// dot there, ready to spawn.
pub fn line_bar(theme: &UiTheme, bar: Bar, width: Val) -> impl Bundle {
    let along = |thickness: f32| Node {
        position_type: PositionType::Absolute,
        left: px(0),
        top: px((DOT - thickness) / 2.0),
        width: percent(100),
        height: px(thickness),
        border_radius: BorderRadius::MAX,
        ..default()
    };
    (
        Bar {
            vertical: false,
            ..bar
        },
        Node {
            width,
            height: px(DOT),
            flex_shrink: 0.0,
            ..default()
        },
        children![
            (
                along(UNFILLED),
                BackgroundColor(theme.slot_edge),
                Pickable::IGNORE,
            ),
            (
                BarFill,
                Node {
                    width: filled(&bar),
                    ..along(FILLED)
                },
                BackgroundColor(bar.color),
                Pickable::IGNORE,
                children![(
                    BarDot,
                    Node {
                        position_type: PositionType::Absolute,
                        right: px(-DOT / 2.0),
                        top: px((FILLED - DOT) / 2.0),
                        width: px(DOT),
                        height: px(DOT),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundColor(bar.color),
                    Pickable::IGNORE,
                )],
            )
        ],
    )
}

/// A bar `width` by `height` logical pixels, border included, ready to
/// spawn.
pub fn bar(theme: &UiTheme, bar: Bar, width: f32, height: f32) -> impl Bundle {
    (
        bar,
        Node {
            width: px(width),
            height: px(height),
            border: UiRect::all(px(theme.slot_border)),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(theme.slot),
        BorderColor::all(theme.slot_edge),
        children![(
            BarFill,
            fill_node(&bar),
            BackgroundColor(bar.color),
            // Picking (and so the tooltip) finds the bar itself.
            Pickable::IGNORE,
        )],
    )
}

/// How much of its length `bar` fills.
fn filled(bar: &Bar) -> Val {
    percent(bar.fraction.clamp(0.0, 1.0) * 100.0)
}

/// The fill's node for `bar`: anchored at the bottom or the left.
fn fill_node(bar: &Bar) -> Node {
    let mut node = Node {
        position_type: PositionType::Absolute,
        left: px(0),
        bottom: px(0),
        width: percent(100),
        height: percent(100),
        border_radius: BorderRadius::MAX,
        ..default()
    };
    if bar.vertical {
        node.height = filled(bar);
    } else {
        node.width = filled(bar);
    }
    node
}

fn fill_bars(
    bars: Query<(&Bar, &Children), Changed<Bar>>,
    mut fills: Query<(&mut Node, &mut BackgroundColor, Option<&Children>), With<BarFill>>,
    mut dots: Query<&mut BackgroundColor, (With<BarDot>, Without<BarFill>)>,
) {
    for (bar, children) in &bars {
        for &child in children {
            let Ok((mut node, mut color, dot)) = fills.get_mut(child) else {
                continue;
            };
            let length = if bar.vertical {
                node.height
            } else {
                node.width
            };
            if length != filled(bar) {
                if bar.vertical {
                    node.height = filled(bar);
                } else {
                    node.width = filled(bar);
                }
            }
            color.set_if_neq(BackgroundColor(bar.color));
            for &dot in dot.into_iter().flatten() {
                if let Ok(mut color) = dots.get_mut(dot) {
                    color.set_if_neq(BackgroundColor(bar.color));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_fills_as_far_as_its_fraction() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .add_plugins(BarPlugin);
        let theme = UiTheme::default();
        let red = Color::srgb(1.0, 0.0, 0.0);
        let shown = Bar {
            fraction: 0.25,
            color: red,
            vertical: true,
        };
        let entity = app.world_mut().spawn(bar(&theme, shown, 20.0, 100.0)).id();
        app.update();
        let fill = app.world().get::<Children>(entity).unwrap()[0];
        let node = |app: &App| app.world().get::<Node>(fill).unwrap().clone();
        assert_eq!(
            (node(&app).width, node(&app).height),
            (percent(100), percent(25))
        );

        // Over full is full.
        app.world_mut().get_mut::<Bar>(entity).unwrap().fraction = 1.5;
        app.update();
        assert_eq!(node(&app).height, percent(100));
    }

    /// Horizontal ones fill their width, and take their new color, a
    /// line's dot with it.
    #[test]
    fn horizontal_bars_fill_their_width() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .add_plugins(BarPlugin);
        let theme = UiTheme::default();
        let empty = Bar {
            fraction: 0.0,
            color: Color::WHITE,
            vertical: false,
        };
        let solid = app.world_mut().spawn(bar(&theme, empty, 100.0, 20.0)).id();
        let line = (app.world_mut())
            .spawn(line_bar(&theme, empty, px(100)))
            .id();
        app.update();
        let blue = Color::srgb(0.0, 0.0, 1.0);
        for entity in [solid, line] {
            *app.world_mut().get_mut::<Bar>(entity).unwrap() = Bar {
                fraction: 0.5,
                color: blue,
                vertical: false,
            };
        }
        app.update();
        let mut fills = app
            .world_mut()
            .query_filtered::<(&Node, &BackgroundColor), With<BarFill>>();
        let widths: Vec<_> = (fills.iter(app.world()))
            .map(|(node, color)| (node.width, color.0))
            .collect();
        assert_eq!(widths, [(percent(50), blue); 2]);
        let mut dots = app
            .world_mut()
            .query_filtered::<&BackgroundColor, With<BarDot>>();
        assert_eq!(dots.single(app.world()).unwrap().0, blue);
    }
}
