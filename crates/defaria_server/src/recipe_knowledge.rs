//! Which recipes each player knows, kept up as their inventory changes
//! (see `defaria_core::recipe_knowledge` for the rule), and sent to their
//! client when it changes.

use bevy::prelude::*;

use crate::server::Connection;
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    inventory::Inventory,
    net::ServerMessage,
    player::Player,
    recipe_knowledge::{KnownRecipes, RecipeKnowledge},
};

pub struct RecipeKnowledgePlugin;

impl Plugin for RecipeKnowledgePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<RecipeKnowledge>()
            .register_type::<KnownRecipes>()
            .register_required_components::<Player, RecipeKnowledge>()
            .register_required_components::<Player, KnownRecipes>()
            .add_systems(Update, learn_from_inventory)
            .add_systems(Last, send_known);
    }
}

/// Notes what each survival player's inventory holds as carried, and
/// works out what they know again when that or what they've learned
/// changes. What a creative player takes from the catalog teaches
/// nothing.
fn learn_from_inventory(
    content: Res<Content>,
    mut players: Query<
        (
            &Inventory,
            Option<&GameMode>,
            &mut RecipeKnowledge,
            &mut KnownRecipes,
        ),
        Or<(Changed<Inventory>, Changed<RecipeKnowledge>)>,
    >,
) {
    for (inventory, mode, mut knowledge, mut known) in &mut players {
        // Only marked changed (and saved, sent) when something's new.
        let creative = mode.is_some_and(|mode| mode.is_creative());
        if !creative
            && knowledge
                .bypass_change_detection()
                .carry(&content, inventory)
        {
            knowledge.set_changed();
        }
        if knowledge.is_changed() {
            known.set_if_neq(KnownRecipes(knowledge.known(&content)));
        }
    }
}

/// Sends each player the recipes they know as they join, and when that
/// changes.
fn send_known(mut players: Query<(&mut Connection, Ref<KnownRecipes>)>) {
    for (mut connection, known) in &mut players {
        if known.is_changed() {
            let ids = known.0.iter().cloned().collect();
            connection.send(ServerMessage::KnownRecipes(ids));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{content::fixture, inventory::ItemStack};

    /// A player's known recipes grow as items arrive, and only then.
    #[test]
    fn known_recipes_follow_the_inventory() {
        let content = fixture();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .add_systems(Update, learn_from_inventory);
        let player = app
            .world_mut()
            .spawn((
                Inventory::new(),
                RecipeKnowledge::default(),
                KnownRecipes::default(),
            ))
            .id();
        app.update();
        let sticks = "fixture:sticks[wood=fixture:oak]";
        let known = |app: &App| app.world().get::<KnownRecipes>(player).unwrap().0.clone();
        assert!(!known(&app).contains(sticks));
        let log = content
            .item("fixture:log")
            .unwrap()
            .state(&[("wood", "fixture:oak")])
            .unwrap();
        app.world_mut()
            .get_mut::<Inventory>(player)
            .unwrap()
            .add(content, ItemStack::new(log, 1));
        app.update();
        assert!(known(&app).contains(sticks));
        // In creative, what's taken teaches nothing.
        app.world_mut()
            .entity_mut(player)
            .insert(GameMode::Creative);
        let stone = content.default_item("fixture:stone").unwrap();
        app.world_mut()
            .get_mut::<Inventory>(player)
            .unwrap()
            .add(content, ItemStack::new(stone, 1));
        app.update();
        let carried = |app: &App| {
            app.world()
                .get::<RecipeKnowledge>(player)
                .unwrap()
                .carried
                .len()
        };
        assert_eq!(carried(&app), 1);
        app.world_mut()
            .entity_mut(player)
            .insert(GameMode::Survival);
        app.world_mut()
            .get_mut::<Inventory>(player)
            .unwrap()
            .set_changed();
        app.update();
        assert_eq!(carried(&app), 2, "noted once back in survival");
        // Learned outright.
        let pickaxe = "fixture:smelt_ore[ore=fixture:iron]";
        assert!(!known(&app).contains(pickaxe));
        app.world_mut()
            .get_mut::<RecipeKnowledge>(player)
            .unwrap()
            .learned
            .insert(pickaxe.to_owned());
        app.update();
        assert!(known(&app).contains(pickaxe));
    }
}
