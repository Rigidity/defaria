//! Server commands mods' scripts register (`commands.register(name,
//! usage, run, options?)`, as a script loads; see `docs/scripting.md`):
//! [`ScriptCommands`] knows them by name, and `command` runs one when a
//! line names no engine command ([`ServerCommand::Mod`]), typed by a
//! player, at the console or by a scenario alike. Only operators may run
//! one unless it says `{ ops = false }`.
//!
//! A name the engine has, or another mod registered first, is refused
//! with an error naming both, as the scripts load. What `run` returns is
//! the reply: text, or `false` and why to refuse. A command that fails is
//! off for whoever ran it (a player, or the console) until the scripts
//! reload.
//!
//! [`ServerCommand::Mod`]: crate::command::ServerCommand::Mod

use std::collections::BTreeMap;

use bevy::prelude::*;
use mlua::{MultiValue, Value};

use super::{ScriptWorld, api::PlayerView, api::player_table, main::Body};
use crate::command::{HELP, NAMES};
use defaria_core::{
    chat::CommandReply,
    script::{CallError, Caller, ScriptCommand, ScriptRuntime, ScriptsReloaded},
};

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<ScriptCommands>()
        .add_systems(Update, rebuild.run_if(on_message::<ScriptsReloaded>));
}

/// The commands mods' scripts registered, by name: the first mod's (in
/// load order) of each name no engine command has.
#[derive(Resource, Debug)]
pub struct ScriptCommands(BTreeMap<String, ScriptCommand>);

impl FromWorld for ScriptCommands {
    fn from_world(world: &mut World) -> Self {
        world
            .get_resource::<ScriptRuntime>()
            .map_or_else(|| Self(BTreeMap::new()), Self::new)
    }
}

impl ScriptCommands {
    /// The runtime's commands, logging those whose name is taken.
    pub fn new(runtime: &ScriptRuntime) -> Self {
        let mut commands: BTreeMap<String, ScriptCommand> = BTreeMap::new();
        for command in runtime.commands() {
            if NAMES.contains(&command.name.as_str()) {
                error!(
                    "mod `{}`'s command `{}` is left out: the engine has a command so named",
                    command.mod_id, command.name
                );
            } else if let Some(first) = commands.get(&command.name) {
                error!(
                    "mod `{}`'s command `{}` is left out: mod `{}` has one so named",
                    command.mod_id, command.name, first.mod_id
                );
            } else {
                commands.insert(command.name.clone(), command.clone());
            }
        }
        Self(commands)
    }

    pub fn get(&self, name: &str) -> Option<&ScriptCommand> {
        self.0.get(name)
    }
}

fn rebuild(runtime: Res<ScriptRuntime>, mut commands: ResMut<ScriptCommands>) {
    *commands = ScriptCommands::new(&runtime);
}

/// The mod command `name`, if a mod registered one.
pub fn find(world: &World, name: &str) -> Option<ScriptCommand> {
    world.get_resource::<ScriptCommands>()?.get(name).cloned()
}

/// What `help` says: the engine's commands, then the mods'.
pub fn help(world: &World) -> String {
    let mut text = HELP.to_owned();
    if let Some(commands) = world.get_resource::<ScriptCommands>() {
        for command in commands.0.values() {
            text.push_str(", ");
            text.push_str(&command.name);
            if !command.usage.is_empty() {
                text.push(' ');
                text.push_str(&command.usage);
            }
        }
    }
    text
}

/// Runs mod command `name` with `args`, for `player` (or the console).
pub fn run(
    world: &mut World,
    player: Option<Entity>,
    name: String,
    args: Vec<String>,
) -> Result<CommandReply, String> {
    world
        .run_system_cached_with(run_command, (player, name, args))
        .map_err(|error| error.to_string())?
}

/// What a mod command's `run` is called with, and makes of what it
/// returns.
fn run_command(
    In((player, name, args)): In<(Option<Entity>, String, Vec<String>)>,
    // Left out in apps with no scripts: no mod has commands there.
    commands: Option<Res<ScriptCommands>>,
    runtime: Option<ResMut<ScriptRuntime>>,
    players: Query<Body>,
    mut world: ScriptWorld,
) -> Result<CommandReply, String> {
    let unknown = || format!("unknown command `{name}`; `help` lists them");
    let command = commands.as_ref().and_then(|commands| commands.get(&name));
    let (Some(command), Some(mut runtime)) = (command, runtime) else {
        return Err(unknown());
    };
    let view = player
        .and_then(|entity| players.get(entity).ok())
        .map(|(id, body, mode)| PlayerView::of(id, body, mode));
    // Off for whoever broke it (the console, or one player), not for
    // everyone: an open command one player's words make fail stays open.
    let caller = Caller::script(&format!("{}:command/{name}", command.mod_id), player);
    let call = world.begin(None);
    let result = runtime.call_command(caller, &command.mod_id, &name, |lua, scope, run| {
        call.run(lua, scope, run, |lua, _| {
            let player = view.map(|view| player_table(lua, &view)).transpose()?;
            Ok((
                player,
                lua.create_sequence_from(args.iter().map(String::as_str))?,
            ))
        })
    });
    let returned: MultiValue = match result {
        Ok(Some(returned)) => returned,
        Ok(None) => return Err(unknown()),
        Err(CallError::Disabled) => {
            return Err(format!(
                "`{name}` failed earlier, and is off until the scripts reload"
            ));
        }
        Err(CallError::Failed(error)) => return Err(format!("`{name}` failed: {}", error.message)),
    };
    // As Lua's `tostring` says it; nothing, or `true`, is a plain yes.
    let text = |value: Option<&Value>| match value {
        Some(Value::Nil | Value::Boolean(true)) | None => String::new(),
        Some(other) => other.to_string().unwrap_or_default(),
    };
    match returned.front() {
        Some(Value::Boolean(false)) => Err(text(returned.get(1))),
        first => Ok(CommandReply::ok(text(first))),
    }
}

#[cfg(test)]
mod tests;
