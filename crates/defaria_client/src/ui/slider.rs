//! Sliders: Bevy's headless [`Slider`], drawn as a line filled as far as
//! its value, with a knob there to drag. A click anywhere on the line puts
//! the knob there.
//!
//! It sends [`ValueChange<f32>`](bevy::ui_widgets::ValueChange) as it's
//! dragged; whoever spawns one observes that, and inserts the
//! [`SliderValue`] it decides on (rounded to a step, say), which the knob
//! follows.

use bevy::{
    picking::hover::Hovered,
    prelude::*,
    ui::Pressed,
    ui_widgets::{Slider, SliderOrientation, SliderRange, SliderThumb, SliderValue, TrackClick},
};

use super::{UiTheme, UiWidgetSystems};

pub struct SliderPlugin;

impl Plugin for SliderPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<UiSlider>()
            .add_systems(PostUpdate, style_sliders.in_set(UiWidgetSystems));
    }
}

/// How wide the knob is, and how tall the slider; how wide the dot in the
/// knob; and how thick the line is where it's filled, and where it isn't.
const KNOB: f32 = 22.0;
const DOT: f32 = 12.0;
const FILLED: f32 = 4.0;
const UNFILLED: f32 = 2.0;

/// One of our sliders.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(Hovered)]
pub struct UiSlider;

/// What the knob moves along: the slider less a knob's width.
#[derive(Component, Debug, Clone, Copy)]
struct Rail;

/// The filled part of the line.
#[derive(Component, Debug, Clone, Copy)]
struct Fill;

/// A slider `width` wide at `value` of `range`, ready to spawn.
pub fn slider(theme: &UiTheme, value: f32, range: SliderRange, width: Val) -> impl Bundle {
    let at = percent(range.thumb_position(value) * 100.0);
    // From the knob's middle at one end to its middle at the other.
    let line = |thickness: f32| Node {
        position_type: PositionType::Absolute,
        left: px(KNOB / 2.0),
        top: px((KNOB - thickness) / 2.0),
        width: percent(100),
        height: px(thickness),
        ..default()
    };
    (
        UiSlider,
        Slider {
            track_click: TrackClick::Snap,
            orientation: SliderOrientation::Horizontal,
        },
        SliderValue(value),
        range,
        Node {
            width,
            height: px(KNOB),
            ..default()
        },
        children![(
            Rail,
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(KNOB),
                height: px(KNOB),
                ..default()
            },
            Pickable::IGNORE,
            children![
                (
                    line(UNFILLED),
                    BackgroundColor(theme.slot_edge),
                    Pickable::IGNORE,
                ),
                (
                    Fill,
                    Node {
                        width: at,
                        ..line(FILLED)
                    },
                    BackgroundColor(theme.slot_selected),
                    Pickable::IGNORE,
                ),
                (
                    SliderThumb,
                    Node {
                        position_type: PositionType::Absolute,
                        left: at,
                        width: px(KNOB),
                        height: px(KNOB),
                        border: UiRect::all(px(theme.slot_border)),
                        border_radius: BorderRadius::MAX,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(theme.panel.with_alpha(1.0)),
                    BorderColor::all(theme.slot_selected),
                    // A press on it is one on the slider.
                    Pickable::IGNORE,
                    children![(
                        Node {
                            width: px(DOT),
                            height: px(DOT),
                            border_radius: BorderRadius::MAX,
                            ..default()
                        },
                        BackgroundColor(theme.slot_selected),
                        Pickable::IGNORE,
                    )],
                ),
            ],
        )],
    )
}

/// Puts the knob and the fill where the value is, and lights the knob's
/// ring while the pointer's on the slider.
fn style_sliders(
    theme: Res<UiTheme>,
    sliders: Query<
        (
            &SliderValue,
            &SliderRange,
            &Hovered,
            Has<Pressed>,
            &Children,
        ),
        With<UiSlider>,
    >,
    rails: Query<&Children, With<Rail>>,
    mut fills: Query<&mut Node, (With<Fill>, Without<SliderThumb>)>,
    mut knobs: Query<(&mut Node, &mut BorderColor), With<SliderThumb>>,
) {
    for (value, range, hovered, pressed, children) in &sliders {
        let at = percent(range.thumb_position(range.clamp(value.0)) * 100.0);
        let ring = if hovered.get() || pressed {
            theme.slot_hovered
        } else {
            theme.slot_selected
        };
        for &part in children.iter().flat_map(|rail| rails.get(rail)).flatten() {
            if let Ok(mut fill) = fills.get_mut(part)
                && fill.width != at
            {
                fill.width = at;
            }
            if let Ok((mut knob, mut edge)) = knobs.get_mut(part) {
                if knob.left != at {
                    knob.left = at;
                }
                edge.set_if_neq(BorderColor::all(ring));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The knob and the fill follow the value, along the range.
    #[test]
    fn the_knob_follows_the_value() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .add_plugins(SliderPlugin);
        let bundle = slider(
            &UiTheme::default(),
            1.0,
            SliderRange::new(0.0, 4.0),
            px(200),
        );
        let slider = app.world_mut().spawn(bundle).id();
        let at = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let knob = world.query_filtered::<&Node, With<SliderThumb>>();
            let mut knob = knob;
            let left = knob.single(world).unwrap().left;
            let mut fill = world.query_filtered::<&Node, With<Fill>>();
            assert_eq!(fill.single(world).unwrap().width, left);
            left
        };
        assert_eq!(at(&mut app), percent(25));
        app.world_mut().entity_mut(slider).insert(SliderValue(3.0));
        assert_eq!(at(&mut app), percent(75));
        app.world_mut().entity_mut(slider).insert(SliderValue(9.0));
        assert_eq!(at(&mut app), percent(100));
    }
}
