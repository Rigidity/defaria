//! Moving players' quests on (`defaria_core::quest`): each open quest's
//! goals counted as the player carries, makes, places and goes, a quest
//! done once all its goals are met, and its rewards given. Scripts
//! complete `script` goals (`player:complete`, `script::api::player`),
//! and mods' main scripts hear of quests done (`on_quest_done`);
//! the `quests` and `quest` commands report and complete them.
//!
//! Every player has a [`QuestLog`]; `inventory::player` gives them the
//! one they had and saves it.

use bevy::prelude::*;

use crate::{
    block_edit::{BlockEditSystems, Placed},
    crafting::{Crafted, give_back},
    server::Connection,
};
use defaria_core::{
    chat::{ChatKind, ChatLine},
    content::{Content, GoalKind, Quest},
    inventory::Inventory,
    net::ServerMessage,
    player::Player,
    quest::QuestLog,
};

pub struct QuestPlugin;

impl Plugin for QuestPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<QuestLog>()
            .add_message::<QuestDone>()
            .register_required_components::<Player, QuestLog>()
            .add_systems(
                Update,
                (
                    (count_made, count_placed, check_have, check_reach),
                    finish_quests,
                )
                    .chain()
                    .in_set(QuestSystems)
                    .after(BlockEditSystems),
            );
    }
}

/// A player finished a quest: an index into `Content::quests`.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuestDone {
    pub player: Entity,
    pub quest: usize,
}

/// Where goals are counted and quests finished.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct QuestSystems;

/// Adds `count` to each open quest's goals of `kind` that `counts` says
/// count it, as [`QuestLog::add`]. Changes `log` only if a count does.
fn add_to_goals(
    log: &mut Mut<QuestLog>,
    content: &Content,
    count: u32,
    counts: impl Fn(&GoalKind) -> bool,
) {
    let open: Vec<usize> = log.open(content).collect();
    for i in open {
        let quest = &content.quests[i];
        for (goal, def) in quest.goals.iter().enumerate() {
            if counts(&def.kind) && !log.is_met(quest, goal) {
                log.add(quest, goal, count);
            }
        }
    }
}

/// Counts what players make by hand towards `make` goals.
fn count_made(
    mut crafted: MessageReader<Crafted>,
    content: Res<Content>,
    mut logs: Query<&mut QuestLog>,
) {
    for made in crafted.read() {
        let Ok(mut log) = logs.get_mut(made.player) else {
            continue;
        };
        add_to_goals(
            &mut log,
            &content,
            made.count,
            |kind| matches!(kind, GoalKind::Make(states) if states.binary_search(&made.item).is_ok()),
        );
    }
}

/// Counts the blocks players place towards `place` goals.
fn count_placed(
    mut placed: MessageReader<Placed>,
    content: Res<Content>,
    mut logs: Query<&mut QuestLog>,
) {
    for placed in placed.read() {
        let Ok(mut log) = logs.get_mut(placed.player) else {
            continue;
        };
        add_to_goals(
            &mut log,
            &content,
            1,
            |kind| matches!(kind, GoalKind::Place(states) if states.binary_search(&placed.block).is_ok()),
        );
    }
}

/// Sets `have` goals to how many of their items the player carries, as
/// what they carry changes, and as quests open.
fn check_have(
    content: Res<Content>,
    mut players: Query<(&Inventory, &mut QuestLog), Or<(Changed<Inventory>, Changed<QuestLog>)>>,
) {
    for (inventory, mut log) in &mut players {
        let open: Vec<usize> = log.open(&content).collect();
        for i in open {
            let quest = &content.quests[i];
            for (goal, def) in quest.goals.iter().enumerate() {
                let GoalKind::Have(states) = &def.kind else {
                    continue;
                };
                if log.is_met(quest, goal) {
                    continue;
                }
                let held: u64 = (inventory.entries().iter())
                    .filter(|stack| states.binary_search(&stack.item).is_ok())
                    .map(|stack| stack.count as u64)
                    .sum();
                let held = held.min(u32::MAX as u64) as u32;
                // Only touched when it changes, or this would run again
                // every frame.
                if log.progress(quest, goal) != held.min(def.count) {
                    log.set(quest, goal, held);
                }
            }
        }
    }
}

/// Meets `reach` goals where the player's feet are there.
fn check_reach(content: Res<Content>, mut players: Query<(&Transform, &mut QuestLog)>) {
    if !(content.quests.iter()).any(|quest| {
        quest
            .goals
            .iter()
            .any(|g| matches!(g.kind, GoalKind::Reach(_)))
    }) {
        return;
    }
    for (transform, mut log) in &mut players {
        let feet = transform.translation;
        let reached: Vec<(usize, usize)> = (log.open(&content))
            .flat_map(|i| {
                let quest = &content.quests[i];
                (quest.goals.iter().enumerate())
                    .filter(move |(_, def)| {
                        matches!(def.kind, GoalKind::Reach(reach) if reach.contains(feet))
                    })
                    .map(move |(goal, _)| (i, goal))
            })
            .filter(|&(i, goal)| !log.is_met(&content.quests[i], goal))
            .collect();
        for (i, goal) in reached {
            log.set(&content.quests[i], goal, 1);
        }
    }
}

/// Finishes the quests whose goals are all met: gives their rewards,
/// whatever the weight limit (as crafting does), tells the player, and
/// says so ([`QuestDone`], for main scripts' `on_quest_done`).
fn finish_quests(
    content: Res<Content>,
    mut players: Query<
        (
            Entity,
            &mut QuestLog,
            Option<&mut Inventory>,
            Option<&mut Connection>,
        ),
        Changed<QuestLog>,
    >,
    mut done: MessageWriter<QuestDone>,
) {
    for (player, mut log, mut inventory, mut connection) in &mut players {
        // Read first, so a log with nothing to finish isn't marked
        // changed again.
        if !log
            .open(&content)
            .any(|i| all_met(&log, &content.quests[i]))
        {
            continue;
        }
        for i in log.finish(&content) {
            let quest = &content.quests[i];
            if let Some(inventory) = inventory.as_deref_mut() {
                give_back(&content, inventory, &quest.rewards);
            }
            if let Some(connection) = connection.as_deref_mut() {
                connection.send(ServerMessage::Chat(ChatLine {
                    kind: ChatKind::Notice,
                    from: None,
                    text: format!("Quest done: {}", quest.title),
                }));
            }
            done.write(QuestDone { player, quest: i });
        }
    }
}

fn all_met(log: &QuestLog, quest: &Quest) -> bool {
    (0..quest.goals.len()).all(|goal| log.is_met(quest, goal))
}

/// Completes `script` goal `goal` of quest `quest` for a player, as
/// `player:complete` does. Returns an error, for the script, if there's
/// no such goal; completing one of a quest that isn't open does nothing.
pub fn complete_script_goal(
    log: &mut QuestLog,
    content: &Content,
    quest: &str,
    goal: &str,
) -> Result<(), String> {
    let (quest, index) = script_goal(content, quest, goal)?;
    if log.is_open(content, quest) {
        log.set(quest, index, 1);
    }
    Ok(())
}

/// Quest `quest`'s `script` goal `goal`, and its index.
pub fn script_goal<'a>(
    content: &'a Content,
    quest: &str,
    goal: &str,
) -> Result<(&'a Quest, usize), String> {
    let found = content
        .quest(quest)
        .ok_or_else(|| format!("there's no quest `{quest}`"))?;
    let index = (found.goals.iter())
        .position(|def| matches!(&def.kind, GoalKind::Script(name) if name == goal))
        .ok_or_else(|| format!("quest `{quest}` has no script goal `{goal}`"))?;
    Ok((found, index))
}

/// What the `quests` command says: each open quest's goals and how far
/// they are, and how many quests are done.
pub fn report(log: &QuestLog, content: &Content) -> String {
    let mut lines = Vec::new();
    for i in log.open(content) {
        let quest = &content.quests[i];
        let goals: Vec<String> = (quest.goals.iter().enumerate())
            .map(|(goal, def)| format!("{} {}/{}", def.text, log.progress(quest, goal), def.count))
            .collect();
        lines.push(format!(
            "{} ({}): {}",
            quest.title,
            quest.id,
            goals.join(", ")
        ));
    }
    let done = (content.quests.iter()).filter(|q| log.is_done(q)).count();
    if lines.is_empty() {
        lines.push("no quests open".into());
    }
    lines.push(format!("{done} of {} quests done", content.quests.len()));
    lines.join("; ")
}

/// Meets every goal of open quest `quest`, as the `quest` command does,
/// so it's done this frame.
pub fn complete(log: &mut QuestLog, content: &Content, quest: &str) -> Result<String, String> {
    let found = content
        .quest(quest)
        .ok_or_else(|| format!("there's no quest `{quest}`"))?;
    if log.is_done(found) {
        return Err(format!("`{quest}` is done already"));
    }
    if !log.is_open(content, found) {
        return Err(format!("`{quest}` isn't open yet"));
    }
    for (goal, def) in found.goals.iter().enumerate() {
        log.set(found, goal, def.count);
    }
    Ok(format!("completed {}", found.title))
}

/// The `quests` command: player `player`'s [`report`].
pub fn report_player(world: &World, player: Entity) -> Result<String, String> {
    let log = (world.get::<QuestLog>(player)).ok_or("quests: the player has no quests")?;
    Ok(report(log, world.resource::<Content>()))
}

/// The `quest` command: [`complete`] for player `player`.
pub fn complete_player(world: &mut World, player: Entity, quest: &str) -> Result<String, String> {
    world.resource_scope(|world, content: Mut<Content>| {
        let mut log =
            (world.get_mut::<QuestLog>(player)).ok_or("quest: the player has no quests")?;
        complete(&mut log, &content, quest)
    })
}

#[cfg(test)]
mod tests;
