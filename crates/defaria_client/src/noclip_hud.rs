//! A line at the top right of the HUD (under the `readouts`) while the local player flies
//! through blocks ([`Player::noclip`], N while flying in creative), so
//! it's clear why walls don't stop it.

use bevy::prelude::*;

use crate::{
    readouts::{HudCorner, corner_line, show_line},
    ui::UiTheme,
};
use defaria_core::player::{LocalPlayer, Player};

/// What the line says.
pub const NOCLIP_TEXT: &str = "Flying through blocks (N to stop)";

pub struct NoclipHudPlugin;

impl Plugin for NoclipHudPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<NoclipLabel>()
            .add_systems(Startup, spawn_label)
            .add_systems(Update, show_label);
    }
}

/// The line's text entity.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
pub struct NoclipLabel;

fn spawn_label(
    mut commands: Commands,
    theme: Res<UiTheme>,
    corner: Single<Entity, With<HudCorner>>,
) {
    commands.entity(*corner).with_child((
        Name::new("Noclip label"),
        NoclipLabel,
        corner_line(&theme, NOCLIP_TEXT),
    ));
}

/// Shows the line while the local player flies through blocks: hidden in
/// the menus, where there's no local player.
fn show_label(
    players: Query<&Player, With<LocalPlayer>>,
    mut labels: Query<&mut Node, With<NoclipLabel>>,
) {
    let on = players.iter().any(|player| player.noclip);
    for mut node in &mut labels {
        show_line(&mut node, on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{readouts::ReadoutsPlugin, settings::PlayerSettings};
    use bevy::math::DVec3;
    use defaria_core::player::{Look, local_player};

    fn shown(app: &mut App) -> bool {
        let mut labels = app.world_mut().query_filtered::<&Node, With<NoclipLabel>>();
        labels.single(app.world()).unwrap().display != Display::None
    }

    /// The line shows while the local player flies through blocks, and
    /// only then.
    #[test]
    fn the_label_follows_noclip() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .init_resource::<PlayerSettings>()
            .add_plugins((ReadoutsPlugin, NoclipHudPlugin));
        app.update();
        assert!(!shown(&mut app), "no player");
        let player = app
            .world_mut()
            .spawn(local_player(DVec3::ZERO, Look::default()))
            .id();
        app.update();
        assert!(!shown(&mut app));
        app.world_mut().get_mut::<Player>(player).unwrap().noclip = true;
        app.update();
        assert!(shown(&mut app));
        app.world_mut().get_mut::<Player>(player).unwrap().noclip = false;
        app.update();
        assert!(!shown(&mut app));
    }
}
