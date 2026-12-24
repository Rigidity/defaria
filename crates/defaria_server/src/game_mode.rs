//! A player's game mode taking effect on the server: the weight limit
//! that goes with it, and flying only in creative. The modes and their rules are
//! `defaria_core::game_mode`.

use bevy::prelude::*;
use defaria_core::{
    content::Content,
    game_mode::{GameMode, GameModeSystems, ground_in_survival},
    inventory::Inventory,
};

pub struct GameModePlugin;

impl Plugin for GameModePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<GameMode>().add_systems(
            Update,
            (limit_weight, ground_in_survival).in_set(GameModeSystems),
        );
    }
}

/// The player's weight limit: none in creative.
fn limit_weight(
    content: Res<Content>,
    mut players: Query<(&GameMode, &mut Inventory), Changed<GameMode>>,
) {
    for (mode, mut inventory) in &mut players {
        let limit = (!mode.is_creative()).then_some(content.player_rules().max_weight);
        if inventory.max_weight != limit {
            inventory.max_weight = limit;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::testing::test_content;

    /// A survival player carries as much as the planet's player says, and
    /// a creative one anything.
    #[test]
    fn the_weight_limit_is_the_planets_players() {
        let content =
            test_content(&[("patches/fixture/players/human.json5", "{ max_weight: 120 }")]);
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, GameModePlugin))
            .insert_resource(content);
        let player = app
            .world_mut()
            .spawn((GameMode::Survival, Inventory::new()))
            .id();
        app.update();
        let limit = |app: &App| app.world().get::<Inventory>(player).unwrap().max_weight;
        assert_eq!(limit(&app), Some(120.0));
        *app.world_mut().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
        app.update();
        assert_eq!(limit(&app), None);
    }
}
