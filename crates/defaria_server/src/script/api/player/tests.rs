//! Scripts acting on players through the player API, in a world of one
//! chunk with no rendering: a survival player, Ada, connected to a client.

use std::{sync::OnceLock, time::Duration};

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    clue::CluePlugin,
    script::{BlockUsed, ScriptPlugin, hooks::HookSettings, storage::ScriptStorage},
    server::PlayerInputs,
    stats::StatsPlugin,
};
use defaria_core::{
    block_entity::Value as Plain,
    content::{BlockState, load::order},
    net::{ClientLink, link},
    physics::Body,
    player::player,
    script::{Caller, ScriptRuntime, ScriptSettings, Side, source::ScriptSources},
    testing::{MAX_HEALTH, chunk_app, insert_chunk, test_mods},
    world::{Chunk, Voxels},
};

const REWARDER: &str = r#"
function on_use(block, player)
    -- 5 copper ingots and 3 iron (the default).
    storage.given = player:give("fixture:ingot", 5, { metal = "fixture:copper" })
        + player:give("fixture:ingot", 3)
    storage.copper = player:count("fixture:ingot", { metal = "fixture:copper" })
    storage.all = player:count("fixture:ingot")
    -- Not 6 copper: nothing's taken.
    storage.too_many = player:take("fixture:ingot", 6, { metal = "fixture:copper" })
    -- 4 of any: the latest first, the 3 iron and a copper.
    storage.took = player:take("fixture:ingot", 4)
    -- Any matcher, as mod files write them.
    storage.listed = player:count({ "fixture:ingot", "fixture:stick" })
    storage.copper_left = player:count({ item = "fixture:ingot", when = { metal = "fixture:copper" } })
    storage.nothing = player:count("nobody:nothing")
    storage.health = player.stats.health.value
    storage.max = player.stats.health.max
    storage.playing = #world.players()
    storage.first = world.players()[1].id == player.id
    player:damage(10, "was zapped")
    storage.too_far = pcall(function()
        player:teleport(vector.create(10000001, 205, 0))
    end)
    player:teleport(vector.create(1.5, 100, 2.5))
    player:tell("well done")
end
"#;

const BAD: &str = r#"
function on_use(block, player)
    player:give("fixture:nothing", 1)
end
"#;

const JOURNAL: &str = r#"
-- Writing in it takes ink, if there's any, and counts its pages; the
-- third fails, and isn't kept. Touching it through `player:items()`
-- touches the same table.
function on_use(item, player)
    player:take("fixture:stick", 1)
    storage.read = item.data.pages
    item.data.pages += 1
    for _, journal in player:items("test:journal") do
        if journal.data == item.data then
            storage.same = true
        end
    end
    if item.data.pages == 3 then
        error("full")
    end
end
"#;

const SCRIBE: &str = r#"
function on_use(block, player)
    -- A new journal, already written in.
    player:give("test:journal", 1, nil, { pages = 7, title = "Notes" })
    local journals = player:items("test:journal")
    storage.journals = #journals
    storage.pages = journals[#journals].data.pages
    -- Changed through the list, and kept.
    journals[1].data.title = "First"
end
"#;

const WRONG_GOAL: &str = r#"
function on_use(block, player)
    player:complete("fixture:waystone", "nope")
end
"#;

const SURVEYOR: &str = r#"
function on_use(block, player)
    player:progress("fixture:prospect", "surveyed", 2)
    storage.wrong = 0
    for _, ask in {
        function() player:progress("fixture:prospect", "nope", 1) end,
        function() player:progress("fixture:nope", "surveyed", 1) end,
        function() player:progress("fixture:prospect", "surveyed", -1) end,
        function() player:progress("fixture:prospect", "surveyed", 0.5) end,
    } do
        if not pcall(ask) then
            storage.wrong += 1
        end
    end
end
"#;

const CLUES: &str = r#"
function on_use(block, player)
    storage.before = player:knows_clue("fixture:plaque")
    player:find_clue("fixture:plaque")
    storage.after = player:knows_clue("fixture:plaque")
end
"#;

const WRONG_CLUE: &str = r#"
function on_use(block, player)
    player:find_clue("fixture:nope")
end
"#;

const UNKNOWN_CLUE: &str = r#"
function on_use(block, player)
    player:knows_clue("fixture:nope")
end
"#;

const STOKER: &str = r#"
function on_use(block, player)
    player:heat_tool(0.5)
end
"#;

const CARER: &str = r#"
function on_use(block, player)
    local held = player.item
    storage.held = if held then held.id else "nothing"
    storage.count = if held then held.count else -1
    storage.broken = held ~= nil and held.broken == true
    player:change_stat("health", 20)
    player:change_stat("fixture:hunger", -25)
    player:learn("fixture:split_planks")
    -- Its bricks' slabs too.
    player:learn("fixture:smooth_bricks")
    player:wear_tool(5)
    storage.done = player:quest_done("fixture:waystone")
    for i = 1, 6 do
        player:notify("Signal found", "Relay " .. i)
    end
    local weather = world.weather()
    storage.raining = weather.raining
    storage.rain = weather.rain
    storage.kind = weather.kind
    local date = world.time()
    storage.spring = date.season == "Spring" and date.year == 1 and date.season_day == 1 and date.temperature == 16 and date.season_progress >= 0
    storage.exposed = world.weather(4, 4, 4).rain
    storage.covered = world.weather(vector.create(5, 4, 4)).raining
    storage.rate = world.weather(4, 4, 4).rate
    -- What can't be asked for.
    storage.wrong = 0
    for _, ask in {
        function() player:change_stat("fixture:nope", 1) end,
        function() player:change_stat("health", 0 / 0) end,
        function() player:learn("fixture:nope") end,
        function() player:wear_tool(-1) end,
        function() player:quest_done("fixture:nope") end,
        function() player:notify("Long", string.rep("x", 65)) end,
    } do
        if not pcall(ask) then
            storage.wrong += 1
        end
    end
end
"#;

/// Changes that change nothing for Ada, in full health with no tool.
const IDLER: &str = r#"
function on_use(block, player)
    player:change_stat("health", 5)
    player:wear_tool(1)
    storage.idled = true
end
"#;

const HARMER: &str = r#"
function on_use(block, player)
    player:change_stat("health", -30)
    player:wear_tool(1e9)
end
"#;

const GREEDY: &str = r#"
function on_use(block, player)
    player:give("fixture:axe", 4294967295)
end
"#;

/// What a player with crates can part with.
const TRADER: &str = r#"
function on_use(block, player)
    storage.hand = if player.item then player.item.count else -1
    storage.count = player:count("fixture:crate")
    storage.took = player:take("fixture:crate", 1)
    storage.again = player:take("fixture:crate", 1)
end
"#;

fn mods() -> Vec<defaria_core::content::load::ModFiles> {
    let block = r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" }, script: "SCRIPT" }"#;
    test_mods(&[
        (
            "blocks/rewarder.json5",
            &block.replace("SCRIPT", "rewarder"),
        ),
        ("blocks/bad.json5", &block.replace("SCRIPT", "bad")),
        ("scripts/rewarder.luau", REWARDER),
        ("scripts/bad.luau", BAD),
        ("blocks/carer.json5", &block.replace("SCRIPT", "carer")),
        ("scripts/carer.luau", CARER),
        ("blocks/idler.json5", &block.replace("SCRIPT", "idler")),
        ("scripts/idler.luau", IDLER),
        (
            "blocks/surveyor.json5",
            &block.replace("SCRIPT", "surveyor"),
        ),
        ("scripts/surveyor.luau", SURVEYOR),
        ("blocks/harmer.json5", &block.replace("SCRIPT", "harmer")),
        ("scripts/harmer.luau", HARMER),
        ("blocks/greedy.json5", &block.replace("SCRIPT", "greedy")),
        ("blocks/scribe.json5", &block.replace("SCRIPT", "scribe")),
        ("blocks/lister.json5", &block.replace("SCRIPT", "lister")),
        (
            "scripts/lister.luau",
            "function on_use(block, player) storage.listed = #player:items() end",
        ),
        ("scripts/scribe.luau", SCRIBE),
        (
            "items/journal.json5",
            r#"{ texture: { texture: "fixture:ingot", materials: { metal: "fixture:iron" } }, unique: true, script: "journal", data: { pages: 0, title: "" } }"#,
        ),
        ("scripts/journal.luau", JOURNAL),
        (
            "items/spade.json5",
            r#"{texture:"fixture:moss", unique:true, script:"spade", tool:{kind:"spade",damage:0.1,durability:2}}"#,
        ),
        (
            "scripts/spade.luau",
            "function on_use(item, player) player:wear_tool(1) end",
        ),
        ("scripts/greedy.luau", GREEDY),
        ("blocks/trader.json5", &block.replace("SCRIPT", "trader")),
        ("scripts/trader.luau", TRADER),
        ("blocks/stoker.json5", &block.replace("SCRIPT", "stoker")),
        ("scripts/stoker.luau", STOKER),
        (
            "items/borer.json5",
            r#"{ texture: "fixture:moss", tool: { kind: "pickaxe", damage: 0.1,
                 heat: { heating: 0.1, cooling: 0.1, vent: 2 } } }"#,
        ),
        (
            "blocks/wrong_goal.json5",
            &block.replace("SCRIPT", "wrong_goal"),
        ),
        ("scripts/wrong_goal.luau", WRONG_GOAL),
        ("blocks/clues.json5", &block.replace("SCRIPT", "clues")),
        ("scripts/clues.luau", CLUES),
        (
            "blocks/wrong_clue.json5",
            &block.replace("SCRIPT", "wrong_clue"),
        ),
        ("scripts/wrong_clue.luau", WRONG_CLUE),
        (
            "blocks/unknown_clue.json5",
            &block.replace("SCRIPT", "unknown_clue"),
        ),
        ("scripts/unknown_clue.luau", UNKNOWN_CLUE),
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
const ADA: PlayerId = PlayerId([9; 32]);

fn app() -> (App, Entity, ClientLink) {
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
        .add_plugins((BlockEntityPlugin, ScriptPlugin, StatsPlugin, CluePlugin));
    insert_chunk(&mut app, IVec3::ZERO, Chunk::default());
    let (client, server) = link();
    let ada = app
        .world_mut()
        .spawn((
            Name::new("Ada"),
            ADA,
            player(DVec3::new(0.5, 50.0, 0.5), Look::default()),
            GameMode::Survival,
            Inventory::new(),
            Connection::new(server),
            PlayerInputs::new(true),
        ))
        .id();
    app.update();
    (app, ada, client)
}

fn set(app: &mut App, pos: IVec3, state: BlockState) {
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set(pos, state))
        .unwrap();
}

fn use_block(app: &mut App, id: &str) {
    set(app, AT, content().default_state(id).unwrap());
    app.update();
    app.world_mut().write_message(BlockUsed {
        pos: AT,
        player: Some(PlayerView {
            id: Some(ADA),
            pos: Vec3::ZERO,
            look: Vec3::NEG_Z,
            mode: GameMode::Survival,
            sneaking: false,
            target: None,
        }),
    });
    for _ in 0..3 {
        app.update();
    }
}

fn stored(app: &App, key: &str) -> Plain {
    app.world().resource::<ScriptStorage>().0["test"][key].clone()
}

fn ingot(metal: &str) -> ItemState {
    let when = vec![("metal".to_string(), metal.to_string())];
    matching(content(), "fixture:ingot", Some(&when)).unwrap()[0]
}

#[test]
fn scripts_reward_hurt_move_and_tell_a_player() {
    let (mut app, ada, mut client) = app();
    use_block(&mut app, "test:rewarder");
    assert!(
        !app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert_eq!(stored(&app, "given"), Plain::Int(8));
    assert_eq!(stored(&app, "copper"), Plain::Int(5));
    assert_eq!(stored(&app, "all"), Plain::Int(8));
    assert_eq!(stored(&app, "too_many"), Plain::Bool(false));
    assert_eq!(stored(&app, "took"), Plain::Bool(true));
    assert_eq!(stored(&app, "listed"), Plain::Int(4));
    assert_eq!(stored(&app, "copper_left"), Plain::Int(4));
    assert_eq!(stored(&app, "nothing"), Plain::Int(0));
    assert_eq!(stored(&app, "health"), Plain::Int(MAX_HEALTH as i64));
    assert_eq!(stored(&app, "max"), Plain::Int(MAX_HEALTH as i64));
    assert_eq!(stored(&app, "playing"), Plain::Int(1));
    assert_eq!(stored(&app, "first"), Plain::Bool(true));
    let inventory = app.world().get::<Inventory>(ada).unwrap();
    assert_eq!(inventory.count(ingot("fixture:copper")), 4);
    assert_eq!(inventory.count(ingot("fixture:iron")), 0);
    // Hurt, as the frame ended.
    let health = app.world().get::<Stats>(ada).unwrap().health();
    assert_eq!(health, MAX_HEALTH - 10.0);
    assert_eq!(stored(&app, "too_far"), Plain::Bool(false));
    // Moved there.
    let feet = app.world().get::<Body>(ada).unwrap().position;
    assert!(
        (feet - DVec3::new(1.5, 100.0, 2.5)).length() < 1e-6,
        "{feet}"
    );
    // Told.
    let told = client.receive().into_iter().any(|message| {
        matches!(message, ServerMessage::Chat(ChatLine { kind: ChatKind::Notice, text, .. }) if text == "well done")
    });
    assert!(told);
}

#[test]
fn give_fits_the_weight_limit() {
    let (mut app, ada, _client) = app();
    app.world_mut()
        .get_mut::<Inventory>(ada)
        .unwrap()
        .max_weight = Some(0.0);
    use_block(&mut app, "test:rewarder");
    assert_eq!(stored(&app, "given"), Plain::Int(0));
    assert!(app.world().get::<Inventory>(ada).unwrap().is_empty());
}

#[test]
fn an_item_that_doesnt_exist_is_an_error() {
    let (mut app, ada, _client) = app();
    use_block(&mut app, "test:bad");
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert!(app.world().get::<Inventory>(ada).unwrap().is_empty());
}

#[test]
fn give_is_capped_however_much_fits() {
    let (mut app, ada, _client) = app();
    // Creative: no weight limit.
    *app.world_mut().get_mut::<GameMode>(ada).unwrap() = GameMode::Creative;
    use_block(&mut app, "test:greedy");
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert!(app.world().get::<Inventory>(ada).unwrap().is_empty());
}

fn journal() -> ItemState {
    content().default_item("test:journal").unwrap()
}

fn journals(app: &App, ada: Entity) -> Vec<Option<crate::script::storage::Table>> {
    let inventory = app.world().get::<Inventory>(ada).unwrap();
    (inventory.entries().iter())
        .filter(|stack| stack.item == journal())
        .map(|stack| stack.data.table.clone())
        .collect()
}

fn use_journal(app: &mut App, ada: Entity) {
    let inventory = app.world().get::<Inventory>(ada).unwrap();
    let copy = (inventory.latest(journal())).and_then(|stack| stack.data.copy);
    app.world_mut().write_message(crate::script::ItemUsed {
        player: ada,
        item: journal(),
        copy,
        view: PlayerView {
            id: Some(ADA),
            pos: Vec3::ZERO,
            look: Vec3::NEG_Z,
            mode: GameMode::Survival,
            sneaking: false,
            target: None,
        },
    });
    for _ in 0..3 {
        app.update();
    }
}

#[test]
fn an_items_on_use_keeps_what_it_writes_in_its_copys_data() {
    let (mut app, ada, _client) = app();
    let mut inventory = app.world_mut().get_mut::<Inventory>(ada).unwrap();
    inventory.add(content(), ItemStack::one(journal()));
    inventory.add(content(), ItemStack::one(journal()));
    // Not written in yet: the item's own data, kept as none.
    assert_eq!(journals(&app, ada), [None, None]);
    use_journal(&mut app, ada);
    use_journal(&mut app, ada);
    // The latest copy's.
    let pages = |table: &Option<crate::script::storage::Table>| {
        table.as_ref().map(|table| table["pages"].clone())
    };
    let now = journals(&app, ada);
    assert_eq!(now[0], None);
    assert_eq!(pages(&now[1]), Some(Plain::Int(2)));
    // The third fails: kept as it was.
    use_journal(&mut app, ada);
    assert_eq!(pages(&journals(&app, ada)[1]), Some(Plain::Int(2)));
}

/// The copy a hook changes is the one it was handed, however the
/// inventory moves around it in the hook: here the ink before it runs
/// out, which moves every entry after it.
#[test]
fn a_copy_keeps_its_data_when_the_inventory_moves() {
    let (mut app, ada, _client) = app();
    let mut inventory = app.world_mut().get_mut::<Inventory>(ada).unwrap();
    inventory.add(
        content(),
        ItemStack::one(content().default_item("fixture:stick").unwrap()),
    );
    inventory.add(content(), ItemStack::one(journal()));
    use_journal(&mut app, ada);
    let now = journals(&app, ada);
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].as_ref().unwrap()["pages"], Plain::Int(1));
    assert_eq!(stored(&app, "same"), Plain::Bool(true));
}

/// A copy whose data is what its item starts with keeps none of its own.
#[test]
fn data_as_the_item_starts_isnt_kept_apart() {
    let (mut app, ada, _client) = app();
    app.world_mut()
        .get_mut::<Inventory>(ada)
        .unwrap()
        .add(content(), ItemStack::one(journal()));
    use_block(&mut app, "test:lister");
    assert_eq!(journals(&app, ada), [None]);
}

#[test]
fn item_data_crosses_the_network() {
    let mut stack = ItemStack::one(journal());
    stack.data.table = Some([("pages".to_string(), Plain::Int(3))].into());
    let mut inventory = Inventory::new();
    inventory.add(content(), stack);
    let bytes = defaria_core::net::encode(&inventory);
    let back: Inventory = defaria_core::net::decode(&bytes).unwrap();
    assert_eq!(back, inventory);
    assert_eq!(
        back.entries()[0].data.table.as_ref().unwrap()["pages"],
        Plain::Int(3)
    );
}

#[test]
fn the_player_api_gives_and_lists_items_with_data() {
    let (mut app, ada, _client) = app();
    app.world_mut()
        .get_mut::<Inventory>(ada)
        .unwrap()
        .add(content(), ItemStack::one(journal()));
    use_block(&mut app, "test:scribe");
    assert_eq!(stored(&app, "journals"), Plain::Int(2));
    assert_eq!(stored(&app, "pages"), Plain::Int(7));
    let now = journals(&app, ada);
    assert_eq!(
        now[0].as_ref().unwrap()["title"],
        Plain::Text("First".into())
    );
    assert_eq!(
        now[1].as_ref().unwrap()["title"],
        Plain::Text("Notes".into())
    );
}

/// A journal a creative player uses without carrying one still has
/// `data`: what the item starts with, kept nowhere.
#[test]
fn using_an_item_not_carried_gets_its_starting_data() {
    let (mut app, ada, _client) = app();
    *app.world_mut().get_mut::<GameMode>(ada).unwrap() = GameMode::Creative;
    use_journal(&mut app, ada);
    assert_eq!(stored(&app, "read"), Plain::Int(0));
    assert!(
        !app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Item(content().item_state(journal()).unwrap().item))
    );
    assert!(journals(&app, ada).is_empty());
}

/// Data given as the item starts is none of the copy's own.
#[test]
fn starting_data_given_is_none_of_the_copys_own() {
    let mut data = defaria_core::inventory::model::ItemData::default();
    let starts = content().item("test:journal").unwrap().data.clone();
    data.set_table(content(), journal(), starts.clone());
    assert_eq!(data.table, None);
    let mut other = starts;
    other.insert("pages".into(), Plain::Int(9));
    data.set_table(content(), journal(), other.clone());
    assert_eq!(data.table, Some(other));
}

/// `player:complete` meets a quest's script goal as the frame ends (the
/// fixture's waystone calls it); naming a goal that isn't there is an
/// error.
#[test]
fn scripts_complete_quest_goals() {
    let (mut app, ada, _client) = app();
    app.world_mut().entity_mut(ada).insert(QuestLog::default());
    use_block(&mut app, "fixture:waystone");
    assert!(
        !app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    let waystone = content().quest("fixture:waystone").unwrap();
    assert!(
        app.world()
            .get::<QuestLog>(ada)
            .unwrap()
            .is_met(waystone, 0)
    );

    let (mut app, ada, _client) = self::app();
    app.world_mut().entity_mut(ada).insert(QuestLog::default());
    use_block(&mut app, "test:wrong_goal");
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert!(app.world().get::<QuestLog>(ada).unwrap().is_empty());
}

/// `player:find_clue` finds a clue as the frame ends, so `knows_clue`
/// says so only after it (the fixture's waystone finds one too); naming
/// a clue that isn't there is an error.
#[test]
fn scripts_find_and_check_clues() {
    let (mut app, ada, _client) = app();
    use_block(&mut app, "test:clues");
    assert!(
        !app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert_eq!(stored(&app, "before"), Plain::Bool(false));
    assert_eq!(
        stored(&app, "after"),
        Plain::Bool(false),
        "as the frame ends"
    );
    let log = app.world().get::<ClueLog>(ada).unwrap();
    assert!(log.knows("fixture:plaque"));
    use_block(&mut app, "test:clues");
    assert_eq!(stored(&app, "before"), Plain::Bool(true));

    use_block(&mut app, "fixture:waystone");
    let log = app.world().get::<ClueLog>(ada).unwrap();
    assert!(log.knows("fixture:waystone"));

    let (mut app, ada, _client) = self::app();
    use_block(&mut app, "test:wrong_clue");
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT))
    );
    assert!(app.world().get::<ClueLog>(ada).unwrap().is_empty());

    let (mut app, _ada, _client) = self::app();
    use_block(&mut app, "test:unknown_clue");
    assert!(
        app.world()
            .resource::<ScriptRuntime>()
            .is_disabled(Caller::Block(AT)),
        "asking of a clue that isn't there"
    );
}

#[test]
fn a_queued_item_use_wears_its_own_copy_after_switching_slots() {
    let (mut app, ada, _client) = app();
    let tool = content().default_item("test:spade").unwrap();
    let other = content().default_item("fixture:pickaxe").unwrap();
    hold(&mut app, ada, ItemStack::one(tool));
    let copy = app
        .world()
        .get::<Inventory>(ada)
        .unwrap()
        .latest(tool)
        .unwrap()
        .data
        .copy;
    app.world_mut().write_message(crate::script::ItemUsed {
        player: ada,
        item: tool,
        copy,
        view: PlayerView::of(Some(&ADA), None, Some(&GameMode::Survival)),
    });
    hold(&mut app, ada, ItemStack::one(other));
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(wear_of(&app, ada, tool), Some(wear_units(1.0)));
    assert_eq!(wear_of(&app, ada, other), Some(0));
}

/// Puts `stack` in Ada's inventory and hand.
fn hold(app: &mut App, ada: Entity, stack: ItemStack) {
    let mut hotbar = Hotbar::default();
    hotbar.assign(0, Some(stack.item));
    let mut ada = app.world_mut().entity_mut(ada);
    ada.insert((hotbar, ActiveSlot(0)));
    let mut inventory = ada.get_mut::<Inventory>().unwrap();
    assert!(inventory.add(content(), stack).is_none());
}

/// How worn Ada's copy of `item` is, if she still has one.
fn wear_of(app: &App, ada: Entity, item: ItemState) -> Option<u32> {
    let inventory = app.world().get::<Inventory>(ada).unwrap();
    inventory.latest(item).map(|stack| stack.data.wear)
}

/// Scripts read what's in a player's hand, whether they've done a quest
/// and the weather, change their stats, teach them recipes, wear their
/// tool and show them notices, so many a frame. In creative, only the
/// reading and the notices do anything.
#[test]
fn scripts_care_for_a_player() {
    for mode in [GameMode::Survival, GameMode::Creative] {
        let (mut app, ada, mut client) = app();
        let pickaxe = content().default_item("fixture:pickaxe").unwrap();
        hold(&mut app, ada, ItemStack::one(pickaxe));
        app.insert_resource(defaria_core::weather::Weather {
            kind: Some("hail".into()),
            rain: 0.5,
            until: None,
        });
        let mut light = defaria_core::light::ChunkLight::default();
        for x in [4, 5] {
            light.set_at(
                IVec3::new(x, 5, 4),
                defaria_core::light::Light::new(15, [0; 3]),
            );
        }
        let chunk = app
            .world_mut()
            .query_filtered::<Entity, With<Chunk>>()
            .single(app.world())
            .unwrap();
        app.world_mut().entity_mut(chunk).insert(light);
        set(
            &mut app,
            IVec3::new(5, 7, 4),
            content().default_state("fixture:glass").unwrap(),
        );
        let waystone = content().quest("fixture:waystone").unwrap();
        let log = QuestLog {
            done: [waystone.id.clone()].into(),
            ..default()
        };
        app.world_mut()
            .entity_mut(ada)
            .insert((log, RecipeKnowledge::default(), mode));
        let mut stats = app.world_mut().get_mut::<Stats>(ada).unwrap();
        stats.health_mut().value = 50.0;
        client.receive();
        use_block(&mut app, "test:carer");
        let failed = (app.world().resource::<ScriptRuntime>()).is_disabled(Caller::Block(AT));
        assert!(!failed);
        assert_eq!(stored(&app, "held"), Plain::Text("fixture:pickaxe".into()));
        assert_eq!(stored(&app, "count"), Plain::Int(1));
        assert_eq!(stored(&app, "broken"), Plain::Bool(false));
        assert_eq!(stored(&app, "done"), Plain::Bool(true));
        assert_eq!(stored(&app, "raining"), Plain::Bool(true));
        assert_eq!(stored(&app, "rain"), Plain::Float(0.5));
        assert_eq!(stored(&app, "kind"), Plain::Text("hail".into()));
        assert_eq!(stored(&app, "spring"), Plain::Bool(true));
        assert_eq!(stored(&app, "exposed"), Plain::Float(0.5));
        assert_eq!(stored(&app, "covered"), Plain::Bool(false));
        assert_eq!(stored(&app, "rate"), Plain::Float(0.0025));
        assert_eq!(stored(&app, "wrong"), Plain::Int(6));

        let survival = !mode.is_creative();
        let stats = app.world().get::<Stats>(ada).unwrap();
        let health = if survival { 70.0 } else { 50.0 };
        assert_eq!(stats.health(), health, "{mode:?}");
        let hunger = stats.get("fixture:hunger").unwrap();
        let lost = hunger.max - hunger.value;
        assert!(
            (lost - if survival { 25.0 } else { 0.0 }).abs() < 0.1,
            "{lost}"
        );
        let knowledge = app.world().get::<RecipeKnowledge>(ada).unwrap();
        let of = |template: &str| -> Vec<String> {
            (content().recipes.iter())
                .filter(|recipe| recipe.template() == template)
                .map(|recipe| recipe.id.clone())
                .collect()
        };
        let split = of("fixture:split_planks");
        assert!(split.len() > 1, "a combination for each wood");
        let slabs = of("fixture:smooth_bricks(fixture:slab)");
        assert!(!slabs.is_empty());
        let taught = [split, slabs, of("fixture:smooth_bricks")].concat();
        let learned = if survival { taught.len() } else { 0 };
        assert_eq!(knowledge.learned.len(), learned);
        assert!(knowledge.learned.iter().all(|id| taught.contains(id)));
        let worn = if survival { wear_units(5.0) } else { 0 };
        assert_eq!(wear_of(&app, ada, pickaxe), Some(worn));
        let notices: Vec<(String, String)> = (client.receive().into_iter())
            .filter_map(|message| match message {
                ServerMessage::Notice { heading, title, .. } => Some((heading, title)),
                _ => None,
            })
            .collect();
        let first = (1..=MAX_NOTICES).map(|i| ("Signal found".into(), format!("Relay {i}")));
        assert_eq!(notices, first.collect::<Vec<_>>());
    }
}

/// Losing health to a script is being hurt, and dying of it; wearing a
/// tool past its durability breaks it, saying so once. It's still in hand,
/// broken.
#[test]
fn scripts_hurt_a_player_and_break_their_tool() {
    let (mut app, ada, _client) = app();
    let pickaxe = content().default_item("fixture:pickaxe").unwrap();
    hold(&mut app, ada, ItemStack::one(pickaxe));
    #[derive(Resource, Default)]
    struct Broke(Vec<ToolBroke>);
    let note = |mut broke: MessageReader<ToolBroke>, mut noted: ResMut<Broke>| {
        noted.0.extend(broke.read());
    };
    app.init_resource::<Broke>().add_systems(Last, note);
    let health = |app: &App| app.world().get::<Stats>(ada).unwrap().health();
    use_block(&mut app, "test:harmer");
    assert_eq!(health(&app), MAX_HEALTH - 30.0);
    let most = defaria_core::durability::most(content(), pickaxe);
    assert_eq!(wear_of(&app, ada, pickaxe), most);
    let broke = ToolBroke {
        player: ada,
        item: pickaxe,
    };
    assert_eq!(app.world().resource::<Broke>().0, [broke]);
    app.insert_resource(defaria_core::weather::Weather::default());
    use_block(&mut app, "test:carer");
    assert_eq!(stored(&app, "held"), Plain::Text("fixture:pickaxe".into()));
    assert_eq!(stored(&app, "broken"), Plain::Bool(true));
    assert_eq!(app.world().resource::<Broke>().0.len(), 1);

    for _ in 0..4 {
        use_block(&mut app, "test:harmer");
    }
    assert_eq!(health(&app), 0.0);
    assert!(app.world().get::<Dead>(ada).is_some());
    // The dead aren't healed.
    use_block(&mut app, "test:carer");
    assert_eq!(health(&app), 0.0);
}

/// What a script asks for that changes nothing (healing at full health,
/// wearing a tool the hotbar names but they've none of) isn't a change,
/// so nothing's sent to their client again.
#[test]
fn asking_for_nothing_new_changes_nothing() {
    let (mut app, ada, _client) = app();
    let pickaxe = content().default_item("fixture:pickaxe").unwrap();
    let mut hotbar = Hotbar::default();
    hotbar.assign(0, Some(pickaxe));
    (app.world_mut().entity_mut(ada)).insert((hotbar, ActiveSlot(0)));
    app.update();
    // How often their stats were marked changed with nothing different
    // (hunger goes down by itself), and their inventory at all.
    #[derive(Resource, Default)]
    struct Changes(usize);
    let note = |stats: Single<&Stats, Changed<Stats>>,
                mut last: Local<Option<Stats>>,
                mut changes: ResMut<Changes>| {
        changes.0 += usize::from(last.as_ref() == Some(*stats));
        *last = Some(stats.clone());
    };
    let note_inventory = |changed: Query<(), Changed<Inventory>>, mut changes: ResMut<Changes>| {
        changes.0 += changed.iter().count();
    };
    app.init_resource::<Changes>()
        .add_systems(Last, (note, note_inventory));
    app.update();
    app.world_mut().resource_mut::<Changes>().0 = 0;
    use_block(&mut app, "test:idler");
    assert_eq!(stored(&app, "idled"), Plain::Bool(true));
    assert_eq!(app.world().resource::<Changes>().0, 0);
}

/// `player:progress` moves a script's goal on by so many as the frame
/// ends, up to its count, and names a goal that's there.
#[test]
fn scripts_move_a_goal_on() {
    let (mut app, ada, _client) = app();
    let quest = content().quest("fixture:prospect").unwrap();
    let after = (quest.after.iter()).map(|&i| content().quests[i].id.clone());
    let log = QuestLog {
        done: after.collect(),
        ..default()
    };
    app.world_mut().entity_mut(ada).insert(log);
    for far in [2, 4, 5] {
        use_block(&mut app, "test:surveyor");
        assert_eq!(stored(&app, "wrong"), Plain::Int(4));
        let log = app.world().get::<QuestLog>(ada).unwrap();
        assert_eq!(log.progress(quest, 2), far);
    }
    // Met: asking for more isn't a change, to send again.
    #[derive(Resource, Default)]
    struct Changes(usize);
    let note = |changed: Query<(), Changed<QuestLog>>, mut changes: ResMut<Changes>| {
        changes.0 += changed.iter().count();
    };
    app.init_resource::<Changes>().add_systems(Last, note);
    app.update();
    app.world_mut().resource_mut::<Changes>().0 = 0;
    use_block(&mut app, "test:surveyor");
    assert_eq!(app.world().resource::<Changes>().0, 0);
}

/// `player:heat_tool` heats what's in their hand as the frame ends, if it
/// heats up, as far as overheating it, and their client is told.
#[test]
fn scripts_heat_the_tool_in_hand() {
    use defaria_core::tool_heat::ToolHeats;
    let (mut app, ada, _client) = app();
    let hold = |app: &mut App, id: &str| {
        let item = content().default_item(id).unwrap();
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(item));
        app.world_mut()
            .entity_mut(ada)
            .insert((hotbar, ActiveSlot(0)));
        item
    };
    // Whether each time their client's told, it's overheated.
    #[derive(Resource, Default)]
    struct Told(Vec<bool>);
    let tell = |mut heated: MessageReader<ToolHeated>, mut told: ResMut<Told>| {
        told.0.extend(heated.read().map(|heated| heated.overheated));
    };
    app.init_resource::<Told>().add_systems(Last, tell);
    app.world_mut().entity_mut(ada).insert(ToolHeats::default());
    let told = |app: &mut App| std::mem::take(&mut app.world_mut().resource_mut::<Told>().0);
    hold(&mut app, "fixture:stick");
    use_block(&mut app, "test:stoker");
    assert!(told(&mut app).is_empty());
    let borer = hold(&mut app, "test:borer");
    use_block(&mut app, "test:stoker");
    assert_eq!(told(&mut app), [false]);
    let heat = |app: &App| app.world().get::<ToolHeats>(ada).unwrap().of(borer);
    assert_eq!(heat(&app).heat, 0.5);
    use_block(&mut app, "test:stoker");
    assert_eq!(told(&mut app), [true]);
    // It's venting: nothing heats it more.
    use_block(&mut app, "test:stoker");
    assert_eq!(told(&mut app), [false]);
    assert!(heat(&app).venting > 0.0);
}

/// A crate with things in it isn't counted, taken, or what's in a hand that
/// only means its kind.
#[test]
fn scripts_dont_count_or_take_what_has_something_in_it() {
    let (mut app, ada, _client) = app();
    let stick = content().default_item("fixture:stick").unwrap();
    let full = defaria_core::testing::crate_of(content(), &[ItemStack::new(stick, 3)]);
    let mut inventory = Inventory::new();
    inventory.add(content(), full.clone());
    let mut hotbar = Hotbar::default();
    hotbar.0[0] = Some(full.item);
    (app.world_mut().entity_mut(ada)).insert((inventory, hotbar, ActiveSlot(0)));
    use_block(&mut app, "test:trader");
    assert_eq!(stored(&app, "hand"), Plain::Int(-1));
    assert_eq!(stored(&app, "count"), Plain::Int(0));
    assert_eq!(stored(&app, "took"), Plain::Bool(false));

    let mut inventory = app.world_mut().get_mut::<Inventory>(ada).unwrap();
    inventory.add(content(), ItemStack::one(full.item));
    set(&mut app, AT, BlockState::AIR);
    use_block(&mut app, "test:trader");
    assert_eq!(stored(&app, "hand"), Plain::Int(1));
    assert_eq!(stored(&app, "count"), Plain::Int(1));
    assert_eq!(stored(&app, "took"), Plain::Bool(true));
    assert_eq!(stored(&app, "again"), Plain::Bool(false));
    let inventory = app.world().get::<Inventory>(ada).unwrap();
    assert_eq!(inventory.entries(), [full]);
}
