//! A mod's Luau state: the libraries scripts get, the ones they don't,
//! `require` limited to the mod and its dependencies, `log`, and the meter
//! that stops a call when it runs out of budget.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use bevy::log::{debug, error, info, warn};
use mlua::{Lua, LuaOptions, MultiValue, StdLib, Table, Value, Variadic, VmState};

use super::{
    ScriptSettings, Side,
    channel::{self, Outbox},
    source::{ModScripts, ScriptSources, Source},
};
use crate::content;

/// The libraries scripts get. Left out: `os` (time and date), `debug`
/// (reaching into other functions), `io` and `package`, which Luau
/// doesn't have anyway.
fn libraries() -> StdLib {
    StdLib::COROUTINE
        | StdLib::TABLE
        | StdLib::STRING
        | StdLib::UTF8
        | StdLib::BIT
        | StdLib::MATH
        | StdLib::BUFFER
        | StdLib::VECTOR
}

/// Base functions taken away: loading code other than through `require`
/// (`loadstring`, and mlua's own file-system `require`), reaching into
/// other functions' globals (`getfenv`, `setfenv`), the collector
/// (`collectgarbage`, `gcinfo`), and `print`, which `log.info` replaces.
const REMOVED: [&str; 7] = [
    "require",
    "loadstring",
    "getfenv",
    "setfenv",
    "collectgarbage",
    "gcinfo",
    "print",
];

/// Registry tables: the scripts loaded so far, by id (each its globals
/// table, or `false` while it's loading), and what each returned.
const ENVS: &str = "defaria.envs";
const RESULTS: &str = "defaria.results";
/// Registry table: the commands the mod's scripts registered, by name,
/// each `{ usage, run, ops }`.
const COMMANDS: &str = "defaria.commands";
/// Registry table, in states that shape trees: the scripts' compiled top
/// levels, by id, for running again.
const COMPILED: &str = "defaria.compiled";
/// Registry table, in those states: the ids of the scripts asked for since
/// [`forget_loaded`], whether they loaded or not.
const ASKED: &str = "defaria.asked";

/// The longest a registered command's name may be.
const MAX_COMMAND_NAME: usize = 32;

/// How often (in steps) [`Meter`] looks at the clock.
const CLOCK_EVERY: u64 = 16;

/// Counts a call's steps down. Luau calls the interrupt at loop back
/// edges and function calls, so a step is about a loop iteration or a
/// call. Once it reaches zero, every step raises an error, so a script
/// can't catch its way past the budget with `pcall`.
///
/// Library functions (`table.clone`, `string.rep`) do as much work in one
/// step as goes with the size of what they're given or make (those that
/// could do far more cost more, see [`charge_library`]), so once [`CLOCK_EVERY`] steps have gone by since it last
/// did (however many at a time, see [`charge_steps`]) it also checks the
/// call hasn't run past its time limit, and stops it the same way if it has.
#[derive(Debug, Default)]
pub(super) struct Meter {
    remaining: AtomicU64,
    budget: AtomicU64,
    overran: AtomicBool,
    /// How long a call may take.
    time_limit: Duration,
    /// The steps that remained when it last looked at the clock.
    looked: AtomicU64,
    /// When the call started.
    started: Mutex<Option<Instant>>,
    out_of_time: AtomicBool,
    /// The lines logged since [`Meter::start`].
    logged: AtomicU64,
    /// The messages sent since [`Meter::start`] (`net.send`).
    sent: AtomicU64,
}

impl Meter {
    /// A meter whose calls may each take `time_limit`.
    pub(super) fn new(time_limit: Duration) -> Self {
        Self {
            time_limit,
            ..Self::default()
        }
    }

    pub(super) fn start(&self, budget: u64) {
        self.budget.store(budget, Ordering::Relaxed);
        self.remaining.store(budget, Ordering::Relaxed);
        self.looked.store(budget, Ordering::Relaxed);
        self.overran.store(false, Ordering::Relaxed);
        self.out_of_time.store(false, Ordering::Relaxed);
        self.logged.store(0, Ordering::Relaxed);
        self.sent.store(0, Ordering::Relaxed);
        *self.started.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    pub(super) fn overran(&self) -> bool {
        self.overran.load(Ordering::Relaxed)
    }

    /// Counts one more message sent in the running call, and returns how
    /// many it had sent before.
    pub(super) fn count_sent(&self) -> u64 {
        self.sent.fetch_add(1, Ordering::Relaxed)
    }

    /// The steps used since [`Meter::start`].
    pub(super) fn used(&self) -> u64 {
        self.budget.load(Ordering::Relaxed) - self.remaining.load(Ordering::Relaxed)
    }

    /// Whether the call has run past its time limit, looking at the clock
    /// only once [`CLOCK_EVERY`] steps have gone by since it last did.
    fn late(&self, remaining: u64) -> bool {
        if self.out_of_time.load(Ordering::Relaxed) {
            return true;
        }
        if self
            .looked
            .load(Ordering::Relaxed)
            .saturating_sub(remaining)
            < CLOCK_EVERY
        {
            return false;
        }
        self.looked.store(remaining, Ordering::Relaxed);
        let started = *self.started.lock().unwrap_or_else(|e| e.into_inner());
        let late = started.is_some_and(|started| started.elapsed() > self.time_limit);
        if late {
            self.out_of_time.store(true, Ordering::Relaxed);
        }
        late
    }

    fn step(&self, lua: &Lua) -> mlua::Result<VmState> {
        let remaining = self.remaining.load(Ordering::Relaxed);
        if remaining > 0 && !self.late(remaining) {
            self.remaining.store(remaining - 1, Ordering::Relaxed);
            return Ok(VmState::Continue);
        }
        self.overran.store(true, Ordering::Relaxed);
        let at = location(lua, 0).map_or(String::new(), |(file, line)| format!("{file}:{line}: "));
        Err(mlua::Error::runtime(
            if self.out_of_time.load(Ordering::Relaxed) {
                format!(
                    "{at}ran past its time limit of {} ms",
                    self.time_limit.as_millis()
                )
            } else {
                format!(
                    "{at}ran past its budget of {} steps",
                    self.budget.load(Ordering::Relaxed)
                )
            },
        ))
    }
}

/// Charges the running call `steps` more steps, for work the engine does
/// for it in one call (a search, an edit of many blocks), so the step
/// budget holds that too. Running out is the same error as a loop's.
pub fn charge_steps(lua: &Lua, steps: u64) -> mlua::Result<()> {
    let Some(meter) = lua.app_data_ref::<Arc<Meter>>().map(|meter| meter.clone()) else {
        return Ok(());
    };
    let remaining = meter.remaining.load(Ordering::Relaxed);
    if remaining >= steps {
        meter.remaining.store(remaining - steps, Ordering::Relaxed);
        return Ok(());
    }
    meter.remaining.store(0, Ordering::Relaxed);
    meter.step(lua).map(|_| ())
}

/// The file and line of the script running at stack `level`, or, if a
/// library function is running there (such as `string.find`, or `pcall`
/// between the script and a function of ours), of the innermost script
/// below it: library functions have no file or line of their own.
fn location(lua: &Lua, level: usize) -> Option<(String, usize)> {
    (level..)
        .map_while(|level| {
            lua.inspect_stack(level, |debug| {
                let source = debug.source();
                if source.what == "C" {
                    return None;
                }
                // (`library.luau`'s functions have no lines.)
                let line = debug.current_line().filter(|&line| line > 0)?;
                Some((source.short_src?.into_owned(), line))
            })
        })
        .flatten()
        .next()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// One line a script logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub mod_id: String,
    pub level: LogLevel,
    /// Where it was logged from, when Luau knows.
    pub file: Option<String>,
    pub line: Option<u32>,
    pub message: String,
}

/// How many recent lines [`LogHistory`] keeps.
const LOG_HISTORY: usize = 256;

/// The longest message a line keeps, in bytes; the rest is cut off and
/// counted, so logging a huge string doesn't keep it.
pub(super) const LOG_LINE_MAX: usize = 4096;

/// How many lines one call (or load) may log. Past that, one line says
/// lines were dropped, and the rest are.
pub(super) const LOG_LINES_PER_CALL: u64 = 100;

/// The most recent lines scripts logged, for tests and tools. Everything
/// also goes to the game's log as it's logged.
#[derive(Debug, Default)]
pub struct LogHistory(Mutex<VecDeque<LogLine>>);

impl LogHistory {
    fn push(&self, line: LogLine) {
        let mut lines = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if lines.len() == LOG_HISTORY {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    pub fn lines(&self) -> Vec<LogLine> {
        let lines = self.0.lock().unwrap_or_else(|e| e.into_inner());
        lines.iter().cloned().collect()
    }
}

/// What every mod's state on one side shares: the side, where what's
/// logged goes, and where what's sent waits.
pub(super) struct Shared {
    pub side: Side,
    pub log: Arc<LogHistory>,
    pub outbox: Arc<Outbox>,
}

/// A new, sandboxed state for `scripts`' mod.
pub(super) fn new_state(
    scripts: &ModScripts,
    sources: Arc<ScriptSources>,
    settings: &ScriptSettings,
    meter: Arc<Meter>,
    shared: &Shared,
) -> mlua::Result<Lua> {
    let lua = Lua::new_with(libraries(), LuaOptions::new())?;
    let globals = lua.globals();
    for name in REMOVED {
        globals.raw_set(name, Value::Nil)?;
    }
    globals.raw_set("log", log_table(&lua, &scripts.id, shared.log.clone())?)?;
    globals.raw_set("world", super::api::world_table(&lua)?)?;
    globals.raw_set("side", shared.side.name())?;
    globals.raw_set(
        "net",
        channel::net_table(&lua, shared.side, &scripts.id, shared.outbox.clone())?,
    )?;
    globals.raw_set("require", require_function(&lua, scripts, sources)?)?;
    super::api::add_lazy_globals(&lua, &globals)?;
    lua.set_app_data(super::api::ScriptMod(scripts.id.clone()));
    charge_library(&lua)?;
    // The same random numbers every run, so headless runs repeat.
    lua.load("math.randomseed(0)").exec()?;
    lua.set_named_registry_value(ENVS, lua.create_table()?)?;
    lua.set_named_registry_value(RESULTS, lua.create_table()?)?;
    lua.set_named_registry_value(COMMANDS, lua.create_table()?)?;
    globals.raw_set("commands", commands_table(&lua, shared.side)?)?;
    // Globals and the libraries become read-only, and every script gets a
    // globals table of its own (see `load`).
    lua.sandbox(true)?;
    lua.set_memory_limit(settings.memory_limit)?;
    // For `log`, which counts the lines each call logs.
    lua.set_app_data(meter.clone());
    lua.set_interrupt(move |lua| meter.step(lua));
    Ok(lua)
}

/// The most bytes of text or pattern a library function may go through for
/// each byte or argument it's given without costing more steps for it:
/// little enough that its work still goes with what it's given. So
/// searches for short text, however long the text searched, cost nothing.
const SHORT: usize = 64;

/// How many bytes Luau compares in about the time a step takes, when it
/// compares text with text (`memcmp`), as measured by `measure_searches`.
const COMPARED_PER_STEP: f64 = 512.0;

/// How many bytes of a pattern's set (`[...]`) Luau goes through in about
/// the time a step takes, looking for a character, or of a number's text.
const READ_PER_STEP: f64 = 16.0;

/// Has the library functions that could do far more work in a step than
/// goes with what they're given cost the steps of it (`library.luau`, which
/// says which and how). The others' work goes with the size of what they're
/// given or make, which the memory limit holds, and the time limit stops
/// those that call them over and over.
pub(super) fn charge_library(lua: &Lua) -> mlua::Result<()> {
    let search = lua.create_function(
        |lua, (name, text, pattern, rest): (mlua::LuaString, Value, mlua::LuaString, MultiValue)| {
            // (A number's text is too short to matter.)
            let Value::String(text) = text else {
                return Ok(());
            };
            let (name, pattern) = (name.as_bytes(), pattern.as_bytes());
            let mut length = text.as_bytes().len();
            if matches!(&*name, b"find" | b"match") {
                length -= skipped(rest.front(), length);
            }
            let plain = match &*name {
                b"split" => true,
                b"find" => {
                    let asked = (rest.get(1))
                        .is_some_and(|plain| !matches!(plain, Value::Nil | Value::Boolean(false)));
                    asked || !pattern.iter().any(|c| b"^$*+?.([%-".contains(c))
                }
                _ => false,
            };
            let (places, bytes, per_step) = if plain {
                // Text longer than what's searched isn't anywhere in it.
                let places = (length + 1).saturating_sub(pattern.len());
                (places, pattern.len(), COMPARED_PER_STEP)
            } else {
                // Each try of a pattern counts a step, but not each
                // character a set goes on for (`[...]*`).
                (length, longest_set(&pattern), READ_PER_STEP)
            };
            let steps = places as f64 * bytes.saturating_sub(SHORT) as f64 / per_step;
            charge_steps(lua, steps as u64)
        },
    )?;
    // Whether `list` is only numbers or only short text, having charged for
    // sorting it if so.
    let sort = lua.create_function(|lua, list: Table| {
        let length = list.raw_len();
        for i in 1..=length {
            match list.raw_get(i)? {
                Value::Integer(_) | Value::Number(_) => {}
                Value::String(text) if text.as_bytes().len() <= SHORT => {}
                _ => return Ok(false),
            }
        }
        let compared = length as f64 * (length.max(1) as f64).log2();
        charge_steps(lua, (compared / ENTRIES_PER_STEP as f64) as u64)?;
        Ok(true)
    })?;
    let texts = lua.create_function(|lua, args: MultiValue| {
        let bytes: usize = (args.iter())
            .map(|arg| match arg {
                Value::String(text) => text.as_bytes().len(),
                _ => 0,
            })
            .sum();
        charge_steps(lua, (bytes as f64 / READ_PER_STEP) as u64)
    })?;
    let is_library =
        lua.create_function(|_, function: mlua::Function| Ok(function.info().what == "C"))?;
    lua.load(include_str!("library.luau"))
        .set_name("=library")
        .set_compiler(mlua::chunk::Compiler::new().set_debug_level(0))
        .call((search, sort, texts, is_library, SHORT))
}

/// How many bytes of a text `length` long a search from `init` (the place
/// to start, from 1, or from the end if negative) skips, as Luau reads it:
/// cut to a whole number, which past an `i32` may be any.
fn skipped(init: Option<&Value>, length: usize) -> usize {
    let init = match init {
        Some(Value::Integer(init)) => *init as f64,
        Some(Value::Number(init)) => init.trunc(),
        _ => 0.0,
    };
    if init == 0.0 || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&init) {
        0
    } else if init < 0.0 {
        length.saturating_sub(-init as usize)
    } else {
        (init as usize - 1).min(length)
    }
}

/// How long the longest set (`[...]`) in `pattern` is.
fn longest_set(pattern: &[u8]) -> usize {
    let (mut longest, mut at) = (0, 0);
    while at < pattern.len() {
        match pattern[at] {
            // (`%bxy` goes from an `x` to its `y`, whatever they are.)
            b'%' if pattern.get(at + 1) == Some(&b'b') => at += 4,
            b'%' => at += 2,
            b'[' => {
                let start = at;
                at += 1 + usize::from(pattern.get(at + 1) == Some(&b'^'));
                // (A `]` that comes first is one of its characters.)
                loop {
                    at += if pattern.get(at) == Some(&b'%') { 2 } else { 1 };
                    if at >= pattern.len() || pattern[at] == b']' {
                        break;
                    }
                }
                longest = longest.max(at.min(pattern.len()) - start);
            }
            _ => at += 1,
        }
    }
    longest
}

/// The `require` of `scripts`' mod.
fn require_function(
    lua: &Lua,
    scripts: &ModScripts,
    sources: Arc<ScriptSources>,
) -> mlua::Result<mlua::Function> {
    let mut allowed = vec![scripts.id.clone()];
    allowed.extend(scripts.dependencies.iter().cloned());
    let mod_id = scripts.id.clone();
    lua.create_function(move |lua, name: String| {
        let id = content::qualify(&name, &mod_id).map_err(mlua::Error::runtime)?;
        let namespace = id.split_once(':').map_or("", |(namespace, _)| namespace);
        if !allowed.iter().any(|a| a == namespace) {
            return Err(mlua::Error::runtime(format!(
                "can't require `{id}`: a script can only require scripts from its own mod \
                 and the mods it depends on"
            )));
        }
        require(lua, &sources, &id)
    })
}

/// What scripts that shape trees don't get, besides [`REMOVED`]: catching
/// errors, since running out of memory is one, and what may do any amount of
/// work in a step.
const NOT_SHAPING: [&str; 4] = ["pcall", "xpcall", "newproxy", "string"];

/// The `table` functions they get, which cost the steps of the work they
/// do; the rest go through a table of any size for nothing.
const SHAPING_TABLE: [&str; 9] = [
    "insert", "remove", "sort", "concat", "clone", "find", "move", "create", "unpack",
];

/// How many of a table's entries, or a string's bytes, a library function
/// goes through in a step.
const ENTRIES_PER_STEP: usize = 16;

/// A new state for shaping trees in (see [`super::shape`]): `scripts`'
/// mod's scripts load in it afresh for each, with nothing but arithmetic,
/// tables and `log`.
pub(super) fn new_shape_state(
    scripts: &ModScripts,
    sources: Arc<ScriptSources>,
    meter: Arc<Meter>,
) -> mlua::Result<Lua> {
    let libraries = StdLib::TABLE | StdLib::BIT | StdLib::MATH | StdLib::VECTOR | StdLib::STRING;
    let lua = Lua::new_with(libraries, LuaOptions::new())?;
    charge_library(&lua)?;
    let globals = lua.globals();
    // Of the string library, only what `{ }` in a string in backticks is.
    let format: mlua::Function = globals.raw_get::<Table>("string")?.raw_get("format")?;
    let strings = lua.create_table()?;
    strings.raw_set(
        "format",
        lua.create_function(move |lua, args: Variadic<Value>| {
            let args: Vec<Value> = (args.into_iter())
                .map(|value| without_address(lua, value))
                .collect::<mlua::Result<_>>()?;
            format.call::<Value>(Variadic::from_iter(args))
        })?,
    )?;
    strings.set_readonly(true);
    let meta = lua.create_table()?;
    meta.raw_set("__index", strings)?;
    lua.set_type_metatable::<mlua::LuaString>(Some(meta));
    for name in REMOVED.into_iter().chain(NOT_SHAPING) {
        globals.raw_set(name, Value::Nil)?;
    }
    let table = metered_table(&lua, &globals.raw_get("table")?)?;
    globals.raw_set("unpack", table.raw_get::<Value>("unpack")?)?;
    globals.raw_set("table", table)?;
    globals.raw_set(
        "tostring",
        lua.create_function(|lua, value: Value| match without_address(lua, value)? {
            text @ Value::String(_) => Ok(text),
            value => Ok(Value::String(lua.create_string(value.to_string()?)?)),
        })?,
    )?;
    let number: mlua::Function = globals.raw_get("tonumber")?;
    globals.raw_set(
        "tonumber",
        lua.create_function(move |lua, args: MultiValue| {
            if let Some(Value::String(text)) = args.front() {
                charge_steps(lua, (text.as_bytes().len() / ENTRIES_PER_STEP) as u64)?;
            }
            number.call::<Value>(args)
        })?,
    )?;
    let log = log_table(&lua, &scripts.id, Arc::default())?;
    globals.raw_set("log", log)?;
    globals.raw_set("require", require_function(&lua, scripts, sources)?)?;
    lua.set_named_registry_value(COMPILED, lua.create_table()?)?;
    lua.sandbox(true)?;
    lua.set_app_data(meter.clone());
    lua.set_interrupt(move |lua| meter.step(lua));
    Ok(lua)
}

/// `value`, or what kind of thing it is if its text would be its address,
/// which is different every run.
fn without_address(lua: &Lua, value: Value) -> mlua::Result<Value> {
    match value {
        Value::Table(_) | Value::Function(_) | Value::UserData(_) | Value::Thread(_) => {
            lua.create_string(value.type_name()).map(Value::String)
        }
        value => Ok(value),
    }
}

/// The [`SHAPING_TABLE`] functions of `library`, metered.
fn metered_table(lua: &Lua, library: &Table) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    for name in SHAPING_TABLE {
        let function: mlua::Function = library.raw_get(name)?;
        let metered = lua.create_function(move |lua, args: MultiValue| {
            let number = |i: usize, default: f64| match args.get(i) {
                None | Some(Value::Nil) => Ok(default),
                Some(Value::Integer(n)) => Ok(*n as f64),
                Some(Value::Number(n)) => Ok(*n),
                // The library takes text for a number too.
                Some(value) => Err(mlua::Error::runtime(format!(
                    "argument {} of `table.{name}` is a {}, not a number",
                    i + 1,
                    value.type_name()
                ))),
            };
            let length = match args.front() {
                Some(Value::Table(table)) => table.raw_len() as f64,
                _ => 0.0,
            };
            let between = |from, to| Ok::<_, mlua::Error>(number(to, length)? - number(from, 1.0)?);
            let entries = match name {
                "create" => number(0, 0.0)?,
                "move" => between(1, 2)?,
                "unpack" => between(1, 2)?,
                "concat" => between(2, 3)?,
                // At the end, neither moves the rest.
                "insert" if args.len() < 3 => 0.0,
                "remove" if args.len() < 2 => 0.0,
                // It may be past a hole, so how far it'd look isn't known.
                "find" if args.len() > 2 => {
                    return Err(mlua::Error::runtime(
                        "`table.find` takes only a table and a value here",
                    ));
                }
                _ => length,
            };
            charge_steps(lua, (entries.max(0.0) / ENTRIES_PER_STEP as f64) as u64)?;
            function.call::<MultiValue>(args)
        })?;
        table.raw_set(name, metered)?;
    }
    table.set_readonly(true);
    Ok(table)
}

/// Forgets the scripts a state has loaded, so they run again, from the
/// top, when next asked for.
pub(super) fn forget_loaded(lua: &Lua) -> mlua::Result<()> {
    lua.set_named_registry_value(ENVS, lua.create_table()?)?;
    lua.set_named_registry_value(ASKED, lua.create_table()?)?;
    lua.set_named_registry_value(RESULTS, lua.create_table()?)
}

/// The files (asset paths) of the scripts a state that shapes trees has
/// been asked for since [`forget_loaded`], those that failed too.
pub(super) fn asked_files(lua: &Lua, sources: &ScriptSources) -> mlua::Result<Vec<String>> {
    let asked: Table = lua.named_registry_value(ASKED)?;
    let ids: Vec<String> = (asked.pairs::<String, Value>())
        .map(|pair| Ok(pair?.0))
        .collect::<mlua::Result<_>>()?;
    Ok((ids.iter())
        .filter_map(|id| Some(sources.get(id)?.file.clone()))
        .collect())
}

/// The top level of `source`, compiled, to run with globals `env`. States
/// that run scripts again and again keep it.
fn compiled(lua: &Lua, source: &Source, env: &Table) -> mlua::Result<mlua::Function> {
    let kept: Option<Table> = lua.named_registry_value(COMPILED)?;
    if let Some(kept) = &kept
        && let Some(function) = kept.raw_get::<Option<mlua::Function>>(source.id.as_str())?
    {
        function.set_environment(env.clone())?;
        return Ok(function);
    }
    // A closure made where the function was loaded may be the same one
    // each time, but is a new one in any other environment. So one that's
    // kept is loaded in an environment that's never used, or its first run
    // could tell itself from the rest.
    let first = match &kept {
        Some(_) => lua.create_table()?,
        None => env.clone(),
    };
    let function = lua
        .load(&source.text)
        .set_name(format!("@{}", source.file))
        .set_environment(first)
        .into_function()?;
    if let Some(kept) = &kept {
        kept.raw_set(source.id.as_str(), &function)?;
        function.set_environment(env.clone())?;
    }
    Ok(function)
}

/// What script `id` returned, loading it into this state the first time.
fn require(lua: &Lua, sources: &ScriptSources, id: &str) -> mlua::Result<Value> {
    load(lua, sources, id)?;
    let results: Table = lua.named_registry_value(RESULTS)?;
    results.raw_get(id)
}

/// Script `id`'s globals table, running the script the first time it's
/// asked for. Each script has its own: what it defines there (hooks
/// included) other scripts don't see, and it reads the shared, read-only
/// globals (the libraries and `log`) through it.
pub(super) fn load(lua: &Lua, sources: &ScriptSources, id: &str) -> mlua::Result<Table> {
    let envs: Table = lua.named_registry_value(ENVS)?;
    match envs.raw_get::<Value>(id)? {
        Value::Table(env) => return Ok(env),
        Value::Boolean(false) => {
            return Err(mlua::Error::runtime(format!(
                "`{id}` requires itself, through the scripts it requires"
            )));
        }
        _ => {}
    }
    let source = sources
        .get(id)
        .ok_or_else(|| mlua::Error::runtime(format!("there's no script `{id}`")))?;
    if let Some(asked) = lua.named_registry_value::<Option<Table>>(ASKED)? {
        asked.raw_set(id, true)?;
    }
    let env = lua.create_table()?;
    let meta = lua.create_table()?;
    meta.raw_set("__index", lua.globals())?;
    env.set_metatable(Some(meta))?;
    envs.raw_set(id, false)?;
    let result = compiled(lua, source, &env).and_then(|function| function.call::<Value>(()));
    match result {
        Ok(value) => {
            envs.raw_set(id, &env)?;
            let value = if value.is_nil() {
                Value::Boolean(true)
            } else {
                value
            };
            let results: Table = lua.named_registry_value(RESULTS)?;
            results.raw_set(id, value)?;
            Ok(env)
        }
        Err(error) => {
            envs.raw_set(id, Value::Nil)?;
            Err(error)
        }
    }
}

/// `log.debug`, `log.info`, `log.warn` and `log.error`: their arguments,
/// turned into text and joined with spaces, go to the game's log under
/// the mod's name. A message is cut to [`LOG_LINE_MAX`] bytes, and a call
/// logs at most [`LOG_LINES_PER_CALL`] lines.
fn log_table(lua: &Lua, mod_id: &str, history: Arc<LogHistory>) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    for (name, level) in [
        ("debug", LogLevel::Debug),
        ("info", LogLevel::Info),
        ("warn", LogLevel::Warn),
        ("error", LogLevel::Error),
    ] {
        let mod_id = mod_id.to_string();
        let history = history.clone();
        let function = lua.create_function(move |lua, values: Variadic<Value>| {
            let logged = lua
                .app_data_ref::<Arc<Meter>>()
                .map_or(0, |meter| meter.logged.fetch_add(1, Ordering::Relaxed));
            let (level, message) = match logged.cmp(&LOG_LINES_PER_CALL) {
                std::cmp::Ordering::Less => (level, log_message(&values)?),
                std::cmp::Ordering::Equal => (
                    LogLevel::Warn,
                    format!(
                        "logged more than {LOG_LINES_PER_CALL} lines in one call; \
                         the rest of this call's lines are dropped"
                    ),
                ),
                std::cmp::Ordering::Greater => return Ok(()),
            };
            // Level 1: what called this function.
            let at = location(lua, 1);
            let place = at
                .as_ref()
                .map_or(String::new(), |(file, line)| format!(" {file}:{line}"));
            match level {
                LogLevel::Debug => debug!(target: "script", "[{mod_id}{place}] {message}"),
                LogLevel::Info => info!(target: "script", "[{mod_id}{place}] {message}"),
                LogLevel::Warn => warn!(target: "script", "[{mod_id}{place}] {message}"),
                LogLevel::Error => error!(target: "script", "[{mod_id}{place}] {message}"),
            }
            let (file, line) = at.map(|(file, line)| (file, line as u32)).unzip();
            history.push(LogLine {
                mod_id: mod_id.clone(),
                level,
                file,
                line,
                message,
            });
            Ok(())
        })?;
        table.raw_set(name, function)?;
    }
    table.set_readonly(true);
    Ok(table)
}

/// `values` as text, joined with spaces, cut to [`LOG_LINE_MAX`] bytes
/// (with how many were cut). Strings are read in place, so a huge one
/// is never copied whole.
fn log_message(values: &[Value]) -> mlua::Result<String> {
    let mut message = Vec::new();
    let mut total = 0;
    let mut add = |bytes: &[u8]| {
        total += bytes.len();
        let room = LOG_LINE_MAX.saturating_sub(message.len());
        message.extend_from_slice(&bytes[..bytes.len().min(room)]);
    };
    for (i, value) in values.iter().enumerate() {
        if i > 0 {
            add(b" ");
        }
        match value {
            Value::String(text) => add(&text.as_bytes()),
            value => add(value.to_string()?.as_bytes()),
        }
    }
    // Cutting may split a character, which decodes as U+FFFD.
    let mut message = String::from_utf8_lossy(&message).into_owned();
    if total > LOG_LINE_MAX {
        message.push_str(&format!("…({total} bytes)"));
    }
    Ok(message)
}

/// The `commands` global: `commands.register(name, usage, run, options?)`
/// adds a server command, run as `run(player, args)` (see
/// `docs/scripting.md`). Only as a script loads; on a client it does
/// nothing, as a client has no commands.
fn commands_table(lua: &Lua, side: Side) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.raw_set(
        "register",
        lua.create_function(
            move |lua, (name, usage, run, options): (String, String, mlua::Function, Option<Table>)| {
                if super::api::in_call(lua) {
                    return Err(mlua::Error::runtime(
                        "`commands.register` registers a command as a script loads, not in a hook",
                    ));
                }
                if side == Side::Client {
                    return Ok(());
                }
                let valid = !name.is_empty()
                    && name.len() <= MAX_COMMAND_NAME
                    && (name.bytes()).all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
                if !valid {
                    return Err(mlua::Error::runtime(format!(
                        "a command's name is 1 to {MAX_COMMAND_NAME} lowercase letters, digits \
                         and `-`, not `{name}`"
                    )));
                }
                let ops = match &options {
                    Some(options) => options.get::<Option<bool>>("ops")?.unwrap_or(true),
                    None => true,
                };
                let commands: Table = lua.named_registry_value(COMMANDS)?;
                if commands.contains_key(name.as_str())? {
                    return Err(mlua::Error::runtime(format!(
                        "the command `{name}` is registered already"
                    )));
                }
                let entry = lua.create_table()?;
                entry.raw_set("usage", usage)?;
                entry.raw_set("run", run)?;
                entry.raw_set("ops", ops)?;
                commands.raw_set(name, entry)
            },
        )?,
    )?;
    table.set_readonly(true);
    Ok(table)
}

/// The commands a mod's scripts registered, by name.
pub(super) fn registered_commands(
    lua: &Lua,
    mod_id: &str,
) -> mlua::Result<Vec<super::ScriptCommand>> {
    let commands: Table = lua.named_registry_value(COMMANDS)?;
    let mut list = Vec::new();
    for pair in commands.pairs::<String, Table>() {
        let (name, entry) = pair?;
        list.push(super::ScriptCommand {
            mod_id: mod_id.to_owned(),
            name,
            usage: entry.raw_get("usage")?,
            ops: entry.raw_get("ops")?,
        });
    }
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

/// The function a mod's command `name` runs, if it registered one.
pub(super) fn command_function(lua: &Lua, name: &str) -> mlua::Result<Option<mlua::Function>> {
    let commands: Table = lua.named_registry_value(COMMANDS)?;
    let Some(entry): Option<Table> = commands.raw_get(name)? else {
        return Ok(None);
    };
    entry.raw_get("run")
}
