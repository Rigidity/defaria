//! What the machine under the crosshair says it's doing: "Raining: 60%".
//! The server says ([`ServerMessage::LookedAt`]) what its script set
//! (`m:set_status`), as it changes and as the player looks at another
//! block, so a machine with no screen can say it too. Shown under the
//! crosshair, below the mining hint, while no screen is open.

use bevy::prelude::*;

use crate::{
    net::FromServer,
    session::GameState,
    ui::{UiScreen, UiTheme, playing},
};
use defaria_core::net::ServerMessage;

/// How far under the middle of the screen it is, in pixels: under the
/// line the mining hint takes.
const BELOW: f32 = 44.0;

pub struct LookedAtPlugin;

impl Plugin for LookedAtPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<LookedAtText>()
            .add_message::<FromServer>()
            .add_systems(OnEnter(GameState::Playing), spawn_line)
            .add_systems(Update, show_line.run_if(in_state(GameState::Playing)));
    }
}

/// The line under the crosshair.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct LookedAtText;

fn spawn_line(mut commands: Commands, theme: Res<UiTheme>) {
    commands.spawn((
        Name::new("Looked at"),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            top: percent(50),
            justify_content: JustifyContent::Center,
            ..default()
        },
        Pickable::IGNORE,
        DespawnOnExit(GameState::Playing),
        children![(
            LookedAtText,
            Text::default(),
            theme.text_font(),
            TextColor(Color::WHITE),
            // Dark behind it: what's looked at is often lit, or on fire.
            BackgroundColor(theme.panel),
            Node {
                margin: UiRect::top(px(BELOW)),
                padding: UiRect::axes(px(6), px(3)),
                ..default()
            },
            Visibility::Hidden,
            Pickable::IGNORE,
        )],
    ));
}

/// Shows what the server last said, if anything, but not over a screen.
fn show_line(
    mut messages: MessageReader<FromServer>,
    screens: Query<(), With<UiScreen>>,
    mut lines: Query<(&mut Text, &mut Visibility), With<LookedAtText>>,
) {
    let playing = playing(screens);
    let said = messages
        .read()
        .filter_map(|FromServer(message)| match message {
            ServerMessage::LookedAt(status) => Some(status),
            _ => None,
        })
        .last();
    for (mut text, mut visibility) in &mut lines {
        if let Some(status) = said {
            text.set_if_neq(Text(status.0.clone()));
        }
        visibility.set_if_neq(if playing && !text.0.is_empty() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::state::app::StatesPlugin;
    use defaria_core::machine::MachineStatus;

    /// The line is what the server last said, hidden once it says nothing
    /// and while a screen is open.
    #[test]
    fn shows_what_the_server_says_but_not_over_a_screen() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin, LookedAtPlugin))
            .init_resource::<UiTheme>()
            .insert_state(GameState::Playing);
        app.update();
        let shown = |app: &mut App| {
            app.update();
            let mut lines = app
                .world_mut()
                .query_filtered::<(&Text, &Visibility), With<LookedAtText>>();
            let (text, visibility) = lines.single(app.world()).unwrap();
            (text.0.clone(), *visibility)
        };
        let say = |app: &mut App, text: &str| {
            let said = ServerMessage::LookedAt(MachineStatus::of(text));
            app.world_mut().write_message(FromServer(said));
        };
        assert_eq!(shown(&mut app), (String::new(), Visibility::Hidden));
        say(&mut app, "Too dark");
        assert_eq!(shown(&mut app), ("Too dark".into(), Visibility::Inherited));
        assert_eq!(shown(&mut app).0, "Too dark");
        let screen = app.world_mut().spawn(UiScreen).id();
        assert_eq!(shown(&mut app).1, Visibility::Hidden);
        app.world_mut().despawn(screen);
        assert_eq!(shown(&mut app), ("Too dark".into(), Visibility::Inherited));
        say(&mut app, "");
        assert_eq!(shown(&mut app), (String::new(), Visibility::Hidden));
    }
}
