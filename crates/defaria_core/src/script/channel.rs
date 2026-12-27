//! The channel a mod's scripts on a client and on its server talk
//! through: `net.send` on one side, the same mod's `on_message` hooks on
//! the other. A message is a channel name the mod picks and a plain value
//! (or none), and goes as a [`ScriptMessage`] in the game's own protocol
//! (`net::ClientMessage::Script`, `net::ServerMessage::Script`).
//!
//! - On a client, `net.send(channel, value?)` sends its server's scripts
//!   a message, and returns whether it went: a client sends at most
//!   [`MESSAGES_PER_SECOND`] (in bursts of up to [`MESSAGE_BURST`]), and
//!   past that its messages are dropped, so a script can't flood the
//!   server. The server holds each connection to the same budget, and
//!   drops what's over it.
//! - On the server, `net.send(player, channel, value?)` sends one player's
//!   client a message (`player` is the `player` an `on_message` was
//!   handed, or its `id`), and `net.broadcast(channel, value?)` every
//!   player's.
//!
//! Either side's message is at most [`MAX_MESSAGE_BYTES`] encoded, its
//! channel at most [`MAX_CHANNEL_BYTES`], and one hook call sends at most
//! [`MESSAGES_PER_CALL`]: more is an error, which fails the hook.
//! What a hook sends is kept in the runtime's [`Outbox`], which each
//! side's systems empty onto the connection once a frame.

use std::sync::{Arc, Mutex};

use bevy::reflect::Reflect;
use mlua::{Lua, Table, Value};

use super::{Side, api::from_lua, sandbox::Meter};
use crate::{block_entity, identity::PlayerId, net::ScriptMessage};

/// The most a message may take encoded, its mod's id and channel
/// included, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 4096;
/// The longest a channel's name may be, in bytes.
pub const MAX_CHANNEL_BYTES: usize = 64;
/// How many messages one hook call may send.
pub const MESSAGES_PER_CALL: u64 = 16;
/// How many messages a second a client's scripts may send, on average.
pub const MESSAGES_PER_SECOND: f64 = 20.0;
/// How many a client's scripts may send at once, after a quiet spell.
pub const MESSAGE_BURST: f64 = 40.0;

/// Who a message is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipient {
    /// The server's scripts: what a client sends.
    Server,
    /// The client of the player with this id, as `player.id` gives it.
    Player(PlayerId),
    /// Every player's client.
    Everyone,
}

/// A message a script sent, waiting to go.
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    pub to: Recipient,
    pub message: ScriptMessage,
}

/// How many times [`MESSAGE_BURST`] the server lets a connection send at
/// once. Messages a client sent at its own rate can arrive bunched up (a
/// frame late, or held behind a lost packet over QUIC), so the server
/// leaves room for that: a client that keeps to its budget, with up to
/// [`MESSAGE_BURST`] / [`MESSAGES_PER_SECOND`] seconds (two) of its
/// messages arriving at once, is never dropped. Only one that ignores its
/// own limit is.
pub const SERVER_SLACK: f64 = 2.0;

/// How many messages may go now: up to a burst, refilled at
/// [`MESSAGES_PER_SECOND`]. A client's scripts are held to
/// [`MessageBudget::default`] (bursts of [`MESSAGE_BURST`]); the server
/// holds each connection to [`MessageBudget::server`], with more room.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct MessageBudget {
    tokens: f64,
    burst: f64,
}

impl Default for MessageBudget {
    fn default() -> Self {
        Self {
            tokens: MESSAGE_BURST,
            burst: MESSAGE_BURST,
        }
    }
}

impl MessageBudget {
    /// The budget the server holds a client's connection to: the client's
    /// rate, with [`SERVER_SLACK`] times its burst.
    pub fn server() -> Self {
        let burst = MESSAGE_BURST * SERVER_SLACK;
        Self {
            tokens: burst,
            burst,
        }
    }

    /// `seconds` more have passed.
    pub fn refill(&mut self, seconds: f64) {
        self.tokens = (self.tokens + seconds.max(0.0) * MESSAGES_PER_SECOND).min(self.burst);
    }

    /// Takes one message's worth, if there is one.
    pub fn take(&mut self) -> bool {
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// What a runtime's scripts sent and the engine hasn't taken yet, shared
/// by its mods' states; and, on a client, the budget its messages are
/// held to.
#[derive(Debug, Default)]
pub struct Outbox(Mutex<OutboxState>);

#[derive(Debug, Default)]
struct OutboxState {
    sent: Vec<Outgoing>,
    budget: MessageBudget,
}

impl Outbox {
    /// What's been sent since the last call, oldest first.
    pub fn take(&self) -> Vec<Outgoing> {
        std::mem::take(&mut self.lock().sent)
    }

    /// `seconds` more have passed, for a client's budget.
    pub fn refill(&self, seconds: f64) {
        self.lock().budget.refill(seconds);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, OutboxState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Whether a message from the other side is one this side takes: its
/// channel and its size within the limits. (Its mod is the receiver's to
/// check: a mod with no scripts takes nothing.)
pub fn check(message: &ScriptMessage) -> Result<(), String> {
    if message.channel.len() > MAX_CHANNEL_BYTES {
        return Err(format!(
            "a channel's name is at most {MAX_CHANNEL_BYTES} bytes"
        ));
    }
    let bytes = crate::net::encode(message).len();
    if bytes > MAX_MESSAGE_BYTES {
        return Err(format!(
            "a message is {bytes} bytes, more than the {MAX_MESSAGE_BYTES} it may take"
        ));
    }
    Ok(())
}

/// The `net` global for mod `mod_id`'s scripts on `side`.
pub(super) fn net_table(
    lua: &Lua,
    side: Side,
    mod_id: &str,
    outbox: Arc<Outbox>,
) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    match side {
        Side::Client => {
            let (mod_id, outbox) = (mod_id.to_string(), outbox.clone());
            table.raw_set(
                "send",
                lua.create_function(move |lua, (channel, value): (String, Value)| {
                    let message = message(lua, &mod_id, channel, value)?;
                    let mut state = outbox.lock();
                    if !state.budget.take() {
                        return Ok(false);
                    }
                    state.sent.push(Outgoing {
                        to: Recipient::Server,
                        message,
                    });
                    Ok(true)
                })?,
            )?;
        }
        Side::Server => {
            let (id, out) = (mod_id.to_string(), outbox.clone());
            table.raw_set(
                "send",
                lua.create_function(
                    move |lua, (player, channel, value): (Value, String, Value)| {
                        let to = Recipient::Player(player_id(&player)?);
                        let message = message(lua, &id, channel, value)?;
                        out.lock().sent.push(Outgoing { to, message });
                        Ok(true)
                    },
                )?,
            )?;
            let id = mod_id.to_string();
            table.raw_set(
                "broadcast",
                lua.create_function(move |lua, (channel, value): (String, Value)| {
                    let message = message(lua, &id, channel, value)?;
                    outbox.lock().sent.push(Outgoing {
                        to: Recipient::Everyone,
                        message,
                    });
                    Ok(true)
                })?,
            )?;
        }
    }
    table.set_readonly(true);
    Ok(table)
}

/// A message from what a script passed `net.send`, counted against the
/// call's [`MESSAGES_PER_CALL`] and checked against the limits.
fn message(lua: &Lua, mod_id: &str, channel: String, value: Value) -> mlua::Result<ScriptMessage> {
    let sent = lua
        .app_data_ref::<Arc<Meter>>()
        .map_or(0, |meter| meter.count_sent());
    if sent >= MESSAGES_PER_CALL {
        return Err(mlua::Error::runtime(format!(
            "`net.send` sent more than {MESSAGES_PER_CALL} messages in one call"
        )));
    }
    let value = match value {
        Value::Nil => None,
        value => Some(from_lua(value, "message", MAX_MESSAGE_BYTES)?),
    };
    let message = ScriptMessage {
        mod_id: mod_id.to_string(),
        channel,
        value,
    };
    check(&message).map_err(mlua::Error::runtime)?;
    Ok(message)
}

/// The id of the player a script names: a player table (its `id`) or the
/// id itself.
fn player_id(player: &Value) -> mlua::Result<PlayerId> {
    let id = match player {
        Value::Table(table) => table.raw_get::<Value>("id")?,
        other => other.clone(),
    };
    let id = match &id {
        Value::String(text) => text.to_str().ok().and_then(|text| text.parse().ok()),
        _ => None,
    };
    match id {
        Some(id) => Ok(id),
        None => Err(mlua::Error::runtime(
            "`net.send` on the server sends to a player: the `player` a hook was handed, or its \
             `id`",
        )),
    }
}

/// A received message's value as a Lua value, for `on_message`.
pub fn value_to_lua(lua: &Lua, value: &Option<block_entity::Value>) -> mlua::Result<Value> {
    match value {
        Some(value) => super::api::to_lua(lua, value),
        None => Ok(Value::Nil),
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;

    use super::*;
    use crate::{
        content::{BlockState, Content, block, fixture, load},
        light::Light,
        script::{
            CallError, Caller, ErrorKind, ScriptRuntime, ScriptSettings, ScriptSources,
            api::{WorldView, call_read_only},
        },
        world::VoxelFluid,
    };

    const CALLER: Caller = Caller::Other(1);

    /// Mod `m` with script `m:s`, on `side`.
    fn runtime(side: Side, script: &str) -> ScriptRuntime {
        let sources = ScriptSources::from_mods(&load::order(
            vec![load::ModFiles::new(
                "mods/m",
                "{ id: \"m\", name: \"M\" }",
                &[("scripts/s.luau", script)],
            )],
            &mut Vec::new(),
        ));
        let runtime = ScriptRuntime::new(side, sources, ScriptSettings::untimed());
        assert!(
            runtime.load_errors().is_empty(),
            "{:?}",
            runtime.load_errors()
        );
        runtime
    }

    fn failure<R: std::fmt::Debug>(result: Result<Option<R>, CallError>) -> String {
        match result {
            Err(CallError::Failed(error)) => error.to_string(),
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn scripts_know_their_side() {
        for side in [Side::Server, Side::Client] {
            let mut runtime = runtime(side, "function on_side() return side end");
            assert_eq!(
                runtime.call_with::<_, String>(CALLER, "m:s", "on_side", ()),
                Ok(Some(side.name().to_string()))
            );
        }
    }

    #[test]
    fn a_client_sends_its_server_messages_within_its_budget() {
        let mut runtime = runtime(
            Side::Client,
            "function on_send(n)\n\
             \tlocal sent = 0\n\
             \tfor i = 1, n do if net.send('ping', { i = i }) then sent += 1 end end\n\
             \treturn sent\n\
             end",
        );
        assert_eq!(
            runtime.call_with::<_, u32>(CALLER, "m:s", "on_send", 2),
            Ok(Some(2))
        );
        let sent = runtime.outbox().take();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].to, Recipient::Server);
        assert_eq!(sent[0].message.mod_id, "m");
        assert_eq!(sent[0].message.channel, "ping");
        assert_eq!(
            sent[1].message.value.as_ref().unwrap().as_table().unwrap()["i"],
            block_entity::Value::Int(2)
        );
        assert!(runtime.outbox().take().is_empty());
        // The rest of the burst, a call at a time; then nothing goes
        // until time passes.
        let mut total = 2;
        for _ in 0..10 {
            total += runtime
                .call_with::<_, u32>(CALLER, "m:s", "on_send", 10)
                .unwrap()
                .unwrap();
        }
        assert_eq!(total, MESSAGE_BURST as u32);
        assert_eq!(runtime.outbox().take().len(), MESSAGE_BURST as usize - 2);
        runtime.outbox().refill(0.5);
        assert_eq!(
            runtime.call_with::<_, u32>(CALLER, "m:s", "on_send", 16),
            Ok(Some((MESSAGES_PER_SECOND / 2.0) as u32))
        );
    }

    #[test]
    fn a_hook_sends_only_so_many_messages_of_limited_size() {
        let mut runtime = runtime(
            Side::Client,
            "function on_flood() for i = 1, 17 do net.send('x') end end\n\
             function on_big() net.send('x', string.rep('a', 5000)) end\n\
             function on_long() net.send(string.rep('c', 65), 1) end\n\
             function on_odd() net.send('x', { f = math.floor }) end",
        );
        let error = failure(runtime.call_with::<_, ()>(CALLER, "m:s", "on_flood", ()));
        assert!(error.contains("more than 16 messages"), "{error}");
        let error = failure(runtime.call_with::<_, ()>(Caller::Other(2), "m:s", "on_big", ()));
        assert!(error.contains("bytes"), "{error}");
        let error = failure(runtime.call_with::<_, ()>(Caller::Other(3), "m:s", "on_long", ()));
        assert!(error.contains("channel"), "{error}");
        let error = failure(runtime.call_with::<_, ()>(Caller::Other(4), "m:s", "on_odd", ()));
        assert!(error.contains("function"), "{error}");
        // What the flood sent before it failed waits, as a failing hook's
        // edits stay made.
        assert_eq!(runtime.outbox().take().len(), 16);
    }

    #[test]
    fn the_server_sends_to_a_player_or_everyone() {
        let mut runtime = runtime(
            Side::Server,
            "function on_reply(player) net.send(player, 'hi', 'there') \
             net.send(string.rep('07', 32), 'hi') end\n\
             function on_all() net.broadcast('news', { a = { 1, 2 } }) end\n\
             function on_nobody() net.send('hi', 1) end",
        );
        runtime
            .call_scoped::<()>(CALLER, "m:s", "on_reply", |lua, _, hook| {
                let player = lua.create_table()?;
                player.raw_set("id", "2a".repeat(32))?;
                hook.call(player)
            })
            .unwrap();
        runtime
            .call_with::<_, ()>(CALLER, "m:s", "on_all", ())
            .unwrap();
        let sent: Vec<_> = runtime.outbox().take();
        let to: Vec<Recipient> = sent.iter().map(|s| s.to).collect();
        assert_eq!(
            to,
            [
                Recipient::Player(PlayerId([42; 32])),
                Recipient::Player(PlayerId([7; 32])),
                Recipient::Everyone
            ]
        );
        assert_eq!(sent[1].message.value, None);
        let error = failure(runtime.call_with::<_, ()>(Caller::Other(6), "m:s", "on_nobody", ()));
        assert!(error.contains("sends to a player"), "{error}");
    }

    /// A world of stone everywhere, with full sky light, at a time.
    struct Stone(Content, u64);

    impl WorldView for Stone {
        fn content(&self) -> &Content {
            &self.0
        }
        fn block(&self, _: IVec3) -> Option<BlockState> {
            Some(block("stone"))
        }
        fn damage(&self, _: IVec3) -> crate::mending::Damage {
            [0; 2]
        }

        fn fluid(&self, _: IVec3) -> Option<VoxelFluid> {
            None
        }
        fn light(&self, _: IVec3) -> Option<Light> {
            Some(Light::new(15, [0; 3]))
        }
        fn time(&self) -> u64 {
            self.1
        }
    }

    #[test]
    fn a_client_reads_the_world_but_cant_change_it() {
        let mut runtime = runtime(
            Side::Client,
            "function on_read(x)\n\
             \tlocal b = world.block(x, 0, 0)\n\
             \treturn b.id, b.light.sky, b.data == nil, b:neighbour('up').id\n\
             end\n\
             function on_write() world.block(0, 0, 0):set('fixture:glass') end\n\
             function on_set_state() world.block(0, 0, 0):set_state({ lit = true }) end",
        );
        let view = Stone(fixture().clone(), 0);
        let read = call_read_only::<_, (String, u8, bool, String)>(
            &mut runtime,
            CALLER,
            "m:s",
            "on_read",
            &view,
            |_| Ok(3),
        );
        assert_eq!(
            read,
            Ok(Some((
                "fixture:stone".into(),
                15,
                true,
                "fixture:stone".into()
            )))
        );
        for (i, hook) in ["on_write", "on_set_state"].into_iter().enumerate() {
            let caller = Caller::Other(10 + i as u64);
            let result =
                call_read_only::<_, ()>(&mut runtime, caller, "m:s", hook, &view, |_| Ok(()));
            let Err(CallError::Failed(error)) = result else {
                panic!("{hook}: {result:?}");
            };
            assert_eq!(error.kind, ErrorKind::Runtime);
            assert!(error.message.contains("read-only on a client"), "{error}");
            assert_eq!(error.line, Some(5 + i as u32), "{error}");
            assert!(runtime.is_disabled(caller));
        }
    }

    /// `world.time()` says the world's ticks, which day it is from 1, the
    /// time of day and the daylight then, on the test planet's 20-minute
    /// days (24000 ticks); with no planet, it's always day 1's midnight
    /// in full daylight.
    #[test]
    fn scripts_read_the_world_time() {
        let mut runtime = runtime(
            Side::Client,
            "function on_time()\n\
             \tlocal t = world.time()\n\
             \treturn t.ticks, t.day, t.time, t.daylight\n\
             end",
        );
        let mut read = |content: &Content, ticks: u64| {
            call_read_only::<_, (u64, u64, f64, f32)>(
                &mut runtime,
                CALLER,
                "m:s",
                "on_time",
                &Stone(content.clone(), ticks),
                |_| Ok(()),
            )
            .unwrap()
            .unwrap()
        };
        assert_eq!(
            read(fixture(), 12_000),
            (12_000, 1, 0.5, 1.0),
            "noon of day 1"
        );
        let (ticks, day, time, daylight) = read(fixture(), 24_000 + 6_000);
        assert_eq!((ticks, day, time), (30_000, 2, 0.25));
        assert!(0.0 < daylight && daylight < 1.0, "dawn: {daylight}");
        let midnight = read(fixture(), 48_000);
        assert_eq!(midnight.1, 3);
        assert!(midnight.3 < 0.2, "night: {}", midnight.3);
        let mut no_planet = fixture().clone();
        no_planet.planets.clear();
        assert_eq!(read(&no_planet, 30_000), (30_000, 1, 0.0, 1.0));
    }

    #[test]
    fn a_budget_allows_a_burst_then_its_rate() {
        let mut budget = MessageBudget::default();
        let burst = (0..100).take_while(|_| budget.take()).count();
        assert_eq!(burst, MESSAGE_BURST as usize);
        assert!(!budget.take());
        budget.refill(0.5);
        let then = (0..100).take_while(|_| budget.take()).count();
        assert_eq!(then, (MESSAGES_PER_SECOND / 2.0) as usize);
        budget.refill(1000.0);
        assert_eq!(
            (0..100).take_while(|_| budget.take()).count(),
            MESSAGE_BURST as usize
        );
    }

    /// A client that sends as fast as its budget lets it, every frame,
    /// never has a message dropped by the server, even when a second's
    /// worth arrives bunched up with the next; one that sends twice as
    /// fast is dropped.
    #[test]
    fn the_server_leaves_room_for_messages_that_arrive_bunched_up() {
        let frame = 1.0 / 60.0;
        // What the client sends each frame, for ten seconds.
        let mut client = MessageBudget::default();
        let sent: Vec<usize> = (0..600)
            .map(|_| {
                client.refill(frame);
                (0..100).take_while(|_| client.take()).count()
            })
            .collect();
        // The server gets nothing for two seconds at a time, then
        // everything sent in them at once.
        let mut server = MessageBudget::server();
        let mut dropped = 0;
        for two_seconds in sent.chunks(120) {
            for _ in 0..120 {
                server.refill(frame);
            }
            let arrived: usize = two_seconds.iter().sum();
            dropped += (0..arrived).filter(|_| !server.take()).count();
        }
        assert_eq!(dropped, 0);
        // A message every frame, three times its rate: a client ignoring
        // its limit, cut to the rate once the slack is spent.
        let mut server = MessageBudget::server();
        let kept = (0..600)
            .filter(|_| {
                server.refill(frame);
                server.take()
            })
            .count();
        let most = MESSAGE_BURST * SERVER_SLACK + 10.0 * MESSAGES_PER_SECOND;
        assert!(kept as f64 <= most + 1.0, "{kept}");
        assert!(kept < 600);
    }

    #[test]
    fn messages_over_the_limits_are_refused() {
        let message = |channel: &str, text: usize| ScriptMessage {
            mod_id: "test".into(),
            channel: channel.into(),
            value: Some(block_entity::Value::Text("x".repeat(text))),
        };
        assert!(check(&message("hello", 100)).is_ok());
        assert!(check(&message(&"c".repeat(65), 1)).is_err());
        assert!(check(&message("hello", 5000)).is_err());
    }

    /// The members `docs/defaria.d.luau` declares for class or type
    /// `name`: each name, and whether it may be nil.
    fn declared(name: &str) -> Vec<(String, bool)> {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/defaria.d.luau");
        let types = std::fs::read_to_string(path).unwrap();
        let start = types
            .find(&format!("declare class {name}\n"))
            .or_else(|| types.find(&format!("export type {name} = {{")))
            .unwrap_or_else(|| panic!("`{name}` isn't declared"));
        let body = &types[start..];
        let body = &body[body.find('\n').unwrap() + 1..];
        let end = body
            .find("\nend\n")
            .into_iter()
            .chain(body.find("\n}"))
            .min()
            .unwrap();
        body[..end]
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("--"))
            .map(|line| match line.strip_prefix("function ") {
                Some(method) => (method[..method.find('(').unwrap()].to_owned(), false),
                None => {
                    let (field, ty) = line.split_once(':').unwrap();
                    (field.to_owned(), ty.trim_end_matches(',').ends_with('?'))
                }
            })
            .collect()
    }

    /// What a client's script reads (a block handle, `world`'s tables)
    /// is what `docs/defaria.d.luau` says, both ways: every member it
    /// declares that isn't optional is there, and everything there is
    /// declared.
    #[test]
    fn what_scripts_read_is_what_the_type_definitions_say() {
        let mut runtime = runtime(
            Side::Client,
            "function on_check(names)\n\
             \tlocal b = world.block(0, 0, 0)\n\
             \tlocal missing = {}\n\
             \tfor _, name in names do\n\
             \t\tif b[name] == nil then table.insert(missing, name) end\n\
             \tend\n\
             \tlocal function keys(t)\n\
             \t\tlocal out = {}\n\
             \t\tfor k in t do table.insert(out, k) end\n\
             \t\treturn out\n\
             \tend\n\
             \treturn missing, {\n\
             \t\tBlockDef = keys(world.block_def(\"fixture:stone\")),\n\
             \t\tItemDef = keys(world.item_def(\"fixture:pickaxe\")),\n\
             \t\tMaterialDef = keys(world.material_def(\"fixture:iron\")),\n\
             \t\tWorldTime = keys(world.time()),\n\
             \t\tLight = keys(b.light),\n\
             \t}\n\
             end",
        );
        let required: Vec<String> = (declared("Block").into_iter())
            .filter(|(_, optional)| !optional)
            .map(|(name, _)| name)
            .collect();
        let view = Stone(fixture().clone(), 0);
        let (missing, tables) = call_read_only::<
            _,
            (Vec<String>, std::collections::BTreeMap<String, Vec<String>>),
        >(&mut runtime, CALLER, "m:s", "on_check", &view, |_| {
            Ok(required.clone())
        })
        .unwrap()
        .unwrap();
        assert!(missing.is_empty(), "a block handle has no {missing:?}");
        assert_eq!(tables.len(), 5);
        for (name, keys) in tables {
            let members = declared(&name);
            for key in &keys {
                assert!(
                    members.iter().any(|(member, _)| member == key),
                    "`{name}.{key}` isn't declared"
                );
            }
            for (member, optional) in members {
                assert!(
                    optional || keys.contains(&member),
                    "`{name}` has no `{member}`"
                );
            }
        }
    }
}
