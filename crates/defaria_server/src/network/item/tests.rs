use std::{sync::OnceLock, time::Duration};

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::NetworkCorePlugin,
    testing::world_app,
};
use defaria_core::{
    content::{ItemState, RecipeInput},
    testing::{test_content, test_mods},
    world::Voxels,
};

/// The fixture, and mod `test` with filtered bins: `wood_bin` takes
/// only items made of wood, `planks_bin` only planks, `metal_out` offers
/// only metal items, `fuel_bin` takes only items tagged `fuel` (`peat`,
/// a block's item, and `charcoal`), and `bad_*` are definitions that must
/// fail.
fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let bin = |filter: &str, role: &str| {
            format!(
                r#"{{ model: "fixture:cube", textures: {{ all: "fixture:crate_side" }},
                     machine: {{
                       ports: [
                         {{ faces: ["up"], network: "fixture:item", role: "{role}", filter: {filter} }},
                         {{ faces: ["down"], network: "fixture:item", role: "output" }},
                       ],
                       slots: {{ items: 2 }},
                     }} }}"#
            )
        };
        // Gives (or takes) on every side: the ends of a line of tubes.
        let ends = |role: &str| {
            format!(
                r#"{{ model: "fixture:cube", textures: {{ all: "fixture:crate_side" }},
                     machine: {{
                       ports: [{{ faces: ["up", "down", "north", "south", "east", "west"],
                                  network: "fixture:item", role: "{role}" }}],
                       slots: {{ items: 9 }},
                     }} }}"#
            )
        };
        let files = [
            (
                "blocks/wood_bin.json5",
                bin(r##"{ materials: "#wood" }"##, "input"),
            ),
            (
                "blocks/planks_bin.json5",
                bin(r#""fixture:planks""#, "input"),
            ),
            (
                "blocks/metal_out.json5",
                bin(r##"{ materials: "#metal" }"##, "output"),
            ),
            ("blocks/fuel_bin.json5", bin(r##""#fuel""##, "input")),
            // Each copy weighs what's in it.
            (
                "items/flask.json5",
                r#"{ texture: "fixture:glass", weight: 1, unique: true,
                     fluid_container: { capacity: 1 } }"#
                    .to_owned(),
            ),
            (
                "blocks/peat.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, tags: ["fuel"] }"#.into(),
            ),
            ("items/charcoal.json5", r#"{ tags: ["fuel"] }"#.into()),
            // Takes planks in front and stone behind.
            (
                "blocks/turner.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                     properties: { facing: ["north", "south", "east", "west"] },
                     machine: {
                       facing: "facing",
                       ports: [
                         { faces: ["front"], network: "fixture:item", role: "input", filter: "fixture:planks" },
                         { faces: ["back"], network: "fixture:item", role: "input", filter: "fixture:stone" },
                       ],
                       slots: { items: 9 },
                     } }"#
                    .into(),
            ),
            ("blocks/chute.json5", ends("output")),
            ("blocks/hold.json5", ends("input")),
            ("blocks/vault.json5", ends("store")),
        ];
        let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (*p, t.as_str())).collect();
        test_content(&files)
    })
}

fn item(id: &str, values: &[(&str, &str)]) -> ItemState {
    content().item(id).unwrap().state(values).unwrap()
}

fn planks() -> ItemState {
    item("fixture:planks", &[])
}

fn group(size: usize, items: &[(ItemState, u32)]) -> SlotGroup {
    let mut group = SlotGroup {
        name: "items".into(),
        slots: vec![None; size],
        size: 64,
        ..default()
    };
    for &(item, count) in items {
        assert!(
            group
                .insert(content(), ItemStack::new(item, count))
                .is_none()
        );
    }
    group
}

fn count(groups: &[SlotGroup], item: ItemState) -> u64 {
    groups
        .iter()
        .flat_map(|g| g.slots.iter().flatten())
        .filter(|s| s.item == item)
        .map(|s| s.count as u64)
        .sum()
}

fn end(group: usize, role: PortRole) -> Endpoint<'static> {
    Endpoint {
        group,
        role,
        orders: None,
        filter: None,
        machine: None,
        at: None,
        room: None,
    }
}

fn filter(block: &str) -> &'static ItemFilter {
    let state = content().default_state(block).unwrap();
    let machine = content().machine(state).unwrap();
    &machine.filters[0]
}

/// One output feeding two inputs sends them items in turn.
#[test]
fn one_source_feeds_two_machines_in_turn() {
    let mut groups = [group(9, &[(planks(), 10)]), group(9, &[]), group(9, &[])];
    let ends = [
        end(0, PortRole::Output),
        end(1, PortRole::Input),
        end(2, PortRole::Input),
    ];
    let mut cursor = Cursor::default();
    for moved in 1..=10 {
        assert_eq!(route(content(), &mut groups, &ends, &mut cursor, 1), 1);
        let (a, b) = (groups[1].total(), groups[2].total());
        assert!(a.abs_diff(b) <= 1, "after {moved}: {a} and {b}");
    }
    assert_eq!((groups[1].total(), groups[2].total()), (5, 5));
    // Nothing left to give.
    assert_eq!(route(content(), &mut groups, &ends, &mut cursor, 5), 0);
}

/// Inputs fill before stores; stores give to inputs but not to each
/// other; nothing goes back into the group it came from.
#[test]
fn inputs_come_before_stores_and_stores_dont_trade() {
    let mut groups = [
        group(9, &[(planks(), 4)]),
        group(1, &[(planks(), 62)]),
        group(9, &[]),
    ];
    let ends = [
        end(0, PortRole::Output),
        end(1, PortRole::Input),
        end(2, PortRole::Store),
    ];
    let mut cursor = Cursor::default();
    assert_eq!(route(content(), &mut groups, &ends, &mut cursor, 4), 4);
    // The input took two (it was full then), the store the rest.
    assert_eq!(
        groups.iter().map(SlotGroup::total).collect::<Vec<_>>(),
        [0, 64, 2]
    );

    let mut groups = [group(9, &[(planks(), 5)]), group(9, &[])];
    let stores = [end(0, PortRole::Store), end(1, PortRole::Store)];
    assert_eq!(route(content(), &mut groups, &stores, &mut cursor, 5), 0);
    // A crate's own input and output, on one network.
    let own = [end(0, PortRole::Output), end(0, PortRole::Input)];
    assert_eq!(route(content(), &mut groups, &own, &mut cursor, 5), 0);
    // A store gives to an input.
    let ends = [end(0, PortRole::Store), end(1, PortRole::Input)];
    assert_eq!(route(content(), &mut groups, &ends, &mut cursor, 5), 5);
    assert_eq!(groups[1].total(), 5);
}

/// A full destination takes nothing more; the items go elsewhere, or
/// stay where they are.
#[test]
fn full_destinations_take_nothing() {
    let stone = item("fixture:stone", &[]);
    let mut groups = [
        group(9, &[(planks(), 100)]),
        group(1, &[(stone, 32)]),
        group(1, &[]),
    ];
    let ends = [
        end(0, PortRole::Output),
        end(1, PortRole::Input),
        end(2, PortRole::Input),
    ];
    let mut cursor = Cursor::default();
    assert_eq!(route(content(), &mut groups, &ends, &mut cursor, 64), 64);
    assert_eq!(groups[2].total(), 64);
    assert_eq!(route(content(), &mut groups, &ends, &mut cursor, 64), 0);
    assert_eq!(count(&groups, planks()), 100);
    assert_eq!(count(&groups, stone), 32);
    assert_eq!(groups[0].total(), 36);
}

/// Inputs with filters take only what passes; outputs with filters offer
/// only what passes.
#[test]
fn filters_pick_what_passes() {
    let content = content();
    let birch = item("fixture:planks", &[("wood", "fixture:birch")]);
    let log = item("fixture:log", &[]);
    let stone = item("fixture:stone", &[]);
    let pick = item("fixture:pickaxe", &[]);
    let wood = filter("test:wood_bin");
    let planks_only = filter("test:planks_bin");
    let metal = filter("test:metal_out");
    for (item, wood_passes, planks_passes, metal_passes) in [
        (planks(), true, true, false),
        (birch, true, true, false),
        (log, true, false, false),
        (stone, false, false, false),
        (pick, true, false, true),
    ] {
        let name = content.saved_item_name(item).unwrap();
        assert_eq!(wood.passes(item), wood_passes, "{name} wood");
        assert_eq!(planks_only.passes(item), planks_passes, "{name} planks");
        assert_eq!(metal.passes(item), metal_passes, "{name} metal");
    }

    // Stone and logs to a planks-only input and a wood input: the logs go
    // to wood, the stone nowhere.
    let mut groups = [
        group(9, &[(stone, 3), (log, 3), (birch, 2)]),
        group(9, &[]),
        group(9, &[]),
    ];
    let ends = [
        end(0, PortRole::Output),
        Endpoint {
            filter: Some(planks_only),
            ..end(1, PortRole::Input)
        },
        Endpoint {
            filter: Some(wood),
            ..end(2, PortRole::Input)
        },
    ];
    let mut cursor = Cursor::default();
    assert_eq!(route(content, &mut groups, &ends, &mut cursor, 64), 5);
    assert_eq!(count(&groups[..1], stone), 3);
    assert_eq!(count(&groups[1..2], log), 0);
    assert_eq!(count(&groups[2..], log), 3);
    assert_eq!(count(&groups[1..], birch), 2);

    // An output that offers only metal: the pickaxe goes, the stone stays.
    let mut groups = [group(9, &[(stone, 3), (pick, 1)]), group(9, &[])];
    let ends = [
        Endpoint {
            filter: Some(metal),
            ..end(0, PortRole::Output)
        },
        end(1, PortRole::Input),
    ];
    assert_eq!(route(content, &mut groups, &ends, &mut cursor, 64), 1);
    assert_eq!(count(&groups[1..], pick), 1);
}

/// A filter naming `#tag` passes items with the tag: a block's item has its
/// block's tags.
#[test]
fn filters_pass_items_by_tag() {
    let fuel = filter("test:fuel_bin");
    assert!(fuel.passes(item("test:peat", &[])));
    assert!(fuel.passes(item("test:charcoal", &[])));
    assert!(!fuel.passes(planks()));
    assert!(!fuel.passes(item("fixture:pickaxe", &[])));
}

/// However items are routed, every item is somewhere, as many as before.
#[test]
fn routing_never_makes_or_loses_items() {
    let content = content();
    let kinds = [
        planks(),
        item("fixture:log", &[]),
        item("fixture:stone", &[]),
        item("fixture:pickaxe", &[]),
    ];
    let mut groups = [
        group(9, &[(kinds[0], 300), (kinds[1], 70), (kinds[3], 1)]),
        group(4, &[(kinds[2], 100)]),
        group(2, &[(kinds[1], 10)]),
        group(4, &[]),
        group(1, &[]),
    ];
    let before: Vec<u64> = kinds.iter().map(|&k| count(&groups, k)).collect();
    let roles = [
        PortRole::Output,
        PortRole::Store,
        PortRole::Input,
        PortRole::Store,
        PortRole::Input,
    ];
    let wood = filter("test:wood_bin");
    let mut ends: Vec<Endpoint> = roles
        .iter()
        .enumerate()
        .map(|(i, &role)| end(i, role))
        .collect();
    ends[4].filter = Some(wood);
    // The store's group, also as an output on another face.
    ends.push(end(1, PortRole::Output));
    let mut cursor = Cursor::default();
    let mut total = 0;
    for budget in [1, 2, 3, 5, 8, 13, 21, 34, 55, 64, 64, 64] {
        total += route(content, &mut groups, &ends, &mut cursor, budget);
        let now: Vec<u64> = kinds.iter().map(|&k| count(&groups, k)).collect();
        assert_eq!(now, before);
    }
    assert!(total > 0);
}

/// Merging keeps a network's round-robin; splitting starts afresh, as
/// nothing in it is an item.
#[test]
fn routing_state_merges_and_splits() {
    let mut a = ItemRouting {
        credit: 500,
        cursor: Cursor { giver: 1, taker: 2 },
        ..default()
    };
    a.merge(ItemRouting {
        credit: 750,
        ..default()
    });
    assert_eq!(a.credit, 750);
    assert_eq!(a.cursor.taker, 2);
    let share = Share {
        conduits: 1,
        capacity: 1.0,
    };
    assert_eq!(
        a.split(&[share, share], share),
        vec![ItemRouting::default(); 2]
    );
}

/// Every filter mistake is an error naming it.
#[test]
fn filter_mistakes_are_reported() {
    for (machine, error) in [
        (
            r#"{ ports: [{ faces: ["up"], network: "fixture:item", role: "input", filter: {} }], slots: { a: 1 } }"#,
            "an empty matcher matches nothing",
        ),
        (
            r##"{ ports: [{ faces: ["up"], network: "fixture:item", role: "input", filter: { materials: "#nope" } }], slots: { a: 1 } }"##,
            "no material has tag `nope`",
        ),
        (
            r##"{ ports: [{ faces: ["up"], network: "fixture:item", role: "input", filter: "#nope" }], slots: { a: 1 } }"##,
            "no item has tag `nope`",
        ),
        (
            r##"{ ports: [{ faces: ["up"], network: "fixture:item", role: "input", filter: { item: "fixture:planks", materials: "fixture:cheese" } }], slots: { a: 1 } }"##,
            "no material `fixture:cheese`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "fixture:fluid", role: "input", filter: "fixture:planks" }], tanks: { a: { capacity: 1 } } }"#,
            "only a port on an item network has a `filter`",
        ),
        (
            r#"{ ports: [{ faces: ["up"], network: "fixture:item", role: "input", filter: ["fixture:planks", "fixture:cheese"] }], slots: { a: 1 } }"#,
            "`filter`: no item `fixture:cheese`",
        ),
        (
            r#"{ slots: { a: 1 }, emits: { item: "fixture:cheese" } }"#,
            "`emits.item` names `fixture:cheese`",
        ),
        (
            r#"{ slots: { a: 1, b: 1 }, emits: { item: "fixture:planks" } }"#,
            "say which with `slots`",
        ),
    ] {
        let block = format!(
            r#"{{ model: "fixture:cube", textures: {{ all: "fixture:crate_side" }}, machine: {machine} }}"#
        );
        let content = Content::from_mods(test_mods(&[("blocks/bad.json5", &block)]));
        assert!(
            content.errors.iter().any(|e| e.contains(error)),
            "{machine}: {:#?}",
            content.errors
        );
    }
}

/// The fixture's creative item source emits planks into its only group.
#[test]
fn the_item_source_emits_planks() {
    let content = defaria_core::content::fixture();
    let state = content.default_state("fixture:item_source").unwrap();
    let source = ItemSource::new(state, content).unwrap();
    assert_eq!(source.item, "fixture:planks");
    assert_eq!(source.slots, 0);
}

// The solver in a world: tubes, crates and the item source, placed
// near the loaded world's middle.

fn app() -> App {
    app_in(None)
}

/// [`app`], saving its world in `folder`.
fn app_in(folder: Option<&std::path::Path>) -> App {
    let mut app = world_app(content().clone())
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            crate::network::energy::EnergyPlugin,
            ItemNetworkPlugin,
            crate::recipe::RecipePlugin,
            crate::dropped_item::DroppedItemPlugin,
        ))
        .folder(folder)
        .build();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        50,
    )));
    app
}

fn state(id: &str) -> BlockState {
    content().default_state(id).unwrap()
}

/// Sets a voxel and runs one network tick. A tick, not a frame: the
/// world's fixed step (64 Hz) doesn't divide a network tick (50 ms), so a
/// 50 ms frame runs none, one or two of them by the clock's phase, which
/// `build`'s wall-clock settling leaves to chance. Counted in ticks, a
/// setup saves up the same credit every run.
fn set(app: &mut App, pos: IVec3, state: BlockState) {
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(pos, state)))
        .unwrap();
    run_ticks(app, 1);
}

fn slots(app: &App, pos: IVec3) -> Slots {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    app.world().get::<Slots>(entity).unwrap().clone()
}

fn fill(app: &mut App, pos: IVec3, stack: ItemStack) {
    let entity = app.world().resource::<BlockEntities>().get(pos).unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
    assert!(slots.0[0].insert(content(), stack).is_none());
}

/// Runs frames until `n` more network ticks have run. Each frame is one
/// fixed step, so none runs more than one tick and it stops on the `n`th
/// whatever phase the clock was in.
fn run_ticks(app: &mut App, n: u64) {
    let clock = |app: &App| app.world().resource::<crate::network::NetworkClock>().ticks;
    let step = app.world().resource::<Time<Fixed>>().timestep();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(step));
    let until = clock(app) + n;
    while clock(app) < until {
        app.update();
    }
    assert_eq!(clock(app), until);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        50,
    )));
}

/// How many of `item` the crates at `at` hold, in all.
fn held(app: &App, at: &[IVec3], item: ItemState) -> u64 {
    let groups: Vec<SlotGroup> = at.iter().flat_map(|&pos| slots(app, pos).0).collect();
    count(&groups, item)
}

/// How many of `item` are in tubes, on their way.
fn in_tubes(app: &mut App, item: ItemState) -> u64 {
    app.world_mut()
        .query::<&transit::Carried>()
        .iter(app.world())
        .filter(|carried| carried.stack.item == item)
        .count() as u64
}

/// How many of `item` lie in the world, dropped.
fn dropped(app: &mut App, item: ItemState) -> u64 {
    app.world_mut()
        .query::<&crate::dropped_item::DroppedItem>()
        .iter(app.world())
        .filter(|dropped| dropped.stack.item == item)
        .map(|dropped| u64::from(dropped.stack.count))
        .sum()
}

/// How many of `item` there are: in the crates at `at`, in tubes and
/// dropped.
fn total(app: &mut App, at: &[IVec3], item: ItemState) -> u64 {
    held(app, at, item) + in_tubes(app, item) + dropped(app, item)
}

/// A source on a tube that runs to two crates fills both, evenly, at the
/// tube's rate, exactly: iron tubes 4 items a second, gold ones 6.
#[test]
fn a_source_fills_two_crates_through_tubes() {
    for (frame, rate) in [("fixture:iron", 4), ("fixture:gold", 6)] {
        fills_two_crates(frame, rate);
    }
}

fn fills_two_crates(frame: &str, rate: u64) {
    let mut app = app();
    let tube = content()
        .block_state("fixture:tube", &[("frame", frame)])
        .unwrap();
    let source = IVec3::new(3, 54, -5);
    let (a, b) = (IVec3::new(2, 51, -5), IVec3::new(4, 51, -5));
    set(&mut app, source, state("fixture:item_source"));
    for pos in [
        IVec3::new(3, 53, -5),
        IVec3::new(3, 52, -5),
        IVec3::new(2, 52, -5),
        IVec3::new(4, 52, -5),
    ] {
        set(&mut app, pos, tube);
    }
    set(&mut app, a, state("fixture:crate"));
    set(&mut app, b, state("fixture:crate"));
    let id = app
        .world()
        .resource::<Networks>()
        .at(source - IVec3::Y)
        .unwrap();
    assert_eq!(
        app.world().resource::<NetworkLimits>().0[&id].throughput,
        rate as f32
    );
    // Start counting after a tick with both crates on the network. Until
    // then the network saves up the credit it can't spend (up to a tick
    // and an item's worth). After a tick that could move, less than an
    // item's worth is left, the same at the end as at the start.
    run_ticks(&mut app, 1);
    let credit = app
        .world()
        .resource::<NetworkMap<ItemRouting>>()
        .get(id)
        .unwrap()
        .credit;
    assert!(credit < 1000, "{frame}: {credit}");
    // What's left the source, in the crates or on its way to them.
    let sent = |app: &mut App| held(app, &[a, b], planks()) + in_tubes(app, planks());
    let start = sent(&mut app);
    run_ticks(&mut app, 60);
    // Three seconds: three seconds' worth exactly, half to each.
    assert_eq!(sent(&mut app) - start, 3 * rate, "{frame}");
    // Each crate's, with what's on its way to it.
    let bound = |app: &mut App, to: IVec3| {
        held(app, &[to], planks())
            + app
                .world_mut()
                .query::<&transit::Carried>()
                .iter(app.world())
                .filter(|carried| carried.to.is_some_and(|d| d.machine == to))
                .count() as u64
    };
    let (in_a, in_b) = (bound(&mut app, a), bound(&mut app, b));
    assert!(in_a.abs_diff(in_b) <= 1, "{frame}: {in_a} {in_b}");
    // The source is still full.
    assert_eq!(held(&app, &[source], planks()), 9 * 100);
}

/// Through moves and a network splitting in two, every item is in one of
/// the crates.
#[test]
fn items_are_kept_through_a_split() {
    let mut app = app();
    let tube = state("fixture:tube");
    let from = IVec3::new(3, 52, -5);
    let (b, c) = (IVec3::new(3, 49, -4), IVec3::new(3, 49, -6));
    set(&mut app, from, state("fixture:crate"));
    set(&mut app, b, state("fixture:crate"));
    set(&mut app, c, state("fixture:crate"));
    let crates = [from, b, c];
    for pos in [
        IVec3::new(3, 51, -5),
        IVec3::new(3, 50, -5),
        IVec3::new(3, 50, -4),
        IVec3::new(3, 50, -6),
    ] {
        set(&mut app, pos, tube);
    }
    let log = item("fixture:log", &[]);
    fill(&mut app, from, ItemStack::new(planks(), 40));
    fill(&mut app, from, ItemStack::new(log, 30));
    for _ in 0..40 {
        app.update();
        assert_eq!(total(&mut app, &crates, planks()), 40);
        assert_eq!(total(&mut app, &crates, log), 30);
    }
    let at_c = slots(&app, c).total();
    assert!(at_c > 0);
    // Break the tube to `c`: it's off the network, and gets no more once
    // the networks have caught up (a network tick can still fall in the
    // frame of the break, before they do).
    set(&mut app, IVec3::new(3, 50, -6), BlockState::AIR);
    app.update();
    let at_c = slots(&app, c).total();
    for _ in 0..40 {
        app.update();
        assert_eq!(total(&mut app, &crates, planks()), 40);
        assert_eq!(total(&mut app, &crates, log), 30);
    }
    assert_eq!(slots(&app, c).total(), at_c);
    assert!(slots(&app, b).total() > at_c);
}

/// A crate of ore feeds an electric furnace (#115) through a tube into its
/// top, and a tube from its bottom takes the ingots on to another crate.
#[test]
fn a_crate_feeds_a_furnace_whose_ingots_go_on_to_a_crate() {
    let mut app = app();
    let tube = state("fixture:tube");
    let ore_crate = IVec3::new(3, 54, -5);
    let furnace = IVec3::new(3, 52, -5);
    let ingot_crate = IVec3::new(4, 50, -5);
    let facing_south = |id: &str| content().block_state(id, &[("facing", "south")]).unwrap();
    set(&mut app, ore_crate, state("fixture:crate"));
    set(&mut app, IVec3::new(3, 53, -5), tube);
    set(&mut app, furnace, facing_south("fixture:electric_furnace"));
    // Its back, north, to the creative generator's side.
    set(&mut app, IVec3::new(3, 52, -6), state("fixture:wire"));
    set(
        &mut app,
        IVec3::new(4, 52, -6),
        facing_south("fixture:creative_generator"),
    );
    set(&mut app, IVec3::new(3, 51, -5), tube);
    set(&mut app, IVec3::new(4, 51, -5), tube);
    set(&mut app, ingot_crate, state("fixture:crate"));
    let ore = item("fixture:stone", &[("ore", "fixture:iron")]);
    let ingot = item("fixture:ingot", &[("metal", "fixture:iron")]);
    fill(&mut app, ore_crate, ItemStack::new(ore, 4));
    // 4 s each, and a tick or two between them.
    for _ in 0..400 {
        app.update();
    }
    assert_eq!(held(&app, &[ore_crate, furnace], ore), 0);
    assert_eq!(held(&app, &[ingot_crate], ingot), 4);
    assert_eq!(held(&app, &[furnace], ingot), 0);
}

/// A crate of glass and ore feeds a furnace: only the ore goes in, as no
/// smelting recipe takes glass, and the glass ahead of it doesn't hold it
/// up.
#[test]
fn a_furnace_takes_only_what_it_smelts() {
    let mut app = app();
    let ore_crate = IVec3::new(3, 54, -5);
    let furnace = IVec3::new(3, 52, -5);
    set(&mut app, ore_crate, state("fixture:crate"));
    set(&mut app, IVec3::new(3, 53, -5), state("fixture:tube"));
    set(
        &mut app,
        furnace,
        content()
            .block_state("fixture:electric_furnace", &[("facing", "south")])
            .unwrap(),
    );
    let glass = item("fixture:glass", &[]);
    let ore = item("fixture:stone", &[("ore", "fixture:iron")]);
    fill(&mut app, ore_crate, ItemStack::new(glass, 3));
    fill(&mut app, ore_crate, ItemStack::new(ore, 2));
    run_ticks(&mut app, 40);
    assert_eq!(held(&app, &[ore_crate], glass), 3);
    assert_eq!(held(&app, &[furnace], glass), 0);
    assert_eq!(held(&app, &[furnace], ore), 2);
}

/// Two furnaces on one line, the second under the first's output tube,
/// which also runs on to a crate: a mix of sand and ore all ends up in
/// the crate as glass and ingots, and none of it in the second furnace,
/// which has no recipe for either.
#[test]
fn chained_furnaces_pass_on_what_the_second_cant_use() {
    let mut app = app();
    let tube = state("fixture:tube");
    let top_crate = IVec3::new(3, 54, -5);
    let first = IVec3::new(3, 52, -5);
    let second = IVec3::new(3, 50, -5);
    let bottom_crate = IVec3::new(4, 50, -5);
    let facing_south = |id: &str| content().block_state(id, &[("facing", "south")]).unwrap();
    set(&mut app, top_crate, state("fixture:crate"));
    set(&mut app, IVec3::new(3, 53, -5), tube);
    set(&mut app, first, facing_south("fixture:electric_furnace"));
    set(&mut app, IVec3::new(3, 52, -6), state("fixture:wire"));
    set(
        &mut app,
        IVec3::new(4, 52, -6),
        facing_south("fixture:creative_generator"),
    );
    set(&mut app, IVec3::new(3, 51, -5), tube);
    set(&mut app, IVec3::new(4, 51, -5), tube);
    set(&mut app, second, facing_south("fixture:electric_furnace"));
    set(&mut app, bottom_crate, state("fixture:crate"));
    let sand = item("fixture:soil", &[("soil", "fixture:sand")]);
    let ore = item("fixture:stone", &[("ore", "fixture:iron")]);
    let glass = item("fixture:glass", &[]);
    let ingot = item("fixture:ingot", &[("metal", "fixture:iron")]);
    fill(&mut app, top_crate, ItemStack::new(sand, 2));
    fill(&mut app, top_crate, ItemStack::new(ore, 2));
    // 3 s for each sand, 4 s for each ore, and a tick or two between.
    run_ticks(&mut app, 320);
    assert_eq!(held(&app, &[bottom_crate], glass), 2);
    assert_eq!(held(&app, &[bottom_crate], ingot), 2);
    assert_eq!(slots(&app, second).total(), 0);
    assert_eq!(slots(&app, first).total(), 0);
}

/// A furnace fed by a tube starts smelting on the tick the ore arrives:
/// items move (and arrive) before recipe machines run.
#[test]
fn a_tube_fed_furnace_starts_on_the_tick_the_ore_arrives() {
    let mut app = app();
    let tube = state("fixture:tube");
    let ore_crate = IVec3::new(3, 54, -5);
    let furnace = IVec3::new(3, 52, -5);
    let facing_south = |id: &str| content().block_state(id, &[("facing", "south")]).unwrap();
    set(&mut app, ore_crate, state("fixture:crate"));
    set(&mut app, IVec3::new(3, 53, -5), tube);
    set(&mut app, furnace, facing_south("fixture:electric_furnace"));
    set(&mut app, IVec3::new(3, 52, -6), state("fixture:wire"));
    set(
        &mut app,
        IVec3::new(4, 52, -6),
        facing_south("fixture:creative_generator"),
    );
    // A second to charge the furnace's buffer.
    for _ in 0..20 {
        app.update();
    }
    let ore = item("fixture:stone", &[("ore", "fixture:iron")]);
    fill(&mut app, ore_crate, ItemStack::new(ore, 1));
    let entity = app
        .world()
        .resource::<BlockEntities>()
        .get(furnace)
        .unwrap();
    for _ in 0..40 {
        app.update();
        if held(&app, &[ore_crate], ore) == 0 && in_tubes(&mut app, ore) == 0 {
            // The tick it came out of the tube, the furnace took it in.
            let progress = app
                .world()
                .get::<defaria_core::recipe::RecipeProgress>(entity);
            assert!(progress.unwrap().recipe.is_some());
            assert_eq!(held(&app, &[furnace], ore), 0);
            return;
        }
    }
    panic!("the ore never left the crate");
}

// Items in tubes.

/// A chute (giving on every side) and a hold (taking on every side)
/// joined by a straight line of tubes.
struct Line {
    from: IVec3,
    to: IVec3,
    tubes: Vec<IVec3>,
}

/// A chute at `start` and a hold `len` tubes east of it.
fn line(app: &mut App, start: IVec3, len: i32) -> Line {
    let from = start;
    let tubes: Vec<IVec3> = (1..=len).map(|i| start + IVec3::X * i).collect();
    let to = start + IVec3::X * (len + 1);
    set(app, from, state("test:chute"));
    for &tube in &tubes {
        set(app, tube, state("fixture:tube"));
    }
    set(app, to, state("test:hold"));
    Line { from, to, tubes }
}

fn carried(app: &mut App) -> Vec<transit::Carried> {
    app.world_mut()
        .query::<&transit::Carried>()
        .iter(app.world())
        .cloned()
        .collect()
}

#[test]
fn equal_paths_use_coordinate_order_and_prefer_clear_tubes() {
    let mut app = app();
    let from = IVec3::new(0, 50, -5);
    let to = from + IVec3::ONE;
    for x in 0..=1 {
        for y in 0..=1 {
            for z in 0..=1 {
                set(&mut app, from + IVec3::new(x, y, z), state("fixture:tube"));
            }
        }
    }
    let networks = app.world().resource::<Networks>();
    let via_z = vec![from, from + IVec3::Z, to - IVec3::X, to];
    assert_eq!(path(networks, from, to, |_| true).unwrap(), via_z);
    assert_eq!(path(networks, from, to, |_| false).unwrap(), via_z);
    assert_eq!(
        path(networks, from, to, |pos| pos != from + IVec3::Z).unwrap(),
        [from, from + IVec3::Y, to - IVec3::X, to]
    );
    assert_eq!(
        path(networks, to, from, |_| true).unwrap(),
        [to, to - IVec3::X, from + IVec3::Z, from]
    );
    assert_eq!(path(networks, from, from, |_| false).unwrap(), [from]);
}

/// Items go from crate to crate through each tube in turn, a tube holding
/// no more than its capacity (one), at the tubes' speed: an iron tube a
/// quarter of a second (four blocks a second), so across six tubes in a
/// second and a half. Where each is drawn moves on with it.
#[test]
fn items_travel_through_the_tubes_in_turn() {
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    fill(&mut app, line.from, ItemStack::new(planks(), 3));
    run_ticks(&mut app, 1);
    let first = carried(&mut app);
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0].tube, line.tubes[0]);
    assert_eq!(first[0].ahead, line.tubes[1..]);
    let mut last_x = f32::MIN;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..30 {
        run_ticks(&mut app, 1);
        let now = carried(&mut app);
        for item in &now {
            seen.insert(item.tube);
        }
        let counts = transit::occupancy(now.iter());
        assert!(counts.values().all(|&n| n <= 1), "{counts:?}");
        // The one furthest along, as drawn.
        let x = app
            .world_mut()
            .query::<(&transit::Carried, &Transform)>()
            .iter(app.world())
            .map(|(_, t)| t.translation.x)
            .fold(f32::MIN, f32::max);
        if !now.is_empty() && held(&app, &[line.to], planks()) == 0 {
            assert!(x >= last_x, "{x} after {last_x}");
            last_x = x;
        }
        assert_eq!(total(&mut app, &[line.from, line.to], planks()), 3);
    }
    assert_eq!(seen.len(), 6, "through every tube");
    // Six tubes at four a second: the first arrives in a second and a half.
    assert!(held(&app, &[line.to], planks()) >= 1);
    run_ticks(&mut app, 40);
    assert_eq!(held(&app, &[line.to], planks()), 3);
    assert!(carried(&mut app).is_empty());
}

/// A destination that fills up while items are on their way holds them
/// at the end of the line, which backs up a tube at a time; once it has
/// room again they go in. None are made or lost. The same whatever phase
/// the clocks are in when the line is built.
#[test]
fn a_full_destination_backs_up_the_line() {
    for phase in 0..5 {
        full_destination_backs_up_the_line(phase);
    }
}

/// [`a_full_destination_backs_up_the_line`], after `phase` frames of 10 ms
/// that move the fixed step's and the network clock's phases.
fn full_destination_backs_up_the_line(phase: u32) {
    let mut app = app();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        10,
    )));
    for _ in 0..phase {
        app.update();
    }
    let line = line(&mut app, IVec3::new(0, 50, -5), 4);
    fill(&mut app, line.from, ItemStack::new(planks(), 6));
    // Two on their way after six ticks, at four a second (the line saved
    // up most of an item's worth while it was built), and none arrived.
    run_ticks(&mut app, 6);
    assert_eq!(carried(&mut app).len(), 2, "phase {phase}");
    assert_eq!(held(&app, &[line.to], planks()), 0, "phase {phase}");
    // Fill the destination by hand, with something else.
    let stone = item("fixture:stone", &[]);
    let entity = app
        .world()
        .resource::<BlockEntities>()
        .get(line.to)
        .unwrap();
    let mut slots_to = app.world_mut().get_mut::<Slots>(entity).unwrap();
    let left = slots_to.0[0].insert(content(), ItemStack::new(stone, 50 * 9));
    assert!(left.is_none());
    run_ticks(&mut app, 60);
    // The two on their way, and no more: nothing leaves for a full crate.
    let now = carried(&mut app);
    assert_eq!(now.len(), 2, "phase {phase}: {now:?}");
    // Waiting, one a tube, from the end back.
    let mut tubes: Vec<IVec3> = now.iter().map(|item| item.tube).collect();
    tubes.sort_by_key(|pos| -pos.x);
    assert_eq!(
        tubes,
        line.tubes[line.tubes.len() - now.len()..]
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>(),
        "phase {phase}"
    );
    assert_eq!(total(&mut app, &[line.from, line.to], planks()), 6);
    // Room again.
    let mut slots_to = app.world_mut().get_mut::<Slots>(entity).unwrap();
    slots_to.0[0].take(0, 50).unwrap();
    run_ticks(&mut app, 60);
    assert_eq!(held(&app, &[line.to], planks()), 6, "phase {phase}");
    assert!(carried(&mut app).is_empty());
}

/// An item whose tube no mod defines any more (its voxel is air) falls
/// out once something's built there.
#[test]
fn building_where_a_tube_was_drops_what_was_in_it() {
    let mut app = app();
    let at = IVec3::new(4, 50, -5);
    set(&mut app, at, BlockState::AIR);
    app.world_mut().spawn(transit::Carried {
        stack: ItemStack::new(planks(), 1),
        tube: at,
        behind: at - IVec3::X,
        along: 0.5,
        to: None,
        ahead: Vec::new(),
    });
    set(&mut app, at + IVec3::Y, state("fixture:stone"));
    app.update();
    assert_eq!(carried(&mut app).len(), 1, "nothing's built there yet");
    set(&mut app, at, state("fixture:stone"));
    app.update();
    assert!(carried(&mut app).is_empty());
    let mut dropped = (app.world_mut()).query::<&crate::dropped_item::DroppedItem>();
    let dropped: Vec<_> = (dropped.iter(app.world()))
        .map(|item| item.stack.clone())
        .collect();
    assert_eq!(dropped, [ItemStack::new(planks(), 1)]);
}

/// Breaking a tube with an item in it drops the item there, as a dropped
/// item; those behind it, cut off, wait in their tubes; none are lost.
#[test]
fn a_broken_tube_drops_what_is_in_it() {
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    fill(&mut app, line.from, ItemStack::new(planks(), 8));
    // Until there's an item in the fourth tube.
    let fourth = line.tubes[3];
    for _ in 0..100 {
        run_ticks(&mut app, 1);
        if carried(&mut app).iter().any(|item| item.tube == fourth) {
            break;
        }
    }
    let before = carried(&mut app).len() as u64;
    assert!(before >= 2);
    set(&mut app, fourth, BlockState::AIR);
    app.update();
    let drops: Vec<(ItemStack, IVec3)> = app
        .world_mut()
        .query::<(&crate::dropped_item::DroppedItem, &Transform)>()
        .iter(app.world())
        .map(|(item, t)| (item.stack.clone(), t.translation.floor().as_ivec3()))
        .collect();
    assert_eq!(drops, [(ItemStack::new(planks(), 1), fourth)]);
    for _ in 0..60 {
        run_ticks(&mut app, 1);
        assert_eq!(total(&mut app, &[line.from, line.to], planks()), 8);
        let now = carried(&mut app);
        // Nothing goes past the break, or into it.
        assert!(now.iter().all(|item| item.tube.x != fourth.x));
        assert!(now.iter().filter(|item| item.tube.x > fourth.x).count() <= 2);
    }
}

/// An item whose way is cut goes on to another crate that takes it, from
/// where it is; with none it waits, and once its way is mended it goes
/// on. None are made or lost.
#[test]
fn items_find_another_way() {
    let mut app = app();
    // A line west to east, with a second crate off its third tube.
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    let side_tube = line.tubes[2] + IVec3::Z;
    let side = side_tube + IVec3::Z;
    let crates = [line.from, line.to, side];
    fill(&mut app, line.from, ItemStack::new(planks(), 4));
    // Until something's on its way to the far crate, past the side one.
    let going_far = |app: &mut App| {
        carried(app).iter().any(|item| {
            item.to.is_some_and(|to| to.machine == line.to) && item.tube.x <= line.tubes[1].x
        })
    };
    for _ in 0..40 {
        run_ticks(&mut app, 1);
        if going_far(&mut app) {
            break;
        }
    }
    assert!(going_far(&mut app));
    // Cut the way to the far crate, and give the side its crate.
    set(&mut app, line.tubes[4], BlockState::AIR);
    set(&mut app, side_tube, state("fixture:tube"));
    set(&mut app, side, state("test:hold"));
    run_ticks(&mut app, 80);
    assert_eq!(total(&mut app, &crates, planks()), 4);
    assert!(held(&app, &[side], planks()) >= 1, "it went to the side");
    assert_eq!(held(&app, &[line.to], planks()), 0);
}

/// A line whose first items are on their way to its hold, none there yet,
/// so what's done to its end catches them all in the tubes.
fn on_their_way(app: &mut App, line: &Line) {
    fill(app, line.from, ItemStack::new(planks(), 4));
    for _ in 0..100 {
        run_ticks(app, 1);
        if carried(app).len() >= 3 {
            break;
        }
    }
    let going = carried(app);
    assert!(going.len() >= 3, "{going:?}");
    assert!(going.iter().all(|item| item.to.unwrap().machine == line.to));
    assert_eq!(held(app, &[line.to], planks()), 0);
}

/// Items whose machine has gone turn to another that takes them at once,
/// not at the end of the line; with none they're going nowhere, and wait
/// where they are until there is one. None are made or lost.
#[test]
fn items_dont_go_on_to_a_machine_thats_gone() {
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    on_their_way(&mut app, &line);
    set(&mut app, line.to, BlockState::AIR);
    run_ticks(&mut app, 2);
    let lost = carried(&mut app);
    assert!(lost.iter().all(|item| item.to.is_none()), "{lost:?}");
    let last = *line.tubes.last().unwrap();
    assert!(lost.iter().all(|item| item.tube != last), "{lost:?}");
    // A crate off the second tube.
    let side_tube = line.tubes[1] + IVec3::Z;
    let side = side_tube + IVec3::Z;
    set(&mut app, side_tube, state("fixture:tube"));
    set(&mut app, side, state("test:hold"));
    run_ticks(&mut app, 1);
    let found = carried(&mut app);
    assert!(
        found.iter().all(|item| item.to.unwrap().machine == side),
        "{found:?}"
    );
    run_ticks(&mut app, 80);
    assert_eq!(held(&app, &[side], planks()), 4);
    assert_eq!(total(&mut app, &[line.from, side], planks()), 4);
}

/// Items turned to storage that's told to stop at so many count each
/// other: no more than that go there, and the rest wait, without one that's
/// stuck ahead keeping it from getting there.
#[test]
fn items_turned_to_storage_stop_at_the_most_its_told() {
    use defaria_core::machine::Keep;
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    on_their_way(&mut app, &line);
    let side_tube = line.tubes[1] + IVec3::Z;
    let side = side_tube + IVec3::Z;
    set(&mut app, side, state("fixture:store"));
    let store = app.world().resource::<BlockEntities>().get(side).unwrap();
    let keep = Keep {
        most: Some(1),
        ..default()
    };
    let mut orders = app.world_mut().get_mut::<Orders>(store).unwrap();
    orders.keep.insert("items".into(), keep);
    // Joined up as the hold goes, so all of them look at once.
    set(&mut app, line.to, BlockState::AIR);
    set(&mut app, side_tube, state("fixture:tube"));
    run_ticks(&mut app, 1);
    let bound = (carried(&mut app).iter())
        .filter(|item| item.to.is_some_and(|to| to.machine == side))
        .count();
    assert_eq!(bound, 1);
    run_ticks(&mut app, 100);
    assert_eq!(held(&app, &[side], planks()), 1);
    assert_eq!(total(&mut app, &[line.from, side], planks()), 4);
}

/// An item that's stuck takes the way of one behind it only if they're of a
/// kind: another may not be let in where that one's going.
#[test]
fn a_stuck_item_doesnt_take_the_way_of_another_kind() {
    use defaria_core::machine::Keep;
    let stone = item("fixture:stone", &[]);
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    fill(&mut app, line.from, ItemStack::new(planks(), 1));
    run_ticks(&mut app, 2);
    fill(&mut app, line.from, ItemStack::new(stone, 1));
    for _ in 0..100 {
        run_ticks(&mut app, 1);
        if carried(&mut app).len() == 2 {
            break;
        }
    }
    let ahead = |app: &mut App, kind: ItemState| {
        let items = carried(app);
        let of = items.iter().find(|item| item.stack.item == kind);
        of.unwrap().tube.x
    };
    assert!(ahead(&mut app, planks()) > ahead(&mut app, stone));
    set(&mut app, line.to, BlockState::AIR);
    run_ticks(&mut app, 40);
    // A store that only takes stone, past both of them.
    let side_tube = *line.tubes.last().unwrap() + IVec3::Z;
    let side = side_tube + IVec3::Z;
    set(&mut app, side, state("fixture:store"));
    let store = app.world().resource::<BlockEntities>().get(side).unwrap();
    let keep = Keep {
        only: Some(vec![stone]),
        ..default()
    };
    let mut orders = app.world_mut().get_mut::<Orders>(store).unwrap();
    orders.keep.insert("items".into(), keep);
    set(&mut app, side_tube, state("fixture:tube"));
    run_ticks(&mut app, 200);
    assert_eq!(held(&app, &[side], planks()), 0);
    assert_eq!(in_tubes(&mut app, planks()), 1);
}

/// Items don't go in by a face that's been closed with a wrench since
/// they left for it, and do once it's open again.
#[test]
fn items_dont_go_in_by_a_closed_face() {
    use crate::connections::BlockedFaces;
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    on_their_way(&mut app, &line);
    let last = *line.tubes.last().unwrap();
    let last = app.world().resource::<BlockEntities>().get(last).unwrap();
    let mut closed = BlockedFaces::default();
    closed.toggle(Direction::East);
    app.world_mut().entity_mut(last).insert(closed);
    app.update();
    for _ in 0..80 {
        run_ticks(&mut app, 1);
        assert_eq!(held(&app, &[line.to], planks()), 0);
        assert_eq!(total(&mut app, &[line.from], planks()), 4);
    }
    app.world_mut().entity_mut(last).remove::<BlockedFaces>();
    app.update();
    run_ticks(&mut app, 80);
    assert_eq!(held(&app, &[line.to], planks()), 4);
}

/// Items on their way to a crate that's replaced don't go into the new
/// machine if it doesn't take them: planks into a furnace, or into a bin
/// filtered for fuel. They go into a crate put back there.
#[test]
fn items_dont_go_into_a_machine_that_doesnt_take_them() {
    for id in ["fixture:electric_furnace", "test:fuel_bin"] {
        let mut app = app();
        // Straight down, into the top of a crate.
        let from = IVec3::new(3, 56, -5);
        let to = IVec3::new(3, 49, -5);
        set(&mut app, from, state("test:chute"));
        let tubes: Vec<IVec3> = (50..56).rev().map(|y| from.with_y(y)).collect();
        for &tube in &tubes {
            set(&mut app, tube, state("fixture:tube"));
        }
        set(&mut app, to, state("fixture:crate"));
        let line = Line { from, to, tubes };
        on_their_way(&mut app, &line);
        set(&mut app, to, state(id));
        for _ in 0..80 {
            run_ticks(&mut app, 1);
            assert_eq!(slots(&app, to).total(), 0, "{id}");
            assert_eq!(total(&mut app, &[from], planks()), 4, "{id}");
        }
        set(&mut app, to, state("fixture:crate"));
        run_ticks(&mut app, 80);
        assert_eq!(held(&app, &[to], planks()), 4, "{id}");
    }
}

/// Items on their way to a machine that's turned round where it stands
/// go by what the port there takes now.
#[test]
fn items_go_by_the_ports_of_a_machine_turned_in_place() {
    let facing = |way: &str| {
        content()
            .block_state("test:turner", &[("facing", way)])
            .unwrap()
    };
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    // Its front to the tubes, taking planks.
    set(&mut app, line.to, facing("west"));
    on_their_way(&mut app, &line);
    // Its back, taking only stone.
    set(&mut app, line.to, facing("east"));
    for _ in 0..80 {
        run_ticks(&mut app, 1);
        assert_eq!(held(&app, &[line.to], planks()), 0);
        assert_eq!(total(&mut app, &[line.from], planks()), 4);
    }
    set(&mut app, line.to, facing("west"));
    run_ticks(&mut app, 80);
    assert_eq!(held(&app, &[line.to], planks()), 4);
}

/// How many of `item` there are anywhere: in machines, in tubes and
/// dropped.
fn anywhere(app: &mut App, item: ItemState) -> u64 {
    let groups: Vec<SlotGroup> = (app.world_mut().query::<&Slots>().iter(app.world()))
        .flat_map(|slots| slots.0.clone())
        .collect();
    count(&groups, item) + in_tubes(app, item) + dropped(app, item)
}

/// Whatever is built, broken, swapped and closed around items on their
/// way, none are made or lost, and none get into a machine that doesn't
/// take them.
fn no_edits_make_or_lose_items(mut dice: u64) {
    use crate::connections::BlockedFaces;
    use defaria_core::perlin::splitmix64;
    const PICKY: [&str; 2] = ["fixture:electric_furnace", "test:fuel_bin"];
    let log = item("fixture:log", &[]);
    let mut app = app();
    let start = line(&mut app, IVec3::new(0, 50, -5), 6);
    fill(&mut app, start.from, ItemStack::new(planks(), 200));
    fill(&mut app, start.from, ItemStack::new(log, 100));
    let mut pick = |n: u64| splitmix64(&mut dice) % n;
    let (mut carried_most, mut turned_away) = (0, 0);
    for step in 0..150 {
        let pos = IVec3::new(1 + pick(7) as i32, 50 + pick(2) as i32, pick(3) as i32 - 6);
        let entity = app.world().resource::<BlockEntities>().get(pos);
        let tube = entity.filter(|_| app.world().resource::<Networks>().has(pos));
        match (pick(3), tube) {
            (0, Some(tube)) => {
                let mut tube = app.world_mut().entity_mut(tube);
                let mut faces = tube.get::<BlockedFaces>().copied().unwrap_or_default();
                faces.toggle(Direction::ALL[pick(6) as usize]);
                tube.insert(faces);
            }
            _ => {
                let blocks = [
                    "fixture:tube",
                    "fixture:tube",
                    "fixture:tube",
                    "test:hold",
                    "fixture:crate",
                    PICKY[0],
                    PICKY[1],
                ];
                let block = match pick(8) as usize {
                    7 => BlockState::AIR,
                    n => state(blocks[n]),
                };
                let bound = (carried(&mut app).iter())
                    .any(|item| item.to.is_some_and(|to| to.machine == pos));
                let picky = PICKY.iter().any(|&id| block == state(id));
                turned_away += usize::from(bound && picky);
                set(&mut app, pos, block);
            }
        }
        run_ticks(&mut app, 1 + pick(8));
        let context = format!("step {step} at {pos}");
        assert_eq!(anywhere(&mut app, planks()), 200, "{context}");
        assert_eq!(anywhere(&mut app, log), 100, "{context}");
        carried_most = carried_most.max(carried(&mut app).len());
        let picky = app
            .world_mut()
            .query::<(&crate::block_entity::BlockEntity, &Slots)>()
            .iter(app.world())
            .map(|(block, slots)| (block.pos, slots.total()))
            .collect::<Vec<_>>();
        for (pos, held) in picky {
            let there = app
                .world_mut()
                .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
                .unwrap();
            if PICKY.iter().any(|id| content().block_of(there).id == *id) {
                assert_eq!(held, 0, "{context}: in the one at {pos}");
            }
        }
    }
    assert!(carried_most >= 3, "items were on their way: {carried_most}");
    assert!(turned_away > 0, "a machine they were going to was replaced");
}

#[test]
fn no_edits_make_or_lose_items_first() {
    no_edits_make_or_lose_items(0);
}

#[test]
fn no_edits_make_or_lose_items_second() {
    no_edits_make_or_lose_items(1);
}

#[test]
fn no_edits_make_or_lose_items_third() {
    no_edits_make_or_lose_items(2);
}

/// Items in tubes are saved with their chunk and come back with it, and
/// go on to where they were going; a network reaching into the chunk
/// that's gone holds its items where they are.
#[test]
fn items_in_tubes_are_saved_and_come_back() {
    let folder = defaria_core::testing::temp_folder("items-in-tubes");
    let mut app = app_in(Some(&folder));
    let line = line(&mut app, IVec3::new(0, 50, -5), 10);
    fill(&mut app, line.from, ItemStack::new(planks(), 5));
    run_ticks(&mut app, 15);
    let before = carried(&mut app);
    assert!(before.len() >= 2, "{before:?}");
    crate::testing::move_loader(&mut app, Vec3::new(8.0, 40.0, -16.0 * 100.0));
    assert!(carried(&mut app).is_empty());
    load_home_again(&mut app);
    // Back where they were (some went on before the chunk unloaded),
    // none made or lost.
    assert!(!carried(&mut app).is_empty());
    assert!(
        carried(&mut app)
            .iter()
            .all(|item| item.to.is_some_and(|to| to.machine == line.to))
    );
    assert_eq!(total(&mut app, &[line.from, line.to], planks()), 5);
    run_ticks(&mut app, 100);
    assert_eq!(held(&app, &[line.to], planks()), 5);
    assert!(carried(&mut app).is_empty());
}

/// What an item in a tube is, a script's `data` on it included, is saved
/// with it.
#[test]
fn items_in_tubes_keep_their_data_when_saved() {
    let title = defaria_core::block_entity::Value::Text("First".into());
    let mut sword = ItemStack::one(item("fixture:sword", &[]));
    sword.data.table = Some([("title".to_string(), title)].into());
    comes_back_in_a_tube("item-data-in-tubes", sword);
}

/// So is one no loaded mod defines, which tubes carry like any other.
#[test]
fn missing_items_in_tubes_are_kept() {
    let mut missing = ItemStack::one(ItemState::MISSING);
    missing.data.missing = Some("gone:gem[cut=round]".into());
    comes_back_in_a_tube("missing-in-tubes", missing);
}

/// A crate with `stack` in it, as breaking it gives.
fn crate_of(stack: ItemStack) -> ItemStack {
    defaria_core::testing::crate_of(content(), &[stack])
}

/// So is a crate with things in it, with all of them.
#[test]
fn full_crates_in_tubes_keep_whats_in_them() {
    let inner = crate_of(ItemStack::new(planks(), 7));
    comes_back_in_a_tube("full-crates-in-tubes", crate_of(inner));
}

/// Tubes put containers in one another no deeper than a player can: a
/// crate three deep stays where it is, and one two deep goes in, whole.
#[test]
fn tubes_nest_crates_no_deeper_than_three() {
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 2);
    let two = crate_of(crate_of(ItemStack::new(planks(), 7)));
    let three = crate_of(two.clone());
    // As if put there before there was a limit.
    let entity = (app.world().resource::<BlockEntities>().get(line.from)).unwrap();
    let mut from = app.world_mut().get_mut::<Slots>(entity).unwrap();
    from.0[0].slots[0] = Some(three.clone());
    from.0[0].slots[1] = Some(two.clone());
    run_ticks(&mut app, 80);
    assert!(carried(&mut app).is_empty());
    let holds = |app: &App, pos| -> Vec<ItemStack> {
        let groups = slots(app, pos).0;
        groups[0].slots.iter().flatten().cloned().collect()
    };
    assert_eq!(holds(&app, line.from), [three]);
    assert_eq!(holds(&app, line.to), [two]);
}

/// One that can't set off, as another did just now, is back in the slot
/// it was in, even in a group that wouldn't take it any more.
#[test]
fn a_crate_that_cant_leave_goes_back_where_it_was() {
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 2);
    // Another chute giving into the same tube.
    let beside = line.tubes[0] + IVec3::Z;
    set(&mut app, beside, state("test:chute"));
    let loaded = crate_of(ItemStack::new(planks(), 7));
    for pos in [line.from, beside] {
        let entity = (app.world().resource::<BlockEntities>().get(pos)).unwrap();
        let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
        slots.0[0].nesting = 0;
        slots.0[0].slots[0] = Some(loaded.clone());
        assert_eq!(slots.0[0].room_for(content(), &loaded), 0);
    }
    for _ in 0..80 {
        run_ticks(&mut app, 1);
        assert_eq!(
            total(&mut app, &[line.from, beside, line.to], loaded.item),
            2
        );
    }
    assert_eq!(held(&app, &[line.to], loaded.item), 2);
}

/// Brings the loader home, with no time passing until the next
/// [`run_ticks`]: loading takes any number of frames, and items in tubes
/// would get to the end of the line in enough of them.
fn load_home_again(app: &mut App) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    crate::testing::move_loader(app, crate::testing::HOME);
    for _ in 0..3 {
        app.update();
    }
}

/// Sends `stack` down a tube, and unloads its chunk and loads it again on
/// the way.
fn comes_back_in_a_tube(name: &str, stack: ItemStack) {
    let folder = defaria_core::testing::temp_folder(name);
    let mut app = app_in(Some(&folder));
    let line = line(&mut app, IVec3::new(0, 50, -5), 10);
    fill(&mut app, line.from, stack.clone());
    run_ticks(&mut app, 15);
    assert_eq!(carried(&mut app).len(), 1);
    crate::testing::move_loader(&mut app, Vec3::new(8.0, 40.0, -16.0 * 100.0));
    assert!(carried(&mut app).is_empty());
    load_home_again(&mut app);
    let [back] = &carried(&mut app)[..] else {
        panic!("it didn't come back");
    };
    assert_eq!(back.stack, stack);
}

/// Items don't go into tubes in chunks that aren't loaded (where they
/// couldn't be saved): with the far end of a line unloaded, they wait at
/// the edge of the loaded world, and go on once it's back. None are made
/// or lost.
#[test]
fn items_wait_at_the_edge_of_the_loaded_world() {
    let mut app = app();
    // From chunk 1 into chunk 2, east of the loader.
    let line = line(&mut app, IVec3::new(17, 50, 8), 20);
    fill(&mut app, line.from, ItemStack::new(planks(), 30));
    run_ticks(&mut app, 15);
    // Far west: chunk 2 unloads, chunk 1 stays (loaded chunks unload a
    // little further out than they load).
    crate::testing::move_loader(&mut app, Vec3::new(-40.0, 40.0, 8.0));
    run_ticks(&mut app, 120);
    let waiting = carried(&mut app);
    assert!(!waiting.is_empty());
    assert!(waiting.iter().all(|item| item.tube.x < 32), "{waiting:?}");
    // Up against the edge.
    assert!(waiting.iter().any(|item| item.tube.x == 31));
    // Still bound for the crate that's unloaded.
    assert!(
        waiting
            .iter()
            .all(|item| item.to.is_some_and(|to| to.machine == line.to)),
        "{waiting:?}"
    );
    crate::testing::move_loader(&mut app, crate::testing::HOME);
    run_ticks(&mut app, 400);
    assert_eq!(held(&app, &[line.to], planks()), 30);
    assert!(carried(&mut app).is_empty());
}

/// An item that gets to its machine just after the machine's chunk loads,
/// before its port is indexed, still goes in there, not to another.
#[test]
fn items_go_into_a_machine_whose_port_isnt_indexed_yet() {
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    on_their_way(&mut app, &line);
    let last = *line.tubes.last().unwrap();
    let nearly =
        |app: &mut App| (carried(app).iter()).any(|item| item.tube == last && item.along > 0.75);
    for _ in 0..100 {
        if nearly(&mut app) {
            break;
        }
        run_ticks(&mut app, 1);
    }
    assert!(nearly(&mut app));
    app.insert_resource(MachinePorts::default());
    run_ticks(&mut app, 2);
    let first = carried(&mut app);
    let first = first.iter().find(|item| item.tube == last).unwrap();
    assert!(first.along >= 1.0, "it's at the end");
    assert_eq!(first.to.map(|to| to.machine), Some(line.to));
    // Something that has the index built again.
    set(&mut app, IVec3::new(0, 55, 0), state("fixture:crate"));
    run_ticks(&mut app, 60);
    assert_eq!(held(&app, &[line.to], planks()), 4);
}

/// An item that gets to a machine that's frozen (out of the simulation's
/// reach) doesn't hold up the line: it goes on to another that takes it,
/// or waits there for the machine if there's none. None are made or lost.
#[test]
fn items_dont_wait_for_a_frozen_machine_if_another_takes_them() {
    use crate::simulation::Frozen;
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    on_their_way(&mut app, &line);
    let hold = app.world().resource::<BlockEntities>().get(line.to);
    let hold = hold.unwrap();
    app.world_mut().entity_mut(hold).insert(Frozen { since: 0 });
    run_ticks(&mut app, 60);
    let waiting = carried(&mut app);
    let last = *line.tubes.last().unwrap();
    assert!(waiting.iter().any(|item| item.tube == last), "{waiting:?}");
    assert_eq!(held(&app, &[line.to], planks()), 0);
    let side = line.tubes[2] + IVec3::Z;
    set(&mut app, side, state("test:hold"));
    run_ticks(&mut app, 60);
    assert_eq!(held(&app, &[side], planks()), 4);
    // And with none but the frozen one, they go in once it thaws.
    set(&mut app, side, BlockState::AIR);
    app.world_mut().entity_mut(hold).remove::<Frozen>();
    on_their_way(&mut app, &line);
    app.world_mut().entity_mut(hold).insert(Frozen { since: 0 });
    run_ticks(&mut app, 60);
    assert_eq!(held(&app, &[line.to], planks()), 0);
    app.world_mut().entity_mut(hold).remove::<Frozen>();
    // As `freeze_and_thaw` would, which thaws a whole chunk.
    app.insert_resource(crate::simulation::FrozenChunks::default());
    run_ticks(&mut app, 60);
    assert_eq!(held(&app, &[line.to], planks()), 4);
}

/// Items going opposite ways along one line pass each other: with a
/// chute at each end and holds under both ends and the middle, every
/// item gets to a hold, and the line never locks up.
#[test]
fn items_pass_each_other_both_ways() {
    let mut app = app();
    let y = 50;
    let (west, east) = (IVec3::new(0, y, -5), IVec3::new(12, y, -5));
    set(&mut app, west, state("test:chute"));
    for x in 1..12 {
        set(&mut app, IVec3::new(x, y, -5), state("fixture:tube"));
    }
    set(&mut app, east, state("test:chute"));
    let holds = [1, 6, 11].map(|x| IVec3::new(x, y - 1, -5));
    for hold in holds {
        set(&mut app, hold, state("test:hold"));
    }
    fill(&mut app, west, ItemStack::new(planks(), 20));
    fill(&mut app, east, ItemStack::new(planks(), 20));
    let mut all = holds.to_vec();
    all.extend([west, east]);
    for _ in 0..40 {
        run_ticks(&mut app, 10);
        assert_eq!(total(&mut app, &all, planks()), 40);
    }
    assert_eq!(held(&app, &holds, planks()), 40);
    assert!(carried(&mut app).is_empty());
}

/// A busy line keeps to its shortest path: items don't go round a longer
/// loop beside it just because the tubes ahead are full for a moment.
#[test]
fn a_busy_line_keeps_to_the_short_way() {
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 5);
    let mut detour = vec![IVec3::new(1, 50, -6), IVec3::new(1, 50, -7)];
    detour.extend((2..=4).map(|x| IVec3::new(x, 50, -7)));
    detour.extend([IVec3::new(5, 50, -7), IVec3::new(5, 50, -6)]);
    for &tube in &detour {
        set(&mut app, tube, state("fixture:tube"));
    }
    fill(&mut app, line.from, ItemStack::new(planks(), 30));
    for _ in 0..100 {
        run_ticks(&mut app, 2);
        let now = carried(&mut app);
        assert!(
            now.iter().all(|item| !detour.contains(&item.tube)),
            "{now:?}"
        );
    }
    assert_eq!(held(&app, &[line.to], planks()), 30);
}

/// How long the item solver takes a network tick on big networks: the
/// numbers in `docs/decisions.md`. Run it by name, with `--ignored
/// --nocapture`.
///
/// - **stuck:** chests of nine kinds of item that nothing takes, and as
///   many furnaces, on one network: nothing can move.
/// - **working:** the same, with one furnace's slots changing each tick.
/// - **backed up:** a line of tubes, an item in each, its hold full.
/// - **lost:** the same line, its hold gone.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_item_networks() {
    #[derive(Resource, Default)]
    struct Spent(Option<std::time::Instant>, Duration);
    let app = || {
        let mut app = app();
        app.init_resource::<Spent>().add_systems(
            FixedUpdate,
            (
                (|mut spent: ResMut<Spent>| spent.0 = Some(std::time::Instant::now()))
                    .before(ItemSystems),
                (|mut spent: ResMut<Spent>| {
                    let since = spent.0.take().unwrap().elapsed();
                    spent.1 += since;
                })
                .after(ItemSystems),
            )
                .in_set(NetworkTick::Solve)
                .run_if(on_network_tick),
        );
        app
    };
    let build = |app: &mut App, blocks: Vec<(IVec3, BlockState)>| {
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                for &(pos, state) in &blocks {
                    assert!(voxels.set(pos, state), "{pos} isn't loaded");
                }
            })
            .unwrap();
        run_ticks(app, 3);
    };
    // The mean of the quickest half of ten batches of ticks, so what else
    // the computer is doing counts little.
    let measure = |app: &mut App, each: &mut dyn FnMut(&mut App)| {
        let mut batches: Vec<Duration> = (0..10)
            .map(|_| {
                app.world_mut().resource_mut::<Spent>().1 = Duration::ZERO;
                for _ in 0..10 {
                    each(app);
                    run_ticks(app, 1);
                }
                app.world().resource::<Spent>().1 / 10
            })
            .collect();
        batches.sort();
        batches[..5].iter().sum::<Duration>() / 5
    };
    let tube = state("fixture:tube");
    // Back and forth in rows of 30, two apart, so it's one line.
    let path = |len: usize| -> Vec<IVec3> {
        let mut path = Vec::new();
        for row in 0.. {
            let z = row * 2 - 10;
            for i in 0..30 {
                path.push(IVec3::new(if row % 2 == 0 { i } else { 29 - i }, 50, z));
            }
            path.push(IVec3::new(if row % 2 == 0 { 29 } else { 0 }, 50, z + 1));
            if path.len() >= len {
                break;
            }
        }
        path.truncate(len);
        path
    };
    let kinds: Vec<ItemState> = (content().item_states.iter().enumerate())
        .map(|(i, _)| ItemState(i as u32))
        .filter(|&kind| {
            let furnace = content().default_state("fixture:electric_furnace").unwrap();
            let machine = content().machine(furnace).unwrap();
            let input = machine.slots.iter().position(|s| s.name == "input");
            !content().slot_group_takes(machine, input.unwrap(), kind)
                && !defaria_core::inventory::model::is_unique(content(), kind)
        })
        .take(9)
        .collect();
    for size in [50, 100, 200] {
        let mut app = app();
        let path = path(size);
        let mut blocks: Vec<(IVec3, BlockState)> = path.iter().map(|&p| (p, tube)).collect();
        blocks.extend((path.iter()).map(|&p| (p + IVec3::Y, state("test:chute"))));
        let furnaces: Vec<IVec3> = path.iter().map(|&p| p - IVec3::Y).collect();
        let furnace = state("fixture:electric_furnace");
        blocks.extend(furnaces.iter().map(|&p| (p, furnace)));
        build(&mut app, blocks);
        for &pos in &path {
            for &kind in &kinds {
                fill(&mut app, pos + IVec3::Y, ItemStack::new(kind, 64));
            }
        }
        run_ticks(&mut app, 30);
        assert!(carried(&mut app).is_empty());
        let still = measure(&mut app, &mut |_| ());
        let entity = app.world().resource::<BlockEntities>().get(furnaces[0]);
        let working = measure(&mut app, &mut |app| {
            let mut slots = app.world_mut().get_mut::<Slots>(entity.unwrap()).unwrap();
            slots.set_changed();
        });
        println!("{size} chests and furnaces: stuck {still:?}, working {working:?}");
    }
    for len in [100, 250, 500] {
        let mut app = app();
        let path = path(len);
        let end = path[len - 1] + IVec3::Y;
        let mut blocks: Vec<(IVec3, BlockState)> = path.iter().map(|&p| (p, tube)).collect();
        blocks.push((end, state("test:hold")));
        build(&mut app, blocks);
        let stone = ItemStack::new(item("fixture:stone", &[]), 50 * 9);
        fill(&mut app, end, stone);
        for (i, &at) in path.iter().enumerate() {
            let to = Destination {
                machine: end,
                face: Direction::Down,
                group: 0,
            };
            let item = Carried {
                stack: ItemStack::one(planks()),
                tube: at,
                behind: at,
                along: 1.0,
                to: Some(to),
                ahead: path[i + 1..].to_vec(),
            };
            app.world_mut().spawn((item, Transform::default()));
        }
        run_ticks(&mut app, 5);
        let backed_up = measure(&mut app, &mut |_| ());
        build(&mut app, vec![(end, BlockState::AIR)]);
        let lost = measure(&mut app, &mut |_| ());
        assert_eq!(in_tubes(&mut app, planks()), len as u64);
        println!("{len} full tubes: backed up {backed_up:?}, lost {lost:?}");
    }
}

/// Tubes fill a crate limited by weight up to it, any number of kinds, and
/// empty it again.
#[test]
fn tubes_fill_and_empty_a_crate_limited_by_weight() {
    let mut app = app();
    // Down through it: a chest above, the bin and a chest below.
    let (from, bin, to) = (
        IVec3::new(2, 56, -5),
        IVec3::new(2, 53, -5),
        IVec3::new(2, 50, -5),
    );
    set(&mut app, from, state("test:chute"));
    set(&mut app, bin, state("fixture:bin"));
    let stone = item("fixture:stone", &[]);
    let small = ["stick", "moss", "glass", "fragment", "planks"]
        .map(|id| item(&format!("fixture:{id}"), &[]));
    let entity = app.world().resource::<BlockEntities>().get(bin).unwrap();
    // All but room for two and a half stone.
    let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
    let nearly = ItemStack::new(stone, 447);
    assert_eq!(slots.0[0].insert(content(), nearly), None);
    for kind in small {
        fill(&mut app, from, ItemStack::one(kind));
    }
    fill(&mut app, from, ItemStack::new(stone, 20));
    for y in [55, 54] {
        set(&mut app, IVec3::new(2, y, -5), state("fixture:tube"));
    }
    let kinds: Vec<ItemState> = small.into_iter().chain([stone]).collect();
    let all = |app: &mut App, at: &[IVec3]| -> Vec<u64> {
        kinds.iter().map(|&kind| total(app, at, kind)).collect()
    };
    for _ in 0..200 {
        run_ticks(&mut app, 1);
        assert_eq!(all(&mut app, &[from, bin]), [1, 1, 1, 1, 1, 467]);
        assert!(slots_weight(&app, bin) <= 900.01);
    }
    for kind in small {
        assert_eq!(held(&app, &[bin], kind), 1);
    }
    assert!(slots_weight(&app, bin) > 898.0, "it's full");
    assert!(held(&app, &[from], stone) >= 18);
    assert_eq!(in_tubes(&mut app, stone), 0, "none set off to wait");

    // Out of its bottom.
    set(&mut app, from, BlockState::AIR);
    let lying = dropped(&mut app, stone);
    set(&mut app, to, state("test:hold"));
    for y in [52, 51] {
        set(&mut app, IVec3::new(2, y, -5), state("fixture:tube"));
    }
    let before = all(&mut app, &[bin, to]);
    run_ticks(&mut app, 200);
    assert_eq!(all(&mut app, &[bin, to]), before);
    assert!(held(&app, &[to], stone) > 20);
    assert_eq!(dropped(&mut app, stone), lying);
}

fn slots_weight(app: &App, pos: IVec3) -> f32 {
    slots(app, pos).0[0].weight(content())
}

/// How long the network takes over two full crates of many kinds, printed:
/// neither has anywhere to send what it holds, and one changes each tick.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_crates_of_many_kinds() {
    let pin = r#"{ name: "Pin", texture: "fixture:glass", weight: 0.4 }"#;
    let files: Vec<String> = (0..defaria_core::machine::MAX_KINDS)
        .map(|n| format!("items/pin_{n}.json5"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|path| (&**path, pin)).collect();
    let content = test_content(&files);
    let bin = content.default_state("fixture:bin").unwrap();
    let mut full = Slots::new(bin, &content).unwrap().0.remove(0);
    for n in 0..defaria_core::machine::MAX_KINDS {
        let pin = content.default_item(&format!("test:pin_{n}")).unwrap();
        assert_eq!(full.insert(&content, ItemStack::new(pin, 2)), None);
    }
    // As many kinds as there may be, and no room for more of any.
    let pin = content.default_item("test:pin_0").unwrap();
    while full.insert(&content, ItemStack::one(pin)).is_none() {}
    let ends = [end(0, PortRole::Output), end(1, PortRole::Input)];
    let mut groups = [full.clone(), full];
    let started = std::time::Instant::now();
    for _ in 0..100 {
        let mut cursor = Cursor::default();
        assert_eq!(route(&content, &mut groups, &ends, &mut cursor, 4), 0);
    }
    println!("1000 kinds, nowhere to go: {:?}", started.elapsed() / 100);
}

/// Networks and items that only look again when something's changed do
/// just what they do looking every tick: two worlds with the same random
/// edits, one told each tick that everything has changed, hold the same
/// items in the same places after every tick.
fn waiting_changes_nothing(mut dice: u64) {
    use crate::connections::BlockedFaces;
    use defaria_core::perlin::splitmix64;
    let log = item("fixture:log", &[]);
    let stone = item("fixture:stone", &[]);
    let mut apps = [app(), app()];
    apps[1].add_systems(
        FixedUpdate,
        (|mut changes: ResMut<Changes>| changes.all())
            .in_set(NetworkTick::Solve)
            .before(ItemSystems),
    );
    for app in &mut apps {
        // The same clock, whatever their building left it at.
        app.insert_resource(crate::network::NetworkClock::default());
        let overstep = app.world().resource::<Time<Fixed>>().overstep();
        app.world_mut()
            .resource_mut::<Time<Fixed>>()
            .discard_overstep(overstep);
        let line = line(app, IVec3::new(0, 50, -5), 6);
        fill(app, line.from, ItemStack::new(planks(), 200));
        fill(app, line.from, ItemStack::new(log, 100));
    }
    // Every item in a tube and in a slot.
    let snapshot = |app: &mut App| {
        let mut items: Vec<String> = (carried(app).iter())
            .map(|item| format!("{item:?}"))
            .collect();
        items.extend(
            app.world_mut()
                .query::<(&crate::block_entity::BlockEntity, &Slots)>()
                .iter(app.world())
                .map(|(block, slots)| format!("{} {slots:?}", block.pos)),
        );
        items.sort();
        items
    };
    let mut pick = |n: u64| splitmix64(&mut dice) % n;
    let mut lost = 0;
    for step in 0..120 {
        let pos = IVec3::new(1 + pick(7) as i32, 49 + pick(3) as i32, pick(3) as i32 - 6);
        let what = pick(9);
        // Now and then, the machine an item is on its way to.
        let bound = (carried(&mut apps[0]).iter()).find_map(|item| Some(item.to?.machine));
        let pos = bound.filter(|_| what == 4).unwrap_or(pos);
        let block = [
            "fixture:tube",
            "fixture:tube",
            "fixture:tube",
            "fixture:tube",
            "fixture:crate",
            "test:hold",
            "test:planks_bin",
            "test:planks_bin",
            "test:vault",
            "test:chute",
        ][pick(10) as usize];
        let (face, slot) = (Direction::ALL[pick(6) as usize], pick(9) as usize);
        let ticks = 1 + pick(12);
        for app in &mut apps {
            let entity = app.world().resource::<BlockEntities>().get(pos);
            let tube = app.world().resource::<Networks>().has(pos);
            match (what, entity) {
                (0, Some(tubes)) if tube => {
                    let mut tubes = app.world_mut().entity_mut(tubes);
                    let mut faces = tubes.get::<BlockedFaces>().copied().unwrap_or_default();
                    faces.toggle(face);
                    tubes.insert(faces);
                }
                // By hand: a slot emptied or filled.
                (1 | 2, Some(machine)) if !tube => {
                    let mut slots = app.world_mut().get_mut::<Slots>(machine).unwrap();
                    let slot = slot % slots.0[0].slots.len();
                    if slots.0[0].take(slot, 64).is_none() {
                        let stack = ItemStack::new(if what == 1 { stone } else { log }, 64);
                        slots.0[0].slots[slot] = Some(stack);
                    }
                }
                (3 | 4, _) => set(app, pos, BlockState::AIR),
                _ => set(app, pos, state(block)),
            }
        }
        for tick in 0..ticks {
            let [ours, always] = &mut apps;
            run_ticks(ours, 1);
            run_ticks(always, 1);
            let now = snapshot(ours);
            assert_eq!(now, snapshot(always), "step {step} at {pos}, tick {tick}");
            lost += carried(ours)
                .iter()
                .filter(|item| item.to.is_none())
                .count();
        }
    }
    assert!(lost > 0, "some had nowhere to go");
}

#[test]
fn waiting_changes_nothing_first() {
    waiting_changes_nothing(0);
}

#[test]
fn waiting_changes_nothing_second() {
    waiting_changes_nothing(1);
}

#[test]
fn waiting_changes_nothing_third() {
    waiting_changes_nothing(2);
}

/// An item that finds its machine full goes to another with room, though
/// nothing else on the network changes once it has.
#[test]
fn an_item_turned_away_looks_for_another_machine() {
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    let side = line.tubes[2] + IVec3::Z;
    fill(&mut app, line.from, ItemStack::one(planks()));
    for _ in 0..100 {
        run_ticks(&mut app, 1);
        if !carried(&mut app).is_empty() {
            break;
        }
    }
    assert_eq!(carried(&mut app)[0].to.unwrap().machine, line.to);
    set(&mut app, side, state("test:hold"));
    let stone = ItemStack::new(item("fixture:stone", &[]), 50 * 9);
    fill(&mut app, line.to, stone);
    run_ticks(&mut app, 100);
    assert_eq!(held(&app, &[side], planks()), 1);
}

/// A machine between two networks passes an item on in the tick it gets
/// it, though the second network was idle until then.
#[test]
fn an_idle_network_sends_on_what_another_brings_the_same_tick() {
    let mut app = app();
    let crate_at = IVec3::new(3, 50, -5);
    let from = crate_at + IVec3::Y * 3;
    set(&mut app, from, state("test:chute"));
    for up in [1, 2, -1, -2] {
        set(&mut app, crate_at + IVec3::Y * up, state("fixture:tube"));
    }
    set(&mut app, crate_at, state("fixture:crate"));
    set(&mut app, crate_at - IVec3::Y * 3, state("test:hold"));
    // Until the second has saved up for an item, and is idle.
    run_ticks(&mut app, 20);
    fill(&mut app, from, ItemStack::one(planks()));
    for _ in 0..100 {
        run_ticks(&mut app, 1);
        assert_eq!(held(&app, &[crate_at], planks()), 0, "it's sent on at once");
        if carried(&mut app)
            .iter()
            .any(|item| item.tube.y < crate_at.y)
        {
            return;
        }
    }
    panic!("it never went on");
}

/// Room in a machine that an item on one network was bound for is there
/// for another network's items once that one falls out of a broken tube,
/// though the networks are the same after as before.
#[test]
fn room_kept_for_an_item_that_fell_out_is_found() {
    let mut app = app();
    // Two lines into one hold, with room for one kind more.
    let first = line(&mut app, IVec3::new(0, 50, -5), 6);
    let hold = first.to;
    let second = hold + IVec3::X * 3;
    for x in 1..3 {
        set(&mut app, hold + IVec3::X * x, state("fixture:tube"));
    }
    let entity = app.world().resource::<BlockEntities>().get(hold).unwrap();
    let stone = ItemStack::new(item("fixture:stone", &[]), 50);
    let mut there = app.world_mut().get_mut::<Slots>(entity).unwrap();
    there.0[0].slots[..8].fill(Some(stone));
    fill(&mut app, first.from, ItemStack::one(planks()));
    for _ in 0..100 {
        run_ticks(&mut app, 1);
        if !carried(&mut app).is_empty() {
            break;
        }
    }
    set(&mut app, second, state("test:chute"));
    let log = item("fixture:log", &[]);
    fill(&mut app, second, ItemStack::one(log));
    run_ticks(&mut app, 5);
    assert_eq!(in_tubes(&mut app, log), 0, "the last slot is spoken for");
    let tube = carried(&mut app)[0].tube;
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            let before = voxels.get(tube).unwrap();
            assert!(voxels.set(tube, BlockState::AIR));
            assert!(voxels.set(tube, before));
        })
        .unwrap();
    run_ticks(&mut app, 100);
    assert_eq!(dropped(&mut app, planks()), 1);
    assert_eq!(held(&app, &[hold], log), 1);
}

/// Items picked are those a plain search of every giver, slot and taker
/// picks, without what [`route_into`] remembers of those refused.
#[test]
fn routing_picks_what_a_plain_search_does() {
    use defaria_core::perlin::splitmix64;
    let content = content();
    let kinds = [
        planks(),
        item("fixture:log", &[]),
        item("fixture:stone", &[]),
        item("fixture:pickaxe", &[]),
        item("test:flask", &[]),
    ];
    let water = |stack: &mut ItemStack, amount| {
        stack.data = defaria_core::inventory::model::ItemData::holding("fixture:water", amount);
    };
    let filters = [filter("test:wood_bin"), filter("test:planks_bin")];
    let mut dice = 7;
    let mut pick = |n: usize| (splitmix64(&mut dice) % n as u64) as usize;
    let mut most = 0;
    for round in 0..400 {
        let mut groups: Vec<SlotGroup> = (0..1 + pick(5))
            .map(|_| {
                let mut group = group(1 + pick(4), &[]);
                for slot in &mut group.slots {
                    let kind = pick(kinds.len() + 1);
                    if let Some(&kind) = kinds.get(kind) {
                        let count = if defaria_core::inventory::model::is_unique(content, kind) {
                            1
                        } else {
                            1 + pick(64)
                        };
                        let mut stack = ItemStack::new(kind, count as u32);
                        // Two of one item with different data are two kinds.
                        match kind == kinds[4] {
                            false => stack.data.wear = pick(3) as u32,
                            true => water(&mut stack, 500 * pick(3) as u64),
                        }
                        *slot = Some(stack);
                    }
                }
                // Some go by weight, with room for a few more, or none.
                if pick(3) == 0 {
                    let weight = group.weight(content).ceil() as u32;
                    group.max_weight = Some(weight + pick(8) as u32);
                }
                group.plain = pick(3) == 0;
                group
            })
            .collect();
        let roles = [PortRole::Input, PortRole::Output, PortRole::Store];
        let ends: Vec<Endpoint> = (0..2 + pick(7))
            .map(|_| Endpoint {
                filter: filters.get(pick(4)).copied(),
                room: [None, Some(1), Some(3)][pick(3)],
                ..end(pick(groups.len()), roles[pick(3)])
            })
            .collect();
        let budget = 1 + pick(12) as u32;
        let mut cursor = Cursor {
            giver: pick(8),
            taker: pick(8),
        };
        let mut plain_groups = groups.clone();
        let mut plain_rooms = groups.clone();
        let mut plain_cursor = cursor;
        let mut rooms = groups.clone();
        let moves = route_into(content, &mut groups, &mut rooms, &ends, &mut cursor, budget);
        // One item a call remembers nothing from one to the next.
        let mut left = ends.clone();
        let mut plain = Vec::new();
        while plain.len() < budget as usize {
            let one = plain_search(
                content,
                &mut plain_groups,
                &mut plain_rooms,
                &mut left,
                &mut plain_cursor,
            );
            let Some(one) = one else { break };
            plain.push(one);
        }
        let moves: Vec<_> = (moves.into_iter())
            .map(|m| (m.giver, m.taker, m.stack))
            .collect();
        assert_eq!(moves, plain, "round {round}");
        assert_eq!(groups, plain_groups, "round {round}");
        assert_eq!(rooms, plain_rooms, "round {round}");
        assert_eq!(cursor, plain_cursor, "round {round}");
        most = most.max(moves.len());
    }
    assert!(most > 6, "{most}");
}

/// The first item that can go, by the rules of the module's docs.
fn plain_search(
    content: &Content,
    groups: &mut [SlotGroup],
    rooms: &mut [SlotGroup],
    ends: &mut [Endpoint],
    cursor: &mut Cursor,
) -> Option<(usize, usize, ItemStack)> {
    let having = |gives: bool| -> Vec<usize> {
        (0..ends.len())
            .filter(|&i| match gives {
                true => ends[i].role.gives(),
                false => ends[i].role.takes(),
            })
            .collect()
    };
    let (givers, takers) = (having(true), having(false));
    if takers.is_empty() {
        return None;
    }
    let passes = |end: &Endpoint, item| end.filter.is_none_or(|filter| filter.passes(item));
    for g in (0..givers.len()).map(|g| (cursor.giver + g) % givers.len()) {
        let giver = ends[givers[g]];
        if giver.room == Some(0) {
            continue;
        }
        for slot in 0..groups[giver.group].slots.len() {
            let Some(stack) = groups[giver.group].slots[slot].clone() else {
                continue;
            };
            let stores = |t: &usize| ends[takers[*t]].role == PortRole::Store;
            let turns = (0..takers.len()).map(|t| (cursor.taker + t) % takers.len());
            let (last, first): (Vec<usize>, Vec<usize>) = turns.partition(stores);
            let found = first.into_iter().chain(last).find(|&t| {
                let taker = &ends[takers[t]];
                passes(&giver, stack.item)
                    && passes(taker, stack.item)
                    && taker.group != giver.group
                    && !(giver.role == PortRole::Store && taker.role == PortRole::Store)
                    && rooms[taker.group].room_for(content, &stack) > 0
            });
            if let Some(t) = found {
                let one = groups[giver.group].take(slot, 1).unwrap();
                let into = ends[takers[t]].group;
                assert!(rooms[into].insert(content, one.clone()).is_none());
                if let Some(room) = &mut ends[givers[g]].room {
                    *room -= 1;
                }
                *cursor = Cursor {
                    giver: (g + 1) % givers.len(),
                    taker: (t + 1) % takers.len(),
                };
                return Some((givers[g], takers[t], one));
            }
        }
    }
    None
}

/// An item waiting for an oncoming one that's lost its way (its taker
/// broken) doesn't swap with it: the other stays where it is, and nothing
/// panics or is lost.
#[test]
fn a_swap_with_an_item_gone_astray_waits() {
    use transit::{Carried, Destination};
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 2);
    let [t1, t2] = [line.tubes[0], line.tubes[1]];
    let east = Destination {
        machine: line.to,
        face: defaria_core::content::Direction::West,
        group: 0,
    };
    let west = Destination {
        machine: line.from,
        face: defaria_core::content::Direction::East,
        group: 0,
    };
    let spawn = |app: &mut App, carried: Carried| {
        app.world_mut().spawn((carried, Transform::default())).id()
    };
    // B waits at the end of t2 for t1, going west, to nowhere that takes
    // it (the chute only gives); A comes the other way.
    spawn(
        &mut app,
        Carried {
            stack: ItemStack::one(planks()),
            tube: t2,
            behind: line.to,
            along: 1.0,
            to: Some(west),
            ahead: vec![t1],
        },
    );
    spawn(
        &mut app,
        Carried {
            stack: ItemStack::one(planks()),
            tube: t1,
            behind: line.from,
            along: 0.9,
            to: Some(east),
            ahead: vec![t2],
        },
    );
    run_ticks(&mut app, 40);
    assert_eq!(total(&mut app, &[line.from, line.to], planks()), 2);
}

#[test]
fn changing_an_input_filter_by_wrench_rechecks_items_already_in_tubes() {
    use defaria_core::{
        content::Direction,
        machine::sides::{Side, Sides},
    };
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    let state = state("test:turner");
    let machine = content().machine(state).unwrap();
    let kind = content().network("fixture:item").unwrap();
    assert_eq!(machine.routes(kind).len(), 2);
    set(&mut app, line.to, state);
    let entity = app
        .world()
        .resource::<BlockEntities>()
        .get(line.to)
        .unwrap();
    let change = |app: &mut App, from| {
        let mut sides = app.world_mut().get_mut::<Sides>(entity).unwrap();
        assert!(sides.set(
            machine,
            Side {
                kind,
                face: Direction::West,
                source: Some((from, PortRole::Input))
            }
        ));
        app.update();
    };
    change(&mut app, Direction::North);
    on_their_way(&mut app, &line);
    change(&mut app, Direction::South);
    run_ticks(&mut app, 80);
    assert_eq!(held(&app, &[line.to], planks()), 0);
    assert_eq!(total(&mut app, &[line.from], planks()), 4);
    change(&mut app, Direction::North);
    run_ticks(&mut app, 80);
    assert_eq!(held(&app, &[line.to], planks()), 4);
}

#[test]
fn a_waiting_item_stays_at_the_end_of_its_tube_in_json5() {
    let item = transit::Carried {
        stack: ItemStack::new(planks(), 1),
        tube: IVec3::ZERO,
        behind: IVec3::X,
        along: 1.,
        to: None,
        ahead: vec![],
    };
    let text = json5::to_string(&transit::save(content(), &item).unwrap()).unwrap();
    let data = json5::from_str(&text).unwrap();
    assert_eq!(transit::load(content(), &data).unwrap().along, 1.);
}

/// Storage told to keep only some kinds gets those first, up to the most
/// it's told, and storage told nothing takes the rest.
#[test]
fn items_go_to_the_storage_thats_for_them() {
    use defaria_core::machine::Keep;
    let store = content().machine(state("fixture:store")).unwrap();
    let stone = item("fixture:stone", &[]);
    let told = |keep: Keep| Orders {
        keep: [("items".into(), keep)].into(),
        ..default()
    };
    let only_stone = told(Keep {
        only: Some(vec![stone]),
        most: Some(20),
        ..default()
    });
    let to = |group: usize, orders| Endpoint {
        machine: Some((store, 0)),
        orders,
        ..end(group, PortRole::Input)
    };
    let mut groups = [
        group(9, &[(stone, 30), (planks(), 30)]),
        group(9, &[]),
        group(9, &[]),
    ];
    // The one told nothing is first in line: it's its turn all the same.
    let ends = [
        end(0, PortRole::Output),
        to(1, None),
        to(2, Some(&only_stone)),
    ];
    let mut cursor = Cursor::default();
    assert_eq!(route(content(), &mut groups, &ends, &mut cursor, 100), 60);
    let held = |groups: &[SlotGroup], at: usize, item| count(&groups[at..=at], item);
    assert_eq!(held(&groups, 2, stone), 20, "up to the most it's told");
    assert_eq!(held(&groups, 2, planks()), 0);
    assert_eq!(held(&groups, 1, stone), 10);
    assert_eq!(held(&groups, 1, planks()), 30);

    // With nowhere else to go, what's too many stays where it is.
    let mut groups = [group(9, &[(stone, 30)]), group(9, &[])];
    let ends = [end(0, PortRole::Output), to(1, Some(&only_stone))];
    assert_eq!(route(content(), &mut groups, &ends, &mut cursor, 100), 20);
    assert_eq!(held(&groups, 0, stone), 10);
}

/// A machine whose recipes are chosen is brought nothing until it's told
/// what to make, then what that takes, and no more than some ahead.
#[test]
fn a_machine_is_brought_what_its_told_to_make() {
    let assembler = content().machine(state("fixture:assembler")).unwrap();
    let oak = item("fixture:planks", &[("wood", "fixture:oak")]);
    let birch = item("fixture:planks", &[("wood", "fixture:birch")]);
    let brought = |orders: &Orders| {
        let mut groups = [group(9, &[(birch, 64), (oak, 64)]), group(4, &[])];
        let taker = Endpoint {
            machine: Some((assembler, 0)),
            orders: Some(orders),
            ..end(1, PortRole::Input)
        };
        let ends = [end(0, PortRole::Output), taker];
        route(content(), &mut groups, &ends, &mut Cursor::default(), 200);
        [birch, oak].map(|item| count(&groups[1..], item))
    };
    assert_eq!(brought(&Orders::default()), [0, 0]);
    let sticks = Orders {
        make: vec!["fixture:sticks[wood=fixture:oak]".into()],
        ..default()
    };
    // (Two each, and its `ahead` is 8.)
    assert_eq!(brought(&sticks), [0, 16]);
}

/// A worn part, which the machine doesn't take, leaves the new ones behind
/// it free to go, and alone is said to be wanted nowhere.
#[test]
fn a_worn_part_holds_up_no_new_ones() {
    let assembler = content().machine(state("fixture:assembler")).unwrap();
    let recipe = (content().recipes_of(&["hand".into()]))
        .find(|recipe| recipe.id.starts_with("fixture:chainsaw"))
        .unwrap();
    let chain = (recipe.inputs.iter())
        .find_map(|input| match input {
            RecipeInput::Item { items, .. } if is_unique(content(), items[0]) => Some(items[0]),
            _ => None,
        })
        .unwrap();
    let orders = Orders {
        make: vec![recipe.id.clone()],
        ..default()
    };
    let new = ItemStack::one(chain);
    let mut worn = new.clone();
    worn.data.wear = 1;
    for there in [[&worn, &new], [&new, &worn]] {
        let mut from = group(2, &[]);
        from.slots = there.map(|stack| Some(stack.clone())).to_vec();
        let to = Slots::new(state("fixture:assembler"), content()).unwrap().0[0].clone();
        let mut groups = [from, to];
        let taker = Endpoint {
            machine: Some((assembler, 0)),
            orders: Some(&orders),
            ..end(1, PortRole::Input)
        };
        let ends = [end(0, PortRole::Output), taker];
        assert_eq!(
            route(content(), &mut groups, &ends, &mut Cursor::default(), 9),
            1
        );
        let left: Vec<_> = groups[0].slots.iter().flatten().collect();
        assert_eq!(left, [&worn]);
        let unsent = to_send(content(), &groups, &ends).unwrap();
        assert!(!unsent.wanted);
    }
}

/// An item waiting beside storage that's kept to other kinds goes in once
/// the player has it take any.
#[test]
fn a_waiting_item_goes_in_once_storage_is_told_to_take_it() {
    use defaria_core::machine::Keep;
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 3);
    on_their_way(&mut app, &line);
    set(&mut app, line.to, BlockState::AIR);
    // Closed to what's coming before it can go in.
    let side_tube = line.tubes[1] + IVec3::Z;
    let side = side_tube + IVec3::Z;
    set(&mut app, side, state("fixture:store"));
    let store = app.world().resource::<BlockEntities>().get(side).unwrap();
    let keep = Keep {
        only: Some(vec![item("fixture:stone", &[])]),
        ..default()
    };
    let orders = |app: &mut App, keep: Option<Keep>| {
        let mut orders = app.world_mut().get_mut::<Orders>(store).unwrap();
        orders.keep = keep
            .map(|keep| ("items".into(), keep))
            .into_iter()
            .collect();
    };
    orders(&mut app, Some(keep));
    set(&mut app, side_tube, state("fixture:tube"));
    run_ticks(&mut app, 60);
    assert_eq!(held(&app, &[side], planks()), 0);
    assert!(in_tubes(&mut app, planks()) > 0);
    orders(&mut app, None);
    run_ticks(&mut app, 100);
    assert_eq!(held(&app, &[side], planks()), 4);
    assert_eq!(in_tubes(&mut app, planks()), 0);
}

/// Items that lose their machine on the way go to storage that's for them
/// before storage that takes anything, however near that is.
#[test]
fn items_turned_away_go_to_the_storage_thats_for_them() {
    use defaria_core::machine::Keep;
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    on_their_way(&mut app, &line);
    // The near one's told nothing, the far one to keep planks.
    let [near, far] = [2, 5].map(|i| line.tubes[i] + IVec3::Z * 2);
    for side in [near, far] {
        set(&mut app, side, state("fixture:store"));
    }
    let store = app.world().resource::<BlockEntities>().get(far).unwrap();
    let keep = Keep {
        only: Some(vec![planks()]),
        ..default()
    };
    let mut orders = app.world_mut().get_mut::<Orders>(store).unwrap();
    orders.keep.insert("items".into(), keep);
    // Joined up as the hold goes.
    let joins = [near, far].map(|side| side - IVec3::Z);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(line.to, BlockState::AIR);
            for join in joins {
                voxels.set(join, state("fixture:tube"));
            }
        })
        .unwrap();
    run_ticks(&mut app, 150);
    assert_eq!(held(&app, &[far], planks()), 4);
    assert_eq!(held(&app, &[near], planks()), 0);
}

/// What's on its way to storage down a tube counts towards the most it's
/// told to hold.
#[test]
fn the_most_counts_whats_on_its_way() {
    use defaria_core::machine::Keep;
    let mut app = app();
    let line = line(&mut app, IVec3::new(0, 50, -5), 6);
    // Down into the store's top from over it.
    set(&mut app, line.to, BlockState::AIR);
    set(&mut app, line.to, state("fixture:tube"));
    let store_at = line.to - IVec3::Y;
    set(&mut app, store_at, state("fixture:store"));
    let store = (app.world().resource::<BlockEntities>())
        .get(store_at)
        .unwrap();
    let mut orders = app.world_mut().get_mut::<Orders>(store).unwrap();
    let keep = Keep {
        most: Some(3),
        ..default()
    };
    orders.keep.insert("items".into(), keep);
    fill(&mut app, line.from, ItemStack::new(planks(), 20));
    run_ticks(&mut app, 400);
    assert_eq!(held(&app, &[store_at], planks()), 3);
    assert_eq!(held(&app, &[line.from], planks()), 17);
}
