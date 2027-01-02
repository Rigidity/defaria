//! The machine screen in the game: using a machine, moving items, and
//! how the screen is laid out.

use bevy::prelude::*;
use defaria_client::machine_screen::*;
use defaria_client::{
    frame::LEFT_COLUMNS,
    inventory_screen::{carried::PutButton, crafting::KnownByServer, list::ListEntry},
    machine_screen::{
        makes::{MakesList, MakesRow},
        moving::TakeButton,
    },
    ui::{Bar, ItemSlot, Tooltip, UiTheme, format::format_energy},
};
use defaria_core::{
    content::{BlockState, Content},
    inventory::Inventory,
    machine::{Slots, has_screen},
    player::LocalPlayer,
    recipe::{RecipeProgress, RecipeStatus},
    world::Voxels,
};
use defaria_server::block_entity::BlockEntities;

use bevy::{
    ui::UiGlobalTransform,
    window::{CursorGrabMode, CursorOptions},
};

use defaria_client::inventory_screen::screen::InventoryScreen;
use defaria_core::{
    content::ItemState,
    inventory::ItemStack,
    testing::{test_content, test_mods},
};

use crate::headless::{Script, run_more, settle, test_game};

/// Where the furnace goes: three blocks in front of the camera.
const FURNACE: IVec3 = IVec3::new(64, 70, 89);

/// A game with an unpowered electric furnace in front of the camera, the
/// cursor locked, and 30 iron ore on the player as well as its stone.
fn game() -> App {
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 electric_furnace[facing=south]\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1",
    );
    assert_eq!(cursor(&mut app), CursorGrabMode::Locked);
    let ore = ore(&app);
    let content = app.world().resource::<Content>().clone();
    let server = crate::headless::server(&mut app);
    let mut players = server.query_filtered::<&mut Inventory, With<defaria_core::player::Player>>();
    let mut inventory = players.single_mut(server).unwrap();
    assert!(inventory.add(&content, ItemStack::new(ore, 30)).is_none());
    run_more(&mut app, "wait 2");
    app
}

fn open(app: &mut App) {
    run_more(app, "hold MouseRight 1\nwait 3");
    assert!(is_open(app), "the screen didn't open");
}

fn is_open(app: &mut App) -> bool {
    let mut screens = app.world_mut().query::<&MachineScreen>();
    screens.iter(app.world()).count() > 0
}

fn cursor(app: &mut App) -> CursorGrabMode {
    let mut cursors = app.world_mut().query::<&CursorOptions>();
    cursors.single(app.world()).unwrap().grab_mode
}

fn voxel(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_cached_with(|In(pos): In<IVec3>, voxels: Voxels| voxels.get(pos), pos)
        .unwrap()
        .unwrap()
}

fn stone(app: &App) -> ItemState {
    app.world()
        .resource::<Content>()
        .default_item("fixture:stone")
        .unwrap()
}

/// Iron ore in stone, which the furnace smelts.
fn ore(app: &App) -> ItemState {
    let content = app.world().resource::<Content>();
    let stone = content.item("fixture:stone").unwrap();
    stone.state(&[("ore", "fixture:iron")]).unwrap()
}

fn carried(app: &mut App, item: ItemState) -> u32 {
    let mut players = app
        .world_mut()
        .query_filtered::<&Inventory, With<LocalPlayer>>();
    players.single(app.world()).unwrap().count(item)
}

/// The furnace's `input` slot.
fn input(app: &App) -> Option<ItemStack> {
    let entity = crate::headless::server_world(app)
        .resource::<BlockEntities>()
        .get(FURNACE)
        .unwrap();
    let slots = crate::headless::server_world(app)
        .get::<Slots>(entity)
        .unwrap();
    slots.group("input").unwrap().slots[0].clone()
}

/// Where the player's inventory entry for `item` is on screen.
fn entry_at(app: &mut App, item: ItemState) -> Vec2 {
    let mut entries = app.world_mut().query::<(&ListEntry, &UiGlobalTransform)>();
    entries
        .iter(app.world())
        .find(|(entry, _)| entry.stack.item == item)
        .expect("no entry for the item")
        .1
        .translation
}

/// Where slot `index` of the machine's slot group `group` is on screen.
fn slot_at(app: &mut App, group: usize, index: usize) -> Vec2 {
    let mut slots = app
        .world_mut()
        .query::<(&MachineSlot, &UiGlobalTransform)>();
    slots
        .iter(app.world())
        .find(|(slot, _)| **slot == MachineSlot { group, index })
        .unwrap()
        .1
        .translation
}

fn click(button: &str, at: Vec2) -> String {
    format!("cursor {} {}\nwait 1\nhold {button} 1\nwait 2", at.x, at.y)
}

fn shift_click(at: Vec2) -> String {
    format!(
        "press ShiftLeft\nwait 1\n{}\nrelease ShiftLeft\nwait 1",
        click("MouseLeft", at)
    )
}

/// Right click on a damaged machine opens its screen, whatever's in hand:
/// what it's made of does nothing to its damage.
#[test]
fn a_damaged_machines_screen_opens() {
    let mut app = game();
    run_more(&mut app, "hotbar 1 electric_furnace\nwait 2");
    let server = crate::headless::server(&mut app);
    server
        .run_system_cached(|mut voxels: Voxels| voxels.set_damage(FURNACE, [500, 0]))
        .unwrap();
    run_more(&mut app, "wait 2");
    open(&mut app);
    let damage = app
        .world_mut()
        .run_system_cached(|voxels: Voxels| voxels.damage(FURNACE))
        .unwrap();
    assert_eq!(damage, [500, 0]);
}

/// Right click on a machine opens its screen and frees the cursor rather
/// than placing the held block against it; E closes it (and doesn't open
/// the inventory), and Shift with right click places as usual.
#[test]
fn using_a_machine_opens_its_screen() {
    let mut app = game();
    let front = FURNACE + IVec3::Z;
    open(&mut app);
    assert_eq!(cursor(&mut app), CursorGrabMode::None);
    assert!(voxel(&mut app, front).is_air());
    let mut screens = app.world_mut().query::<&MachineScreen>();
    let screen = screens.single(app.world()).unwrap().clone();
    assert_eq!(screen.pos, FURNACE);
    // The layout follows the definition: a slot each for input and
    // output, a progress bar and an energy bar, and no tanks.
    let world = app.world_mut();
    assert_eq!(world.query::<&MachineSlot>().iter(world).count(), 2);
    assert_eq!(world.query::<&ProgressBar>().iter(world).count(), 1);
    assert_eq!(world.query::<&EnergyBar>().iter(world).count(), 1);
    assert_eq!(world.query::<&TankBar>().iter(world).count(), 0);
    let mut lines = world.query_filtered::<&Text, With<StatusText>>();
    assert_eq!(lines.single(world).unwrap().0, "Idle");
    let mut tips = world.query_filtered::<&Tooltip, With<EnergyBar>>();
    assert_eq!(tips.single(world).unwrap().0, "Energy\n0 J of 10 kJ");
    let mut numbers = world.query_filtered::<&Text, With<EnergyText>>();
    assert_eq!(numbers.single(world).unwrap().0, "0 J of 10 kJ");

    run_more(&mut app, "hold KeyE 1\nwait 3");
    assert!(!is_open(&mut app));
    let mut inventories = app.world_mut().query::<&InventoryScreen>();
    assert_eq!(inventories.iter(app.world()).count(), 0);
    assert_eq!(cursor(&mut app), CursorGrabMode::Locked);

    // Escape closes it too.
    open(&mut app);
    run_more(&mut app, "hold Escape 1\nwait 3");
    assert!(!is_open(&mut app));
    // Escape closing a screen leaves the cursor locked (it frees it only
    // with nothing open to close).
    assert_eq!(cursor(&mut app), CursorGrabMode::Locked);

    run_more(
        &mut app,
        "press ShiftLeft\nhold MouseRight 1\nwait 1\nrelease ShiftLeft\nwait 2",
    );
    assert!(!is_open(&mut app));
    assert!(!voxel(&mut app, front).is_air(), "nothing was placed");
}

/// Clicks move items between the player and the machine as they do in the
/// inventory: one, all with Shift, half with the right button; never
/// more than a slot holds, and nothing is made or lost.
#[test]
fn clicks_move_items_between_the_player_and_the_machine() {
    let mut app = game();
    open(&mut app);
    // Plain stone, which no smelting recipe takes, stays with the player.
    let plain = stone(&app);
    let before = carried(&mut app, plain);
    let at = entry_at(&mut app, plain);
    run_more(&mut app, &shift_click(at));
    assert_eq!(input(&app), None);
    assert_eq!(carried(&mut app, plain), before);

    let stone = ore(&app);
    let start = carried(&mut app, stone);
    assert_eq!(start, 30);

    let mine = entry_at(&mut app, stone);
    run_more(&mut app, &click("MouseLeft", mine));
    assert_eq!(input(&app), Some(ItemStack::new(stone, 1)));
    assert_eq!(carried(&mut app, stone), start - 1);
    // Every frame, the screen shows what the slot holds.
    // `input` comes before `output`.
    let input_group = 0;
    let mut slots = app.world_mut().query::<(&MachineSlot, &ItemSlot)>();
    let shown = slots
        .iter(app.world())
        .find(|(slot, _)| slot.group == input_group)
        .unwrap()
        .1;
    assert_eq!((shown.item, shown.count), (Some(stone), 1));

    run_more(&mut app, &click("MouseRight", mine));
    let half = (start - 1).div_ceil(2);
    assert_eq!(input(&app).unwrap().count, 1 + half);
    run_more(&mut app, &shift_click(mine));
    assert_eq!(input(&app).unwrap().count, start);
    assert_eq!(carried(&mut app, stone), 0);

    // Back out: half, then the rest.
    let slot = slot_at(&mut app, input_group, 0);
    run_more(&mut app, &click("MouseRight", slot));
    assert_eq!(carried(&mut app, stone), start / 2);
    run_more(&mut app, &click("MouseLeft", slot));
    assert_eq!(carried(&mut app, stone), start / 2 + 1);
    run_more(&mut app, &shift_click(slot));
    assert_eq!(carried(&mut app, stone), start);
    assert_eq!(input(&app), None);
}

/// Dragging an entry of the player's inventory onto the machine moves all
/// of it into the input.
#[test]
fn dragging_onto_the_machine_moves_it_all() {
    let mut app = game();
    open(&mut app);
    let stone = ore(&app);
    let (from, to) = (entry_at(&mut app, stone), slot_at(&mut app, 0, 0));
    run_more(
        &mut app,
        &super::inventory_screen::drag("MouseLeft", from, to),
    );
    assert_eq!(input(&app), Some(ItemStack::new(stone, 30)));
    assert_eq!(carried(&mut app, stone), 0);
}

/// Dropped on a slot of a group no recipe names (one a script reads),
/// the player's items go into that group (provisional, for the user:
/// docs/decisions.md); dropped elsewhere on the machine, into its inputs,
/// which don't take them.
#[test]
fn dropping_on_a_group_puts_items_there() {
    let content = test_content(&[
        (
            "blocks/bench.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, machine: { slots: { work: 1, catalyst: 1, done: 1 }, recipes: { tags: "polish", inputs: ["work"], outputs: ["done"] } } }"#,
        ),
        (
            "recipes/polish.json5",
            r#"{ tags: "polish", inputs: [{ item: "fixture:planks" }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        ),
    ]);
    let catalyst = content
        .machine(content.default_state("test:bench").unwrap())
        .unwrap()
        .slot_group("catalyst")
        .unwrap();
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 test:bench\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1",
    );
    open(&mut app);
    let stone = stone(&app);
    let before = carried(&mut app, stone);
    assert!(before > 0);
    let drag = |from, to| super::inventory_screen::drag("MouseLeft", from, to);
    let held = |app: &App| {
        let entity = crate::headless::server_world(app)
            .resource::<BlockEntities>()
            .get(FURNACE)
            .unwrap();
        let slots = crate::headless::server_world(app)
            .get::<Slots>(entity)
            .unwrap();
        slots.0[catalyst].slots[0].clone()
    };
    // On the machine's name, above its slots: nothing takes stone.
    let (from, name) = (entry_at(&mut app, stone), slot_at(&mut app, catalyst, 0));
    run_more(&mut app, &drag(from, name - Vec2::new(0.0, 40.0)));
    assert_eq!(held(&app), None);
    assert_eq!(carried(&mut app, stone), before);
    run_more(&mut app, &drag(from, name));
    let moved = before.min(defaria_core::machine::SLOT_SIZE);
    assert_eq!(held(&app), Some(ItemStack::new(stone, moved)));
    assert_eq!(carried(&mut app, stone), before - moved);
}

/// Breaking the machine closes its screen, and so does its chunk
/// unloading.
#[test]
fn the_screen_closes_when_the_machine_goes() {
    let mut app = game();
    open(&mut app);
    run_more(&mut app, "fill 64 70 89 64 70 89 air\nwait 2");
    assert!(!is_open(&mut app));
    assert_eq!(cursor(&mut app), CursorGrabMode::Locked);

    run_more(
        &mut app,
        "fill 64 70 89 64 70 89 electric_furnace[facing=south]\nwait 2",
    );
    open(&mut app);
    // Somewhere far away: the furnace's chunk unloads.
    run_more(
        &mut app,
        "camera 64.5 70.5 2092.5 0 0\nwait 2\nsettle\nwait 2",
    );
    assert!(
        crate::headless::server_world(&app)
            .resource::<BlockEntities>()
            .get(FURNACE)
            .is_none()
    );
    assert!(!is_open(&mut app));
}

/// Mid-recipe, the screen shows the progress, and the status says when
/// it's waiting.
#[test]
fn the_screen_shows_progress_and_status() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 64 69 88 64 69 88 stone\n\
         fill 64 70 88 64 70 88 wire\n\
         fill 64 70 87 64 70 87 creative_generator\n\
         put 64 70 89 input 2 stone[ore=fixture:iron]\n\
         wait 30",
    );
    open(&mut app);
    let world = app.world_mut();
    let mut bars = world.query_filtered::<&Bar, With<ProgressBar>>();
    let fraction = bars.single(world).unwrap().fraction;
    assert!(fraction > 0.0 && fraction < 1.0, "{fraction}");
    let mut lines = world.query_filtered::<&Text, With<StatusText>>();
    let line = &lines.single(world).unwrap().0;
    assert!(line.contains(" of ") && line.ends_with(" s"), "{line}");
}

/// The list of what a machine makes: a click on what ore makes puts in the
/// ore for one, Shift all of it, and it's marked while it's being made;
/// the output's Take button takes it. What the furnace won't take is dim,
/// and its Put buttons are off.
#[test]
fn a_row_of_what_it_makes_puts_in_what_it_takes() {
    let mut app = game();
    open(&mut app);
    let (ore, stone) = (ore(&app), stone(&app));
    let world = app.world_mut();
    let mut rows = world.query::<(&MakesRow, &UiGlobalTransform)>();
    let ready: Vec<_> = (rows.iter(world))
        .filter(|(row, _)| row.recipes().any(|id| id.contains("iron")))
        .map(|(row, at)| (row.clone(), at.translation))
        .collect();
    let (row, at) = ready.iter().find(|(row, _)| row.enough == 30).unwrap();
    run_more(&mut app, &click("MouseLeft", *at));
    assert_eq!(input(&app), Some(ItemStack::new(ore, 1)), "{row:?}");
    run_more(&mut app, &shift_click(*at));
    assert_eq!(input(&app), Some(ItemStack::new(ore, 30)));
    assert_eq!(carried(&mut app, ore), 0);

    let faded = |app: &mut App, item| {
        let mut entries = app.world_mut().query::<(&ListEntry, &ItemSlot)>();
        let mut entries = entries.iter(app.world());
        entries
            .find(|(entry, _)| entry.stack.item == item)
            .map(|(_, slot)| slot.faded)
    };
    let planks = app
        .world()
        .resource::<Content>()
        .default_item("fixture:planks")
        .unwrap();
    assert_eq!(faded(&mut app, planks), Some(true));
    let content = app.world().resource::<Content>().clone();
    let soil = content.item("fixture:soil").unwrap();
    let sand = soil.state(&[("soil", "fixture:sand")]).unwrap();
    assert_eq!(faded(&mut app, sand), Some(false), "it smelts to glass");
    let put_off = |app: &mut App| {
        let mut buttons = app
            .world_mut()
            .query_filtered::<Has<bevy::ui::InteractionDisabled>, With<PutButton>>();
        buttons.iter(app.world()).collect::<Vec<bool>>()
    };
    let at = entry_at(&mut app, planks);
    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(put_off(&mut app), [true, true]);
    let mut entries = app.world_mut().query::<(&ListEntry, &ItemSlot)>();
    let marked = (entries.iter(app.world())).filter(|(_, slot)| slot.selected);
    let marked: Vec<ItemState> = marked.map(|(entry, _)| entry.stack.item).collect();
    assert_eq!(marked, [planks], "what's picked is marked");
    let at = entry_at(&mut app, stone);
    run_more(&mut app, &click("MouseLeft", at));
    assert!(input(&app).unwrap().item == ore, "nothing else went in");

    // Something in the output, as if it had smelted.
    let take = |app: &mut App| {
        let world = app.world_mut();
        let mut buttons = world.query_filtered::<(
            &UiGlobalTransform,
            Has<bevy::ui::InteractionDisabled>,
        ), With<TakeButton>>();
        let (at, off) = buttons.single(world).unwrap();
        (at.translation, off)
    };
    assert!(take(&mut app).1, "nothing to take");
    run_more(&mut app, "put 64 70 89 output 5 glass\nwait 3");
    let (at, off) = take(&mut app);
    assert!(!off);
    let glass = app
        .world()
        .resource::<Content>()
        .default_item("fixture:glass")
        .unwrap();
    let had = carried(&mut app, glass);
    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(carried(&mut app, glass), had + 5);
    assert!(take(&mut app).1);
}

#[test]
fn numbers_for_people() {
    assert_eq!(
        [0, 999, 1000, 4300, 10_000, 2_500_000].map(format_energy),
        ["0 J", "999 J", "1 kJ", "4.3 kJ", "10 kJ", "2.5 MJ"]
    );
    let progress = |status, ticks| RecipeProgress {
        status,
        ticks,
        total: 80,
        ..default()
    };
    assert_eq!(
        status_text(&progress(RecipeStatus::Running, 20), None),
        "1 of 4 s"
    );
    assert_eq!(status_text(&progress(RecipeStatus::Idle, 0), None), "Idle");
    let fire = defaria_core::machine::Burning {
        left: 1,
        total: 10,
        ..default()
    };
    assert_eq!(
        status_text(&progress(RecipeStatus::NoEnergy, 3), Some(&fire)),
        "Heating up"
    );
    assert_eq!(
        status_text(&progress(RecipeStatus::NoEnergy, 3), None),
        "Needs energy"
    );
    assert_eq!(
        status_text(&progress(RecipeStatus::OutputFull, 80), None),
        "Output full"
    );
}

/// Machines with slots, tanks or recipes have a screen; a lamp or battery,
/// with only energy, has none, so right click places against it.
#[test]
fn only_machines_with_something_to_handle_have_screens() {
    let content = defaria_core::content::fixture();
    let screen =
        |name: &str| has_screen(content.machine(defaria_core::content::block(name)).unwrap());
    for name in ["electric_furnace", "combustion_generator", "crate", "tank"] {
        assert!(screen(name), "{name}");
    }
    for name in ["powered_lamp", "battery", "creative_generator"] {
        assert!(!screen(name), "{name}");
    }
}

/// Slot groups up to four are a row; bigger ones are square-ish, so a
/// crate's nine are three by three.
#[test]
fn slot_groups_are_square_ish() {
    assert_eq!(
        [0, 1, 2, 4, 5, 6, 9, 10, 16, 17, 200].map(group_columns),
        [1, 1, 2, 4, 3, 3, 3, 4, 4, 5, 8]
    );
}

/// A slot group that's both a recipe's input and its output is drawn
/// once, with the inputs.
#[test]
fn a_group_both_in_and_out_is_drawn_once() {
    let content = test_content(&[
        (
            "blocks/bench.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, machine: { slots: { work: 2, spare: 1 }, recipes: { tags: "polish", inputs: ["work"], outputs: ["work"] } } }"#,
        ),
        (
            "recipes/polish.json5",
            r#"{ tags: "polish", inputs: [{ item: "fixture:planks" }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        ),
    ]);
    let state = content.default_state("test:bench").unwrap();
    let mut world = World::new();
    let screen = MachineScreen {
        machine: Entity::PLACEHOLDER,
        pos: IVec3::ZERO,
        state,
    };
    let theme = UiTheme::default();
    spawn_machine_screen(&mut world.commands(), &theme, &content, screen, "E".into());
    world.flush();
    let mut slots: Vec<(usize, usize)> = world
        .query::<&MachineSlot>()
        .iter(&world)
        .map(|slot| (slot.group, slot.index))
        .collect();
    slots.sort();
    let work = content
        .machine(state)
        .unwrap()
        .recipes
        .as_ref()
        .unwrap()
        .input_slots[0];
    let spare = 1 - work;
    let mut expected = vec![(work, 0), (work, 1), (spare, 0)];
    expected.sort();
    assert_eq!(slots, expected);
}

/// The panel's machine part starts at the same height for a furnace, a
/// crate (nine slots, three by three) and a generator, so the screen
/// doesn't jump between machines.
#[test]
fn the_panel_stays_put_between_machines() {
    let mut app = game();
    let mut tops = Vec::new();
    for block in [
        "electric_furnace[facing=south]",
        "crate",
        "combustion_generator[facing=south]",
    ] {
        run_more(&mut app, &format!("fill 64 70 89 64 70 89 {block}\nwait 2"));
        open(&mut app);
        let world = app.world_mut();
        let mut panels =
            world.query_filtered::<(&ComputedNode, &UiGlobalTransform), With<MachinePanel>>();
        let (node, at) = panels.single(world).unwrap();
        tops.push(at.translation.y - node.size.y / 2.0);
        run_more(
            &mut app,
            "hold KeyE 1\nwait 3\nfill 64 70 89 64 70 89 air\nwait 2",
        );
    }
    assert_eq!(tops[0], tops[1], "{tops:?}");
    assert_eq!(tops[0], tops[2], "{tops:?}");
}

/// All that a machine burning fuel has is side by side, which leaves the most
/// room for what it makes, whatever its Take button says.
#[test]
fn a_forges_parts_are_on_one_line() {
    let mut app = game();
    run_more(&mut app, "fill 64 70 89 64 70 89 forge\nwait 2");
    open(&mut app);
    let world = app.world_mut();
    let mut slots = world.query_filtered::<(&MachineSlot, &UiGlobalTransform), With<ItemSlot>>();
    let at: Vec<f32> = slots.iter(world).map(|(_, at)| at.translation.y).collect();
    assert_eq!(at.len(), 3, "in, fuel and out");
    assert!(at.iter().all(|y| *y == at[0]), "{at:?}");
}

/// Two inputs, progress and a Take button push the tank onto a second
/// row. Its capacity must be readable without scrolling the parts.
#[test]
fn a_wrapped_tank_shows_its_capacity() {
    let content = test_content(&[(
        "blocks/wet_furnace.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, machine: {
            ports: [{ faces: ["up"], network: "fixture:electric", role: "consume" }],
            slots: { input: 1, feed: 1, output: 1 },
            tanks: { water: { capacity: 4, accepts: "fixture:water" } },
            energy: { capacity: 10000, max_in: 1000 },
            recipes: { tags: "smelting", inputs: ["input", "feed", "water"], outputs: ["output"] },
        } }"#,
    )]);
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 test:wet_furnace\nwait 2\nhold MouseLeft 1\nwait 1",
    );
    open(&mut app);
    for amount in ["0 L", "4,000 L"] {
        if amount != "0 L" {
            run_more(&mut app, "put 64 70 89 water 4 water\nwait 5");
        }
        for (width, height) in [(1280, 720), (800, 600)] {
            let world = app.world_mut();
            let mut windows = world.query::<&mut Window>();
            windows
                .single_mut(world)
                .unwrap()
                .resolution
                .set_physical_resolution(width, height);
            run_more(&mut app, "wait 5");
            let world = app.world_mut();
            let mut parts =
                world.query_filtered::<(&ComputedNode, &UiGlobalTransform), With<MachineParts>>();
            let mut labels = world
                .query_filtered::<(&Text, &ComputedNode, &UiGlobalTransform), With<TankText>>();
            let (panel, center) = parts.single(world).unwrap();
            let (text, label, at) = labels.single(world).unwrap();
            assert_eq!(text.0, format!("{amount}\nof 4,000 L"));
            let extent = (at.translation - center.translation).abs() + label.size / 2.0;
            assert!(
                extent.cmple(panel.size / 2.0).all(),
                "{width} {amount}: {extent} in {:?}",
                panel.size
            );
        }
    }
}

/// A machine with three big slot groups, wider together than the window,
/// wraps them onto more lines: the whole screen stays in the window.
#[test]
fn wide_machines_wrap_to_fit_the_window() {
    let content = test_content(&[(
        "blocks/wide.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, machine: { slots: { a: 40, b: 40, c: 40 } } }"#,
    )]);
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 test:wide\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1",
    );
    open(&mut app);
    let world = app.world_mut();
    let width = world
        .query::<&Window>()
        .single(world)
        .unwrap()
        .physical_width() as f32;
    let mut panels = world.query_filtered::<&ChildOf, With<MachinePanel>>();
    let half = panels.single(world).unwrap().parent();
    let outer = world.get::<ChildOf>(half).unwrap().parent();
    let (node, at) = world
        .query::<(&ComputedNode, &UiGlobalTransform)>()
        .get(world, outer)
        .unwrap();
    let (min, max) = (
        at.translation - node.size / 2.0,
        at.translation + node.size / 2.0,
    );
    assert!(min.x >= 0.0 && max.x <= width, "{min} {max} in {width}");
    assert!(min.y >= 0.0, "the screen's top is above the window: {min}");
    // The player's inventory keeps its size.
    let mut lists = world.query::<(&Name, &ComputedNode)>();
    let list = lists
        .iter(world)
        .find(|(name, _)| name.as_str() == "Inventory list")
        .unwrap()
        .1
        .size;
    let (theme, columns) = (UiTheme::default(), LEFT_COLUMNS as f32);
    let row = theme.slot_size + theme.slot_gap;
    assert_eq!(list.x, columns * row - theme.slot_gap);
    assert!(list.y > 6.0 * row, "{list}");
    // The machine's part scrolls, since its parts don't fit even wrapped.
    let mut machine = world.query_filtered::<&ComputedNode, With<MachineParts>>();
    let node = machine.single(world).unwrap();
    assert!(defaria_client::ui::scroll::max_scroll(node) > 0.0);
}

/// The fixture and a test mod with `big_crate`: 120 slots, 15 rows of 8.
fn big_crate_content() -> Content {
    test_content(&[(
        "blocks/big_crate.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, machine: { slots: { items: 120 } } }"#,
    )])
}

/// A slot group too tall for the screen scrolls, so the screen fits in
/// the window, at the same height as a furnace's.
#[test]
fn a_big_slot_group_scrolls() {
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(big_crate_content());
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 test:big_crate\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1",
    );
    open(&mut app);
    let world = app.world_mut();
    let mut panels =
        world.query_filtered::<(&ComputedNode, &UiGlobalTransform, &ChildOf), With<MachinePanel>>();
    let (node, at, parent) = panels.single(world).unwrap();
    let (machine_top, half) = (at.translation.y - node.size.y / 2.0, parent.parent());
    let parent = world.get::<ChildOf>(half).unwrap().parent();
    let (outer, outer_at) = world
        .query::<(&ComputedNode, &UiGlobalTransform)>()
        .get(world, parent)
        .unwrap();
    assert!(
        outer_at.translation.y - outer.size.y / 2.0 >= 0.0,
        "the screen's top is above the window"
    );
    let mut scrolled = world
        .query_filtered::<(&Name, &ComputedNode), With<defaria_client::ui::scroll::Scrollable>>();
    let grids: Vec<f32> = scrolled
        .iter(world)
        .filter(|(name, _)| name.as_str() == "Slot group")
        .map(|(_, node)| defaria_client::ui::scroll::max_scroll(node))
        .collect();
    assert_eq!(grids.len(), 1);
    assert!(grids[0] > 0.0, "{grids:?}");

    // The wheel over it scrolls it; the last row comes into view.
    let first = slot_at(&mut app, 0, 0);
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 1\nscroll -20\nwait 3", first.x, first.y),
    );
    let last = slot_at(&mut app, 0, 119);
    assert!(last.y < first.y + 8.0 * 60.0, "{last} {first}");
    assert!(slot_at(&mut app, 0, 0).y < first.y);

    // The same height as a furnace's.
    run_more(
        &mut app,
        "hold KeyE 1\nwait 3\nfill 64 70 89 64 70 89 electric_furnace[facing=south]\nwait 2",
    );
    open(&mut app);
    let world = app.world_mut();
    let mut panels =
        world.query_filtered::<(&ComputedNode, &UiGlobalTransform), With<MachinePanel>>();
    let (node, at) = panels.single(world).unwrap();
    assert_eq!(at.translation.y - node.size.y / 2.0, machine_top);
}

/// The fixture and a test mod with a machine that has slots (so a
/// screen) and a script counting its uses.
fn scripted_machine_mods() -> Vec<defaria_core::content::load::ModFiles> {
    test_mods(&[
        (
            "blocks/box.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, script: "box", machine: { slots: { items: 1 } } }"#,
        ),
        (
            "scripts/box.luau",
            "function on_use(block, player)\n\tblock.data.used = (block.data.used or 0) + 1\nend\n",
        ),
    ])
}

/// Right click on a machine whose script has `on_use` runs the script
/// instead of opening its screen; with a wrench in hand, the wrench takes
/// the click and neither happens.
#[test]
fn a_scripted_machine_is_used_rather_than_opened() {
    use defaria_core::script::{ScriptRuntime, ScriptSettings, ScriptSources, Side};
    use defaria_core::{block_entity::Value, content::load::order};
    use defaria_server::{block_entity::BlockData, script::ScriptIndex};
    let content = Content::from_mods(scripted_machine_mods());
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let runtime = || {
        let sources = ScriptSources::from_mods(&order(scripted_machine_mods(), &mut Vec::new()));
        ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed())
    };
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    // The server runs the scripts (it starts on the first frame); both
    // sides have the content.
    app.update();
    let server = crate::headless::server(&mut app);
    let runtime = runtime();
    server.insert_resource(ScriptIndex::new(&content, &runtime));
    server.insert_resource(runtime);
    server.insert_resource(content.clone());
    app.insert_resource(content);
    settle(&mut app);
    let used = |app: &mut App| {
        let entity = crate::headless::server_world(app)
            .resource::<BlockEntities>()
            .get(FURNACE)
            .unwrap();
        crate::headless::server_world(app)
            .get::<BlockData>(entity)
            .and_then(|data| data.0.get("used").cloned())
    };
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 test:box\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1\n\
         hold MouseRight 1\n\
         wait 5",
    );
    assert!(!is_open(&mut app));
    assert_eq!(used(&mut app), Some(Value::Int(1)));

    run_more(
        &mut app,
        "hotbar 1 wrench\nwait 1\nhold MouseRight 1\nwait 5",
    );
    assert!(!is_open(&mut app));
    assert_eq!(used(&mut app), Some(Value::Int(1)));
}

/// A machine's screen calls its parts what their `label`s say, and shows
/// what its script says it's doing, as it changes.
#[test]
fn the_screen_shows_labels_and_what_the_script_says() {
    use defaria_core::content::load::order;
    use defaria_core::script::{ScriptRuntime, ScriptSettings, ScriptSources, Side};
    use defaria_server::script::ScriptIndex;
    let mods = || {
        test_mods(&[
            (
                "blocks/box.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, script: "box",
                     machine: { slots: { items: { count: 1, label: "Offerings" } },
                                tanks: { waste: { capacity: 1, label: "Dregs" } } } }"#,
            ),
            (
                "scripts/box.luau",
                "function on_tick(m)\n\tm:set_status(if m.slots.items:count() > 1 then nil elseif m.slots.items:count() > 0 then \"Pleased\" else \"Waiting\")\nend\n",
            ),
        ])
    };
    let content = Content::from_mods(mods());
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    app.update();
    let sources = ScriptSources::from_mods(&order(mods(), &mut Vec::new()));
    let runtime = ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed());
    let server = crate::headless::server(&mut app);
    server.insert_resource(ScriptIndex::new(&content, &runtime));
    server.insert_resource(runtime);
    server.insert_resource(content.clone());
    app.insert_resource(content);
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 test:box\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1",
    );
    open(&mut app);
    run_more(&mut app, "wait 10");
    let texts = |app: &mut App| -> Vec<String> {
        let mut texts = app.world_mut().query::<&Text>();
        texts.iter(app.world()).map(|text| text.0.clone()).collect()
    };
    let shown = texts(&mut app);
    for text in ["Offerings", "Dregs", "Waiting"] {
        assert!(shown.iter().any(|shown| shown == text), "{text}: {shown:?}");
    }
    run_more(&mut app, "put 64 70 89 items 1 log\nwait 10");
    let shown = texts(&mut app);
    assert!(shown.iter().any(|shown| shown == "Pleased"), "{shown:?}");
    // Its line is kept while it says nothing.
    let line = |app: &mut App| {
        let world = app.world_mut();
        let mut lines =
            world.query_filtered::<(&ComputedNode, &UiGlobalTransform), With<ScriptStatusText>>();
        let (node, at) = lines.single(world).unwrap();
        (node.size.y, at.translation.y)
    };
    let saying = line(&mut app);
    run_more(&mut app, "put 64 70 89 items 1 log\nwait 10");
    assert!(!texts(&mut app).iter().any(|shown| shown == "Pleased"));
    assert_eq!(line(&mut app), saying);
}

/// The fixture and a test mod with a block whose item's script has
/// `on_use` (turning the block aimed at into a marker), a machine with a
/// screen and no script, and the scripted machine of
/// [`scripted_machine_mods`].
fn scripted_item_mods() -> Vec<defaria_core::content::load::ModFiles> {
    test_mods(&[
        (
            "blocks/box.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, script: "box", machine: { slots: { items: 1 } } }"#,
        ),
        (
            "scripts/box.luau",
            "function on_use(block, player)\n\tblock.data.used = (block.data.used or 0) + 1\nend\n",
        ),
        (
            "blocks/crate.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, machine: { slots: { items: 1 } } }"#,
        ),
        (
            "blocks/marker.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" } }"#,
        ),
        (
            "blocks/wand.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" } }"#,
        ),
        ("items/wand.json5", r#"{ script: "wand" }"#),
        (
            "scripts/wand.luau",
            "function on_use(item, player)\n\treturn player.target:set(\"test:marker\")\nend\n",
        ),
    ])
}

/// An item's `on_use` comes after what the block it's used on does: with
/// a scripted item that would also place a block, right click on stone
/// uses the item (and places nothing), on a machine opens its screen, and
/// on a scripted machine runs the machine's `on_use`.
#[test]
fn a_scripted_item_comes_after_the_block_it_is_used_on() {
    use defaria_core::script::{ScriptRuntime, ScriptSettings, ScriptSources, Side};
    use defaria_core::{block_entity::Value, content::load::order};
    use defaria_server::{block_entity::BlockData, script::ScriptIndex};
    let content = Content::from_mods(scripted_item_mods());
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let state = |id: &str| content.default_state(id).unwrap();
    let [stone, crate_, scripted, marker] =
        ["fixture:stone", "test:crate", "test:box", "test:marker"].map(state);
    let runtime = || {
        let sources = ScriptSources::from_mods(&order(scripted_item_mods(), &mut Vec::new()));
        ScriptRuntime::new(Side::Server, sources, ScriptSettings::untimed())
    };
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    // The server runs the scripts (it starts on the first frame); both
    // sides have the content.
    app.update();
    let server = crate::headless::server(&mut app);
    let runtime = runtime();
    server.insert_resource(ScriptIndex::new(&content, &runtime));
    server.insert_resource(runtime);
    server.insert_resource(content.clone());
    app.insert_resource(content);
    settle(&mut app);
    let front = FURNACE + IVec3::Z;
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 stone\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1\n\
         hotbar 1 test:wand\n\
         wait 1",
    );
    assert_eq!(voxel(&mut app, FURNACE), stone);

    run_more(&mut app, "hold MouseRight 1\nwait 5");
    assert_eq!(voxel(&mut app, FURNACE), marker, "the item was used");
    assert!(voxel(&mut app, front).is_air(), "and nothing was placed");

    run_more(
        &mut app,
        "fill 64 70 89 64 70 89 test:crate\nwait 2\nhold MouseRight 1\nwait 5",
    );
    assert!(is_open(&mut app), "the machine's screen opened");
    assert_eq!(voxel(&mut app, FURNACE), crate_, "and the item wasn't used");

    run_more(
        &mut app,
        "hold KeyE 1\nwait 3\n\
         fill 64 70 89 64 70 89 test:box\n\
         wait 2\n\
         hold MouseRight 1\n\
         wait 5",
    );
    assert!(!is_open(&mut app));
    assert_eq!(voxel(&mut app, FURNACE), scripted, "the item wasn't used");
    let entity = crate::headless::server_world(&app)
        .resource::<BlockEntities>()
        .get(FURNACE)
        .unwrap();
    let used = crate::headless::server_world(&app)
        .get::<BlockData>(entity)
        .and_then(|data| data.0.get("used").cloned());
    assert_eq!(used, Some(Value::Int(1)), "the machine was used");
    assert!(voxel(&mut app, front).is_air(), "nothing was placed");
}

/// Once a use has opened a machine's screen the mouse doesn't turn the
/// view, and the use is gone by the end of the frame it was made; a right
/// click on air leaves no use behind either. (The screen opens when the
/// server says so, a frame after the click, so the mouse can still turn
/// the view on the click's own frame.)
#[test]
fn opening_a_screen_stops_the_view_turning() {
    use defaria_core::{player::Look, use_action::UseAction};
    let mut app = game();
    let look = |app: &mut App| {
        let mut looks = app
            .world_mut()
            .query_filtered::<(&Look, &UseAction), With<LocalPlayer>>();
        let (look, action) = looks.single(app.world()).unwrap();
        (look.yaw, action.pending())
    };
    run_more(&mut app, "hold MouseRight 1\nwait 3");
    assert!(is_open(&mut app));
    let (before, _) = look(&mut app);
    run_more(&mut app, "mouse 200 0\nwait 2");
    assert_eq!(look(&mut app), (before, None));

    run_more(
        &mut app,
        "hold KeyE 1\nwait 3\nfill 64 70 89 64 70 89 air\nwait 2\nhold MouseRight 1\nwait 1",
    );
    assert_eq!(look(&mut app).1, None, "no use outlasts its frame");
}

/// Two right clicks too quick for the first's screen to have opened open
/// it once, and it stays the server's: what goes into the machine shows.
#[test]
fn a_double_click_opens_one_screen_that_stays_live() {
    let mut app = game();
    run_more(
        &mut app,
        "press MouseRight\nwait 1\nrelease MouseRight\npress MouseRight\nwait 1\nrelease MouseRight\nwait 3",
    );
    assert!(is_open(&mut app));
    let mut screens = app.world_mut().query::<&MachineScreen>();
    assert_eq!(screens.iter(app.world()).count(), 1);
    run_more(
        &mut app,
        "put 64 70 89 input 3 stone[ore=fixture:iron]\nwait 3",
    );
    let mut views = app
        .world_mut()
        .query_filtered::<&defaria_core::machine::Slots, With<MachineView>>();
    let slots = views.single(app.world()).unwrap();
    let input = slots.group("input").unwrap().slots[0].clone();
    assert_eq!(input.map(|stack| stack.count), Some(3));
}

#[test]
fn dragging_hotbar_to_machine_moves_carried_items() {
    use super::inventory_screen::{drag, hotbar, hotbar_slot_at};
    let mut app = game();
    run_more(&mut app, "hotbar 1 stone[ore=fixture:iron]\nwait 3");
    open(&mut app);
    let item = ore(&app);
    assert_eq!(hotbar(&mut app).0[0], Some(item));
    let from = hotbar_slot_at(&mut app, 0);
    let to = slot_at(&mut app, 0, 0);
    run_more(&mut app, &drag("MouseLeft", from, to));
    assert_eq!(
        (hotbar(&mut app).0[0], carried(&mut app, item), input(&app)),
        (Some(item), 0, Some(ItemStack::new(item, 30)))
    );
}

/// Items a survival player collects by being near them, with a machine's
/// screen open, go to the shortcut that's run out of them, which moves them
/// on as it does any others. A new kind takes the free slot.
#[test]
fn a_shortcut_moves_items_collected_with_the_screen_open() {
    use super::inventory_screen::{drag, hotbar, hotbar_slot_at};
    use bevy::{ecs::system::RunSystemOnce, math::DVec3};
    use defaria_core::content::PickupRules;
    use defaria_server::dropped_item::drop_item;
    let mut app = game();
    // Standing on a floor, with the last slot free.
    run_more(
        &mut app,
        "hotbar 9 none\nhotbar 1 stone[ore=fixture:iron]\n\
         camera 64.5 70.95 92.5 0 0\nwait 2\nfill 60 68 84 68 68 94 stone\nwait 3\n\
         hold KeyC 1\nwait 28",
    );
    let server = crate::headless::server(&mut app);
    let mut content = server.resource_mut::<Content>();
    let glass = content.default_item("fixture:glass").unwrap();
    content.players.get_mut("fixture:human").unwrap().pickup = Some(PickupRules {
        reach: 1.5,
        delay: 1.0,
    });
    let collect = |app: &mut App, stack: ItemStack| {
        crate::headless::server(app)
            .run_system_once(move |mut commands: Commands| {
                let at = DVec3::new(64.5, 69.0, 91.5);
                drop_item(&mut commands, stack.clone(), at, DVec3::ZERO);
            })
            .unwrap();
        run_more(app, "wait 5");
    };
    let item = ore(&app);
    open(&mut app);
    let mut bar = hotbar(&mut app);
    assert_eq!((bar.0[0], bar.0[8]), (Some(item), None));
    let quick = hotbar_slot_at(&mut app, 0);
    let slot = slot_at(&mut app, 0, 0);
    run_more(&mut app, &drag("MouseLeft", quick, slot));
    assert_eq!(carried(&mut app, item), 0);

    collect(&mut app, ItemStack::new(item, 5));
    assert!(is_open(&mut app));
    assert_eq!(carried(&mut app, item), 5);
    assert_eq!(hotbar(&mut app), bar, "in the slot it had, and no other");
    collect(&mut app, ItemStack::new(glass, 2));
    let free = bar.0.iter().position(Option::is_none).unwrap();
    bar.0[free] = Some(glass);
    assert_eq!(hotbar(&mut app), bar);

    // Half of the five, then everything back out onto the shortcut.
    run_more(&mut app, &drag("MouseRight", quick, slot));
    assert_eq!(input(&app), Some(ItemStack::new(item, 33)));
    assert_eq!(carried(&mut app, item), 2);
    run_more(&mut app, &drag("MouseLeft", slot, quick));
    assert_eq!((input(&app), carried(&mut app, item)), (None, 35));
    assert_eq!(hotbar(&mut app), bar);
}

/// Moving fuel within a forge never needs room in the pack. A drag onto
/// the wrong group must not spill over into another group that takes it.
#[test]
fn drag_output_directly_to_fuel() {
    use super::inventory_screen::drag;
    use defaria_core::player::Player;
    let mut app = game();
    run_more(&mut app, "fill 64 70 89 64 70 89 forge\nwait 3");
    let world = crate::headless::server(&mut app);
    *world
        .query_filtered::<&mut Inventory, With<Player>>()
        .single_mut(world)
        .unwrap() = Inventory::new().with_max_weight(0.0);
    open(&mut app);
    let content = app.world().resource::<Content>();
    let machine = content
        .machine(content.default_state("fixture:forge").unwrap())
        .unwrap();
    let [input, fuel, output] =
        ["input", "fuel", "output"].map(|name| machine.slot_group(name).unwrap());
    // The output appears after the press but before the first movement.
    // It must stay put until the next drag.
    let out = slot_at(&mut app, output, 0);
    let burn = slot_at(&mut app, fuel, 0);
    run_more(
        &mut app,
        &drag("MouseLeft", out, burn).replace(
            "press MouseLeft",
            "press MouseLeft\nwait 1\nput 64 70 89 output 5 log\nwait 4",
        ),
    );
    let content = app.world().resource::<Content>();
    // Stale source, stale screen, and out-of-range indices.
    use defaria_client::net::ToServer;
    use defaria_core::net::{ClientMessage, Transfer};
    let log = content.default_item("fixture:log").unwrap();
    for (pos, group, index, item, to) in [
        (FURNACE, output, 0, stone(&app), fuel),
        (FURNACE + IVec3::Y, output, 0, log, fuel),
        (FURNACE, output, 99, log, fuel),
        (FURNACE, 99, 0, log, fuel),
        (FURNACE, output, 0, log, 99),
    ] {
        app.world_mut()
            .write_message(ToServer(ClientMessage::Transfer(Transfer::WithinMachine {
                pos,
                group,
                index,
                stack: ItemStack::one(item),
                to,
            })));
    }
    run_more(&mut app, "wait 3");
    let into = slot_at(&mut app, input, 0);
    for (button, from, to, expected) in [
        ("MouseLeft", out, into, [0, 0, 5]),
        ("MouseRight", out, burn, [0, 3, 2]),
        ("MouseLeft", burn, out, [0, 3, 2]),
        ("MouseLeft", out, burn, [0, 5, 0]),
    ] {
        run_more(&mut app, &drag(button, from, to));
        let world = crate::headless::server_world(&app);
        let entity = world.resource::<BlockEntities>().get(FURNACE).unwrap();
        let slots = world.get::<Slots>(entity).unwrap();
        assert_eq!([input, fuel, output].map(|g| slots.0[g].total()), expected);
    }
    // With space in the pack, a click must also leave newly arrived
    // output alone if the slot was empty on press.
    let world = crate::headless::server(&mut app);
    world
        .query_filtered::<&mut Inventory, With<Player>>()
        .single_mut(world)
        .unwrap()
        .max_weight = None;
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 2\npress MouseLeft\nwait 1\nput 64 70 89 output 3 log\nwait 4\nrelease MouseLeft\nwait 3",
            out.x, out.y
        ),
    );
    let world = crate::headless::server_world(&app);
    let entity = world.resource::<BlockEntities>().get(FURNACE).unwrap();
    let slots = world.get::<Slots>(entity).unwrap();
    assert_eq!(slots.0[output].total(), 3);
}

/// Reordering the grid changes which slot a button displays. A click or
/// drag already in progress must still take from the slot we pressed.
#[test]
fn moving_a_machine_slot_keeps_the_pressed_index() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 64 70 89 64 70 89 crate\nwait 3\nput 64 70 89 items 5 log\nput 64 70 89 items 2 glass\nwait 2",
    );
    open(&mut app);
    let content = app.world().resource::<Content>();
    let log = content.default_item("fixture:log").unwrap();
    let glass = content.default_item("fixture:glass").unwrap();
    let before = carried(&mut app, log);
    for drag in [false, true] {
        let from = slot_at(&mut app, 0, 0);
        run_more(
            &mut app,
            &format!(
                "cursor {} {}\nwait 2\npress MouseLeft\nwait 2",
                from.x, from.y
            ),
        );

        // Exchange the two displayed positions, leaving storage untouched.
        let world = app.world_mut();
        for mut slot in world.query::<&mut MachineSlot>().iter_mut(world) {
            if slot.index < 2 {
                slot.index = 1 - slot.index;
            }
        }
        if drag {
            let ore = ore(&app);
            let to = entry_at(&mut app, ore);
            let middle = (from + to) * 0.5;
            run_more(
                &mut app,
                &format!(
                    "cursor {} {}\nwait 1\ncursor {} {}\nwait 2",
                    middle.x, middle.y, to.x, to.y
                ),
            );
        }
        run_more(&mut app, "release MouseLeft\nwait 4");
        let taken = if drag { 5 } else { 1 };
        assert_eq!(carried(&mut app, log), before + taken);
        let world = crate::headless::server_world(&app);
        let entity = world.resource::<BlockEntities>().get(FURNACE).unwrap();
        let slots = world.get::<Slots>(entity).unwrap();
        assert_eq!(slots.0[0].slots[1], Some(ItemStack::new(glass, 2)));
        assert_eq!(slots.total(), u64::from(7 - taken));
    }
}

/// Reopening even the same machine retires the old screen. A held
/// button must not withdraw from the new one, even with an exact match.
#[test]
fn replacing_the_screen_cancels_a_machine_drag() {
    use defaria_client::{inventory_screen::gesture::DragIcon, net::FromServer};
    use defaria_core::net::ServerMessage;

    let dragging = |world: &mut World| {
        *world
            .query_filtered::<&Visibility, With<DragIcon>>()
            .single(world)
            .unwrap()
            != Visibility::Hidden
    };

    for started in [false, true] {
        let mut app = game();
        run_more(
            &mut app,
            "fill 64 70 89 64 70 89 crate\nwait 3\nput 64 70 89 items 5 log\nwait 2",
        );
        open(&mut app);
        let from = slot_at(&mut app, 0, 0);
        let ore = ore(&app);
        let to = entry_at(&mut app, ore);
        let log = app
            .world()
            .resource::<Content>()
            .default_item("fixture:log")
            .unwrap();
        let before = carried(&mut app, log);
        run_more(
            &mut app,
            &format!(
                "cursor {} {}\nwait 2\npress MouseLeft\nwait 2",
                from.x, from.y
            ),
        );
        if started {
            let middle = (from + to) * 0.5;
            run_more(
                &mut app,
                &format!("cursor {} {}\nwait 2", middle.x, middle.y),
            );
        }
        let world = app.world_mut();
        assert_eq!(dragging(world), started);
        let (old, screen) = world
            .query::<(Entity, &MachineScreen)>()
            .single(world)
            .unwrap();
        world.write_message(FromServer(ServerMessage::OpenScreen {
            pos: screen.pos,
            state: screen.state,
            side: None,
        }));
        app.update();
        assert!(is_open(&mut app) && app.world().get_entity(old).is_err());
        assert!(!dragging(app.world_mut()));
        run_more(&mut app, "wait 4");
        assert_eq!(entry_at(&mut app, ore), to);
        run_more(
            &mut app,
            &format!(
                "cursor {} {}\nwait 2\nrelease MouseLeft\nwait 4",
                to.x, to.y
            ),
        );
        assert_eq!(carried(&mut app, log), before, "drag started: {started}");
    }
}

/// The same transfer routes in both modes. Keep input and fuel separate
/// so that starting a recipe can't consume any of the stacks we count.
#[test]
fn machine_drags_conserve_stacks_in_both_modes() {
    use super::inventory_screen::{drag, hotbar, hotbar_slot_at};
    use defaria_core::{game_mode::GameMode, player::Player};
    let mut app = game();
    let bar = hotbar(&mut app);
    let sand = bar.0[3].unwrap();
    let logs = bar.0[5].unwrap();
    let plain = bar.0[0].unwrap();
    let server = crate::headless::server(&mut app);
    let content = server.resource::<Content>().clone();
    let mut players = server.query_filtered::<&mut Inventory, With<Player>>();
    let mut pack = players.single_mut(server).unwrap();
    *pack = Inventory::new();
    for item in [sand, logs, plain] {
        pack.add(&content, ItemStack::new(item, 9));
    }
    // Put the feet above the floor before switching off flight.
    run_more(
        &mut app,
        "camera 64.5 70.95 92.5 0 0\nwait 2\nfill 60 68 84 68 68 94 stone\nwait 3",
    );
    for mode in [GameMode::Creative, GameMode::Survival] {
        if mode == GameMode::Survival {
            run_more(&mut app, "hold KeyC 1\nwait 28");
        }
        let world = app.world_mut();
        assert_eq!(
            *world
                .query_filtered::<&GameMode, With<LocalPlayer>>()
                .single(world)
                .unwrap(),
            mode
        );
        for (block, name, shortcut, item) in [
            ("forge", "input", 3, sand),
            ("forge", "fuel", 5, logs),
            ("crate", "items", 5, logs),
        ] {
            run_more(&mut app, &format!("fill 64 70 89 64 70 89 {block}\nwait 3"));
            open(&mut app);
            let content = app.world().resource::<Content>();
            let group = content
                .machine(content.default_state(&format!("fixture:{block}")).unwrap())
                .unwrap()
                .slot_group(name)
                .unwrap();
            let slot = slot_at(&mut app, group, 0);
            let quick = hotbar_slot_at(&mut app, shortcut);
            let check = |app: &mut App, held: u32| {
                let world = crate::headless::server_world(app);
                let entity = world.resource::<BlockEntities>().get(FURNACE).unwrap();
                let slots = world.get::<Slots>(entity).unwrap();
                let here = slots.0[group].slots[0].clone();
                assert_eq!(
                    here,
                    (held > 0).then(|| ItemStack::new(item, held)),
                    "{mode:?} {block} {name}"
                );
                assert_eq!(slots.total(), u64::from(held));
                assert_eq!(carried(app, item), 9 - held);
                assert_eq!(hotbar(app).0[shortcut], Some(item));
            };
            for from_bar in [true, false] {
                for (button, moved) in [("MouseRight", 5), ("MouseLeft", 9)] {
                    let from = if from_bar {
                        quick
                    } else {
                        entry_at(&mut app, item)
                    };
                    run_more(&mut app, &drag(button, from, slot));
                    check(&mut app, moved);
                    // With no matching items left even creative can't create more.
                    if moved == 9 {
                        run_more(&mut app, &drag("MouseLeft", quick, slot));
                        check(&mut app, 9);
                    }
                    let pack = entry_at(&mut app, plain);
                    run_more(&mut app, &drag("MouseRight", slot, pack));
                    check(&mut app, moved / 2);
                    run_more(&mut app, &drag("MouseLeft", slot, quick));
                    check(&mut app, 0);
                }
            }
            if block == "forge" {
                // Plain stone is neither smeltable nor fuel. Outputs are take-only.
                let output = slot_at(&mut app, 2, 0);
                for from in [hotbar_slot_at(&mut app, 0), entry_at(&mut app, plain)] {
                    for target in [slot, output] {
                        run_more(&mut app, &drag("MouseLeft", from, target));
                        check(&mut app, 0);
                        assert_eq!(carried(&mut app, plain), 9);
                        assert_eq!(hotbar(&mut app).0[0], Some(plain));
                    }
                }
            }
            run_more(&mut app, "hold KeyE 1\nwait 3");
        }
    }
}

#[test]
fn a_full_slot_leaves_the_rest_in_the_pack() {
    use super::inventory_screen::{drag, hotbar, hotbar_slot_at};
    let mut app = game();
    let ore = ore(&app);
    let start = carried(&mut app, ore);
    let content = app.world().resource::<Content>();
    let group = defaria_core::machine::SlotGroup {
        size: defaria_core::machine::SLOT_SIZE,
        ..default()
    };
    let size = group.slot_size(content, &ItemStack::one(ore));
    run_more(
        &mut app,
        &format!(
            "hotbar 1 stone[ore=fixture:iron]\nput 64 70 89 input {} stone[ore=fixture:iron]\nput 64 70 89 output 5 glass\nwait 3",
            size - 1
        ),
    );
    open(&mut app);
    let slot = slot_at(&mut app, 0, 0);
    let from = hotbar_slot_at(&mut app, 0);
    let pack = entry_at(&mut app, ore);
    for source in [from, pack, from] {
        run_more(&mut app, &drag("MouseLeft", source, slot));
        assert_eq!(carried(&mut app, ore), start - 1);
        assert_eq!(input(&app), Some(ItemStack::new(ore, size)));
        assert_eq!(hotbar(&mut app).0[0], Some(ore));
    }
    let output = slot_at(&mut app, 1, 0);
    let glass = app
        .world()
        .resource::<Content>()
        .default_item("fixture:glass")
        .unwrap();
    run_more(&mut app, &drag("MouseRight", output, pack));
    assert_eq!(carried(&mut app, glass), 3);
    run_more(&mut app, &drag("MouseLeft", output, from));
    assert_eq!(hotbar(&mut app).0[0], Some(glass));
    assert_eq!(carried(&mut app, glass), 5);
    let server = crate::headless::server_world(&app);
    let machine = server.resource::<BlockEntities>().get(FURNACE).unwrap();
    let slots = server.get::<Slots>(machine).unwrap();
    assert!(slots.group("output").unwrap().slots[0].is_none());
}

/// An equal replacement still needs to reach the screen. Only a new
/// gesture may take the second copy.
#[test]
fn a_machine_click_cannot_take_another_copy() {
    use defaria_core::testing::crate_of;

    let mut app = game();
    run_more(&mut app, "fill 64 70 89 64 70 89 crate\nwait 3");
    let content = app.world().resource::<Content>();
    let packed = crate_of(content, &[ItemStack::one(stone(&app))]);
    let item = packed.item;
    let before = carried(&mut app, item);
    let replace = |app: &mut App, copy| {
        let mut stack = packed.clone();
        stack.data.copy = Some(copy);
        let server = crate::headless::server(app);
        let machine = server.resource::<BlockEntities>().get(FURNACE).unwrap();
        server.get_mut::<Slots>(machine).unwrap().0[0].slots[0] = Some(stack);
    };
    let shown = |app: &mut App| {
        let world = app.world_mut();
        let screen = world.query::<&MachineScreen>().single(world).unwrap();
        world.get::<Slots>(screen.machine).unwrap().0[0].slots[0]
            .as_ref()
            .unwrap()
            .data
            .copy
    };
    replace(&mut app, 101);
    open(&mut app);
    assert_eq!(shown(&mut app), Some(101));
    let at = slot_at(&mut app, 0, 0);
    run_more(
        &mut app,
        &format!("cursor {} {}\nwait 2\npress MouseLeft\nwait 2", at.x, at.y),
    );
    replace(&mut app, 102);
    run_more(&mut app, "wait 4");
    assert_eq!(shown(&mut app), Some(102));
    run_more(&mut app, "release MouseLeft\nwait 4");
    assert_eq!(carried(&mut app, item), before);
    assert_eq!(shown(&mut app), Some(102));
    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(carried(&mut app, item), before + 1);
}

#[test]
fn refused_and_stale_withdrawals_keep_the_shortcut() {
    use super::inventory_screen::{drag, hotbar, hotbar_slot_at};
    use defaria_client::net::ToServer;
    use defaria_core::{
        net::{Bind, ClientMessage, Transfer},
        player::Player,
    };
    let mut app = game();
    run_more(&mut app, "put 64 70 89 output 5 glass\nwait 3");
    open(&mut app);
    let before = hotbar(&mut app);
    let output = slot_at(&mut app, 1, 0);
    let shortcut = hotbar_slot_at(&mut app, 0);
    let glass = app
        .world()
        .resource::<Content>()
        .default_item("fixture:glass")
        .unwrap();
    // The client saw ore, but the machine now has glass there.
    let stack = ItemStack::one(ore(&app));
    app.world_mut()
        .write_message(ToServer(ClientMessage::Transfer(Transfer::OutOfMachine {
            group: 1,
            index: 0,
            stack,
            bind: Some(Bind {
                slot: 0,
                saw: before.0[0],
            }),
        })));
    run_more(&mut app, "wait 3");
    assert_eq!(hotbar(&mut app), before);
    assert_eq!(carried(&mut app, glass), 0);
    let server = crate::headless::server(&mut app);
    server
        .query_filtered::<&mut Inventory, With<Player>>()
        .single_mut(server)
        .unwrap()
        .max_weight = Some(0.0);
    run_more(&mut app, &drag("MouseLeft", output, shortcut));
    assert_eq!(hotbar(&mut app), before);
    assert_eq!(carried(&mut app, glass), 0);
    let server = crate::headless::server_world(&app);
    let machine = server.resource::<BlockEntities>().get(FURNACE).unwrap();
    let slots = server.get::<Slots>(machine).unwrap();
    assert_eq!(
        slots.group("output").unwrap().slots[0],
        Some(ItemStack::new(glass, 5))
    );
}

#[test]
fn a_hotbar_transfer_uses_the_held_stack_with_its_data() {
    use super::inventory_screen::{drag, hotbar, hotbar_slot_at};
    let mut app = game();
    run_more(
        &mut app,
        "fill 64 70 89 64 70 89 crate\ngive bucket 2\ngive bucket 3 water 0.5\nhotbar 1 bucket\nwait 3",
    );
    open(&mut app);
    let bucket = hotbar(&mut app).0[0].unwrap();
    let quick = hotbar_slot_at(&mut app, 0);
    let to = slot_at(&mut app, 0, 0);
    run_more(&mut app, &drag("MouseLeft", quick, to));
    assert_eq!(carried(&mut app, bucket), 2);
    let server = crate::headless::server_world(&app);
    let machine = server.resource::<BlockEntities>().get(FURNACE).unwrap();
    let slots = server.get::<Slots>(machine).unwrap();
    let mut expected = ItemStack::new(bucket, 3);
    expected.data = defaria_core::inventory::model::ItemData::holding("fixture:water", 500);
    assert_eq!(slots.0[0].slots[0], Some(expected));
}

#[test]
fn a_second_button_cannot_redirect_a_drag() {
    use super::inventory_screen::{hotbar, hotbar_slot_at};
    let mut app = game();
    run_more(&mut app, "fill 64 70 89 64 70 89 crate\nwait 3");
    open(&mut app);
    let bar = hotbar(&mut app);
    let sand = bar.0[3].unwrap();
    let log = bar.0[5].unwrap();
    let from = entry_at(&mut app, sand);
    let over = hotbar_slot_at(&mut app, 5);
    let to = slot_at(&mut app, 0, 0);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 2\npress MouseLeft\nwait 1\ncursor {} {}\nwait 2\npress MouseRight\nwait 1\ncursor {} {}\nwait 2\npress MouseMiddle\nwait 1\nrelease MouseLeft\nwait 1\nrelease MouseRight\nrelease MouseMiddle\nwait 3",
            from.x, from.y, over.x, over.y, to.x, to.y
        ),
    );
    assert_eq!(carried(&mut app, log), 32);
    assert_eq!(carried(&mut app, sand), 0);
    let server = crate::headless::server_world(&app);
    let machine = server.resource::<BlockEntities>().get(FURNACE).unwrap();
    assert_eq!(
        server.get::<Slots>(machine).unwrap().0[0].slots[0],
        Some(ItemStack::new(sand, 32))
    );
}

/// Network batching must not let a withdrawal undo a later shortcut edit.
#[test]
fn withdrawals_and_shortcut_edits_follow_inbox_order() {
    use defaria_client::net::ToServer;
    use defaria_core::{
        hotbar::{HOTBAR_SLOTS, Hotbar, SlotEdit},
        net::{Bind, ClientMessage, Transfer},
        player::Player,
    };
    let mut app = game();
    run_more(&mut app, "put 64 70 89 output 2 glass\nwait 3");
    open(&mut app);
    let glass = app
        .world()
        .resource::<Content>()
        .default_item("fixture:glass")
        .unwrap();
    for (change, expected) in [(1, None), (2, Some(glass))] {
        let mut slots = [None; HOTBAR_SLOTS];
        // Clears what the client saw there: the glass, when that came first.
        slots[0] = Some(SlotEdit {
            saw: Some(glass),
            item: None,
            copy: None,
        });
        let mut messages = [
            ClientMessage::Transfer(Transfer::OutOfMachine {
                group: 1,
                index: 0,
                stack: ItemStack::one(glass),
                bind: Some(Bind { slot: 0, saw: None }),
            }),
            ClientMessage::Hand {
                slots,
                active: None,
                change,
            },
        ];
        if change == 2 {
            messages.reverse();
        }
        for message in messages {
            app.world_mut().write_message(ToServer(message));
        }
        run_more(&mut app, "wait 3");
        let server = crate::headless::server(&mut app);
        let (bar, pack) = server
            .query_filtered::<(&Hotbar, &Inventory), With<Player>>()
            .single(server)
            .unwrap();
        assert_eq!(bar.0[0], expected);
        assert_eq!(pack.count(glass), change);
    }
}

#[test]
fn dragging_a_charging_pack_binds_the_copy_with_its_latest_charge() {
    use defaria_client::net::ToServer;
    use defaria_core::{
        hotbar::Hotbar,
        net::{Bind, ClientMessage, Transfer},
        player::Player,
        portable::{Cell, charge},
    };
    let mut app = game();
    run_more(
        &mut app,
        "fill 64 70 89 64 70 89 cell_charger\nwait 3\nput 64 70 89 charging 1 flight_pack\nwait 3",
    );
    open(&mut app);
    let content = app.world().resource::<Content>().clone();
    let server = crate::headless::server(&mut app);
    let machine = server.resource::<BlockEntities>().get(FURNACE).unwrap();
    let mut slots = server.get_mut::<Slots>(machine).unwrap();
    let pack = slots.0[0].slots[0].as_mut().unwrap();
    let seen = pack.clone();
    assert_eq!(charge(&content, pack, 17), 17);
    app.world_mut()
        .write_message(ToServer(ClientMessage::Transfer(Transfer::OutOfMachine {
            group: 0,
            index: 0,
            stack: seen,
            bind: Some(Bind { slot: 4, saw: None }),
        })));
    run_more(&mut app, "wait 3");
    let server = crate::headless::server(&mut app);
    assert!(server.get::<Slots>(machine).unwrap().0[0].slots[0].is_none());
    let mut players = server.query_filtered::<(&Hotbar, &Inventory), With<Player>>();
    let (bar, inventory) = players.single(server).unwrap();
    let taken = inventory.copy(bar.copy(4).unwrap()).unwrap();
    assert_eq!(Cell::read(&content, taken).unwrap().charge, 17);
}

/// A tool taken out of a machine onto the hotbar has a slot of its own: one
/// like it that another slot names keeps its.
#[test]
fn a_tool_dragged_out_leaves_the_slot_of_another_like_it() {
    use defaria_client::net::ToServer;
    use defaria_core::{
        hotbar::Hotbar,
        net::{Bind, ClientMessage, Transfer},
        player::Player,
    };
    let mut app = game();
    run_more(
        &mut app,
        "give pickaxe 1\nhotbar 1 pickaxe\nput 64 70 89 output 1 pickaxe\nwait 3",
    );
    open(&mut app);
    let bar = |app: &mut App| {
        let server = crate::headless::server(app);
        let mut players = server.query_filtered::<&Hotbar, With<Player>>();
        players.single(server).unwrap().clone()
    };
    let before = bar(&mut app);
    assert!(before.copy(0).is_some());
    let pickaxe = before.0[0].unwrap();
    app.world_mut()
        .write_message(ToServer(ClientMessage::Transfer(Transfer::OutOfMachine {
            group: 1,
            index: 0,
            stack: ItemStack::one(pickaxe),
            bind: Some(Bind { slot: 4, saw: None }),
        })));
    run_more(&mut app, "wait 3");
    let after = bar(&mut app);
    assert_eq!((after.0[0], after.copy(0)), (Some(pickaxe), before.copy(0)));
    assert_eq!(after.0[4], Some(pickaxe));
    assert!(
        after
            .copy(4)
            .is_some_and(|copy| Some(copy) != before.copy(0))
    );
}

#[test]
fn a_fuel_fired_machine_shows_time_and_asks_for_fuel() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 64 70 89 64 70 89 forge\nwait 3\nput 64 70 89 input 1 stone[ore=fixture:iron]\nwait 12",
    );
    open(&mut app);
    let world = app.world_mut();
    assert_eq!(world.query::<&EnergyBar>().iter(world).count(), 0);
    assert_eq!(world.query::<&EnergyText>().iter(world).count(), 0);
    assert_eq!(
        world
            .query_filtered::<&Text, With<StatusText>>()
            .single(world)
            .unwrap()
            .0,
        "Needs fuel"
    );
    run_more(&mut app, "put 64 70 89 fuel 1 log\nwait 20");
    let world = app.world_mut();
    let tip = world
        .query_filtered::<&Tooltip, With<BurnBar>>()
        .single(world)
        .unwrap();
    assert_eq!(tip.0, "Burning\n15 s left");
    assert_eq!(
        world
            .query_filtered::<&Text, With<BurnText>>()
            .single(world)
            .unwrap()
            .0,
        "15 s\nleft"
    );
}

#[test]
fn a_crate_explains_weight_and_count_limits_as_it_fills() {
    let mut app = game();
    run_more(
        &mut app,
        "fill 64 70 89 64 70 89 crate\nwait 4\nput 64 70 89 items 49 stone\nwait 3",
    );
    open(&mut app);
    let tip = |app: &mut App, index: usize| {
        let world = app.world_mut();
        world
            .query::<(&MachineSlot, &Tooltip)>()
            .iter(world)
            .find(|(at, _)| at.index == index)
            .unwrap()
            .1
            .0
            .clone()
    };
    assert!(tip(&mut app, 0).contains("Limit at 50 · weight limit 100"));
    run_more(
        &mut app,
        "put 64 70 89 items 1 stone\nput 64 70 89 items 100 log\nwait 5",
    );
    assert!(tip(&mut app, 0).contains("Full at 50 · weight limit 100"));
    assert!(tip(&mut app, 1).ends_with("Full at 100"));
}

/// Items arriving between pressing on one of the player's entries and
/// letting go move the entries along: nothing goes in the machine, rather
/// than the wrong kind.
#[test]
fn a_click_on_an_entry_that_changed_kind_puts_nothing_in() {
    let mut app = game();
    run_more(&mut app, "fill 64 70 89 64 70 89 crate\nwait 3");
    open(&mut app);
    let content = app.world().resource::<Content>();
    let soil = content.item("fixture:soil").unwrap();
    let sand = soil.state(&[("soil", "fixture:sand")]).unwrap();
    let gravel = soil.state(&[("soil", "fixture:gravel")]).unwrap();
    let at = entry_at(&mut app, sand);
    run_more(
        &mut app,
        &format!(
            "cursor {} {}\nwait 1\npress MouseLeft\nwait 1\ngive soil[soil=fixture:gravel] 5\nwait 3",
            at.x, at.y
        ),
    );
    assert_eq!(entry_at(&mut app, gravel), at, "not where the sand was");
    run_more(&mut app, "release MouseLeft\nwait 3");
    let machine = crate::headless::server_world(&app)
        .resource::<BlockEntities>()
        .get(FURNACE)
        .unwrap();
    let slots = crate::headless::server_world(&app)
        .get::<Slots>(machine)
        .unwrap();
    assert!(slots.0[0].slots.iter().all(Option::is_none), "{slots:?}");
}

/// The server gives a slot to a new kind just as the player drags a
/// machine's output there: the output gets the slot, and the new kind the
/// first free one. What the player saw in the slot just goes.
#[test]
fn a_new_kind_moves_over_for_an_output_dragged_to_its_slot() {
    use super::inventory_screen::{hotbar, hotbar_slot_at};
    use defaria_core::{hotbar::Hotbar, player::Player};
    let mut app = game();
    run_more(
        &mut app,
        "put 64 70 89 output 5 glass\nhotbar 3 none\nhotbar 8 none\nwait 3",
    );
    open(&mut app);
    let content = app.world().resource::<Content>();
    let glass = content.default_item("fixture:glass").unwrap();
    let axe = content.default_item("fixture:axe").unwrap();
    let from = slot_at(&mut app, 1, 0);
    let mut expected = hotbar(&mut app);
    // A slot free on both sides at first, then one that holds the axe on
    // both.
    for (slot, crossed) in [(2, true), (7, false)] {
        let to = hotbar_slot_at(&mut app, slot);
        run_more(
            &mut app,
            &format!(
                "cursor {} {}\nwait 1\npress MouseRight\nwait 1\ncursor {} {}\nwait 1\ncursor {} {}\nwait 1",
                from.x,
                from.y,
                (from.x + to.x) / 2.0,
                (from.y + to.y) / 2.0,
                to.x,
                to.y
            ),
        );
        if crossed {
            let server = crate::headless::server(&mut app);
            let mut bars = server.query_filtered::<&mut Hotbar, With<Player>>();
            bars.single_mut(server).unwrap().0[slot] = Some(axe);
        }
        run_more(&mut app, "release MouseRight\nwait 3");
        expected.assign(slot, Some(glass));
        if crossed {
            expected.assign(7, Some(axe));
        }
        assert_eq!(hotbar(&mut app), expected);
    }
}

/// Where each of the machine's parts is, and the list of what it makes.
fn layout(app: &mut App) -> Vec<Rect> {
    let world = app.world_mut();
    let mut parts = world.query_filtered::<&Children, With<MachineParts>>();
    let mut shown = parts.single(world).unwrap().to_vec();
    let mut list = world.query_filtered::<Entity, With<MakesList>>();
    shown.push(list.single(world).unwrap());
    shown.into_iter().map(|part| rect(world, part)).collect()
}

fn rect(world: &World, entity: Entity) -> Rect {
    let at = world.get::<UiGlobalTransform>(entity).unwrap().translation;
    Rect::from_center_size(at, world.get::<ComputedNode>(entity).unwrap().size)
}

/// What the machine in front of the camera has made, and is making.
fn output(app: &App) -> (u32, Option<String>) {
    let world = crate::headless::server_world(app);
    let entity = world.resource::<BlockEntities>().get(FURNACE).unwrap();
    let slots = world.get::<Slots>(entity).unwrap();
    let made = slots.group("output").unwrap().slots[0].as_ref();
    let progress = world.get::<RecipeProgress>(entity).unwrap();
    (made.map_or(0, |stack| stack.count), progress.recipe.clone())
}

/// What the machine says of itself fits the room it has.
fn assert_words_fit(app: &mut App) {
    let world = app.world_mut();
    let mut words = world
        .query_filtered::<(&Text, &ComputedNode, &ChildOf), Or<(With<StatusText>, With<BurnText>)>>(
        );
    for (text, node, parent) in words.iter(world) {
        let room = world.get::<ComputedNode>(parent.parent()).unwrap().size;
        let size = node.size;
        assert!(size.y <= room.y + 1.0, "{:?}: {size} in {room}", text.0);
    }
}

/// Nothing the machine says of itself moves anything on its screen: from no
/// fuel, through its fire going out halfway and being lit again, to the
/// last of what it makes.
#[test]
fn the_list_keeps_its_height_through_a_smelt() {
    let mut app = game();
    run_more(&mut app, "fill 64 70 89 64 70 89 forge\nwait 3");
    open(&mut app);
    let before = layout(&mut app);
    let mut said = std::collections::BTreeSet::new();
    let mut last = Vec::new();
    for (step, samples) in [
        ("wait 1", 5),
        ("put 64 70 89 input 3 stone[ore=fixture:iron]\nwait 1", 5),
        ("put 64 70 89 fuel 1 log\nwait 1", 200),
        ("put 64 70 89 fuel 2 log\nwait 1", 200),
    ] {
        // One log isn't enough for them all: the fire went out halfway.
        if step.contains("fuel 2") {
            assert_eq!(last, ["Needs fuel", "Out"]);
            assert!(output(&app).0 < 3);
        }
        run_more(&mut app, step);
        for _ in 0..samples {
            run_more(&mut app, "wait 6");
            let world = app.world_mut();
            let mut status = world.query_filtered::<&Text, With<StatusText>>();
            let mut burning = world.query_filtered::<&Text, With<BurnText>>();
            last = vec![
                status.single(world).unwrap().0.clone(),
                burning.single(world).unwrap().0.clone(),
            ];
            assert_eq!(layout(&mut app), before, "saying {last:?}");
            assert_words_fit(&mut app);
            said.extend(last.clone());
        }
    }
    // It went through all of it.
    assert!(said.iter().any(|text| text.contains(" of ")), "{said:?}");
    for words in ["Idle", "1 s\nleft"] {
        assert!(said.contains(words), "{words} isn't in {said:?}");
    }
    assert_eq!(output(&app).0, 3);
}

/// The list scrolls to what the machine's making as it starts on it, and
/// as the screen opens on one that's at work, and then leaves the player to
/// scroll, through the next of the same.
#[test]
fn the_list_scrolls_to_what_is_being_made() {
    let mut app = game();
    // Room for one or so of its rows, from when it's spawned.
    app.world_mut()
        .add_observer(|list: On<Add<MakesList>>, mut nodes: Query<&mut Node>| {
            nodes.get_mut(list.entity).unwrap().max_height = px(60);
        });
    run_more(&mut app, "fill 64 70 89 64 70 89 forge\nwait 3");
    open(&mut app);
    // The list, and its row of `recipe`, or else its last.
    let find = |app: &mut App, recipe: Option<&String>| -> (String, Rect, Rect) {
        let world = app.world_mut();
        let mut lists = world.query_filtered::<(Entity, &Children), With<MakesList>>();
        let (list, rows) = lists.single(world).unwrap();
        let is_it = |row: &Entity| {
            let row = world.get::<MakesRow>(*row).unwrap();
            recipe.is_none_or(|recipe| row.recipes().any(|id| id == recipe))
        };
        let row = rows.iter().rev().find(is_it).unwrap();
        let recipe = world.get::<MakesRow>(row).unwrap().ways[0][0].clone();
        (recipe, rect(world, list), rect(world, row))
    };
    let shows = |(_, list, row): &(String, Rect, Rect)| {
        row.min.y >= list.min.y - 1.0 && row.max.y <= list.max.y + 1.0
    };
    let last = find(&mut app, None);
    assert!(!shows(&last), "it's below what shows at first");
    let recipe = last.0;
    let content = app.world().resource::<Content>().clone();
    let (item, count) = (content.recipe(&recipe).unwrap().inputs.iter())
        .find_map(|input| match input {
            defaria_core::content::RecipeInput::Item { items, count, .. } => {
                Some((items[0], *count))
            }
            _ => None,
        })
        .unwrap();
    let item = content.saved_item_name(item).unwrap();
    let two = count * 2;
    run_more(
        &mut app,
        &format!("put 64 70 89 fuel 9 log\nput 64 70 89 input {two} {item}\nwait 10"),
    );
    let now = find(&mut app, Some(&recipe));
    assert!(shows(&now), "{now:?}");
    let at = now.1.center();
    run_more(
        &mut app,
        &format!("cursor {} {}\nscroll 30\nwait 10", at.x, at.y),
    );
    assert!(!shows(&find(&mut app, Some(&recipe))), "scrolled away");
    // Nor does something arriving that there's enough for now move it, or
    // the rows, not even when the list is filled again.
    let order = |app: &mut App| -> Vec<Vec<Vec<String>>> {
        let world = app.world_mut();
        let mut lists = world.query_filtered::<&Children, With<MakesList>>();
        let rows = lists.single(world).unwrap().iter();
        rows.map(|row| world.get::<MakesRow>(row).unwrap().ways.clone())
            .collect()
    };
    let before = order(&mut app);
    assert!(before.len() > 1);
    run_more(&mut app, &format!("give {item} {two}\nwait 5"));
    let enough = |app: &mut App| {
        let mut rows = app.world_mut().query::<&MakesRow>();
        let row = (rows.iter(app.world())).find(|row| row.recipes().any(|id| *id == recipe));
        row.unwrap().enough
    };
    assert!(enough(&mut app) > 0);
    for refilled in [false, true] {
        if refilled {
            app.world_mut()
                .resource_mut::<KnownByServer>()
                .set_changed();
            run_more(&mut app, "wait 5");
        }
        assert_eq!(order(&mut app), before, "refilled: {refilled}");
        assert!(!shows(&find(&mut app, Some(&recipe))), "still there");
    }
    // The next of the same leaves it there.
    for _ in 0..200 {
        if output(&app).0 > 0 {
            break;
        }
        run_more(&mut app, "wait 6");
    }
    assert!(output(&app).0 > 0, "the first was never done");
    run_more(&mut app, "wait 10");
    assert_eq!(output(&app).1.as_ref(), Some(&recipe), "on the next");
    assert!(
        !shows(&find(&mut app, Some(&recipe))),
        "still scrolled away"
    );
    // Opened again, it's shown.
    run_more(&mut app, "hold KeyE 1\nwait 3");
    assert!(!is_open(&mut app));
    open(&mut app);
    let again = find(&mut app, Some(&recipe));
    assert!(shows(&again), "{again:?}");
}

/// Equal yields share a row that continues with what's in the machine.
/// The larger batch keeps its own row and quantity throughout.
#[test]
fn a_row_goes_on_with_what_is_in_the_machine() {
    let content = test_content(&[
        (
            "blocks/kiln.json5",
            r#"{ name: "Kiln", model: "fixture:cube", textures: { all: "fixture:glass" },
                 machine: { slots: { input: 1, output: 1 }, recipes: "testing" } }"#,
        ),
        (
            "recipes/a.json5",
            r#"{ tags: "testing", inputs: [{ item: "fixture:stone" }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        ),
        (
            "recipes/b.json5",
            r#"{ tags: "testing", inputs: [{ item: "fixture:lamp", count: 2 }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        ),
        (
            "recipes/c.json5",
            r#"{ tags: "testing", inputs: [{ item: "fixture:log" }],
                 outputs: [{ item: "fixture:glass", count: 3 }], time: 1 }"#,
        ),
    ]);
    let lamp = content.default_item("fixture:lamp").unwrap();
    let mut app = test_game(Script::parse("camera 64.5 70.5 92.5 0 0\nwait 2").unwrap());
    app.insert_resource(content);
    settle(&mut app);
    run_more(
        &mut app,
        "fill 60 66 84 68 74 92 air\n\
         fill 64 70 89 64 70 89 test:kiln\n\
         wait 2\n\
         hold MouseLeft 1\n\
         wait 1",
    );
    open(&mut app);
    let row = |app: &mut App| {
        let world = app.world_mut();
        let mut rows = world.query::<(Entity, &MakesRow, &Tooltip, &UiGlobalTransform)>();
        let mut children = world.query::<&Children>();
        let (rows, children) = (rows.query(world), children.query(world));
        let shows = |entity, label: &str| {
            children
                .iter_descendants(entity)
                .any(|child| world.get::<Text>(child).is_some_and(|text| text.0 == label))
        };
        assert_eq!(rows.iter().count(), 2);
        let find = |id: &str| {
            rows.iter()
                .find(|(_, row, ..)| row.recipes().any(|r| r == id))
                .unwrap()
        };
        let (single, row, tip, at) = find("test:a");
        assert_eq!(row.ways.len(), 2);
        assert!(row.recipes().any(|r| r == "test:b"));
        assert!(shows(single, "Glass"));
        let (batch, row, ..) = find("test:c");
        assert_eq!(row.ways.len(), 1);
        assert!(shows(batch, "3 Glass"));
        (tip.0.clone(), at.translation)
    };
    let stone = stone(&app);
    let (lamps, stones) = (carried(&mut app, lamp), carried(&mut app, stone));
    assert!(stones > lamps / 2, "{stones} and {lamps}");
    let (tip, _) = row(&mut app);
    assert!(tip.contains("Stone"), "what there's most of: {tip}");
    // Enough for one, and one that's left in the slot after.
    run_more(&mut app, "put 64 70 89 input 3 lamp\nwait 5");
    let (tip, at) = row(&mut app);
    assert!(tip.contains("Lamp"), "{tip}");
    run_more(&mut app, &click("MouseLeft", at));
    assert_eq!(carried(&mut app, lamp), lamps - 2);
    assert_eq!(carried(&mut app, stone), stones);
}

/// A machine's screen closes as its player is taken out of its reach, or
/// dies, and what they ask of it after is refused, whatever their game says.
#[test]
fn the_screen_closes_out_of_reach() {
    use defaria_client::net::ToServer;
    use defaria_core::net::{ClientMessage, Transfer};

    let mut app = game();
    let ore = ore(&app);
    let put = |app: &mut App| {
        let transfer = Transfer::IntoMachine {
            kind: ItemStack::one(ore),
            count: 1,
            first: None,
        };
        app.world_mut()
            .write_message(ToServer(ClientMessage::Transfer(transfer)));
        run_more(app, "wait 3");
    };
    open(&mut app);
    put(&mut app);
    assert_eq!(input(&app), Some(ItemStack::new(ore, 1)));
    // A step back is fine, a little further than it can be opened from
    // (8 blocks) too.
    run_more(&mut app, "camera 64.5 70.5 99 0 0\nwait 5");
    assert!(is_open(&mut app));
    run_more(&mut app, "camera 64.5 70.5 100.5 0 0\nwait 5");
    assert!(!is_open(&mut app));
    put(&mut app);
    assert_eq!(input(&app), Some(ItemStack::new(ore, 1)));

    run_more(&mut app, "camera 64.5 70.5 92.5 0 0\nwait 5");
    open(&mut app);
    let server = crate::headless::server(&mut app);
    let mut players = server.query_filtered::<Entity, With<defaria_core::player::Player>>();
    let player = players.single(server).unwrap();
    server
        .entity_mut(player)
        .insert(defaria_server::stats::Dead("Fell".into()));
    // Asked before their game knows, which then closes the screen itself.
    app.update();
    put(&mut app);
    assert_eq!(input(&app), Some(ItemStack::new(ore, 1)));
    assert!(!is_open(&mut app));
}
