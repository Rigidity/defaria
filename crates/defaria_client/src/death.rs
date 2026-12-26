//! The death screen: when the server says the player died
//! (`ServerMessage::Died`), whatever screens were open close and this
//! one opens, saying how, until **Respawn** asks the server to bring them
//! back (`ClientMessage::Respawn`) where players start. Escape doesn't
//! close it.

use bevy::{
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};

use crate::{
    net::{FromServer, ToServer},
    session::GameState,
    ui::{
        UiScreen, UiTheme, button,
        screen::{CloseScreens, StaysOnEscape},
    },
};
use defaria_core::net::{ClientMessage, ServerMessage};

pub struct DeathPlugin;

impl Plugin for DeathPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<DeathScreen>()
            .add_systems(Update, open_death_screen.in_set(CloseScreens));
    }
}

/// The death screen's root.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(UiScreen, StaysOnEscape)]
pub struct DeathScreen;

/// The death screen's **Respawn** button.
#[derive(Component, Debug, Clone, Copy)]
pub struct RespawnButton;

fn open_death_screen(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    theme: Res<UiTheme>,
    open: Query<(), With<DeathScreen>>,
    screens: Query<Entity, (With<UiScreen>, Without<StaysOnEscape>)>,
) {
    let mut died = None;
    for FromServer(message) in messages.read() {
        if let ServerMessage::Died(how) = message {
            died = Some(how.clone());
        }
    }
    let Some(how) = died else {
        return;
    };
    if !open.is_empty() {
        return;
    }
    for screen in &screens {
        commands.entity(screen).try_despawn();
    }
    spawn_death_screen(&mut commands, &theme, &how);
}

/// Spawns the death screen, saying `how` the player died.
pub fn spawn_death_screen(commands: &mut Commands, theme: &UiTheme, how: &str) {
    commands
        .spawn((
            Name::new("Death screen"),
            DeathScreen,
            DespawnOnExit(GameState::Playing),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(theme.health.with_alpha(0.35)),
            // Over the HUD.
            GlobalZIndex(1),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    padding: UiRect::all(px(theme.panel_padding)),
                    border: UiRect::all(px(theme.panel_edge)),
                    border_radius: BorderRadius::all(px(theme.panel_radius)),
                    row_gap: px(10),
                    min_width: px(260),
                    ..default()
                },
                BackgroundColor(theme.panel),
                BorderColor::all(theme.panel_border),
            ))
            .with_children(|panel| {
                let centred = || Node {
                    align_self: AlignSelf::Center,
                    ..default()
                };
                panel.spawn((
                    Text::new("You died"),
                    theme.title_font(),
                    TextColor(theme.text),
                    centred(),
                ));
                panel.spawn((
                    Text::new(how),
                    theme.text_font(),
                    TextColor(theme.text_dim),
                    centred(),
                ));
                panel
                    .spawn((
                        Name::new("Respawn"),
                        RespawnButton,
                        button(theme, "Respawn"),
                    ))
                    .observe(respawn);
            });
        });
}

/// **Respawn** asks the server to bring the player back, and closes the
/// screen.
fn respawn(
    click: On<PointerClick>,
    mut commands: Commands,
    screens: Query<Entity, With<DeathScreen>>,
    mut to_server: MessageWriter<ToServer>,
) {
    // The left button only (Bevy's buttons take any).
    if click.button != PointerButton::Primary {
        return;
    }
    to_server.write(ToServer(ClientMessage::Respawn));
    for screen in &screens {
        commands.entity(screen).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{inventory_screen::screen::InventoryScreen, net::FromServer};

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .add_message::<FromServer>()
            .add_message::<ToServer>()
            .add_plugins(DeathPlugin);
        app
    }

    fn death_screens(app: &mut App) -> usize {
        let world = app.world_mut();
        world.query::<&DeathScreen>().iter(world).count()
    }

    /// Dying opens the death screen once, saying how, and closes what
    /// else was open.
    #[test]
    fn dying_opens_the_death_screen() {
        let mut app = app();
        let inventory = app.world_mut().spawn((InventoryScreen, UiScreen)).id();
        app.update();
        assert_eq!(death_screens(&mut app), 0);
        for _ in 0..2 {
            app.world_mut()
                .write_message(FromServer(ServerMessage::Died("Ada died".into())));
            app.update();
        }
        assert_eq!(death_screens(&mut app), 1);
        assert!(app.world().get_entity(inventory).is_err(), "closed");
        let texts: Vec<String> = {
            let world = app.world_mut();
            world
                .query::<&Text>()
                .iter(world)
                .map(|text| text.0.clone())
                .collect()
        };
        assert!(texts.contains(&"Ada died".to_string()), "{texts:?}");

        // Respawn's click is the end-to-end tests' (`headless::tests::stats`).
        let world = app.world_mut();
        let buttons = world.query::<&RespawnButton>().iter(world).count();
        assert_eq!(buttons, 1);
    }
}
