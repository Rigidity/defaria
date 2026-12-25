//! The storage file, and scripts keeping `storage` and `player.data`
//! through hooks, in a world of one chunk with no rendering.

use std::{sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    script::{BlockUsed, ScriptPlugin, api::PlayerView, hooks::HookSettings},
};
use defaria_core::{
    content::{BlockState, Content, load::order},
    game_mode::GameMode,
    identity::PlayerId,
    script::{Caller, ScriptRuntime, ScriptSettings, Side, source::ScriptSources},
    testing::{chunk_app, insert_chunk, test_mods},
    world::{Chunk, Voxels},
};

#[test]
fn storage_round_trips_through_its_file() {
    let folder = defaria_core::testing::temp_folder("storage");
    assert_eq!(read(&folder), Ok(BTreeMap::new()), "no file: nothing");
    let mods = BTreeMap::from([(
        "quests".to_string(),
        Table::from([
            ("found".to_string(), Value::Int(3)),
            ("ratio".to_string(), Value::Float(0.25)),
            (
                "clues".to_string(),
                Value::List(vec![Value::Text("a \"b\"".into()), Value::Bool(true)]),
            ),
            ("nested".to_string(), Value::Table(Table::new())),
        ]),
    )]);
    write(&WorldFiles::at_once(), &folder, &mods).unwrap();
    assert_eq!(read(&folder), Ok(mods));
    std::fs::write(
        folder.join(STORAGE_FILE),
        format!("{{ format: {} }}", STORAGE_FORMAT + 1),
    )
    .unwrap();
    assert!(read(&folder).unwrap_err().contains("newer"));
}

const COUNTER: &str = r#"
-- Nothing to read as the script loads.
assert(storage == nil)

-- Counts uses in the mod's storage and the player's data; the third
-- fails, so it's as if it never happened.
function on_use(block, player)
    storage.uses = (storage.uses or 0) + 1
    storage.log = storage.log or {}
    table.insert(storage.log, "used")
    player.data.uses = (player.data.uses or 0) + 1
    if storage.uses == 3 then
        error("the third")
    end
end

-- Keeps what it can't.
function on_placed(block)
    storage.bad = function() end
end
"#;

fn mods() -> Vec<defaria_core::content::load::ModFiles> {
    test_mods(&[
        (
            "blocks/counter.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" }, script: "counter" }"#,
        ),
        ("scripts/counter.luau", COUNTER),
    ])
}

fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let content = Content::from_mods(mods());
        assert!(content.errors.is_empty(), "{:#?}", content.errors);
        content
    })
}

const AT: IVec3 = IVec3::new(4, 4, 4);
const ADA: PlayerId = PlayerId([7; 32]);

/// The scripts over one chunk with a counter at [`AT`] (whose
/// `on_placed` has failed), and a player, Ada.
fn app() -> App {
    let mut app = chunk_app(content().clone(), Duration::from_millis(50));
    let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
    let runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    assert!(
        runtime.load_errors().is_empty(),
        "{:?}",
        runtime.load_errors()
    );
    app.add_plugins(AssetPlugin::default())
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(HookSettings::untimed())
        .insert_resource(runtime)
        .add_plugins((BlockEntityPlugin, ScriptPlugin));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    app.world_mut().spawn((ADA, PlayerScriptData::default()));
    app.update();
    let counter = content().default_state("test:counter").unwrap();
    set(&mut app, AT, counter);
    frames(&mut app, 3);
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT)),
        "keeping a function fails"
    );
    app.world_mut()
        .resource_mut::<ScriptRuntime>()
        .enable(Caller::Block(AT));
    app
}

fn set(app: &mut App, pos: IVec3, state: BlockState) {
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set(pos, state))
        .unwrap();
}

fn frames(app: &mut App, n: usize) {
    for _ in 0..n {
        app.update();
    }
}

fn use_it(app: &mut App) {
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: Some(PlayerView {
            id: Some(ADA),
            pos: Vec3::ZERO,
            look: Vec3::NEG_Z,
            mode: GameMode::Creative,
            sneaking: false,
            target: None,
        }),
    });
    frames(app, 2);
}

fn stored(app: &App) -> Option<Table> {
    app.world()
        .resource::<ScriptStorage>()
        .0
        .get("test")
        .cloned()
}

fn ada(app: &mut App) -> Option<Table> {
    let mut players = app.world_mut().query::<(&PlayerId, &PlayerScriptData)>();
    let (_, data) = players.single(app.world()).unwrap();
    data.0.get("test").cloned()
}

#[test]
fn hooks_keep_storage_and_player_data_when_they_succeed() {
    let mut app = app();
    // The failed `on_placed` kept nothing.
    assert_eq!(stored(&app), None);
    use_it(&mut app);
    use_it(&mut app);
    let storage = stored(&app).unwrap();
    assert_eq!(storage["uses"], Value::Int(2));
    assert_eq!(
        storage["log"],
        Value::List(vec![Value::Text("used".into()), Value::Text("used".into())])
    );
    assert_eq!(ada(&mut app).unwrap()["uses"], Value::Int(2));
    // The third fails: neither changes.
    use_it(&mut app);
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert_eq!(stored(&app).unwrap()["uses"], Value::Int(2));
    assert_eq!(ada(&mut app).unwrap()["uses"], Value::Int(2));
}

/// The storage saved with the chunks, emptied included, and read when the
/// world opens.
#[test]
fn storage_is_read_with_the_world_and_saved_when_it_changes() {
    let folder = defaria_core::testing::temp_folder("storage-app");
    let mods = BTreeMap::from([(
        "test".to_string(),
        Table::from([("stage".to_string(), Value::Int(3))]),
    )]);
    let files = WorldFiles::at_once();
    write(&files, &folder, &mods).unwrap();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(defaria_core::save::WorldFolder(folder.clone()))
        .insert_resource(files)
        .init_resource::<ChunksSaving>();
    plugin(&mut app);
    app.update();
    assert_eq!(app.world().resource::<ScriptStorage>().0, mods);
    // Emptied, and saved with the chunks: the file is empty too.
    app.world_mut().resource_mut::<ScriptStorage>().0.clear();
    app.update();
    assert_eq!(read(&folder), Ok(mods.clone()), "not until the chunks save");
    app.world_mut().resource_mut::<ChunksSaving>().loaded = true;
    app.update();
    assert_eq!(read(&folder), Ok(BTreeMap::new()));
}

/// A script can't take `storage` away from its mod's other scripts.
#[test]
fn the_shared_metatable_is_locked() {
    let sources = ScriptSources::from_mods(&order(
        test_mods(&[(
            "scripts/meddler.luau",
            "function on_meddle() setmetatable(_G, nil) end\n\
             function on_peek() return getmetatable(_G) end",
        )]),
        &mut Vec::new(),
    ));
    let mut runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    assert!(
        runtime
            .call_with::<_, ()>(Caller::Other(1), "test:meddler", "on_meddle", ())
            .is_err()
    );
    assert_eq!(
        runtime.call_with::<_, bool>(Caller::Other(2), "test:meddler", "on_peek", ()),
        Ok(Some(false))
    );
}
