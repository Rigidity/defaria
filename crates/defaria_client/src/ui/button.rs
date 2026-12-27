//! Buttons: Bevy's headless [`Button`](bevy::ui_widgets::Button), framed
//! and colored from the theme.
//!
//! Bevy's widget does the behaviour: it's pressed while the pointer holds
//! it down ([`Pressed`]), sends [`Activate`](bevy::ui_widgets::Activate)
//! when it's clicked (or Enter or Space while it has the keyboard focus),
//! and does nothing with [`InteractionDisabled`]. Whoever spawns one
//! observes its `Activate`.

use bevy::{
    picking::hover::Hovered,
    prelude::*,
    ui::{InteractionDisabled, Pressed},
};

use super::{UiTheme, UiWidgetSystems};

pub struct ButtonPlugin;

impl Plugin for ButtonPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<UiButton>()
            .register_type::<Prominent>()
            .register_type::<Plain>()
            .register_type::<Faded>()
            .add_systems(PostUpdate, style_buttons.in_set(UiWidgetSystems));
    }
}

/// One of our buttons, styled by the theme.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(bevy::ui_widgets::Button, Hovered)]
pub struct UiButton;

/// On a [`UiButton`]: filled with the picked colour, so it's the one seen
/// first. For what a screen is mostly for, or the choice that's on of a
/// few.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Prominent;

/// On a [`UiButton`]: its words dim, as what it's for isn't to be had now,
/// though it may still be pressed.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Faded;

/// Makes `button` [`Prominent`] or not, if it isn't already (`prominent`).
pub fn set_prominent(commands: &mut Commands, button: Entity, on: bool, prominent: bool) {
    match (on, prominent) {
        (true, false) => {
            commands.entity(button).insert(Prominent);
        }
        (false, true) => {
            commands.entity(button).remove::<Prominent>();
        }
        _ => {}
    }
}

/// On a [`UiButton`]: only its words, in the picked colour while the
/// pointer's on it. For a menu that's a list of them ([`plain_button`]).
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct Plain;

/// A button's layout, to change some of (`Node { flex_grow: 1.0,
/// ..button_node(theme) }`) and insert over the [`button`]'s.
pub fn button_node(theme: &UiTheme) -> Node {
    Node {
        padding: UiRect::axes(px(theme.button_padding), px(theme.button_padding / 2.0)),
        border: UiRect::all(px(theme.slot_border)),
        border_radius: BorderRadius::MAX,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    }
}

/// A button showing `label`, ready to spawn.
pub fn button(theme: &UiTheme, label: impl Into<String>) -> impl Bundle {
    (
        UiButton,
        button_node(theme),
        BackgroundColor(theme.button),
        BorderColor::all(theme.button_edge),
        children![(
            Text::new(label),
            theme.text_font(),
            TextColor(theme.text),
            TextLayout::no_wrap(),
            // Picking finds the button itself.
            Pickable::IGNORE,
        )],
    )
}

/// A [`Plain`] button showing `label` in the big font, ready to spawn.
pub fn plain_button(theme: &UiTheme, label: impl Into<String>) -> impl Bundle {
    (
        UiButton,
        Plain,
        Node {
            padding: UiRect::vertical(px(theme.button_padding / 2.0)),
            ..default()
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
        children![(
            Text::new(label),
            theme.big_font(),
            TextColor(theme.text),
            TextLayout::no_wrap(),
            Pickable::IGNORE,
        )],
    )
}

/// The colors for how the button is: disabled, held down, hovered or at
/// rest.
pub fn button_colors(
    theme: &UiTheme,
    hovered: bool,
    pressed: bool,
    disabled: bool,
) -> (Color, Color, Color) {
    if disabled {
        (theme.slot, theme.slot_edge, theme.text_dim)
    } else if pressed {
        (theme.button_pressed, theme.slot_hovered, theme.text)
    } else if hovered {
        (theme.button_hovered, theme.slot_hovered, theme.text)
    } else {
        (theme.button, theme.button_edge, theme.text)
    }
}

/// [`button_colors`] for a [`Prominent`] one.
fn prominent_colors(theme: &UiTheme, hovered: bool, pressed: bool) -> (Color, Color, Color) {
    let edge = if hovered || pressed {
        theme.slot_hovered
    } else {
        theme.slot_selected
    };
    let fill = if pressed {
        theme.slot_selected.darker(0.1)
    } else {
        theme.slot_selected
    };
    (fill, edge, theme.text_on_selected)
}

/// [`button_colors`] for a [`Plain`] one.
fn plain_colors(theme: &UiTheme, hovered: bool, pressed: bool) -> (Color, Color, Color) {
    let text = if hovered || pressed {
        theme.slot_selected
    } else {
        theme.text
    };
    (Color::NONE, Color::NONE, text)
}

fn style_buttons(
    theme: Res<UiTheme>,
    mut buttons: Query<
        (
            &Hovered,
            Has<Pressed>,
            Has<InteractionDisabled>,
            Has<Prominent>,
            Has<Plain>,
            Has<Faded>,
            &mut BackgroundColor,
            &mut BorderColor,
            &Children,
        ),
        With<UiButton>,
    >,
    mut labels: Query<&mut TextColor>,
) {
    for (
        hovered,
        pressed,
        disabled,
        prominent,
        plain,
        faded,
        mut background,
        mut border,
        children,
    ) in &mut buttons
    {
        let (fill, edge, text) = if plain && !disabled {
            plain_colors(&theme, hovered.get(), pressed)
        } else if prominent && !disabled {
            prominent_colors(&theme, hovered.get(), pressed)
        } else {
            let (fill, edge, text) = button_colors(&theme, hovered.get(), pressed, disabled);
            (fill, edge, if faded { theme.text_dim } else { text })
        };
        background.set_if_neq(BackgroundColor(fill));
        border.set_if_neq(BorderColor::all(edge));
        for &child in children {
            if let Ok(mut color) = labels.get_mut(child) {
                color.set_if_neq(TextColor(text));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_shows_how_it_is() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .add_plugins(ButtonPlugin);
        let theme = UiTheme::default();
        let button = app.world_mut().spawn(button(&theme, "Done")).id();
        let look = |app: &App| {
            let world = app.world();
            let label = world.get::<Children>(button).unwrap()[0];
            (
                world.get::<BackgroundColor>(button).unwrap().0,
                world.get::<TextColor>(label).unwrap().0,
            )
        };
        app.update();
        assert_eq!(look(&app), (theme.button, theme.text));
        app.world_mut().entity_mut(button).insert(Hovered(true));
        app.update();
        assert_eq!(look(&app), (theme.button_hovered, theme.text));
        app.world_mut().entity_mut(button).insert(Pressed);
        app.update();
        assert_eq!(look(&app), (theme.button_pressed, theme.text));
        app.world_mut()
            .entity_mut(button)
            .insert(InteractionDisabled);
        app.update();
        assert_eq!(look(&app), (theme.slot, theme.text_dim));
        // A prominent one is filled, but not while it's disabled.
        app.world_mut().entity_mut(button).insert(Prominent);
        app.update();
        assert_eq!(look(&app), (theme.slot, theme.text_dim));
        app.world_mut()
            .entity_mut(button)
            .remove::<(InteractionDisabled, Pressed)>();
        app.update();
        assert_eq!(look(&app), (theme.slot_selected, theme.text_on_selected));
        // A plain one is only its words, lit while the pointer's on it.
        app.world_mut().entity_mut(button).insert(Plain);
        app.update();
        assert_eq!(look(&app), (Color::NONE, theme.slot_selected));
        app.world_mut().entity_mut(button).insert(Hovered(false));
        app.update();
        assert_eq!(look(&app), (Color::NONE, theme.text));
    }
}
