//! Which recipes each player knows, kept up as their inventory changes
//! (see `defaria_core::recipe_knowledge` for the rule), and sent to their
//! client when it changes.
//!
//! Analysing an item teaches the recipes it names in `teaches`: using it
//! (right click) with it in hand learns them, saying in chat what was
//! learned, or that there's nothing new; in creative, nothing. The item
//! is kept. It's a step of a use ([`UseStep::Item`]), after every
//! block's; an item that teaches does nothing else on use (content checks
//! it has no script, food, action or block).

use bevy::prelude::*;

use crate::server::Connection;
use defaria_core::{
    chat::{ChatKind, ChatLine},
    content::{Content, ItemState},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    net::ServerMessage,
    player::Player,
    recipe_knowledge::{KnownRecipes, RecipeKnowledge},
    use_action::{UseAction, UseStep},
};

pub struct RecipeKnowledgePlugin;

impl Plugin for RecipeKnowledgePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<RecipeKnowledge>()
            .register_type::<KnownRecipes>()
            .register_required_components::<Player, RecipeKnowledge>()
            .register_required_components::<Player, KnownRecipes>()
            .add_systems(
                Update,
                (analyse_items.in_set(UseStep::Item), learn_from_inventory).chain(),
            )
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

/// Analyses the item in hand of each player using one that teaches
/// recipes, learning them, and claims the use.
pub(crate) fn analyse_items(
    content: Res<Content>,
    mut players: Query<(
        &mut UseAction,
        &Hotbar,
        &ActiveSlot,
        &Inventory,
        Option<&GameMode>,
        &mut RecipeKnowledge,
        Option<&mut Connection>,
    )>,
) {
    for (mut action, hotbar, active, inventory, mode, mut knowledge, connection) in &mut players {
        if action.pending().is_none() {
            continue;
        }
        let Some(item) = hotbar.item(*active) else {
            continue;
        };
        let Some(def) = content.item_of(item).filter(|def| !def.teaches.is_empty()) else {
            continue;
        };
        // Creative knows every recipe, and what it learns would stay for
        // survival: it learns nothing. In survival, only one they have.
        let creative = mode.is_some_and(|mode| mode.is_creative());
        if !creative && hotbar.count(active.0, inventory) == 0 {
            continue;
        }
        action.claim();
        let new: Vec<String> = (def.teaches.iter())
            .filter(|id| !knowledge.learned.contains(*id))
            .cloned()
            .collect();
        let name = content.item_name(item).unwrap_or_default();
        let text = if creative {
            "Analysing teaches nothing in creative, which knows every recipe".to_owned()
        } else if new.is_empty() {
            format!("Nothing new to learn from the {name}")
        } else {
            let names = learned_names(&content, &new);
            knowledge.learned.extend(new);
            format!("Analysing the {name} taught you: {}", names.join(", "))
        };
        if let Some(mut connection) = connection {
            connection.send(ServerMessage::Chat(ChatLine {
                kind: ChatKind::Notice,
                from: None,
                text,
            }));
        }
    }
}

/// What the recipes `ids` make, a recipe file at a time: its first
/// combination's first item output (or what a repair mends), and how
/// many more combinations there are.
fn learned_names(content: &Content, ids: &[String]) -> Vec<String> {
    let mut files: Vec<(&str, ItemState, usize)> = Vec::new();
    for recipe in ids.iter().filter_map(|id| content.recipe(id)) {
        let item = (recipe.item_outputs().next().map(|output| output.item))
            .or_else(|| recipe.repair.as_ref()?.items.first().copied());
        let Some(item) = item else {
            continue;
        };
        match files
            .iter_mut()
            .find(|(file, ..)| *file == recipe.template())
        {
            Some((.., more)) => *more += 1,
            None => files.push((recipe.template(), item, 0)),
        }
    }
    files
        .into_iter()
        .map(|(_, item, more)| {
            let name = content.item_name(item).unwrap_or_default();
            match more {
                0 => name.to_owned(),
                more => format!("{name} (and {more} more like it)"),
            }
        })
        .collect()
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
