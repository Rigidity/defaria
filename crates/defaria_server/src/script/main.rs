//! Mods' main scripts (`main` in `mod.json5`): the mod-wide hooks the
//! server calls, for what happens to players and the world rather than
//! to one block or item.
//!
//! - `on_player_joined(player)`, `on_player_left(player)`,
//!   `on_player_died(player)` and `on_player_respawned(player)`,
//!   `on_block_mined(block, player, old)` and `on_block_placed(block,
//!   player, placed)`, `on_crafted(player, item, count)`, `on_tool_broke(player,
//!   item)` and `on_item_eaten(player, item)`, `on_quest_done(player,
//!   quest)` and `on_clue_found(player, clue)`:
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
    api::{PlayerView, ScriptWorld, handle, item_table, player_table},
    hooks::{HookSettings, HookSystems, state_info},
};
use crate::{
    block_edit::{BlockEditSystems, Placed},
    chat::{ChatFilter, Said},
    clue::ClueFound,
    crafting::Crafted,
    durability::{DurabilitySystems, ToolBroke},
    food::{EatSystems, Eaten},
    mining::BlockMined,
    quest::{QuestDone, QuestSystems},
    server::Connection,
    stats::{DamageFilter, Dead, IncomingDamage, PlayerDied, StatSystems},
};
use defaria_core::{
    content::{BlockState, Content, ItemState},
    game_mode::GameMode,
    identity::PlayerId,
    mining::MiningSystems,
    player::{Look, Player},
    script::{
        Caller, ScriptRuntime,
        hook::{
            ON_BLOCK_MINED, ON_BLOCK_PLACED, ON_CHAT, ON_CLUE_FOUND, ON_CRAFTED, ON_DAMAGE,
            ON_ITEM_EATEN, ON_PLAYER_DIED, ON_PLAYER_JOINED, ON_PLAYER_LEFT, ON_PLAYER_RESPAWNED,
            ON_QUEST_DONE, ON_SHIP_LANDED, ON_SHIP_LAUNCHED, ON_TOOL_BROKE,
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
        .add_message::<Placed>()
        .add_message::<Crafted>()
        .add_message::<ToolBroke>()
        .add_message::<Eaten>()
        .add_observer(player_joined)
        .add_observer(player_left)
        .add_observer(player_respawned)
        .add_systems(Update, collect_mined.after(MiningSystems))
        .add_systems(Update, collect_deaths.after(StatSystems))
        .add_systems(Update, collect_quests_done.after(QuestSystems))
        .add_systems(Update, collect_clues_found)
        .add_systems(Update, collect_placed.after(BlockEditSystems))
        .add_systems(
            Update,
            (collect_item_events.after(DurabilitySystems)).after(EatSystems),
        )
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
    Ship {
        hook: &'static str,
        other: String,
        seat: IVec3,
    },
    /// Their table is made when the hook runs, once what they were saved
    /// with (their game mode, where they were) is theirs.
    Joined(Entity),
    Left(PlayerView),
    Died(PlayerView),
    /// Theirs is made when the hook runs too, once they're where they
    /// come back to.
    Respawned(Entity),
    Mined {
        player: PlayerView,
        pos: IVec3,
        old: BlockState,
    },
    Placed {
        player: PlayerView,
        pos: IVec3,
        placed: BlockState,
    },
    Crafted {
        player: PlayerView,
        item: ItemState,
        count: u32,
    },
    ToolBroke {
        player: PlayerView,
        item: ItemState,
    },
    Eaten {
        player: PlayerView,
        item: ItemState,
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

/// Queue the hook while changing planets. The seat is the same
/// reference point at either end, even on an asymmetric ship.
pub(crate) fn ship(world: &mut World, landed: bool, other: &str, seat: IVec3) {
    let hook = if landed {
        ON_SHIP_LANDED
    } else {
        ON_SHIP_LAUNCHED
    };
    world.resource_scope(|world, mut pending: Mut<PendingMain>| {
        pending.push(
            MainEvent::Ship {
                hook,
                other: other.into(),
                seat,
            },
            world.get_resource(),
            hook,
        );
    });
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

/// A player no longer dead has respawned, or left: one who's gone when
/// the hook would run doesn't get it.
fn player_respawned(
    remove: On<Remove<Dead>>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    pending.push(
        MainEvent::Respawned(remove.entity),
        runtime.as_deref(),
        ON_PLAYER_RESPAWNED,
    );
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

fn collect_placed(
    mut placed: MessageReader<Placed>,
    players: Query<Body>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    for placed in placed.read() {
        if let Ok((id, body, mode)) = players.get(placed.player) {
            let event = MainEvent::Placed {
                player: PlayerView::of(id, body, mode),
                pos: placed.pos,
                placed: placed.block,
            };
            pending.push(event, runtime.as_deref(), ON_BLOCK_PLACED);
        }
    }
}

/// What players make by hand, wear out and eat.
fn collect_item_events(
    mut crafted: MessageReader<Crafted>,
    mut broke: MessageReader<ToolBroke>,
    mut eaten: MessageReader<Eaten>,
    players: Query<Body>,
    runtime: Option<Res<ScriptRuntime>>,
    mut pending: ResMut<PendingMain>,
) {
    let view = |player| {
        let (id, body, mode) = players.get(player).ok()?;
        Some(PlayerView::of(id, body, mode))
    };
    let crafted = crafted.read().filter_map(|&made| {
        let event = MainEvent::Crafted {
            player: view(made.player)?,
            item: made.item,
            count: made.count,
        };
        Some((event, ON_CRAFTED))
    });
    let broke = broke.read().filter_map(|&ToolBroke { player, item }| {
        let player = view(player)?;
        Some((MainEvent::ToolBroke { player, item }, ON_TOOL_BROKE))
    });
    let eaten = eaten.read().filter_map(|&Eaten { player, item }| {
        let player = view(player)?;
        Some((MainEvent::Eaten { player, item }, ON_ITEM_EATEN))
    });
    for (event, hook) in crafted.chain(broke).chain(eaten) {
        pending.push(event, runtime.as_deref(), hook);
    }
}

fn collect_quests_done(
    mut done: MessageReader<QuestDone>,
    players: Query<Body>,
    content: Res<Content>,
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
    content: Res<Content>,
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

/// What a waiting hook is told beside the player.
#[derive(Clone, Copy)]
enum About<'a> {
    /// Nothing: `(player)`.
    Player,
    /// A voxel, and what a player mined from it or placed in it:
    /// `(block, player, state)`.
    Block(IVec3, BlockState),
    /// `(player, item)`, and how many: `(player, item, count)`.
    Item(ItemState, Option<u32>),
    /// The id of a quest or a clue: `(player, id)`.
    Id(&'a str),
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
        let entered;
        let (hook, player, about) = match &event {
            MainEvent::Ship { hook, other, seat } => {
                let mains: Vec<String> = runtime
                    .mains_with_hook(hook)
                    .into_iter()
                    .map(String::from)
                    .collect();
                for main in mains {
                    let _ = world.call::<_, ()>(
                        &mut runtime,
                        Caller::script(&main, None),
                        &main,
                        hook,
                        Some(*seat),
                        |_, content| {
                            let here = content.planet().map_or("", |p| &p.id);
                            Ok((here.to_owned(), other.clone(), seat.x, seat.y, seat.z))
                        },
                    );
                }
                continue;
            }
            MainEvent::Joined(entity) | MainEvent::Respawned(entity) => {
                // Gone already: nothing to say.
                let Ok((id, body, mode)) = players.get(*entity) else {
                    continue;
                };
                entered = PlayerView::of(id, body, mode);
                let hook = match event {
                    MainEvent::Joined(_) => ON_PLAYER_JOINED,
                    _ => ON_PLAYER_RESPAWNED,
                };
                (hook, &entered, About::Player)
            }
            MainEvent::Left(player) => (ON_PLAYER_LEFT, player, About::Player),
            MainEvent::Died(player) => (ON_PLAYER_DIED, player, About::Player),
            MainEvent::Mined { player, pos, old } => {
                (ON_BLOCK_MINED, player, About::Block(*pos, *old))
            }
            MainEvent::Placed {
                player,
                pos,
                placed,
            } => (ON_BLOCK_PLACED, player, About::Block(*pos, *placed)),
            MainEvent::Crafted {
                player,
                item,
                count,
            } => (ON_CRAFTED, player, About::Item(*item, Some(*count))),
            MainEvent::ToolBroke { player, item } => {
                (ON_TOOL_BROKE, player, About::Item(*item, None))
            }
            MainEvent::Eaten { player, item } => (ON_ITEM_EATEN, player, About::Item(*item, None)),
            MainEvent::QuestDone { player, quest } => (ON_QUEST_DONE, player, About::Id(quest)),
            MainEvent::ClueFound { player, clue } => (ON_CLUE_FOUND, player, About::Id(clue)),
        };
        // Nor to tell of what someone did just before they left: a script
        // that then gave or told them something would fail, which would
        // disable it for everyone. (Told of one leaving, it always would.)
        if hook != ON_PLAYER_LEFT && world.players.has_left(player) {
            continue;
        }
        let origin = match about {
            About::Block(pos, _) => Some(pos),
            _ => None,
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
                origin,
                |lua, content| {
                    let mut args = MultiValue::new();
                    if let About::Block(pos, _) = about {
                        args.push_back(Value::UserData(handle(lua, pos, false)?));
                    }
                    args.push_back(Value::Table(player_table(lua, player)?));
                    match about {
                        About::Player => {}
                        About::Block(_, state) => {
                            args.push_back(Value::Table(state_info(lua, content, state)?));
                        }
                        About::Item(item, count) => {
                            args.push_back(Value::Table(item_table(lua, content, item)?));
                            args.extend(count.map(|count| Value::Integer(count.into())));
                        }
                        About::Id(id) => args.push_back(Value::String(lua.create_string(id)?)),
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
