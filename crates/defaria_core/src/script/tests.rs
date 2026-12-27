//! The runtime against the test mods in this crate's
//! `tests/fixtures/script-mods`.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use mlua::{UserData, UserDataMethods};

use super::*;

/// The fixture mods' scripts, read from disk as the game reads its own.
pub(super) fn fixture() -> ScriptSources {
    let sources = ScriptSources::read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/script-mods"),
        crate::content::MODS_DIR,
        &["scripted".into(), "other".into(), "stranger".into()],
    );
    assert!(sources.errors.is_empty(), "{:?}", sources.errors);
    sources
}

/// The fixture runtime, with no time limit, so what runs out runs out
/// of steps, the same every run.
fn runtime() -> ScriptRuntime {
    ScriptRuntime::new(Side::Server, fixture(), ScriptSettings::untimed())
}

const CALLER: Caller = Caller::Other(1);

fn failure(result: Result<Option<()>, CallError>) -> ScriptError {
    match result {
        Err(CallError::Failed(error)) => *error,
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn loads_every_mods_scripts() {
    let runtime = runtime();
    for id in [
        "scripted:answer",
        "scripted:counter",
        "scripted:util",
        "scripted:uses_util",
        "other:peek",
        "stranger:snoop",
    ] {
        assert!(runtime.is_loaded(id), "{id}");
    }
    assert!(runtime.has_hook("scripted:counter", "on_tick"));
    assert!(!runtime.has_hook("scripted:counter", "on_placed"));
    // A module's non-hook functions aren't hooks.
    assert!(!runtime.has_hook("scripted:util", "double"));
    // Only the broken script failed.
    let failed: Vec<_> = runtime.load_errors().iter().map(|e| &e.script).collect();
    assert_eq!(failed, ["scripted:broken"]);
}

#[test]
fn hooks_return_values_and_keep_script_state() {
    let mut runtime = runtime();
    for expected in 1..=3 {
        let count = runtime.call_with::<_, i32>(CALLER, "scripted:counter", "on_tick", 0.05);
        assert_eq!(count, Ok(Some(expected)));
    }
    assert_eq!(
        runtime.call_with::<_, i32>(CALLER, "scripted:uses_util", "on_double", 4),
        Ok(Some(8))
    );
}

#[test]
fn a_missing_hook_costs_nothing_and_does_nothing() {
    let mut runtime = runtime();
    assert_eq!(
        runtime.call_with::<_, ()>(CALLER, "scripted:answer", "on_placed", ()),
        Ok(None)
    );
    assert!(!runtime.is_disabled(CALLER));
}

#[test]
fn log_lines_name_the_mod_file_and_line() {
    let mut runtime = runtime();
    runtime
        .call_with::<_, i32>(CALLER, "scripted:counter", "on_tick", 0.5)
        .unwrap();
    let line = runtime.log_lines().pop().unwrap();
    assert_eq!(line.mod_id, "scripted");
    assert_eq!(line.level, LogLevel::Info);
    assert_eq!(line.message, "tick 1 0.5");
    assert_eq!(
        line.file.as_deref(),
        Some("mods/scripted/scripts/counter.luau")
    );
    assert_eq!(line.line, Some(6));
}

#[test]
fn log_lines_through_a_library_function_name_the_scripts_line() {
    let mut runtime = runtime();
    runtime
        .call_with::<_, ()>(CALLER, "scripted:counter", "on_log_caught", ())
        .unwrap();
    let line = runtime.log_lines().pop().unwrap();
    assert_eq!(line.message, "caught");
    assert_eq!(
        line.file.as_deref(),
        Some("mods/scripted/scripts/counter.luau")
    );
    assert_eq!(line.line, Some(12));
}

#[test]
fn logging_huge_strings_keeps_the_history_small() {
    let mut runtime = runtime();
    runtime
        .call_with::<_, ()>(CALLER, "scripted:counter", "on_log_huge", ())
        .unwrap();
    let lines = runtime.log_lines();
    // A hundred lines, then one saying the rest were dropped.
    assert_eq!(lines.len(), 101);
    assert!(lines[100].message.contains("dropped"), "{:?}", lines[100]);
    assert_eq!(lines[100].level, LogLevel::Warn);
    let first = &lines[0].message;
    assert!(first.ends_with("…(1000000 bytes)"), "{}", &first[4000..]);
    assert!(first.len() < 5000);
    // The next call logs again.
    runtime
        .call_with::<_, ()>(CALLER, "scripted:counter", "on_log_caught", ())
        .unwrap();
    assert_eq!(runtime.log_lines().pop().unwrap().message, "caught");
}

#[test]
fn a_huge_error_message_is_cut_like_a_log_line() {
    let mut runtime = runtime();
    let error = failure(runtime.call_with(CALLER, "scripted:counter", "on_error_huge", ()));
    assert_eq!(error.kind, ErrorKind::Runtime);
    assert!(
        error.message.ends_with("…(1000000 bytes)"),
        "{}",
        &error.message[4000..]
    );
    assert!(error.message.len() < 5000);
    // It still says where it happened.
    assert_eq!(
        error.file.as_deref(),
        Some("mods/scripted/scripts/counter.luau")
    );
    assert_eq!(error.line, Some(25));
}

#[test]
fn a_syntax_error_is_reported_with_its_line() {
    let runtime = runtime();
    let error = &runtime.load_errors()[0];
    assert_eq!(error.kind, ErrorKind::Syntax);
    assert_eq!(error.mod_id, "scripted");
    assert_eq!(
        error.file.as_deref(),
        Some("mods/scripted/scripts/broken.luau")
    );
    assert_eq!(error.line, Some(3));
    assert!(!runtime.is_loaded("scripted:broken"));
}

#[test]
fn calling_a_script_that_didnt_load_disables_the_caller() {
    let mut runtime = runtime();
    let error = failure(runtime.call_with(CALLER, "scripted:broken", "on_tick", ()));
    assert_eq!(error.kind, ErrorKind::Syntax);
    assert!(runtime.is_disabled(CALLER));
    let error = failure(runtime.call_with(Caller::Other(2), "scripted:nowhere", "on_tick", ()));
    assert_eq!(error.kind, ErrorKind::Missing);
}

#[test]
fn a_runtime_error_names_the_line_and_disables_only_its_caller() {
    let mut runtime = runtime();
    let error = failure(runtime.call_with(CALLER, "scripted:failing", "on_tick", ()));
    assert_eq!(error.kind, ErrorKind::Runtime);
    assert_eq!(
        error.file.as_deref(),
        Some("mods/scripted/scripts/failing.luau")
    );
    assert_eq!(error.line, Some(4));
    assert_eq!(error.hook.as_deref(), Some("on_tick"));
    assert!(error.message.contains("attempt to index nil"), "{error}");

    // Disabled from now on, without running or logging again.
    assert!(runtime.is_disabled(CALLER));
    assert_eq!(
        runtime.call_with::<_, i32>(CALLER, "scripted:answer", "on_answer", ()),
        Err(CallError::Disabled)
    );
    // Other callers carry on.
    let other = Caller::Other(2);
    assert_eq!(
        runtime.call_with::<_, i32>(other, "scripted:answer", "on_answer", ()),
        Ok(Some(42))
    );
    // Until the scripts reload.
    runtime.reload(None);
    assert!(!runtime.is_disabled(CALLER));
    assert_eq!(runtime.generation(), 1);
}

#[test]
fn a_runaway_loop_is_stopped_by_the_budget() {
    let mut runtime = runtime();
    let error = failure(runtime.call_with(CALLER, "scripted:runaway", "on_tick", ()));
    assert_eq!(error.kind, ErrorKind::Budget);
    assert_eq!(
        error.file.as_deref(),
        Some("mods/scripted/scripts/runaway.luau")
    );
    assert!(matches!(error.line, Some(2 | 3)), "{error}");
    assert_eq!(
        runtime.steps_used("scripted"),
        Some(ScriptSettings::default().step_budget)
    );
}

#[test]
fn running_out_in_a_library_function_names_the_scripts_line() {
    let mut runtime = runtime();
    let error = failure(runtime.call_with(CALLER, "scripted:runaway", "on_find", ()));
    assert_eq!(error.kind, ErrorKind::Budget);
    assert_eq!(
        error.file.as_deref(),
        Some("mods/scripted/scripts/runaway.luau")
    );
    assert_eq!(error.line, Some(18), "{error}");
}

#[test]
fn catching_the_budgets_error_doesnt_escape_it() {
    let mut runtime = runtime();
    let error = failure(runtime.call_with(CALLER, "scripted:runaway", "on_catch", ()));
    assert_eq!(error.kind, ErrorKind::Budget);
}

#[test]
fn long_library_calls_are_stopped_by_the_time_limit() {
    let mut runtime = ScriptRuntime::new(Side::Server, fixture(), ScriptSettings::default());
    let started = Instant::now();
    let error = failure(runtime.call_with(CALLER, "scripted:runaway", "on_clone", ()));
    let took = started.elapsed();
    assert_eq!(error.kind, ErrorKind::Budget);
    assert!(error.message.contains("time limit of 20 ms"), "{error}");
    // Far fewer steps than the budget: it was the clock that stopped it.
    assert!(runtime.steps_used("scripted").unwrap() < 10_000);
    // The clock is read every few steps, a few copies apart.
    assert!(took < Duration::from_secs(2), "took {took:?}");
}

/// The clock is looked at however many steps are charged at once, and
/// however many came before: a loop whose every turn takes the same number
/// mustn't step over each look.
#[test]
fn work_charged_many_steps_at_once_is_stopped_by_the_time_limit() {
    let settings = ScriptSettings {
        time_limit: Duration::from_millis(1),
        ..default()
    };
    let mut runtime = ScriptRuntime::new(Side::Server, fixture(), settings);
    for turn in 0..16 * 16 {
        let (steps, before) = (turn / 16, turn % 16);
        let call = runtime.call_scoped::<()>(
            Caller::Other(turn),
            "scripted:runaway",
            "on_work",
            |lua, _, hook| {
                let work = lua.create_function(move |lua, ()| {
                    std::thread::sleep(Duration::from_micros(50));
                    charge_steps(lua, steps)
                })?;
                charge_steps(lua, before)?;
                hook.call(work)
            },
        );
        let error = failure(call);
        let stopped = error.message.contains("time limit");
        assert!(stopped, "{steps} a turn, after {before}: {error}");
    }
}

/// A call the clock stopped, after a few slow steps, counts as its whole
/// step budget, so a tick's pool of steps can't be drained by slow
/// library calls at a few steps each.
#[test]
fn a_call_that_runs_out_counts_as_its_whole_budget() {
    let mut runtime = ScriptRuntime::new(Side::Server, fixture(), ScriptSettings::default());
    let before = runtime.steps_spent();
    failure(runtime.call_with(CALLER, "scripted:runaway", "on_clone", ()));
    assert!(runtime.steps_used("scripted").unwrap() < 10_000);
    assert_eq!(
        runtime.steps_spent() - before,
        ScriptSettings::default().step_budget
    );
}

#[test]
fn a_smaller_budget_stops_sooner() {
    let mut runtime = ScriptRuntime::new(
        Side::Server,
        fixture(),
        ScriptSettings {
            step_budget: 1,
            ..default()
        },
    );
    // Even loading needs more than one step for a script with a loop at
    // its top level; these have none, so they load.
    assert!(runtime.is_loaded("scripted:counter"));
    let error = failure(runtime.call_with(CALLER, "scripted:hog", "on_tick", ()));
    assert_eq!(error.kind, ErrorKind::Budget);
}

#[test]
fn a_mod_over_its_memory_cap_fails_alone() {
    let mut runtime = ScriptRuntime::new(
        Side::Server,
        fixture(),
        ScriptSettings {
            step_budget: u64::MAX,
            time_limit: Duration::MAX,
            memory_limit: 4 << 20,
        },
    );
    let error = failure(runtime.call_with(CALLER, "scripted:hog", "on_tick", ()));
    assert_eq!(error.kind, ErrorKind::Memory);
    assert!(error.message.contains("4096 KiB"), "{error}");
    assert!(runtime.memory_used("scripted").unwrap() <= 4 << 20);
    // Other mods have caps of their own.
    assert_eq!(
        runtime.call_with::<_, i32>(Caller::Other(2), "other:peek", "on_require", ()),
        Ok(Some(42))
    );
}

#[test]
fn scripts_dont_see_each_others_globals() {
    let mut runtime = runtime();
    assert_eq!(
        runtime.call_with::<_, String>(CALLER, "scripted:secret", "on_secret", ()),
        Ok(Some("mine".into()))
    );
    // Not from another mod, hooks included...
    let (secret, hook) = runtime
        .call_with::<_, (Option<String>, Option<mlua::Function>)>(
            CALLER,
            "other:peek",
            "on_peek",
            (),
        )
        .unwrap()
        .unwrap();
    assert_eq!(secret, None);
    assert!(hook.is_none());
    // ...nor through the shared globals, which are read-only.
    let error = failure(runtime.call_with(CALLER, "other:peek", "on_write_global", ()));
    assert_eq!(error.line, Some(11), "{error}");
    assert_eq!(
        runtime.call_with::<_, String>(Caller::Other(2), "scripted:secret", "on_secret", ()),
        Ok(Some("mine".into()))
    );
}

#[test]
fn scripts_from_the_same_mod_dont_share_globals_either() {
    let sources = ScriptSources::from_mods(&crate::content::load::order(
        vec![crate::content::load::ModFiles::new(
            "mods/m",
            "{ id: \"m\", name: \"M\" }",
            &[
                ("scripts/a.luau", "shared = 1"),
                ("scripts/b.luau", "function on_read() return shared end"),
            ],
        )],
        &mut Vec::new(),
    ));
    let mut runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    assert_eq!(
        runtime.call_with::<_, Option<i32>>(CALLER, "m:b", "on_read", ()),
        Ok(Some(None))
    );
}

#[test]
fn require_reaches_only_the_mod_and_its_dependencies() {
    let mut runtime = runtime();
    assert_eq!(
        runtime.call_with::<_, i32>(CALLER, "other:peek", "on_require", ()),
        Ok(Some(42))
    );
    let error = failure(runtime.call_with(CALLER, "stranger:snoop", "on_snoop", ()));
    assert!(error.message.contains("depends on"), "{error}");
    assert_eq!(
        error.file.as_deref(),
        Some("mods/stranger/scripts/snoop.luau")
    );
    assert_eq!(error.line, Some(3));
}

#[test]
fn the_sandbox_leaves_out_the_os_files_and_loading_code() {
    let mut runtime = runtime();
    let types: Vec<String> = runtime
        .call_with::<_, mlua::Variadic<String>>(CALLER, "other:peek", "on_escape", ())
        .unwrap()
        .unwrap()
        .to_vec();
    assert!(types.iter().all(|t| t == "nil"), "{types:?}");
}

/// A stand-in for engine state, such as a machine's tank.
#[derive(Debug, Default)]
struct Tank {
    amount: f64,
}

impl UserData for Tank {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("amount", |_, tank, ()| Ok(tank.amount));
        methods.add_method_mut("fill", |_, tank, amount: f64| {
            tank.amount += amount;
            Ok(())
        });
    }
}

#[test]
fn hooks_change_engine_state_handed_to_them() {
    let mut runtime = runtime();
    let mut tank = Tank { amount: 1.0 };
    let amount = runtime.call::<_, f64>(CALLER, "scripted:tank", "on_fill", |scope| {
        Ok((scope.create_userdata_ref_mut(&mut tank)?, 2.5))
    });
    assert_eq!(amount, Ok(Some(3.5)));
    assert_eq!(tank.amount, 3.5);
}

#[test]
fn engine_handles_dont_outlive_the_call() {
    let mut runtime = runtime();
    let mut tank = Tank::default();
    runtime
        .call::<_, ()>(CALLER, "scripted:tank", "on_keep", |scope| {
            scope.create_userdata_ref_mut(&mut tank)
        })
        .unwrap();
    let error = failure(runtime.call_with(CALLER, "scripted:tank", "on_use_kept", ()));
    assert_eq!(error.kind, ErrorKind::Runtime);
    assert_eq!(error.line, Some(14), "{error}");
}

#[test]
fn changing_the_settings_reloads() {
    let mut runtime = runtime();
    runtime.set_settings(runtime.settings().clone());
    assert_eq!(runtime.generation(), 0);
    runtime.set_settings(ScriptSettings {
        step_budget: 10,
        ..default()
    });
    assert_eq!(runtime.generation(), 1);
    assert_eq!(runtime.settings().step_budget, 10);
}

#[test]
fn forgetting_a_player_enables_only_its_scripts() {
    let mut runtime = runtime();
    let (gone, stays) = (
        Entity::from_raw_u32(1).unwrap(),
        Entity::from_raw_u32(2).unwrap(),
    );
    for caller in [
        Caller::script("scripted:failing", Some(gone)),
        Caller::script("scripted:failing", Some(stays)),
        CALLER,
    ] {
        let _ = runtime.call_with::<_, ()>(caller, "scripted:failing", "on_tick", ());
        assert!(runtime.is_disabled(caller), "{caller:?}");
    }
    runtime.forget_player(gone);
    assert!(!runtime.is_disabled(Caller::script("scripted:failing", Some(gone))));
    assert!(runtime.is_disabled(Caller::script("scripted:failing", Some(stays))));
    assert!(runtime.is_disabled(CALLER));
}

/// A server's scripts run on its clients too, so a script's memory is
/// held to the cap there as well, by default: a huge string fails as a
/// script error, and the runtime goes on.
#[test]
fn a_huge_allocation_fails_on_either_side() {
    use crate::content::load::{ModFiles, order};
    let mods = order(
        vec![ModFiles::new(
            "received/greedy",
            r#"{ id: "greedy", name: "Greedy" }"#,
            &[(
                "scripts/hog.luau",
                "function on_hog() local s = string.rep('x', 2^30) end\nfunction on_fine() end",
            )],
        )],
        &mut Vec::new(),
    );
    for side in [Side::Client, Side::Server] {
        let mut runtime = ScriptRuntime::new(
            side,
            ScriptSources::from_mods(&mods),
            ScriptSettings::default(),
        );
        let error = failure(runtime.call_with(CALLER, "greedy:hog", "on_hog", ()));
        assert_eq!(error.kind, ErrorKind::Memory, "{error}");
        // The caller that failed is disabled; another call still runs.
        assert_eq!(
            runtime.call_with::<_, ()>(Caller::Other(2), "greedy:hog", "on_fine", ()),
            Ok(Some(()))
        );
    }
}

#[test]
fn loading_warns_about_on_functions_that_arent_hooks() {
    let sources = ScriptSources::from_mods(&crate::content::load::order(
        vec![crate::content::load::ModFiles::new(
            "mods/m",
            "{ id: \"m\", name: \"M\" }",
            &[(
                "scripts/lamp.luau",
                "function on_used(block) end\n\
                 function on_tik() end\n\
                 function on_use(block) end\n\
                 function on_ground() end\n\
                 local function on_helper() end\n\
                 function helper() end",
            )],
        )],
        &mut Vec::new(),
    ));
    let runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    assert_eq!(
        runtime.load_warnings(),
        [
            "mods/m/scripts/lamp.luau: `on_ground` isn't a hook, so nothing calls it; name helpers without `on_`, or make them `local` (`m:lamp`, on the server)",
            "mods/m/scripts/lamp.luau: `on_tik` isn't a hook, so nothing calls it; did you mean `on_tick`? (`m:lamp`, on the server)",
            "mods/m/scripts/lamp.luau: `on_used` isn't a hook, so nothing calls it; did you mean `on_use`? (`m:lamp`, on the server)",
        ]
    );
    // It still loads, and its real hook is still a hook.
    assert!(runtime.is_loaded("m:lamp"));
    assert!(runtime.has_hook("m:lamp", "on_use"));
}

#[test]
fn commands_are_registered_only_as_scripts_load_with_good_names_once() {
    let sources = |text: &str| {
        ScriptSources::from_mods(&crate::content::load::order(
            vec![crate::content::load::ModFiles::new(
                "mods/m",
                "{ id: \"m\", name: \"M\" }",
                &[("scripts/s.luau", text)],
            )],
            &mut Vec::new(),
        ))
    };
    let load =
        |text: &str| ScriptRuntime::new(Side::Server, sources(text), ScriptSettings::untimed());
    let ok = load("commands.register(\"good-1\", \"\", function() end)");
    assert!(ok.load_errors().is_empty(), "{:?}", ok.load_errors());
    assert_eq!(ok.commands()[0].name, "good-1");
    assert!(ok.commands()[0].ops);
    for bad in [
        "commands.register(\"Bad\", \"\", function() end)",
        "commands.register(\"\", \"\", function() end)",
        "commands.register(string.rep(\"x\", 33), \"\", function() end)",
        "commands.register(\"twice\", \"\", function() end)\ncommands.register(\"twice\", \"\", function() end)",
    ] {
        let runtime = load(bad);
        assert_eq!(runtime.load_errors().len(), 1, "{bad}");
    }
    // Not in a hook.
    let mut late = load("function on_late() commands.register(\"late\", \"\", function() end) end");
    let error = failure(
        late.call_scoped(CALLER, "m:s", "on_late", |lua, scope, hook| {
            crate::script::api::with_world(
                lua,
                scope,
                |_, _, _, _| Ok(mlua::Value::Nil),
                || hook.call::<()>(()),
            )
        }),
    );
    assert!(error.message.contains("as a script loads"), "{error}");
}

/// `docs/defaria.d.luau`, the API's types for modders' editors, names
/// every hook the engine calls and everything in the shared globals'
/// tables a script can reach (on the server, which has the most).
#[test]
fn the_type_definitions_name_the_whole_api() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/defaria.d.luau");
    let types = std::fs::read_to_string(&path).unwrap();
    for hook in hook::ALL {
        assert!(
            types.contains(&format!("type {hook} =")),
            "`{hook}` has no type"
        );
    }
    for global in [
        "world", "net", "log", "commands", "side", "storage", "require",
    ] {
        assert!(
            types.contains(&format!("declare {global}:"))
                || types.contains(&format!("declare function {global}(")),
            "`{global}` isn't declared"
        );
    }
    let sources = ScriptSources::from_mods(&crate::content::load::order(
        vec![crate::content::load::ModFiles::new(
            "mods/m",
            "{ id: \"m\", name: \"M\" }",
            &[(
                "scripts/keys.luau",
                "function on_keys()\n\
                 local keys = {}\n\
                 for _, global in { \"world\", \"net\", \"log\", \"commands\" } do\n\
                     for key in _G[global] do\n\
                         table.insert(keys, global .. \".\" .. key)\n\
                     end\n\
                 end\n\
                 return keys\n\
                 end",
            )],
        )],
        &mut Vec::new(),
    ));
    let mut runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    let keys = runtime
        .call_with::<_, Vec<String>>(CALLER, "m:keys", "on_keys", ())
        .unwrap()
        .unwrap();
    assert!(keys.len() > 15, "{keys:?}");
    for key in keys {
        let (global, name) = key.split_once('.').unwrap();
        let start = types.find(&format!("declare {global}:")).unwrap();
        let end = start + types[start..].find("\n}").unwrap();
        assert!(
            types[start..end].contains(&format!("\t{name}:")),
            "`{key}` isn't in the type definitions"
        );
    }
}

/// Runs `source` as a hook of the fixture's would be.
fn run_text<R: mlua::FromLuaMulti>(
    runtime: &mut ScriptRuntime,
    source: &str,
) -> Result<Option<R>, CallError> {
    runtime.call_scoped(CALLER, "scripted:runaway", "on_work", |lua, _, _| {
        lua.load(source)
            .set_name("@mods/scripted/scripts/text.luau")
            .call(())
    })
}

/// A library call that would do far more than what it's given would suggest
/// is refused before it starts, as a loop that long would be stopped.
#[test]
fn library_calls_that_would_take_too_long_are_refused() {
    let long = r#"local text, part = string.rep("a", 32768), string.rep("a", 16383) .. "b"
        local set = "[^" .. string.rep("b", 16384) .. "]*c"
        local numbers = table.create(100, string.rep("1", 32768))
        local numerals = string.rep("%d", 100)
        "#;
    for call in [
        "text:find(part)",
        "string.find(text, part, 1, true)",
        // What'd be special but for the flag.
        r#"text:find(part .. "%", 1, true)"#,
        // Starts that skip nothing.
        "text:find(part, -32768)",
        "text:find(part, 0)",
        "text:find(part, -0.5)",
        "text:find(part, 1.9)",
        "text:find(part, 1e10)",
        "text:find(part, 0/0)",
        r#"text:find(part, "1")"#,
        "text:split(part)",
        "text:find(set)",
        "text:match(set)",
        r#"text:match("^" .. set)"#,
        "text:gmatch(set)",
        r#"text:gsub(set, "")"#,
        // What `%b` goes between may be anything.
        r#"string.match("x%" .. text, "%bx%" .. set)"#,
        "math.max(unpack(numbers))",
        "bit32.bor(unpack(numbers))",
        "numerals:format(unpack(numbers))",
        // Catching it doesn't get past it.
        "pcall(string.find, text, part)",
    ] {
        let mut runtime = runtime();
        let error = failure(run_text(&mut runtime, &format!("{long}{call}")));
        assert_eq!(error.kind, ErrorKind::Budget, "{call}: {error}");
        assert!(error.message.contains("budget of 100000 steps"), "{error}");
        let file = Some("mods/scripted/scripts/text.luau");
        assert_eq!((error.file.as_deref(), error.line), (file, Some(5)));
    }
}

/// What a library function does over and over, each time as much as any
/// call may, costs a step each time, so the time limit can stop it.
#[test]
fn library_calls_count_what_they_do_over_and_over() {
    let lists = r#"local numbers, things, texts = {}, {}, {}
        local meta = { __lt = table.find, __eq = table.find }
        for i = 1, 500 do
            numbers[i] = i * 7919 % 1000
            things[i] = setmetatable({}, meta)
            texts[i] = tostring(numbers[i])
        end
        texts[500] = string.rep("1", 65)
        "#;
    let mut runtime = runtime();
    run_text::<()>(&mut runtime, lists).unwrap();
    let before = runtime.steps_used("scripted").unwrap();
    for call in [
        "table.sort(numbers, math.isnan)",
        // One long text among short ones.
        "table.sort(texts)",
        "table.sort(things)",
        "table.find(things, setmetatable({}, meta))",
        "table.foreach(numbers, math.randomseed)",
        "table.foreachi(numbers, math.randomseed)",
        // Gaps, to where there's nothing.
        "table.move({}, 1, 500, 1000000, numbers)",
        r#"table.move({}, "1", 500.5, -1000000, numbers)"#,
    ] {
        assert_eq!(
            run_text::<()>(&mut runtime, &format!("{lists}{call}")),
            Ok(Some(())),
            "{call}"
        );
        let used = runtime.steps_used("scripted").unwrap() - before;
        assert!(used >= 499, "{call}: {used}");
    }
}

/// Searching and sorting as scripts usually do costs a step or two a call,
/// however long the text searched, and a long search that can't get far
/// costs little.
#[test]
fn ordinary_library_calls_cost_next_to_nothing() {
    let text = r#"local text = string.rep("some words, ", 5000)
        "#;
    for (call, most) in [
        (r#"for i = 1, 100 do text:find("words;", i, true) end"#, 450),
        (r#"for i = 1, 100 do text:find("w", i) end"#, 450),
        // The whole text, and all but its end.
        ("for i = 1, 100 do text:find(text) end", 13_000),
        ("for i = 1, 100 do text:find(text:sub(-100), -120) end", 750),
        // (A step for each place a pattern's tried, as ever.)
        (
            r#"for i = 1, 100 do text:match("^[%a_][%w_]*", i) end"#,
            600,
        ),
        (r#"for _ = 1, 10 do text:split(", ") end"#, 50),
        // A long pattern, tried in one place.
        (
            r#"for i = 1, 100 do text:match("^%s*([%a_][%w_]*)" .. ("%s*(%w*)"):rep(20), i) end"#,
            6_000,
        ),
        // (A step for each time two are compared.)
        ("for _ = 1, 100 do table.sort({ 3, 1, 2 }) end", 1_000),
        (
            "for i = 1, 10 do local list = table.create(1000)
             for j = 1, 1000 do list[j] = j * 7919 % 1009 end table.sort(list) end",
            // (Of which 10,000 are the loop.)
            17_000,
        ),
        // Moving a list along, or on to the end of another.
        (
            "local list = table.create(1000, 1) for _ = 1, 100 do
                 table.move(list, 1, 1000, 2) table.move(list, 1, 1000, 1, {}) end",
            1_000,
        ),
        (
            "for i = 1, 100 do local _ = math.max(i, 2), bit32.bor(i, 2) end",
            200,
        ),
    ] {
        let mut runtime = runtime();
        assert_eq!(
            run_text::<()>(&mut runtime, &format!("{text}{call}")),
            Ok(Some(()))
        );
        let used = runtime.steps_used("scripted").unwrap();
        assert!(used <= most, "{call}: {used}");
    }
}

/// The library functions we wrap still do as they did, errors and all.
#[test]
fn wrapped_library_functions_work_as_they_did() {
    for (call, expected) in [
        (r#"return ("a.b.c"):find(".", 3, true)"#, "4 4"),
        (r#"return ("a1b22"):find("(%d)(%d)")"#, "4 5 2 2"),
        (r#"return ("key = 5"):match("(%w+) = (%w+)")"#, "key 5"),
        (r#"return ("aXbX"):gsub("X", { X = "-" })"#, "a-b- 2"),
        (r#"return ("aaa"):gsub("a", "b", 2)"#, "bba 2"),
        (r#"return table.concat(("a,b"):split(), "|")"#, "a|b"),
        (r#"return string.find(1234, 3)"#, "3 3"),
        (
            r#"local all = {} for w in ("a bc"):gmatch("%a+") do table.insert(all, w) end
               return #all, all[2]"#,
            "2 bc",
        ),
        (
            "local list = { 3, 1, 2 } table.sort(list) return unpack(list)",
            "1 2 3",
        ),
        (
            "local list = { 3, 1, 2 }
             table.sort(list, function(a, b) return a > b end) return unpack(list)",
            "3 2 1",
        ),
        (
            "local list = { 1, 2, 3 } table.move(list, 1, 3, 2) return unpack(list)",
            "1 1 2 3",
        ),
        // Far off and overlapping, either way, by a count of its own.
        (
            "local list = {} for i = 1, 200 do list[1000 + i] = i end
             table.move(list, 1001, 1200, 1050) table.move(list, 1050, 1249, 1040)
             return list[1001], list[1040], list[1239], list[1249], list[1250]",
            "1 1 200 200 nil",
        ),
        (
            r#"return ("%d %s"):format(5, "a"), string.char(72, 105)"#,
            "5 a Hi",
        ),
        (
            r#"return table.concat({ 1, 2 }, "-"), table.find({ 4, 5 }, 5)"#,
            "1-2 2",
        ),
        // Whatever a list says its length is.
        (
            "local list = setmetatable({ 3, 1, 2 }, { __len = error })
             table.sort(list) return unpack(list)",
            "1 2 3",
        ),
        // What can't be done is said as Luau says it.
        (
            r#"return select(2, pcall(table.sort, { 1, "a" }))"#,
            "attempt to compare string < number",
        ),
        (
            "return select(2, pcall(table.sort, { {}, {} }))",
            "attempt to compare table < table",
        ),
        (
            "return select(2, pcall(table.sort, { 1, true, 2 }))",
            "attempt to compare boolean < number",
        ),
        (
            "return select(2, pcall(table.sort, { 1, nil, 3 }))",
            "attempt to compare nil < number",
        ),
        (
            r#"local a, b = newproxy(true), newproxy(true)
               getmetatable(a).__metatable = false getmetatable(b).__metatable = false
               return select(2, pcall(table.sort, { a, b }))"#,
            "attempt to compare userdata < userdata",
        ),
        (
            "local function lt(a, b) return a.v < b.v end
             local a = setmetatable({ v = 1 }, { __lt = lt })
             return select(2, pcall(table.sort, { { v = 2 }, a }))",
            "attempt to compare table < table",
        ),
        // Compared by their own `__lt`, as often as Luau would.
        (
            "local calls, meta = 0, { __metatable = {} }
             function meta.__lt(a, b) calls += 1 return a.v < b.v end
             local list = {}
             for i = 1, 50 do list[i] = setmetatable({ v = i * 7 % 51 }, meta) end
             table.sort(list)
             for i = 1, 50 do assert(list[i].v == i) end
             return calls",
            "263",
        ),
        (
            "return select(2, pcall(table.move, { 1 }, -1, 2 ^ 31 - 1, 5))",
            "invalid argument #3 to 'move' (too many elements to move)",
        ),
        (
            "return select(2, pcall(table.move, { 1 }, 1, 100, 2 ^ 31 - 50))",
            "invalid argument #4 to 'move' (destination wrap around)",
        ),
        // What a function handed to one raises comes out as it was.
        (
            r#"local _, e = pcall(table.sort, { 1, 2 }, function() error({ code = 7 }) end)
               return e.code"#,
            "7",
        ),
        (
            r#"local _, e = pcall(string.gsub, "a", "a", function() error("no", 0) end)
               return type(e), e"#,
            "string no",
        ),
        (
            r#"return select(2, pcall(function() return ("a"):find("[") end))"#,
            "malformed pattern (missing ']')",
        ),
    ] {
        let source = format!(
            r#"local all = table.pack((function() {call} end)())
               for i = 1, all.n do all[i] = tostring(all[i]) end
               return table.concat(all, " ")"#
        );
        let got = run_text::<String>(&mut runtime(), &source);
        assert_eq!(got, Ok(Some(expected.to_string())), "{call}");
        // Luau's own may say where it was called in what `pcall` returns,
        // which the wrapped ones leave to what reports the error.
        let own: String = mlua::Lua::new().load(source).call(()).unwrap();
        assert!(own.ends_with(expected), "{call}, as Luau has it: {own}");
    }
    let error = failure(run_text(&mut runtime(), "\n\nlocal x = (\"a\"):find({})"));
    assert_eq!(error.kind, ErrorKind::Runtime);
    assert_eq!(error.line, Some(3), "{error}");
    assert!(
        error.message.starts_with("invalid argument #2 to 'find'"),
        "{error}"
    );
}

/// How long a step takes, and how fast the slow library functions compare,
/// for `COMPARED_PER_STEP` and `READ_PER_STEP`; and how long the longest
/// calls the budget lets by take. The rates need the charges left out, so
/// they're from calls to the functions as Luau has them.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_searches() {
    use mlua::{Lua, VmState};
    let lua = Lua::new();
    lua.set_interrupt(|_| Ok(VmState::Continue));
    let time = |source: &str| {
        let run = lua.load(source).into_function().unwrap();
        (0..5)
            .map(|_| {
                let started = Instant::now();
                run.call::<()>(()).unwrap();
                started.elapsed().as_secs_f64() * 1e9
            })
            .fold(f64::MAX, f64::min)
    };
    let kib = 1024.0;
    let step = time("for i = 1, 1000000 do end") / 1e6;
    println!("a step: {step:.1} ns, without the game's meter");
    let mut metered = runtime();
    let started = Instant::now();
    run_text::<()>(&mut metered, "for i = 1, 99000 do end").unwrap();
    let step = started.elapsed().as_secs_f64() * 1e9 / 99000.0;
    println!("a step: {step:.1} ns, with it");
    for (part, whole) in [(1.0, 64.0), (16.0, 32.0), (64.0, 128.0), (128.0, 256.0)] {
        let set_up = format!(
            r#"local text, part = string.rep("a", {}), string.rep("a", {} - 1) .. "b"
            "#,
            whole * kib,
            part * kib
        );
        let made = time(&set_up);
        let bytes = (whole - part) * kib * part * kib;
        for call in [
            "text:find(part, 1, true)",
            "text:find(part)",
            "text:split(part)",
        ] {
            let took = time(&format!("{set_up}{call}")) - made;
            println!(
                "{call}, {part} KiB in {whole}: {:.2} ms, {:.1} bytes/ns",
                took / 1e6,
                bytes / took
            );
        }
    }
    for (set, whole) in [(1.0, 64.0), (4.0, 16.0), (16.0, 32.0)] {
        let set_up = format!(
            r#"local text, set = string.rep("a", {}), "[^" .. string.rep("b", {}) .. "]*"
            "#,
            whole * kib,
            set * kib
        );
        let made = time(&set_up);
        let took = time(&format!("{set_up}text:match(set)")) - made;
        let bytes = whole * kib * set * kib;
        println!(
            "match, a set of {set} KiB on {whole}: {:.2} ms, {:.2} bytes/ns",
            took / 1e6,
            bytes / took
        );
    }
    for (entries, bytes) in [
        (4096, 16 * 1024),
        (256, 256 * 1024),
        (100_000, 8),
        (100_000, 0),
    ] {
        let set_up = if bytes == 0 {
            format!(
                "local list = table.create({entries}) for i = 1, {entries} do list[i] = i * 7919 % 100003 end\n"
            )
        } else {
            format!(
                r#"local a, b = string.rep("a", {bytes}) .. "a", string.rep("a", {bytes}) .. "b"
                local list = table.create({entries}, a) for i = 1, {entries}, 2 do list[i] = b end
                "#
            )
        };
        let made = time(&set_up);
        let took = time(&format!("{set_up}table.sort(list)")) - made;
        let compared = f64::from(entries) * f64::from(entries).log2();
        println!(
            "sort, {entries} of {bytes} bytes: {:.2} ms, {:.1} ns and {:.1} bytes/ns a comparison of n log n",
            took / 1e6,
            took / compared,
            compared * f64::from(bytes) / took
        );
    }
    // What wrapping them costs an ordinary call.
    let wrapped = Lua::new();
    wrapped.set_interrupt(|_| Ok(VmState::Continue));
    sandbox::charge_library(&wrapped).unwrap();
    for lua in [&lua, &wrapped] {
        lua.sandbox(true).unwrap();
    }
    for call in [
        r#"text:find("words", 1, true)"#,
        r#"text:match("(%w+), (%w+)")"#,
        r#"table.sort({ 3, 1, 2 })"#,
        r#"table.sort({ "stone", "dirt", "log" })"#,
        "math.max(i, 5)",
        "table.find({ 3, 1, 2 }, 2)",
        "table.move({ 1, 2, 3 }, 1, 3, 2)",
    ] {
        let source = format!(r#"local text = "some words, more" for i = 1, 100000 do {call} end"#);
        let [before, after] = [&lua, &wrapped].map(|lua| {
            let run = lua.load(&source).into_function().unwrap();
            (0..5)
                .map(|_| {
                    let started = Instant::now();
                    run.call::<()>(()).unwrap();
                    started.elapsed().as_secs_f64() * 1e4
                })
                .fold(f64::MAX, f64::min)
        });
        println!("{call}: {before:.0} ns, {after:.0} ns wrapped");
    }
    let numbers =
        "local list = table.create(1000) for i = 1, 1000 do list[i] = i * 7919 % 1009 end\n";
    for (name, lua) in [("", &lua), (" wrapped", &wrapped)] {
        let run = |source: &str| {
            let run = lua.load(source).into_function().unwrap();
            (0..20)
                .map(|_| {
                    let started = Instant::now();
                    run.call::<()>(()).unwrap();
                    started.elapsed().as_secs_f64() * 1e6
                })
                .fold(f64::MAX, f64::min)
        };
        let took = run(&format!("{numbers} table.sort(list)")) - run(numbers);
        println!("sorting 1,000 numbers{name}: {took:.0} us");
    }
    // Through the runtime, the longest calls its budget has room for.
    for call in [
        r#"string.rep("a", 14000):find(string.rep("a", 6900) .. "b")"#,
        r#"string.rep("a", 1024 * 1024):find(string.rep("a", 100) .. "b", 1, true)"#,
        r#"string.rep("a", 1280):match("[^" .. string.rep("b", 1200) .. "]*")"#,
        r#"string.rep("a", 20000):match("[^" .. string.rep("b", 120) .. "]*")"#,
    ] {
        let mut runtime = runtime();
        let started = Instant::now();
        let ran = run_text::<()>(&mut runtime, call).is_ok();
        println!(
            "{call}: {:.2} ms, ran {ran}, {:?} steps",
            started.elapsed().as_secs_f64() * 1e3,
            runtime.steps_used("scripted")
        );
    }
}
