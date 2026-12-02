//! A line at the top left of the HUD while the local player flies
//! through blocks ([`Player::noclip`], N while flying in creative), so
//! it's clear why walls don't stop it.

use bevy::prelude::*;

use crate::ui::UiTheme;
use defaria_core::player::{LocalPlayer, Player};

/// What the line says.
pub const NOCLIP_TEXT: &str = "Flying through blocks (N)";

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

fn spawn_label(mut commands: Commands, theme: Res<UiTheme>) {
    commands.spawn((
        Name::new("Noclip label"),
        NoclipLabel,
        Text::new(NOCLIP_TEXT),
        theme.text_font(),
        TextColor(Color::WHITE),
        TextShadow {
            offset: Vec2::splat(1.0),
            ..default()
        },
        Node {
            position_type: PositionType::Absolute,
            top: px(theme.slot_gap * 2.0),
            left: px(theme.slot_gap * 2.0),
            ..default()
        },
        Visibility::Hidden,
        Pickable::IGNORE,
    ));
}

/// Shows the line while the local player flies through blocks: hidden in
/// the menus, where there's no local player.
fn show_label(
    players: Query<&Player, With<LocalPlayer>>,
    mut labels: Query<&mut Visibility, With<NoclipLabel>>,
) {
    let on = players.iter().any(|player| player.noclip);
    let wanted = if on {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for mut visibility in &mut labels {
        visibility.set_if_neq(wanted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::DVec3;
    use defaria_core::player::{Look, local_player};

    fn shown(app: &mut App) -> Visibility {
        let mut labels = app
            .world_mut()
            .query_filtered::<&Visibility, With<NoclipLabel>>();
        *labels.single(app.world()).unwrap()
    }

    /// The line shows while the local player flies through blocks, and
    /// only then.
    #[test]
    fn the_label_follows_noclip() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiTheme>()
            .add_plugins(NoclipHudPlugin);
        app.update();
        assert_eq!(shown(&mut app), Visibility::Hidden, "no player");
        let player = app
            .world_mut()
            .spawn(local_player(DVec3::ZERO, Look::default()))
            .id();
        app.update();
        assert_eq!(shown(&mut app), Visibility::Hidden);
        app.world_mut().get_mut::<Player>(player).unwrap().noclip = true;
        app.update();
        assert_eq!(shown(&mut app), Visibility::Inherited);
        app.world_mut().get_mut::<Player>(player).unwrap().noclip = false;
        app.update();
        assert_eq!(shown(&mut app), Visibility::Hidden);
    }
}
