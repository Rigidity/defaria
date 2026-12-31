//! The game mode key (C unless rebound) switches the local player between creative and survival while
//! playing (see `game_mode`).

use bevy::prelude::*;

use crate::{
    input::actions::Actions,
    net::ToServer,
    ui::{playing, typing},
};
use defaria_core::{
    game_mode::{GameModeSystems, ground_in_survival},
    net::ClientMessage,
    settings::Action,
};

pub struct GameModeInputPlugin;

impl Plugin for GameModeInputPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            switch_mode
                .run_if(playing)
                .run_if(not(typing))
                .before(GameModeSystems),
        )
        // The server's, predicted: no flying in survival. As soon as a
        // new mode arrives, before the physics steps that predict with it,
        // as the server does.
        .add_systems(
            PreUpdate,
            ground_in_survival
                .after(crate::net::ReceiveSystems)
                .before(crate::prediction::ReconcileSystems),
        );
    }
}

/// The game mode key (C unless rebound) asks the server to switch
/// between creative and survival.
fn switch_mode(actions: Actions, mut to_server: MessageWriter<ToServer>) {
    if actions.just_pressed(Action::GameMode) {
        to_server.write(ToServer(ClientMessage::ToggleGameMode));
    }
}
