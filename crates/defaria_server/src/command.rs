//! Server commands: what a player types after `/` in chat
//! ([`ClientMessage::Command`]), the dedicated server's console types, and
//! a headless scenario sends to build its scene. One parser ([`parse`])
//! and one way to run them ([`run`]), wherever they come from: each
//! answers with a [`CommandReply`], sent back to whoever ran it (the
//! console's go in [`Console::replies`]).
//!
//! Commands are allowed by player id: the console and the player hosting
//! a world in the game's own process ([`Host`]) always may, and on a
//! dedicated server those the world's `ops.json5` lists ([`Operators`]),
//! read again before every command that needs an operator (so an edit
//! to the file counts at once; one that can't be read allows nobody).
//! Anyone may run `list` and `help`. A player who isn't allowed is
//! answered why, and what they send is held to chat's rate
//! (`defaria_core::chat::Allowance`).
//!
//! [`ClientMessage::Command`]: defaria_core::net::ClientMessage::Command

pub mod ops;
pub mod parse;
pub mod report;
pub mod scene;
#[cfg(test)]
mod tests;

pub use ops::{Host, OPS_FILE, Operators};
pub use parse::{HELP, NAMES, ServerCommand, parse};

use std::time::Instant;

use bevy::prelude::*;

use crate::{
    chat::{ChatAllowance, broadcast},
    fluid::evaporation::EvaporationSpeed,
    script::random_tick::RandomTicks,
    server::{Connection, ReceiveSystems},
    streaming::SaveNow,
};
use defaria_core::{
    chat::{ChatKind, ChatLine, CommandReply, Filled, MAX_MESSAGE, clean_text},
    identity::PlayerId,
    net::{ClientMessage, ServerMessage},
    save::WorldFolder,
};

pub struct CommandPlugin;

impl Plugin for CommandPlugin {
    fn build(&self, app: &mut App) {
        // Mods' own commands run with a `ScriptWorld`.
        crate::script::api::script_world_needs(app);
        app.init_resource::<Console>()
            .init_resource::<Operators>()
            .add_systems(Startup, load_operators)
            .add_systems(
                PreUpdate,
                run_commands
                    .after(ReceiveSystems)
                    .after(crate::chat::ChatSystems),
            );
    }
}

/// The console's side of commands: lines typed at it to run, and what
/// they answered, for it to show.
#[derive(Resource, Debug, Default)]
pub struct Console {
    pub lines: Vec<String>,
    pub replies: Vec<CommandReply>,
}

/// Who runs a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The server's own console: always allowed, with no player.
    Console,
    /// A player, by their entity.
    Player(Entity),
}

impl Source {
    /// The player who runs it, for a command that acts on them.
    fn player(self, command: &str) -> Result<Entity, String> {
        match self {
            Source::Player(entity) => Ok(entity),
            Source::Console => Err(format!("{command}: the console has no player to act on")),
        }
    }
}

/// Reads the world's operators as the server starts.
fn load_operators(mut commands: Commands, folder: Option<Res<WorldFolder>>) {
    let Some(folder) = folder else {
        return;
    };
    match ops::read(&folder.0) {
        Ok(operators) => commands.insert_resource(operators),
        Err(error) => error!("{error}; nobody may run commands until it's fixed"),
    }
}

/// Runs the commands players sent this frame, and those typed at the
/// console, in order, answering each.
fn run_commands(world: &mut World) {
    let mut connections = world.query::<(Entity, &Connection)>();
    let lines: Vec<(Entity, u32, String)> = connections
        .iter(world)
        .flat_map(|(entity, connection)| {
            connection
                .inbox()
                .iter()
                .filter_map(move |message| match message {
                    ClientMessage::Command { id, line } => Some((entity, *id, line.clone())),
                    _ => None,
                })
        })
        .collect();
    for (entity, id, line) in lines {
        let reply = CommandReply {
            id,
            ..run(world, Source::Player(entity), &line)
        };
        if let Some(mut connection) = world.get_mut::<Connection>(entity) {
            connection.send(ServerMessage::CommandReply(reply));
        }
    }
    let lines = std::mem::take(&mut world.resource_mut::<Console>().lines);
    for line in lines {
        let reply = run(world, Source::Console, &line);
        world.resource_mut::<Console>().replies.push(reply);
    }
}

/// Runs the command `line` (a leading `/` is allowed) as `source`, if
/// they may, and says what came of it.
pub fn run(world: &mut World, source: Source, line: &str) -> CommandReply {
    let line = clean_text(line);
    if line.chars().count() > MAX_MESSAGE {
        return CommandReply::refused(format!(
            "that command is too long: at most {MAX_MESSAGE} characters"
        ));
    }
    let parsed = parse(&line);
    if !hosts(world, source) {
        // Anyone not known as an operator is held to chat's rate, before
        // anything else (mistakes and refusals too), so nonsense can't be
        // sent as fast as anything, nor the file read for each.
        if !listed(world, source) && !take_allowance(world, source) {
            return slow_down();
        }
        let needs_operator = match &parsed {
            // A mod's says; one there's no such command for is answered so.
            Ok(ServerCommand::Mod { name, .. }) => {
                crate::script::command::find(world, name).is_some_and(|command| command.ops)
            }
            Ok(command) => !command.open_to_all(),
            Err(_) => false,
        };
        // Read again for every command an operator's needed for, so a
        // name taken out of the file by hand counts at once.
        if needs_operator && (refresh_operators(world).is_err() || !listed(world, source)) {
            info!("{} isn't allowed to run `{line}`", who(world, source));
            return CommandReply::refused(
                "you're not allowed to run commands on this server: its operators are \
                 listed in the world's ops.json5 (`list` shows your id)",
            );
        }
    }
    let command = match parsed {
        Ok(command) => command,
        Err(error) => return CommandReply::refused(error),
    };
    // Logged for a server's operators to see who did what; a game's own
    // (single player, and scenarios building their scene) keeps quiet.
    if world.contains_resource::<Host>() {
        debug!("{} ran `{line}`", who(world, source));
    } else {
        info!("{} ran `{line}`", who(world, source));
    }
    execute(world, source, command).unwrap_or_else(CommandReply::refused)
}

fn slow_down() -> CommandReply {
    CommandReply::refused("you're sending too fast; wait a moment")
}

/// Who `source` is, for the log.
fn who(world: &World, source: Source) -> String {
    match source {
        Source::Console => "the console".into(),
        Source::Player(entity) => world
            .get::<Name>(entity)
            .map_or("a player".into(), |name| name.to_string()),
    }
}

/// Whether `source` is the console or the player hosting the server,
/// who may always run commands.
fn hosts(world: &World, source: Source) -> bool {
    let Source::Player(entity) = source else {
        return true;
    };
    world.get::<PlayerId>(entity).is_some_and(|id| {
        world
            .get_resource::<Host>()
            .is_some_and(|host| host.0 == *id)
    })
}

/// Whether `source` may run any command, as far as the operators last
/// read say.
fn listed(world: &World, source: Source) -> bool {
    let Source::Player(entity) = source else {
        return true;
    };
    hosts(world, source)
        || world
            .get::<PlayerId>(entity)
            .is_some_and(|id| world.resource::<Operators>().0.contains(id))
}

/// Reads the world's operators again (a world in memory keeps what it
/// has). A file that can't be read allows nobody until it's fixed.
fn refresh_operators(world: &mut World) -> Result<(), String> {
    let Some(folder) = world.get_resource::<WorldFolder>() else {
        return Ok(());
    };
    match ops::read(&folder.0) {
        Ok(operators) => {
            world.insert_resource(operators);
            Ok(())
        }
        Err(error) => {
            warn!("{error}; nobody may run commands until it's fixed");
            world.insert_resource(Operators::default());
            Err(error)
        }
    }
}

/// Takes one message's worth of the player's allowance, if they have it.
fn take_allowance(world: &mut World, source: Source) -> bool {
    let Source::Player(entity) = source else {
        return true;
    };
    world
        .get_mut::<ChatAllowance>(entity)
        .is_none_or(|mut allowance| allowance.0.take())
}

/// Runs an allowed command.
fn execute(
    world: &mut World,
    source: Source,
    command: ServerCommand,
) -> Result<CommandReply, String> {
    let text = match command {
        ServerCommand::Fill { min, max, block } => {
            let start = Instant::now();
            let (set, unsupported) = world
                .run_system_cached_with(scene::fill, (min, max, block))
                .map_err(|error| error.to_string())??;
            let took = start.elapsed();
            let mut text = format!("filled {set} voxel{}", if set == 1 { "" } else { "s" });
            if unsupported > 0 {
                text += &format!(
                    "; {unsupported} of them {} nothing to rest on and break, \
                     unless a fill on the same frame gives them something",
                    if unsupported == 1 { "has" } else { "have" }
                );
            }
            return Ok(CommandReply {
                filled: Some(Filled {
                    voxels: set as u64,
                    nanos: took.as_nanos() as u64,
                    unsupported: unsupported as u64,
                }),
                ..CommandReply::ok(text)
            });
        }
        ServerCommand::Pour { pos, fluid, amount } => {
            let text = format!(
                "poured {amount} of {fluid} at {} {} {}",
                pos.x, pos.y, pos.z
            );
            world
                .run_system_cached_with(scene::pour, (pos, fluid, amount))
                .map_err(|error| error.to_string())??;
            text
        }
        ServerCommand::Put {
            pos,
            name,
            amount,
            what,
        } => {
            let text = format!("put {amount} of {what} in {name}");
            world
                .run_system_cached_with(scene::put, (pos, name, amount, what))
                .map_err(|error| error.to_string())??;
            text
        }
        ServerCommand::Hotbar { slot, item } => {
            let player = source.player("hotbar")?;
            let text = format!("holding {item}");
            world
                .run_system_cached_with(scene::hold_item, (player, slot, item))
                .map_err(|error| error.to_string())??;
            text
        }
        ServerCommand::Give { item, count, fluid } => {
            let player = source.player("give")?;
            let left = world
                .run_system_cached_with(scene::give_items, (player, item.clone(), count, fluid))
                .map_err(|error| error.to_string())??;
            if left > 0 {
                warn!("give: {left} of `{item}` didn't fit");
                format!("gave {} of {item}; {left} didn't fit", count - left)
            } else {
                format!("gave {count} of {item}")
            }
        }
        ServerCommand::Structure {
            min,
            max,
            mod_id,
            name,
        } => {
            let path = world
                .run_system_cached_with(scene::save_structure, (min, max, mod_id, name))
                .map_err(|error| error.to_string())??;
            format!("saved the structure to {path}")
        }
        ServerCommand::Drop { at, item, count } => {
            let text = format!("dropped {count} of {item}");
            world
                .run_system_cached_with(scene::drop_items, (at, item, count))
                .map_err(|error| error.to_string())??;
            text
        }
        ServerCommand::Teleport(eyes) => {
            let player = source.player("tp")?;
            scene::teleport(world, player, eyes)?;
            format!("teleported to {} {} {}", eyes.x, eyes.y, eyes.z)
        }
        ServerCommand::Loader { at, radius } => {
            // A loader needs only the voxel. Round down before converting,
            // or a position just short of a boundary can load the next chunk.
            let voxel = at.floor().as_vec3();
            world.spawn((
                Name::new("Chunk Loader (command)"),
                crate::streaming::ChunkLoader::patch(defaria_core::streaming::Reach::round(radius)),
                Transform::from_translation(voxel),
                // Or it plans around the origin for a frame.
                GlobalTransform::from_translation(voxel),
            ));
            format!(
                "loading {radius} chunks around {} {} {}, undrawn",
                at.x, at.y, at.z
            )
        }
        ServerCommand::Wear(uses) => {
            let player = source.player("wear")?;
            crate::durability::wear_in_hand(world, player, uses)?
        }
        ServerCommand::Health(None) => {
            let player = source.player("health")?;
            crate::stats::report_health(world, player)?
        }
        ServerCommand::Health(Some(amount)) => {
            let player = source.player("health")?;
            let now = crate::stats::set_health(world, player, amount)?;
            format!("health set to {now}")
        }
        ServerCommand::Stat { stat, value: None } => {
            let player = source.player("stat")?;
            crate::stats::report_stat(world, player, &stat)?
        }
        ServerCommand::Stat {
            stat,
            value: Some(amount),
        } => {
            let player = source.player("stat")?;
            let (id, now) = crate::stats::set_stat(world, player, &stat, amount)?;
            format!("{id} set to {now}")
        }
        ServerCommand::Quests => {
            let player = source.player("quests")?;
            crate::quest::report_player(world, player)?
        }
        ServerCommand::Quest(quest) => {
            let player = source.player("quest")?;
            crate::quest::complete_player(world, player, &quest)?
        }
        ServerCommand::Clues => {
            let player = source.player("clues")?;
            crate::clue::report_player(world, player)?
        }
        ServerCommand::Clue(clue) => {
            let player = source.player("clue")?;
            crate::clue::find_player(world, player, &clue)?
        }
        ServerCommand::RandomTicks(per_chunk) => {
            world
                .get_resource_mut::<RandomTicks>()
                .ok_or("this server has no random ticks")?
                .per_chunk = per_chunk;
            format!("{per_chunk} random ticks a chunk each tick")
        }
        ServerCommand::Evaporation(speed) => {
            world
                .get_resource_mut::<EvaporationSpeed>()
                .ok_or("this server has no evaporation")?
                .0 = speed;
            format!("films evaporate {speed} times as fast")
        }
        ServerCommand::Fluids(region) => {
            let region = match region {
                Some((min, max)) => report::FluidRegion::Box { min, max },
                None => report::FluidRegion::Window(match source {
                    Source::Player(entity) => Some(entity),
                    Source::Console => None,
                }),
            };
            report::fluid_report(world, region)
        }
        ServerCommand::Network(pos) => report::network_report(world, pos),
        ServerCommand::Time(None) => crate::day::report(world),
        ServerCommand::Time(Some(time)) => crate::day::set(world, time)?,
        ServerCommand::Season(name, day) => crate::day::set_season(world, &name, day)?,
        ServerCommand::Weather(None) => crate::weather::report(world),
        ServerCommand::Weather(Some((kind, rain, seconds))) => {
            crate::weather::set(world, &kind, rain, seconds)?
        }
        ServerCommand::Save => {
            world.resource_mut::<SaveNow>().ask(SaveNow::Now);
            "saving the world".into()
        }
        ServerCommand::Stop => {
            world.write_message(AppExit::Success);
            "stopping the server".into()
        }
        ServerCommand::List => list(world, source),
        ServerCommand::Help => crate::script::command::help(world),
        ServerCommand::Mod { name, args } => {
            let player = match source {
                Source::Console => None,
                Source::Player(entity) => Some(entity),
            };
            return crate::script::command::run(world, player, name, args);
        }
        ServerCommand::Say(text) => {
            let from = match source {
                Source::Console => "Server".into(),
                Source::Player(_) => who(world, source),
            };
            broadcast(
                world,
                ChatLine {
                    kind: ChatKind::Said,
                    from: Some(from),
                    text,
                },
            );
            String::new()
        }
        ServerCommand::Planet(None) => {
            crate::planet::report(world.resource::<defaria_core::content::Content>())
        }
        ServerCommand::Planet(Some((to, who))) => send_to_planet(world, source, to, who)?,
        ServerCommand::Op(player) => set_operator(world, &player, true)?,
        ServerCommand::Deop(player) => set_operator(world, &player, false)?,
    };
    Ok(CommandReply::ok(text))
}

/// The players playing, by name; with their ids for those who may run
/// commands (whose job it is to list operators by id) and for the asker.
fn list(world: &mut World, source: Source) -> String {
    let full = listed(world, source);
    let asker = match source {
        Source::Player(entity) => Some(entity),
        Source::Console => None,
    };
    let mut players: Vec<String> = world
        .query_filtered::<(Entity, &Name, Option<&PlayerId>), With<Connection>>()
        .iter(world)
        .map(|(entity, name, id)| match id {
            Some(id) if full || asker == Some(entity) => format!("{name} ({id})"),
            _ => name.to_string(),
        })
        .collect();
    players.sort();
    match players.len() {
        0 => "nobody's playing".into(),
        1 => format!("1 player: {}", players[0]),
        n => format!("{n} players: {}", players.join(", ")),
    }
}

/// The player playing called `who`: the one called exactly that, or else
/// the one called that in any case; two of either is too many to guess
/// between.
fn playing_named(
    world: &mut World,
    who: &str,
) -> Result<Option<(String, PlayerId, Entity)>, String> {
    let playing: Vec<(String, PlayerId, Entity)> = world
        .query_filtered::<(&Name, &PlayerId, Entity), With<Connection>>()
        .iter(world)
        .map(|(name, id, entity)| (name.to_string(), *id, entity))
        .collect();
    let exact: Vec<_> = playing.iter().filter(|(name, ..)| name == who).collect();
    let loose: Vec<_> = (playing.iter())
        .filter(|(name, ..)| name.eq_ignore_ascii_case(who))
        .collect();
    match (exact.as_slice(), loose.as_slice()) {
        ([one], _) | ([], [one]) => Ok(Some((*one).clone())),
        ([], []) => Ok(None),
        _ => Err(format!(
            "more than one player playing is called `{who}`; give their id \
             (`list` shows it)"
        )),
    }
}

/// Sends a player (`who`, by name or id, or the one running it) to
/// another planet of the world.
fn send_to_planet(
    world: &mut World,
    source: Source,
    to: String,
    who: Option<String>,
) -> Result<String, String> {
    crate::planet::check_destination(world.resource::<defaria_core::content::Content>(), &to)?;
    let player = match who {
        Some(who) => match playing_named(world, &who)? {
            Some((_, _, entity)) => entity,
            None => {
                let id: PlayerId = who
                    .parse()
                    .map_err(|_| format!("no player called `{who}` is on this planet"))?;
                world
                    .query::<(Entity, &PlayerId)>()
                    .iter(world)
                    .find(|(_, playing)| **playing == id)
                    .map(|(entity, _)| entity)
                    .ok_or(format!("no player with id {id} is on this planet"))?
            }
        },
        None => source.player("planet")?,
    };
    let name = world
        .get::<Name>(player)
        .map_or("the player".into(), Name::to_string);
    let mut departures = world.resource_mut::<crate::planet::Departures>();
    if let Some((_, going)) = departures.0.iter().find(|(going, _)| *going == player) {
        return Err(format!("{name} is already going to {going}"));
    }
    departures.0.push((player, to.clone()));
    Ok(format!("sending {name} to {to}"))
}

/// Lets `who` (an online player's name, or an id) run commands, or stops
/// letting them, saving the list in the world's `ops.json5`.
fn set_operator(world: &mut World, who: &str, allow: bool) -> Result<String, String> {
    let named = playing_named(world, who)?.map(|(name, id, _)| (name, id));
    let (name, id) = match named {
        Some(found) => found,
        None => {
            let id: PlayerId = who
                .parse()
                .map_err(|_| format!("no player called `{who}` is playing, and it isn't an id"))?;
            (id.to_string(), id)
        }
    };
    // From the file as it is now, not as it was read: what was changed
    // by hand stays changed. One that can't be read isn't written over.
    refresh_operators(world).map_err(|error| {
        format!("can't change the operators: {error}; fix or remove the file first")
    })?;
    let mut operators = world.resource::<Operators>().clone();
    let changed = if allow {
        operators.0.insert(id)
    } else {
        operators.0.remove(&id)
    };
    if let Some(folder) = world.get_resource::<WorldFolder>() {
        ops::write(&folder.0, &operators)?;
    }
    world.insert_resource(operators);
    Ok(match (allow, changed) {
        (true, true) => format!("{name} may run commands now"),
        (true, false) => format!("{name} could already run commands"),
        (false, true) => format!("{name} may no longer run commands"),
        (false, false) => format!("{name} wasn't an operator"),
    })
}
