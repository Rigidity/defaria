//! Private location updates from the server. Keep the readout on the player
//! so it disappears with them when leaving a world.
use crate::{net::FromServer, sound::PlaySound, ui::UiTheme};
use bevy::prelude::*;
use defaria_core::{
    content::{Content, GameSound},
    net::ServerMessage,
    player::LocalPlayer,
};

pub struct ArrivalPlugin;
impl Plugin for ArrivalPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn).add_systems(Update, show);
    }
}

pub use defaria_core::net::Region;

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Arrival {
    left: f32,
    duration: f32,
    first: bool,
}

/// The top of the title, as a percentage of the screen height. The
/// crosshair panel makes room for it while it's showing.
pub(crate) const TOP_PERCENT: f32 = 36.0;

impl Arrival {
    pub(crate) fn showing(&self) -> bool {
        self.left > 0.
    }
}

fn spawn(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                top: percent(TOP_PERCENT),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_child((
            Arrival::default(),
            Text::default(),
            TextFont::default(),
            TextColor(Color::NONE),
            BackgroundColor(Color::NONE),
            Node {
                padding: UiRect::axes(px(18), px(5)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            Pickable::IGNORE,
        ));
}

pub(crate) fn show(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    mut sounds: MessageWriter<PlaySound>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    time: Res<Time>,
    player: Option<Single<Entity, With<LocalPlayer>>>,
    mut title: Single<(
        &mut Arrival,
        &mut Text,
        &mut TextFont,
        &mut TextColor,
        &mut BackgroundColor,
    )>,
) {
    let (state, text, font, color, bg) = &mut *title;
    for FromServer(message) in messages.read() {
        let Some(player) = player.as_deref() else {
            continue;
        };
        match message {
            ServerMessage::Planet { .. } | ServerMessage::Died(_) => {
                commands.entity(*player).remove::<Region>();
                state.left = 0.;
            }
            ServerMessage::Biome(Some(region)) => {
                commands.entity(*player).insert(region.clone());
            }
            ServerMessage::Biome(None) => {
                commands.entity(*player).remove::<Region>();
            }
            ServerMessage::Arrival { title, first } => {
                state.first = *first;
                state.duration = if *first { 3.2 } else { 2. };
                state.left = state.duration;
                text.0.clone_from(title);
                **font = if *first {
                    theme.big_font()
                } else {
                    theme.text_font()
                };
                if *first && let Some(sound) = content.game_sound(GameSound::Discovery) {
                    sounds.write(PlaySound { sound, at: None });
                }
            }
            _ => {}
        }
    }
    if player.is_none() {
        state.left = 0.;
    }
    if state.left <= 0. && color.0.alpha() == 0. {
        return;
    }
    state.left = (state.left - time.delta_secs()).max(0.);
    let fade = (state.left / 0.65)
        .min((state.duration - state.left) / 0.3)
        .min(1.);
    let alpha = fade * if state.first { 1. } else { 0.78 };
    color.0 = theme.text.with_alpha(alpha);
    bg.0 = theme.pod.with_alpha(theme.pod.alpha() * alpha);
}
