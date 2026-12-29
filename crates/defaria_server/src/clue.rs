//! Players finding clues (`defaria_core::clue`): every way a clue is
//! found goes through [`FindClue`], which adds it to the player's
//! [`ClueLog`] and, if it's new, says so ([`ClueFound`], for main
//! scripts' `on_clue_found`). The log is sent to the player's client as
//! they join and when it changes; their journal shows it.
//!
//! - Reading: using (right click) a block a clue's `read` matches finds
//!   it, and opens the journal at it (`ServerMessage::ReadClue`), found
//!   before or not. It's a step of a use ([`UseStep::Read`]), after a
//!   block's script's and before a machine's screen; Shift sneaks past
//!   it, to place.
//! - Analysing: using an item a clue's `analyse` matches, in hand, finds
//!   it, and keeps the item ([`UseStep::Item`], with analysing an item
//!   that teaches recipes, which says what it taught too).
//! - Scripts: `player:find_clue(id)` (`script::api::player`).
//! - The `clue` command finds one, and `clues` says which are found.
//!
//! Powering a structure finds nothing on its own: a machine's script
//! (`on_tick`) finds a clue for the players near it.
//!
//! Every player has a [`ClueLog`]; `inventory::player` gives them the
//! one they had and saves it.

use bevy::prelude::*;

use crate::server::Connection;
use defaria_core::{
    clue::ClueLog,
    content::Content,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    net::ServerMessage,
    player::Player,
    use_action::{UseAction, UseStep},
    world::{Chunk, ChunkMap, ChunkReader},
};

pub struct CluePlugin;

impl Plugin for CluePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ClueLog>()
            .add_message::<FindClue>()
            .add_message::<ClueFound>()
            .register_required_components::<Player, ClueLog>()
            .add_systems(
                Update,
                (
                    read_blocks.in_set(UseStep::Read),
                    analyse_items
                        .in_set(UseStep::Item)
                        .before(crate::recipe_knowledge::analyse_items),
                ),
            )
            .add_systems(Last, (find_clues, send_clues).chain().in_set(ClueSystems));
    }
}

/// Where clues are found and sent.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClueSystems;

/// Player `player` finds clue `clue` (an index into `Content::clues`),
/// found before or not.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindClue {
    pub player: Entity,
    pub clue: usize,
}

/// Player `player` found clue `clue` (an index into `Content::clues`)
/// that they hadn't before.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClueFound {
    pub player: Entity,
    pub clue: usize,
}

/// Reads the block each player uses, if a clue's `read` matches it:
/// finds its clues, opens the journal at the first, and claims the use.
fn read_blocks(
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&'static Chunk>,
    mut players: Query<(Entity, &mut UseAction, Option<&mut Connection>)>,
    mut find: MessageWriter<FindClue>,
) {
    if content.clues_read.is_empty() {
        return;
    }
    let reader = ChunkReader::new(&map, &chunks);
    for (player, mut action, connection) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        let Some(hit) = using.target.filter(|_| !using.sneak) else {
            continue;
        };
        let Some(clues) = (reader.get(hit.block)).and_then(|state| content.clues_read.get(&state))
        else {
            continue;
        };
        // Read: nothing is placed against it.
        action.claim();
        for &clue in clues {
            find.write(FindClue { player, clue });
        }
        if let (Some(mut connection), Some(&first)) = (connection, clues.first()) {
            let id = content.clues[first].id.clone();
            connection.send(ServerMessage::ReadClue(id));
        }
    }
}

/// Analyses the item in hand of each player using one a clue's `analyse`
/// matches, finding its clues, and claims the use unless the item
/// teaches recipes too, for analysing it for those to claim.
fn analyse_items(
    content: Res<Content>,
    mut players: Query<(
        Entity,
        &mut UseAction,
        &Hotbar,
        &ActiveSlot,
        &Inventory,
        Option<&GameMode>,
    )>,
    mut find: MessageWriter<FindClue>,
) {
    if content.clues_analysed.is_empty() {
        return;
    }
    for (player, mut action, hotbar, active, inventory, mode) in &mut players {
        if action.pending().is_none() {
            continue;
        }
        let Some(item) = hotbar.item(*active) else {
            continue;
        };
        let Some(clues) = content.clues_analysed.get(&item) else {
            continue;
        };
        // In survival, only one they have.
        let creative = mode.is_some_and(|mode| mode.is_creative());
        if !creative && hotbar.count(active.0, inventory) == 0 {
            continue;
        }
        let teaches = content
            .item_of(item)
            .is_some_and(|def| !def.teaches.is_empty());
        if !teaches {
            action.claim();
        }
        for &clue in clues {
            find.write(FindClue { player, clue });
        }
    }
}

/// Adds the clues found to the players' logs, and says which are new.
fn find_clues(
    mut finds: MessageReader<FindClue>,
    content: Res<Content>,
    mut logs: Query<&mut ClueLog>,
    mut found: MessageWriter<ClueFound>,
) {
    for &FindClue { player, clue } in finds.read() {
        let (Ok(mut log), Some(def)) = (logs.get_mut(player), content.clues.get(clue)) else {
            continue;
        };
        // Only marked changed (and sent) when it's new.
        if !log.knows(&def.id) && log.find(&def.id) {
            found.write(ClueFound { player, clue });
        }
    }
}

/// Sends each player's log to their client as it joins, and when it
/// changes.
fn send_clues(mut players: Query<(&mut Connection, Ref<ClueLog>)>) {
    for (mut connection, log) in &mut players {
        if log.is_changed() {
            connection.send(ServerMessage::Clues((*log).clone()));
        }
    }
}

/// What the `clues` command says: the clues found, by title and id, and
/// how many there are.
pub fn report(log: &ClueLog, content: &Content) -> String {
    let found: Vec<String> = (content.clues.iter())
        .filter(|clue| log.knows(&clue.id))
        .map(|clue| format!("{} ({})", clue.title, clue.id))
        .collect();
    let mut lines = Vec::new();
    if found.is_empty() {
        lines.push("no clues found".to_owned());
    } else {
        lines.push(found.join(", "));
    }
    lines.push(format!(
        "{} of {} clues found",
        found.len(),
        content.clues.len()
    ));
    lines.join("; ")
}

/// The `clues` command: player `player`'s [`report`].
pub fn report_player(world: &World, player: Entity) -> Result<String, String> {
    let log = (world.get::<ClueLog>(player)).ok_or("clues: the player has no journal")?;
    Ok(report(log, world.resource::<Content>()))
}

/// The `clue` command: player `player` finds clue `id`, as a script's
/// `player:find_clue` does, this frame.
pub fn find_player(world: &mut World, player: Entity, id: &str) -> Result<String, String> {
    let content = world.resource::<Content>();
    let clue = (content.clue_index(id)).ok_or_else(|| format!("there's no clue `{id}`"))?;
    let title = content.clues[clue].title.clone();
    let known = (world.get::<ClueLog>(player))
        .ok_or("clue: the player has no journal")?
        .knows(id);
    if known {
        return Err(format!("`{id}` is found already"));
    }
    world.write_message(FindClue { player, clue });
    Ok(format!("found {title}"))
}

#[cfg(test)]
mod tests;
