//! Toggles: a switch that's on or off, Bevy's headless [`Checkbox`] drawn
//! as a pill with a dot at its right end while it's on.
//!
//! It sends [`ValueChange<bool>`](bevy::ui_widgets::ValueChange) when it's
//! clicked; whoever spawns one observes that, and [`set_toggle`]s it to
//! what it decides on.

use bevy::{picking::hover::Hovered, prelude::*, ui::Checked, ui_widgets::Checkbox};

use super::{UiTheme, UiWidgetSystems};

pub struct TogglePlugin;

impl Plugin for TogglePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<UiToggle>()
            .add_systems(PostUpdate, style_toggles.in_set(UiWidgetSystems));
    }
}

const WIDTH: f32 = 48.0;
const HEIGHT: f32 = 24.0;
const DOT: f32 = 12.0;

/// One of our toggles.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(Hovered)]
pub struct UiToggle;

/// A toggle that's off, ready to spawn. It shows on once it's
/// [`set_toggle`].
pub fn toggle(theme: &UiTheme) -> impl Bundle {
    (
        UiToggle,
        Checkbox,
        Node {
            width: px(WIDTH),
            height: px(HEIGHT),
            flex_shrink: 0.0,
            padding: UiRect::horizontal(px(4)),
            border: UiRect::all(px(theme.slot_border)),
            border_radius: BorderRadius::MAX,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(theme.field),
        BorderColor::all(theme.slot_edge),
        children![(
            Node {
                width: px(DOT),
                height: px(DOT),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(theme.slot_edge),
            Pickable::IGNORE,
        )],
    )
}

/// Turns `toggle` on or off, if it isn't already (`checked`).
pub fn set_toggle(commands: &mut Commands, toggle: Entity, on: bool, checked: bool) {
    match (on, checked) {
        (true, false) => {
            commands.entity(toggle).insert(Checked);
        }
        (false, true) => {
            commands.entity(toggle).remove::<Checked>();
        }
        _ => {}
    }
}

fn style_toggles(
    theme: Res<UiTheme>,
    mut toggles: Query<
        (
            &Hovered,
            Has<Checked>,
            &mut Node,
            &mut BorderColor,
            &Children,
        ),
        With<UiToggle>,
    >,
    mut dots: Query<&mut BackgroundColor>,
) {
    for (hovered, on, mut node, mut edge, children) in &mut toggles {
        let (color, side) = if on {
            (theme.slot_selected, JustifyContent::FlexEnd)
        } else {
            (theme.panel_border, JustifyContent::FlexStart)
        };
        if node.justify_content != side {
            node.justify_content = side;
        }
        let ring = if hovered.get() {
            theme.slot_hovered
        } else {
            color
        };
        edge.set_if_neq(BorderColor::all(ring));
        for &dot in children {
            if let Ok(mut fill) = dots.get_mut(dot) {
                fill.set_if_neq(BackgroundColor(color));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dot's at the right end, lit, while it's on.
    #[test]
    fn a_toggle_shows_whether_its_on() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .add_plugins(TogglePlugin);
        let theme = UiTheme::default();
        let toggle = app.world_mut().spawn(toggle(&theme)).id();
        for on in [false, true, false] {
            let checked = app.world().entity(toggle).contains::<Checked>();
            set_toggle(&mut app.world_mut().commands(), toggle, on, checked);
            app.update();
            let world = app.world();
            let dot = world.get::<Children>(toggle).unwrap()[0];
            let lit = world.get::<BackgroundColor>(dot).unwrap().0 == theme.slot_selected;
            let side = world.get::<Node>(toggle).unwrap().justify_content;
            assert_eq!((lit, side == JustifyContent::FlexEnd), (on, on));
        }
    }
}
