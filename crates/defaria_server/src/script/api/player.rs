//! Players, as the server's hooks reach them: a player table's methods
//! (`player:give`, `:take`, `:damage`, `:tell` and the rest, in
//! [`ScriptPlayers::op`]), `player.stats` and `player.item`, and
//! `world.players()`. Each finds its player by id among those playing, so
//! any hook can act on any player it's handed or finds. The inventory
//! changes at once, within its weight limit (so `give` can say how many
//! fit); the rest of what a script does to a player ([`PlayerAction`])
//! happens as the frame ends ([`PlayerActions`]), as the engine's own
//! would.

use bevy::{ecs::system::SystemParam, math::DVec3, platform::collections::HashMap, prelude::*};
use mlua::{Lua, MultiValue, Table, Value};

use super::{PlayerView, player_table};
use crate::{
    clue::FindClue,
    durability::{ToolBroke, wear_held},
    quest::{complete_script_goal, progress_script_goal},
    script::storage::PlayerScriptData,
    server::Connection,
    spawn::put_player,
    stats::{Damage, DamageCause, Dead},
    tool_heat::ToolHeated,
};
use defaria_core::{
    chat::{ChatKind, ChatLine, MAX_MESSAGE, clean_text},
    clue::ClueLog,
    content::{Content, ItemState, matcher::item_matches, schema::MatcherDef},
    durability::wear_units,
    game_mode::{GameMode, use_up},
    hotbar::{ActiveSlot, Hotbar},
    identity::PlayerId,
    inventory::{Inventory, ItemStack, model::Held},
    net::ServerMessage,
    player::{Look, Player, WORLD_LIMIT, eyes, within_world},
    quest::QuestLog,
    recipe_knowledge::RecipeKnowledge,
    script::api::matcher_from_lua,
    stats::{HEALTH, Stats},
    tool_heat::ToolHeats,
};

pub(in crate::script) fn plugin(app: &mut App) {
    app.init_resource::<PlayerActions>()
        .add_message::<Damage>()
        .add_message::<FindClue>()
        .add_message::<ToolHeated>()
        .add_message::<ToolBroke>()
        .add_systems(PostUpdate, apply_player_actions);
}

/// What a hook reaches of a player.
type PlayerParts = (
    Entity,
    // A test's player may have none: it's reached only by its entity.
    Option<&'static PlayerId>,
    Option<&'static mut Inventory>,
    Option<&'static mut PlayerScriptData>,
    Option<&'static GameMode>,
    Option<&'static Stats>,
    Option<(&'static Transform, &'static Player, &'static Look)>,
    Option<&'static ClueLog>,
    Option<&'static QuestLog>,
    Option<(&'static Hotbar, &'static ActiveSlot)>,
);

/// The players hooks reach: by id, those playing.
#[derive(SystemParam)]
pub struct ScriptPlayers<'w, 's> {
    players: Query<'w, 's, PlayerParts, Or<(With<PlayerId>, With<Inventory>)>>,
    /// Left out in apps without it, such as some tests: what it would
    /// hold is an error there.
    actions: Option<ResMut<'w, PlayerActions>>,
}

/// What scripts did to players that happens as the frame ends: damage,
/// moving them and telling them something, in the order they asked.
#[derive(Resource, Debug, Default)]
pub struct PlayerActions(Vec<(Entity, PlayerAction)>);

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerAction {
    Damage {
        amount: f32,
        cause: String,
    },
    /// Put their feet here.
    Teleport(DVec3),
    Tell(String),
    /// Complete a quest's `script` goal (checked to be one).
    Complete {
        quest: String,
        goal: String,
    },
    /// Move a quest's `script` goal (checked to be one) on by `count`.
    Progress {
        quest: String,
        goal: String,
        count: u32,
    },
    /// Find a clue, by its index in `Content::clues`.
    FindClue(usize),
    /// Heat what's in their hand by this much, or cool it by one less than
    /// 0, if it's a tool that heats up.
    HeatTool(f32),
    /// Change stat `stat` (health's or a mod's, checked to be there) by
    /// `amount`, in survival.
    ChangeStat {
        stat: String,
        amount: f32,
    },
    /// Learn these recipes, by id, in survival.
    Learn(Vec<String>),
    /// Wear the tool in their hand by this much (`durability::wear`), in
    /// survival.
    WearTool(u32),
    /// Wearing the copy that triggered an item hook broke it.
    BrokeTool(ItemState),
    /// Show them a notice at the top of the screen.
    Notify {
        heading: String,
        title: String,
    },
}

/// The most of an item a script makes at once (`give`, `world.drop`): a
/// unique item is an entry per copy in an inventory, so a bigger count
/// could take all the server's memory.
const MAX_NEW_ITEMS: u32 = 1 << 16;

/// The longest a damage's cause may be, in characters: it's part of the
/// death message everyone's told.
const MAX_CAUSE: usize = 100;

/// The longest a notice's heading and title may each be, in characters: a
/// line at the top of the screen.
const MAX_NOTICE: usize = 64;

/// The most notices a player's sent a frame, whichever scripts they're
/// from; more are dropped, as they'd wait too long to be news.
const MAX_NOTICES: usize = 4;

impl ScriptPlayers<'_, '_> {
    /// The playing player with this id (64 hex digits), if any.
    fn find(&self, id: &str) -> Option<Entity> {
        let id: PlayerId = id.parse().ok()?;
        (self.players.iter())
            .find(|(_, player, ..)| *player == Some(&id))
            .map(|(entity, ..)| entity)
    }

    /// Whether the player `view` was of has left since, so a script handed
    /// them can't act on them. (A test's player without an id hasn't.)
    pub(in crate::script) fn has_left(&self, view: &PlayerView) -> bool {
        view.id.is_some_and(|id| {
            !self
                .players
                .iter()
                .any(|(_, player, ..)| player == Some(&id))
        })
    }

    /// Player `id`'s script data, if they're playing.
    pub(super) fn script_data(&mut self, id: PlayerId) -> Option<Mut<'_, PlayerScriptData>> {
        (self.players.iter_mut())
            .find(|(_, player, ..)| *player == Some(&id))
            .and_then(|(_, _, _, data, ..)| data)
    }

    /// Whether `player` is playing and still has what they `held` to use
    /// (always in creative).
    pub fn has(&self, content: &Content, player: Entity, held: Held) -> bool {
        let Ok((_, _, inventory, _, mode, ..)) = self.players.get(player) else {
            return false;
        };
        mode.is_none_or(|mode| mode.is_creative())
            || inventory.is_some_and(|inventory| match held.copy {
                Some(copy) => {
                    inventory.copy(copy).is_some_and(|stack| {
                        stack.item == held.item
                            && !defaria_core::durability::is_broken(content, stack)
                    }) && !inventory.is_loaded(copy)
                }
                None => inventory.spare(held.item) > 0,
            })
    }

    /// Uses up what `player` `held` and used, in survival: whether they
    /// had it (or play in creative).
    pub fn use_up(&mut self, player: Entity, held: Held) -> bool {
        let Ok((_, _, inventory, _, mode, ..)) = self.players.get_mut(player) else {
            return false;
        };
        let mode = mode.copied().unwrap_or_default();
        use_up(mode, inventory.map(Mut::into_inner), held)
    }

    /// The unique copy `player` `held` (see `ItemData::copy`), if they
    /// still have it, and its table (what the item starts with, if no
    /// script has changed it).
    pub fn copy_data(
        &self,
        content: &Content,
        player: Entity,
        held: Held,
    ) -> Option<(u64, crate::script::storage::Table)> {
        let (_, _, inventory, ..) = self.players.get(player).ok()?;
        let copy = held.copy?;
        let stack = inventory?.copy(copy)?;
        let table = stack.data.table(content, stack.item)?.clone();
        Some((copy, table))
    }

    /// Keeps `table` as the data of `player`'s unique copy `copy`, if they
    /// still have it.
    pub fn set_copy_data(
        &mut self,
        content: &Content,
        player: Entity,
        copy: u64,
        table: crate::script::storage::Table,
    ) {
        // Looked at first, so a table handed out and left alone doesn't
        // mark the inventory changed (and send it again).
        let differs = self
            .players
            .get(player)
            .ok()
            .and_then(|(_, _, inventory, ..)| {
                let stack = inventory?.copy(copy)?;
                Some(stack.data.table_differs(content, stack.item, &table))
            });
        if differs == Some(true)
            && let Ok((_, _, Some(mut inventory), ..)) = self.players.get_mut(player)
        {
            inventory.set_table(content, copy, table);
        }
    }

    /// What player `id` carries that `what` (and `when`) match, or all of
    /// it; `None` if they aren't playing.
    pub(super) fn entries(
        &self,
        lua: &Lua,
        content: &Content,
        id: &str,
        what: Value,
        when: Value,
    ) -> mlua::Result<Option<(Entity, Vec<ItemStack>)>> {
        let Some(entity) = self.find(id) else {
            return Ok(None);
        };
        let matcher = match what {
            Value::Nil => None,
            what => Some(matcher(lua, what, when)?),
        };
        let Ok((_, _, Some(inventory), ..)) = self.players.get(entity) else {
            return Ok(Some((entity, Vec::new())));
        };
        let mut entries = Vec::new();
        for stack in inventory.entries() {
            let matches = match &matcher {
                Some(matcher) => {
                    item_matches(matcher, "", content, stack.item).map_err(mlua::Error::runtime)?
                }
                None => true,
            };
            if matches {
                entries.push(stack.clone());
            }
        }
        Ok(Some((entity, entries)))
    }

    /// Player `id` and what's in their hand: the item their active hotbar
    /// slot names, how many they have or the unique copy they'd use. None
    /// if nothing is, or a survival player has none left.
    pub(super) fn in_hand(&self, id: &str) -> Option<(Entity, ItemStack)> {
        let entity = self.find(id)?;
        let (_, _, inventory, _, mode, .., hand) = self.players.get(entity).ok()?;
        let (hotbar, active) = hand?;
        let item = hotbar.item(*active)?;
        let count = inventory.map_or(0, |inventory| hotbar.count(active.0, inventory));
        if count == 0 && !mode.is_none_or(|mode| mode.is_creative()) {
            return None;
        }
        let copy = inventory.and_then(|inventory| hotbar.held(*active, inventory).cloned());
        Some((entity, copy.unwrap_or_else(|| ItemStack::new(item, count))))
    }

    /// `world.players()`: a table for every player playing, in id order.
    pub(super) fn list(&self, lua: &Lua) -> mlua::Result<Value> {
        let mut views: Vec<PlayerView> = (self.players.iter())
            .filter_map(|(_, id, _, _, mode, _, body, ..)| Some((*id?, mode, body)))
            .map(|(id, mode, body)| PlayerView {
                id: Some(id),
                pos: body.map_or(Vec3::ZERO, |(t, p, l)| eyes(t, p, l).translation),
                look: body.map_or(Vec3::NEG_Z, |(t, p, l)| *eyes(t, p, l).forward()),
                mode: mode.copied().unwrap_or_default(),
                sneaking: body.is_some_and(|(_, player, _)| player.sneaking),
                target: None,
            })
            .collect();
        views.sort_by_key(|view| view.id.map(|id| id.0));
        let list = lua.create_table()?;
        for view in &views {
            list.raw_push(player_table(lua, view)?)?;
        }
        Ok(Value::Table(list))
    }

    /// A player table's method or field: `args` are the player's id, what's
    /// asked for (`"give"`, `"stats"`, ...) and the script's arguments.
    pub(super) fn op(
        &mut self,
        lua: &Lua,
        content: &Content,
        used: Option<(Entity, Held)>,
        args: MultiValue,
    ) -> mlua::Result<Value> {
        let mut args = args.into_iter();
        let mut arg = move || args.next().unwrap_or(Value::Nil);
        let id: String = lua.unpack(arg())?;
        let what: String = lua.unpack(arg())?;
        let Some(entity) = self.find(&id) else {
            return match what.as_str() {
                // Someone who's left has nothing to read.
                "stats" | "count" | "knows_clue" | "quest_done" => Ok(Value::Nil),
                _ => Err(mlua::Error::runtime(format!(
                    "`player:{what}`: that player isn't playing"
                ))),
            };
        };
        let Ok((_, _, inventory, _, mode, stats, _, clues, quests, _)) =
            self.players.get_mut(entity)
        else {
            return Ok(Value::Nil);
        };
        Ok(match what.as_str() {
            "stats" => {
                let Some(stats) = stats else {
                    return Ok(Value::Nil);
                };
                let table = lua.create_table()?;
                for (id, stat) in stats.iter() {
                    let entry = lua.create_table()?;
                    entry.raw_set("value", stat.value)?;
                    entry.raw_set("max", stat.max)?;
                    table.raw_set(id, entry)?;
                }
                table.set_readonly(true);
                Value::Table(table)
            }
            "give" => {
                let stack = new_stack(lua, content, "player:give", arg)?;
                let count = stack.count;
                let mut inventory = inventory.ok_or_else(no_inventory)?;
                let refused = inventory.add(content, stack);
                Value::Integer((count - refused.map_or(0, |stack| stack.count)) as i64)
            }
            "take" => {
                let first = arg();
                let count = count(lua, arg())?;
                let matcher = matcher(lua, first, arg())?;
                let mut inventory = inventory.ok_or_else(no_inventory)?;
                let states = held(content, &inventory, &matcher)?;
                let total: u64 = states.iter().map(|&s| inventory.spare(s) as u64).sum();
                if total < count as u64 {
                    return Ok(Value::Boolean(false));
                }
                // The latest first, as the inventory takes.
                let mut left = count;
                for state in states.into_iter().rev() {
                    let taken = left.min(inventory.spare(state));
                    inventory.remove(state, taken);
                    left -= taken;
                }
                Value::Boolean(true)
            }
            "count" => {
                let first = arg();
                let matcher = matcher(lua, first, arg())?;
                let Some(inventory) = inventory else {
                    return Ok(Value::Integer(0));
                };
                let states = held(content, &inventory, &matcher)?;
                let total: u64 = states.iter().map(|&s| inventory.spare(s) as u64).sum();
                Value::Integer(total.min(i64::MAX as u64) as i64)
            }
            "damage" => {
                let amount: f64 = lua.unpack(arg())?;
                if !(amount.is_finite() && amount > 0.0) {
                    return Err(mlua::Error::runtime(
                        "`player:damage` takes an amount above 0",
                    ));
                }
                let cause: Option<String> = lua.unpack(arg())?;
                let cause = clean_text(cause.as_deref().unwrap_or("died"));
                let cause: String = cause.chars().take(MAX_CAUSE).collect();
                self.act(
                    entity,
                    PlayerAction::Damage {
                        amount: amount as f32,
                        cause,
                    },
                )?
            }
            "teleport" => {
                let Value::Vector(pos) = arg() else {
                    return Err(mlua::Error::runtime("`player:teleport` takes a vector"));
                };
                let feet = DVec3::new(pos.x() as f64, pos.y() as f64, pos.z() as f64);
                if !within_world(feet) {
                    return Err(mlua::Error::runtime(format!(
                        "`player:teleport` takes a position at most {WORLD_LIMIT} blocks from the origin on each axis"
                    )));
                }
                self.act(entity, PlayerAction::Teleport(feet))?
            }
            "tell" => {
                let text: String = lua.unpack(arg())?;
                let text = clean_text(&text);
                if text.chars().count() > MAX_MESSAGE {
                    return Err(mlua::Error::runtime(format!(
                        "`player:tell` takes at most {MAX_MESSAGE} characters"
                    )));
                }
                self.act(entity, PlayerAction::Tell(text))?
            }
            "complete" => {
                let quest: String = lua.unpack(arg())?;
                let goal: String = lua.unpack(arg())?;
                crate::quest::script_goal(content, &quest, &goal)
                    .map_err(|error| mlua::Error::runtime(format!("`player:complete`: {error}")))?;
                self.act(entity, PlayerAction::Complete { quest, goal })?
            }
            "progress" => {
                let quest: String = lua.unpack(arg())?;
                let goal: String = lua.unpack(arg())?;
                let count = count(lua, arg())?;
                crate::quest::script_goal(content, &quest, &goal)
                    .map_err(|error| mlua::Error::runtime(format!("`player:progress`: {error}")))?;
                self.act(entity, PlayerAction::Progress { quest, goal, count })?
            }
            "find_clue" => {
                let id: String = lua.unpack(arg())?;
                let clue = clue_index(content, &id, "find_clue")?;
                self.act(entity, PlayerAction::FindClue(clue))?
            }
            "knows_clue" => {
                let id: String = lua.unpack(arg())?;
                clue_index(content, &id, "knows_clue")?;
                Value::Boolean(clues.is_some_and(|log| log.knows(&id)))
            }
            "heat_tool" => {
                let amount: f32 = lua.unpack(arg())?;
                if !amount.is_finite() {
                    return Err(mlua::Error::runtime("`player:heat_tool` takes a number"));
                }
                self.act(entity, PlayerAction::HeatTool(amount))?
            }
            "change_stat" => {
                let stat: String = lua.unpack(arg())?;
                let amount: f32 = lua.unpack(arg())?;
                if stat != HEALTH && content.stat(&stat).is_none() {
                    return Err(mlua::Error::runtime(format!(
                        "`player:change_stat`: there's no stat `{stat}`"
                    )));
                }
                if !amount.is_finite() {
                    return Err(mlua::Error::runtime("`player:change_stat` takes a number"));
                }
                self.act(entity, PlayerAction::ChangeStat { stat, amount })?
            }
            "learn" => {
                let id: String = lua.unpack(arg())?;
                // A recipe file's, every combination it makes, or one's.
                let recipes: Vec<String> = (content.recipes.iter())
                    .filter(|recipe| recipe.is_named(&id))
                    .map(|recipe| recipe.id.clone())
                    .collect();
                if recipes.is_empty() {
                    return Err(mlua::Error::runtime(format!(
                        "`player:learn`: there's no recipe `{id}`"
                    )));
                }
                self.act(entity, PlayerAction::Learn(recipes))?
            }
            "wear_tool" => {
                let uses: f32 = lua.unpack(arg())?;
                if !(uses.is_finite() && uses >= 0.0) {
                    return Err(mlua::Error::runtime(
                        "`player:wear_tool` takes a number of uses, 0 or more",
                    ));
                }
                let amount = wear_units(uses);
                if let Some((_, held)) = used.filter(|(player, _)| *player == entity) {
                    // Charge now, before another queued use or inventory change.
                    use defaria_core::durability::{Wore, wear};
                    if amount > 0
                        && mode.is_some_and(|m| !m.is_creative())
                        && let Some(copy) = held.copy
                        && let Some(mut inventory) = inventory
                        && wear(content, &mut inventory, copy, amount) == Some(Wore::Broke)
                    {
                        self.act(entity, PlayerAction::BrokeTool(held.item))?;
                    }
                    Value::Nil
                } else {
                    self.act(entity, PlayerAction::WearTool(amount))?
                }
            }
            "quest_done" => {
                let id: String = lua.unpack(arg())?;
                let quest = content.quest(&id).ok_or_else(|| {
                    mlua::Error::runtime(format!("`player:quest_done`: there's no quest `{id}`"))
                })?;
                Value::Boolean(quests.is_some_and(|log| log.is_done(quest)))
            }
            "notify" => {
                let heading: String = lua.unpack(arg())?;
                let title: String = lua.unpack(arg())?;
                let (heading, title) = (clean_text(&heading), clean_text(&title));
                if [&heading, &title]
                    .iter()
                    .any(|text| text.chars().count() > MAX_NOTICE)
                {
                    return Err(mlua::Error::runtime(format!(
                        "`player:notify` takes a heading and a title of at most {MAX_NOTICE} \
                         characters"
                    )));
                }
                self.act(entity, PlayerAction::Notify { heading, title })?
            }
            _ => return Err(mlua::Error::runtime(format!("a player has no `{what}`"))),
        })
    }

    /// Queues `action` for `entity`, for the end of the frame.
    fn act(&mut self, entity: Entity, action: PlayerAction) -> mlua::Result<Value> {
        let actions = self
            .actions
            .as_deref_mut()
            .ok_or_else(|| mlua::Error::runtime("players can't be changed here"))?;
        actions.0.push((entity, action));
        Ok(Value::Nil)
    }
}

/// Clue `id`'s index, or an error for `player:<method>`.
fn clue_index(content: &Content, id: &str, method: &str) -> mlua::Result<usize> {
    content
        .clue_index(id)
        .ok_or_else(|| mlua::Error::runtime(format!("`player:{method}`: there's no clue `{id}`")))
}

/// The items a script makes with `what` (`player:give`), from its
/// arguments: an item's id, how many, the properties set and, for a unique
/// item, its `data`.
pub(super) fn new_stack(
    lua: &Lua,
    content: &Content,
    what: &str,
    mut arg: impl FnMut() -> Value,
) -> mlua::Result<ItemStack> {
    let id = arg();
    let count = count(lua, arg())?;
    let properties = arg();
    let data: Option<Table> = lua.unpack(arg())?;
    if count > MAX_NEW_ITEMS {
        return Err(mlua::Error::runtime(format!(
            "`{what}` takes at most {MAX_NEW_ITEMS} at once"
        )));
    }
    let item = item_state(lua, content, id, arg_values(lua, properties)?.as_ref())?;
    let mut stack = ItemStack::new(item, count);
    if let Some(data) = data {
        if !defaria_core::inventory::model::is_unique(content, item) {
            return Err(mlua::Error::runtime(format!(
                "`{what}`: only a unique item has `data`"
            )));
        }
        let table = super::table_from_lua(&data, "item.data")?;
        stack.data.set_table(content, item, table);
    }
    Ok(stack)
}

fn no_inventory() -> mlua::Error {
    mlua::Error::runtime("that player has no inventory")
}

/// A count a script gave: a whole number, 0 or more.
fn count(lua: &Lua, value: Value) -> mlua::Result<u32> {
    let n: f64 = lua.unpack(value)?;
    if n.fract() != 0.0 || !(0.0..=u32::MAX as f64).contains(&n) {
        return Err(mlua::Error::runtime(format!(
            "a count is a whole number from 0 to {}",
            u32::MAX
        )));
    }
    Ok(n as u32)
}

/// Property values a script gave (`{ head = "defaria:brindle" }`), if any,
/// as text.
fn arg_values(lua: &Lua, value: Value) -> mlua::Result<Option<Vec<(String, String)>>> {
    let Some(table): Option<Table> = lua.unpack(value)? else {
        return Ok(None);
    };
    let mut values = Vec::new();
    for pair in table.pairs::<String, Value>() {
        let (name, value) = pair?;
        let text = match value {
            Value::Boolean(b) => b.to_string(),
            Value::Integer(n) => n.to_string(),
            Value::Number(n) if n.fract() == 0.0 => (n as i64).to_string(),
            Value::String(text) => text.to_str()?.to_string(),
            other => {
                return Err(mlua::Error::runtime(format!(
                    "property `{name}` can't be a {}",
                    other.type_name()
                )));
            }
        };
        values.push((name, text));
    }
    Ok(Some(values))
}

/// What `take` and `count` match: a matcher as mod files write them (an
/// id, a `#tag`, a table, a list), or an id with property values `when`.
fn matcher(lua: &Lua, first: Value, when: Value) -> mlua::Result<MatcherDef> {
    let value = match when {
        Value::Nil => first,
        Value::Table(when) if matches!(first, Value::String(_)) => {
            let table = lua.create_table()?;
            table.raw_set("item", first)?;
            table.raw_set("when", when)?;
            Value::Table(table)
        }
        _ => {
            return Err(mlua::Error::runtime(
                "`when` goes with an item's id: `player:count(\"mymod:ingot\", { metal = ... })`",
            ));
        }
    };
    matcher_from_lua(value)
}

/// The item states in `inventory` that `matcher` matches, in the order
/// of its entries, each once.
fn held(
    content: &Content,
    inventory: &Inventory,
    matcher: &MatcherDef,
) -> mlua::Result<Vec<ItemState>> {
    let mut states: Vec<ItemState> = Vec::new();
    for stack in inventory.entries() {
        if !states.contains(&stack.item)
            && item_matches(matcher, "", content, stack.item).map_err(mlua::Error::runtime)?
        {
            states.push(stack.item);
        }
    }
    Ok(states)
}

/// The states of item `id` whose property values include `when`'s (all
/// of them, with no `when`).
fn matching(
    content: &Content,
    id: &str,
    when: Option<&Vec<(String, String)>>,
) -> mlua::Result<Vec<ItemState>> {
    let item = content
        .item(id)
        .ok_or_else(|| mlua::Error::runtime(format!("there's no item `{id}`")))?;
    if let Some(when) = when {
        for (name, _) in when {
            if !item.properties.iter().any(|p| &p.name == name) {
                return Err(mlua::Error::runtime(format!(
                    "item `{id}` has no property `{name}`"
                )));
            }
        }
    }
    Ok((item.first_state..item.first_state + item.state_count)
        .map(ItemState)
        .filter(|&state| {
            let info = content.item_state(state);
            when.is_none_or(|when| {
                info.is_some_and(|info| when.iter().all(|pair| info.values.contains(pair)))
            })
        })
        .collect())
}

/// Item `id` with the property values `values` sets (the rest its
/// default's).
fn item_state(
    lua: &Lua,
    content: &Content,
    id: Value,
    values: Option<&Vec<(String, String)>>,
) -> mlua::Result<ItemState> {
    let id: String = lua.unpack(id)?;
    let item = content
        .item(&id)
        .ok_or_else(|| mlua::Error::runtime(format!("there's no item `{id}`")))?;
    let Some(values) = values else {
        return Ok(item.default_state());
    };
    let default = content
        .item_state(item.default_state())
        .map(|info| info.values.clone())
        .unwrap_or_default();
    let mut wanted = default;
    for (name, value) in values {
        let property = item
            .properties
            .iter()
            .find(|p| &p.name == name)
            .ok_or_else(|| mlua::Error::runtime(format!("item `{id}` has no property `{name}`")))?;
        if !property.values.contains(value) {
            return Err(mlua::Error::runtime(format!(
                "item `{id}`'s `{name}` can't be `{value}`: it's one of {}",
                property.values.join(", ")
            )));
        }
        if let Some(slot) = wanted.iter_mut().find(|(n, _)| n == name) {
            slot.1 = value.clone();
        }
    }
    matching(content, &id, Some(&wanted))?
        .first()
        .copied()
        .ok_or_else(|| mlua::Error::runtime(format!("item `{id}` has no such state")))
}

/// Moves a player's quests on, marking them changed only if `change` says
/// it did, so a goal met already isn't sent again.
fn change_quests(
    mut log: Mut<QuestLog>,
    change: impl FnOnce(&mut QuestLog) -> Result<bool, String>,
) {
    match change(log.bypass_change_detection()) {
        Ok(true) => log.set_changed(),
        Ok(false) => {}
        // Checked when it was asked; the content is the same.
        Err(error) => warn!("{error}"),
    }
}

/// Does what scripts asked for players this frame: damage (a `Damage`),
/// moving them (`put_player`), telling them (a chat line, a notice),
/// completing quests' goals, finding clues (a `FindClue`), heating and
/// wearing tools, changing stats and learning recipes. The last four leave
/// a creative player as they are, but for a tool's heat.
fn apply_player_actions(
    mut actions: ResMut<PlayerActions>,
    mut damage: MessageWriter<Damage>,
    mut connections: Query<&mut Connection>,
    players: Query<&Player>,
    mut logs: Query<&mut QuestLog>,
    content: Res<Content>,
    mut find: MessageWriter<FindClue>,
    mut heats: Query<(&mut ToolHeats, &Hotbar, &ActiveSlot)>,
    mut heated: MessageWriter<ToolHeated>,
    mut stats: Query<&mut Stats, Without<Dead>>,
    mut knowledge: Query<&mut RecipeKnowledge>,
    mut tools: Query<(&mut Inventory, &Hotbar, &ActiveSlot)>,
    mut broke: MessageWriter<ToolBroke>,
    modes: Query<&GameMode>,
    mut commands: Commands,
) {
    let survival = |entity| modes.get(entity).is_ok_and(|mode| !mode.is_creative());
    let mut notices: HashMap<Entity, usize> = HashMap::new();
    for (entity, action) in actions.0.drain(..) {
        match action {
            PlayerAction::Damage { amount, cause } => {
                damage.write(Damage {
                    target: entity,
                    amount,
                    cause: DamageCause::Script(cause),
                });
            }
            PlayerAction::Teleport(feet) => {
                let flying = players.get(entity).is_ok_and(|player| player.flying);
                commands
                    .entity(entity)
                    .queue_silenced(move |mut entity: EntityWorldMut| {
                        put_player(&mut entity, feet, flying, None);
                    });
            }
            PlayerAction::Tell(text) => {
                if let Ok(mut connection) = connections.get_mut(entity) {
                    connection.send(ServerMessage::Chat(ChatLine {
                        kind: ChatKind::Notice,
                        from: None,
                        text,
                    }));
                }
            }
            PlayerAction::Complete { quest, goal } => {
                if let Ok(log) = logs.get_mut(entity) {
                    change_quests(log, |log| {
                        complete_script_goal(log, &content, &quest, &goal)
                    });
                }
            }
            PlayerAction::Progress { quest, goal, count } => {
                if let Ok(log) = logs.get_mut(entity) {
                    change_quests(log, |log| {
                        progress_script_goal(log, &content, &quest, &goal, count)
                    });
                }
            }
            PlayerAction::FindClue(clue) => {
                find.write(FindClue {
                    player: entity,
                    clue,
                });
            }
            PlayerAction::HeatTool(amount) => {
                if let Ok((mut heats, hotbar, active)) = heats.get_mut(entity)
                    && let Some(item) = hotbar.item(*active)
                    && let was = heats.of(item).venting
                    && let Some(heat) = heats.add(&content, item, amount)
                {
                    heated.write(ToolHeated {
                        player: entity,
                        heat,
                        overheated: was <= 0.0 && heat.venting > 0.0,
                    });
                }
            }
            // Losing health is being hurt: `on_damage` hears of it, and
            // it's what they died of.
            PlayerAction::ChangeStat { stat, amount } if stat == HEALTH && amount < 0.0 => {
                damage.write(Damage {
                    target: entity,
                    amount: -amount,
                    cause: DamageCause::Script("died".into()),
                });
            }
            PlayerAction::ChangeStat { stat, amount } => {
                if survival(entity)
                    && let Ok(mut stats) = stats.get_mut(entity)
                    && let Some(stat) = stats.bypass_change_detection().get_mut(&stat)
                    // (Only then marked changed, so stats that are full
                    // already aren't sent again.)
                    && stat.change(amount) != 0.0
                {
                    stats.set_changed();
                }
            }
            PlayerAction::Learn(recipes) => {
                // Creative knows every recipe, and what it learned would
                // stay for survival (as analysing an item goes).
                if survival(entity)
                    && let Ok(mut knowledge) = knowledge.get_mut(entity)
                    && recipes.iter().any(|id| !knowledge.learned.contains(id))
                {
                    knowledge.learned.extend(recipes);
                }
            }
            PlayerAction::BrokeTool(item) => {
                broke.write(ToolBroke {
                    player: entity,
                    item,
                });
            }
            PlayerAction::WearTool(amount) => {
                if survival(entity)
                    && let Ok((mut inventory, hotbar, active)) = tools.get_mut(entity)
                    && let Some((_, Some(it))) =
                        wear_held(&content, entity, (hotbar, *active), &mut inventory, amount)
                {
                    broke.write(it);
                }
            }
            PlayerAction::Notify { heading, title } => {
                let sent = notices.entry(entity).or_default();
                *sent += 1;
                if *sent <= MAX_NOTICES
                    && let Ok(mut connection) = connections.get_mut(entity)
                {
                    connection.send(ServerMessage::Notice {
                        heading,
                        title,
                        replaces: false,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
