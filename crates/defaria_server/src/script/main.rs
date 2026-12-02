//! Mods' main scripts (`main` in `mod.json5`): the mod-wide hooks the
//! server calls, for what happens to players and the world rather than
//! to one block or item.
//!
//! - `on_player_joined(player)`, `on_player_left(player)` and
//!   `on_player_died(player)`, `on_block_mined(block, player, old)` and
//!   `on_quest_done(player, quest)` and `on_clue_found(player, clue)`:
//!   queued as they happen ([`PendingMain`]) and run in `FixedUpdate`
//!   with the block hooks, within a budget of their own as big as theirs
//!   ([`HookSettings`]), the rest waiting for the next tick, oldest first.
//! - `on_damage(player, amount, cause)`, returning how much it should be
//!   (0 or less cancels it), and `on_chat(player, text)`, returning
//!   `false` to drop it: called as the damage is about to be taken
//!   ([`DamageFilter`]) and what was said about to be sent
//!   ([`ChatFilter`]), since they decide what happens. Each call still
//!   has its step budget.
//!
//! Each main script is called with [`Caller::script`] for no player, so
//! a failure disables that mod's main script until the scripts reload.
//! Every mod's main that defines a hook gets it, in the mods' load order.

use std::{collections::VecDeque, time::Instant};

use bevy::prelude::*;
use mlua::{MultiValue, Value};

use super::{
    api::{PlayerView, ScriptWorld, handle, player_table},
    hooks::{HookSettings, HookSystems, state_info},
};
use crate::{
    chat::{ChatFilter, Said},
    clue::ClueFound,
    mining::BlockMined,
    quest::{QuestDone, QuestSystems},
    server::Connection,
    stats::{DamageFilter, Dead, IncomingDamage, PlayerDied, StatSystems},
};
use defaria_core::{
    content::BlockState,
    game_mode::GameMode,
    identity::PlayerId,
    mining::MiningSystems,
    player::{Look, Player},
    script::{
        Caller, ScriptRuntime,
        hook::{
            ON_BLOCK_MINED, ON_CHAT, ON_CLUE_FOUND, ON_DAMAGE, ON_PLAYER_DIED, ON_PLAYER_JOINED,
            ON_PLAYER_LEFT, ON_QUEST_DONE,
        },
    },
};

pub(super) fn plugin(app: &mut App) {
    // Each also added by its own plugin, which apps with scripts may
    // not have.
    app.init_resource::<PendingMain>()
        .init_resource::<IncomingDamage>()
        .init_resource::<Said>()
        .add_message::<BlockMined>()
        .add_message::<PlayerDied>()
        .add_message::<QuestDone>()
        .add_message::<ClueFound>()
        .add_observer(player_joined)
        .add_observer(player_left)
        .add_systems(Update, collect_mined.after(MiningSystems))
        .add_systems(Update, collect_deaths.after(StatSystems))
        .add_systems(Update, collect_quests_done.after(QuestSystems))
        .add_systems(Update, collect_clues_found)
        .add_systems(
            FixedUpdate,
            run_main_hooks
                .after(super::hooks::run_item_hooks)
                .in_set(HookSystems::Run),
        )
        .add_systems(Update, filter_damage.in_set(DamageFilter))
        .add_systems(PreUpdate, filter_chat.in_set(ChatFilter));
}

/// What a player's parts are, to make their [`PlayerView`].
pub(super) type Body = (
    Option<&'static PlayerId>,
    Option<(&'static Transform, &'static Player, &'static Look)>,
    Option<&'static GameMode>,
);

/// A mod-wide hook waiting to be called.
#[derive(Debug, Clone, PartialEq)]
enum MainEvent {
    /// Their table is made when the hook runs, once what they were saved
    /// with (their game mode, where they were) is theirs.
    Joined(Entity),
    Left(PlayerView),
    Died(PlayerView),
    Mined {
        player: PlayerView,
        pos: IVec3,
        old: BlockState,
    },
    QuestDone {
        player: PlayerView,
        /// Its id.
        quest: String,
    },
    ClueFound {
        player: PlayerView,
        /// Its id.
        clue: String,
    },
}

/// The most mod-wide hooks waiting at once; past that, new ones are
/// dropped (with a warning).
const MAX_WAITING: usize = 1 << 14;

/// The mod-wide hooks waiting to be called, oldest first.
#[derive(Resource, Debug, Default)]
pub struct PendingMain {
    events: VecDeque<MainEvent>,
    dropping: super::hooks::DropWarning,
}

impl PendingMain {
    fn push(&mut self, event: MainEvent, runtime: Option<&ScriptRuntime>, hook: &str) {
        // Only what some main script listens for.
        if runtime.is_none_or(|runtime| runtime.mains_with_hook(hook).is_empty()) {
            return;
        }
        if self
            .dropping
            .admits(self.events.len(), MAX_WAITING, "mod-wide hooks")
        {
            self.events.push_back(event);
        }
    }
}

fn player_joined(
    add: On<Add<Connection>>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    pending.push(
        MainEvent::Joined(add.entity),
        runtime.as_deref(),
        ON_PLAYER_JOINED,
    );
}

fn player_left(
    remove: On<Remove<Connection>>,
    players: Query<Body>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    if let Ok((id, body, mode)) = players.get(remove.entity) {
        let view = PlayerView::of(id, body, mode);
        pending.push(MainEvent::Left(view), runtime.as_deref(), ON_PLAYER_LEFT);
    }
}

fn collect_deaths(
    mut died: MessageReader<PlayerDied>,
    players: Query<Body>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    for died in died.read() {
        if let Ok((id, body, mode)) = players.get(died.player) {
            let view = PlayerView::of(id, body, mode);
            pending.push(MainEvent::Died(view), runtime.as_deref(), ON_PLAYER_DIED);
        }
    }
}

fn collect_mined(
    mut mined: MessageReader<BlockMined>,
    players: Query<Body>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    for mined in mined.read() {
        let Ok((id, body, mode)) = players.get(mined.player) else {
            continue;
        };
        let event = MainEvent::Mined {
            player: PlayerView::of(id, body, mode),
            pos: mined.pos,
            old: mined.old,
        };
        pending.push(event, runtime.as_deref(), ON_BLOCK_MINED);
    }
}

fn collect_quests_done(
    mut done: MessageReader<QuestDone>,
    players: Query<Body>,
    content: Res<defaria_core::content::Content>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    for done in done.read() {
        let (Ok((id, body, mode)), Some(quest)) =
            (players.get(done.player), content.quests.get(done.quest))
        else {
            continue;
        };
        let event = MainEvent::QuestDone {
            player: PlayerView::of(id, body, mode),
            quest: quest.id.clone(),
        };
        pending.push(event, runtime.as_deref(), ON_QUEST_DONE);
    }
}

fn collect_clues_found(
    mut found: MessageReader<ClueFound>,
    players: Query<Body>,
    content: Res<defaria_core::content::Content>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    for found in found.read() {
        let (Ok((id, body, mode)), Some(clue)) =
            (players.get(found.player), content.clues.get(found.clue))
        else {
            continue;
        };
        let event = MainEvent::ClueFound {
            player: PlayerView::of(id, body, mode),
            clue: clue.id.clone(),
        };
        pending.push(event, runtime.as_deref(), ON_CLUE_FOUND);
    }
}

/// Calls the waiting mod-wide hooks, oldest first, until they've used
/// [`HookSettings::steps_per_tick`] or [`HookSettings::time_per_tick`];
/// the rest wait for the next tick.
fn run_main_hooks(
    mut pending: ResMut<PendingMain>,
    settings: Res<HookSettings>,
    runtime: Option<ResMut<ScriptRuntime>>,
    players: Query<Body>,
    mut world: ScriptWorld,
) {
    let Some(mut runtime) = runtime else {
        pending.events.clear();
        return;
    };
    let start = runtime.steps_spent();
    let started = Instant::now();
    let mut count = 0;
    while runtime.steps_spent().saturating_sub(start) < settings.steps_per_tick
        && (count == 0 || started.elapsed() < settings.time_per_tick)
    {
        let Some(event) = pending.events.pop_front() else {
            break;
        };
        count += 1;
        let joined;
        let (hook, player, mined, quest) = match &event {
            MainEvent::Joined(entity) => {
                // Gone already: nothing to say.
                let Ok((id, body, mode)) = players.get(*entity) else {
                    continue;
                };
                joined = PlayerView::of(id, body, mode);
                (ON_PLAYER_JOINED, &joined, None, None)
            }
            MainEvent::Left(player) => (ON_PLAYER_LEFT, player, None, None),
            MainEvent::Died(player) => (ON_PLAYER_DIED, player, None, None),
            MainEvent::Mined { player, pos, old } => {
                (ON_BLOCK_MINED, player, Some((*pos, *old)), None)
            }
            MainEvent::QuestDone { player, quest } => {
                (ON_QUEST_DONE, player, None, Some(quest.as_str()))
            }
            MainEvent::ClueFound { player, clue } => {
                (ON_CLUE_FOUND, player, None, Some(clue.as_str()))
            }
        };
        let mains: Vec<String> = (runtime.mains_with_hook(hook).into_iter())
            .map(String::from)
            .collect();
        for main in mains {
            // Failures are logged, and disable the mod's main script.
            let _ = world.call::<_, ()>(
                &mut runtime,
                Caller::script(&main, None),
                &main,
                hook,
                mined.map(|(pos, _)| pos),
                |lua, content| {
                    // `(player)`, `(block, player, old)` for a block mined
                    // or `(player, quest)` for a quest done, `(player,
                    // clue)` for a clue found.
                    let mut args = MultiValue::new();
                    if let Some((pos, _)) = mined {
                        args.push_back(Value::UserData(handle(lua, pos, false)?));
                    }
                    args.push_back(Value::Table(player_table(lua, player)?));
                    if let Some((_, old)) = mined {
                        args.push_back(Value::Table(state_info(lua, content, old)?));
                    }
                    if let Some(quest) = quest {
                        args.push_back(Value::String(lua.create_string(quest)?));
                    }
                    Ok(args)
                },
            );
        }
    }
}

/// Asks the main scripts what each of this frame's damage should be:
/// each `on_damage` gets what the last one said, and 0 or less drops it.
fn filter_damage(
    mut incoming: ResMut<IncomingDamage>,
    players: Query<(Body, Has<Dead>)>,
    runtime: Option<ResMut<ScriptRuntime>>,
    mut world: ScriptWorld,
) {
    let Some(mut runtime) = runtime else {
        return;
    };
    let mains: Vec<String> = (runtime.mains_with_hook(ON_DAMAGE).into_iter())
        .map(String::from)
        .collect();
    if mains.is_empty() {
        return;
    }
    incoming.0.retain_mut(|damage| {
        let Ok(((id, body, mode), dead)) = players.get(damage.target) else {
            return true;
        };
        // What isn't taken (by the dead, or in creative) isn't asked about.
        if dead || mode.is_none_or(|mode| mode.is_creative()) {
            return true;
        }
        let view = PlayerView::of(id, body, mode);
        for main in &mains {
            let result = world.call::<_, Option<f64>>(
                &mut runtime,
                Caller::script(main, None),
                main,
                ON_DAMAGE,
                None,
                |lua, _| {
                    Ok((
                        player_table(lua, &view)?,
                        damage.amount as f64,
                        damage.cause.name().to_owned(),
                    ))
                },
            );
            // A failure, or nothing returned, leaves it as it was.
            if let Ok(Some(Some(amount))) = result
                && amount.is_finite()
            {
                damage.amount = amount as f32;
            }
            if damage.amount <= 0.0 {
                return false;
            }
        }
        true
    });
}

/// Asks the main scripts whether each thing said this frame goes out:
/// one `on_chat` returning `false` drops it.
fn filter_chat(
    mut said: ResMut<Said>,
    players: Query<Body>,
    runtime: Option<ResMut<ScriptRuntime>>,
    mut world: ScriptWorld,
) {
    let Some(mut runtime) = runtime else {
        return;
    };
    let mains: Vec<String> = (runtime.mains_with_hook(ON_CHAT).into_iter())
        .map(String::from)
        .collect();
    if mains.is_empty() {
        return;
    }
    said.0.retain(|(player, line)| {
        let Ok((id, body, mode)) = players.get(*player) else {
            return true;
        };
        let view = PlayerView::of(id, body, mode);
        mains.iter().all(|main| {
            let result = world.call::<_, Option<bool>>(
                &mut runtime,
                Caller::script(main, None),
                main,
                ON_CHAT,
                None,
                |lua, _| Ok((player_table(lua, &view)?, line.text.clone())),
            );
            !matches!(result, Ok(Some(Some(false))))
        })
    });
}

#[cfg(test)]
mod tests;
