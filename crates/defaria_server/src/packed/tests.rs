use std::sync::OnceLock;

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use super::*;
use crate::{
    block_entity::{BlockEntityPlugin, RegisterBlockEntityPart, SavedParts},
    burner::BurnerPlugin,
    connections::{BlockedFaces, ConnectionsPlugin},
    dropped_item::DroppedItem,
    durability::DurabilityPlugin,
    fluid_network::PipeFluid,
    machine::MachinePlugin,
    mining::{HitFilter, HitLanded, IncomingHit, IncomingHits, MiningPlugin},
    network::{NetworkCorePlugin, energy::EnergyReport},
    recipe::RecipePlugin,
    support::SupportPlugin,
    testing::world_app,
};
use defaria_core::{
    block_entity::Value,
    game_mode::GameMode,
    inventory::{
        Inventory,
        saved::{load_stack, save_stack},
    },
    machine::{
        Burning, EnergyBuffer, MachineStatus, Slots, Tanks,
        sides::{Side, Sides},
    },
    mining::{Blocked, HitBlocked},
    recipe::RecipeProgress,
    testing::test_content,
    world::Voxels,
};

const POS: IVec3 = IVec3::new(3, 50, -5);

/// The fixture, with a `bin` that breaks into planks rather than itself.
fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| {
        test_content(&[
            (
                "blocks/bin.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, weight: 3,
                     hardness: 1.5, machine: { slots: { items: 2 } },
                     drops: [{ item: "fixture:planks", count: 2 }] }"#,
            ),
            (
                "blocks/shelf.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, weight: 1,
                     hardness: 1, machine: { slots: { items: 2 } },
                     support: { solid: true }, drops_unsupported: true }"#,
            ),
            (
                "blocks/cell.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:battery_side" }, weight: 1,
                     hardness: 1, machine: { energy: { capacity: 2000 } },
                     support: { solid: true } }"#,
            ),
        ])
    })
}

/// The hits to land next, and what became of those that have.
#[derive(Resource, Default)]
struct Hits {
    next: Vec<IncomingHit>,
    blocked: Vec<Blocked>,
    landed: usize,
}

fn app() -> App {
    let mut app = world_app(content().clone())
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            BurnerPlugin,
            RecipePlugin,
            MiningPlugin,
            SupportPlugin,
            DurabilityPlugin,
        ))
        // The machines report what they make and use, with no solver to read
        // it, from the first tick, which can come as the world loads.
        .resource(EnergyReport::default())
        .build();
    app.init_resource::<Hits>().add_systems(
        Update,
        (
            (|mut hits: ResMut<Hits>, mut incoming: ResMut<IncomingHits>| {
                incoming.0.append(&mut hits.next);
            })
            .in_set(HitFilter),
            (|mut hits: ResMut<Hits>,
              mut blocked: MessageReader<HitBlocked>,
              mut landed: MessageReader<HitLanded>| {
                hits.blocked.extend(blocked.read().map(|hit| hit.why));
                hits.landed += landed.read().count();
            })
            .after(defaria_core::mining::MiningSystems),
        ),
    );
    app
}

/// Someone who can carry `max_weight`, with nothing.
fn player(app: &mut App, max_weight: f32, mode: GameMode) -> Entity {
    let inventory = Inventory::new().with_max_weight(max_weight);
    app.world_mut().spawn((inventory, mode)).id()
}

fn set(app: &mut App, pos: IVec3, id: &str) {
    let state = content().default_state(id).unwrap();
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(pos, state)))
        .unwrap();
    app.update();
    app.update();
}

fn get(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

fn entity(app: &App, pos: IVec3) -> Entity {
    app.world().resource::<BlockEntities>().get(pos).unwrap()
}

fn part<P: Component + Clone>(app: &App, pos: IVec3) -> P {
    app.world().get::<P>(entity(app, pos)).unwrap().clone()
}

fn edit<P: Component<Mutability = bevy::ecs::component::Mutable>>(
    app: &mut App,
    change: impl FnOnce(&mut P),
) {
    let entity = entity(app, POS);
    change(&mut app.world_mut().get_mut::<P>(entity).unwrap());
}

/// Puts `stack` in the block at [`POS`]'s first slot group.
fn put(app: &mut App, stack: ItemStack) {
    edit::<Slots>(app, |slots| {
        assert_eq!(slots.0[0].insert(content(), stack), None);
    });
}

fn stack(id: &str, count: u32) -> ItemStack {
    ItemStack::new(content().default_item(id).unwrap(), count)
}

fn hit(app: &mut App, by: Entity, damage: f32) -> IncomingHit {
    IncomingHit {
        player: by,
        pos: POS,
        part: 0,
        state: get(app, POS),
        item: None,
        copy: None,
        damage,
        wear: 1,
        blocked: None,
        heat: 0.0,
        seconds: 0.25,
        creative: app.world().get::<GameMode>(by).unwrap().is_creative(),
    }
}

/// `by` hits the block at [`POS`].
fn strike(app: &mut App, by: Entity, damage: f32) {
    let hit = hit(app, by, damage);
    app.world_mut().resource_mut::<Hits>().next.push(hit);
    app.update();
}

fn carried(app: &App, by: Entity) -> Vec<ItemStack> {
    let inventory = app.world().get::<Inventory>(by).unwrap();
    inventory.entries().to_vec()
}

/// Everything lying in the world.
fn lying(app: &mut App) -> Vec<ItemStack> {
    let mut items = app.world_mut().query::<&DroppedItem>();
    items
        .iter(app.world())
        .map(|item| item.stack.clone())
        .collect()
}

/// Places the only thing `by` carries at [`POS`], as `block_edit` does.
fn place(app: &mut App, by: Entity) {
    let [stack] = &carried(app, by)[..] else {
        panic!("carrying one thing");
    };
    let stack = stack.clone();
    let state = content().item_state(stack.item).unwrap().block.unwrap();
    let mut inventory = app.world_mut().get_mut::<Inventory>(by).unwrap();
    assert!(inventory.remove_kind(&stack, 1));
    let placed = &mut app.world_mut().resource_mut::<PlacedContents>().0;
    placed.insert(POS, stack);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(POS, state)))
        .unwrap();
    app.update();
}

/// A machine's sides as set with a wrench go with it, though it's empty, and
/// are as they were when it's put down.
#[test]
fn a_crate_keeps_its_sides() {
    let mut app = app();
    set(&mut app, POS, "fixture:crate");
    let machine = content().machine(get(&mut app, POS)).unwrap();
    let kind = machine.side_kinds().next().unwrap();
    let port = machine.ports.iter().find(|port| port.network == kind);
    let closed = Side {
        kind,
        face: machine.local_face(port.unwrap().face),
        source: None,
    };
    edit::<Sides>(&mut app, |sides| assert!(sides.set(machine, closed)));
    let before = part::<Sides>(&app, POS);
    assert_ne!(before, Sides::default());

    let by = player(&mut app, 500.0, GameMode::Survival);
    strike(&mut app, by, 100.0);
    let [crate_] = &carried(&app, by)[..] else {
        panic!("one crate")
    };
    assert!(crate_.data.packed.as_ref().unwrap().about.is_only_sides());
    place(&mut app, by);
    assert_eq!(part::<Sides>(&app, POS), before);
}

/// A forge taken up partway through a smelt goes on from there when it's
/// put down again: its items, fire, charge and recipe are all as they were,
/// through a save of the item too, and nothing of it's left where it was.
#[test]
fn a_forge_goes_on_with_its_smelt() {
    let mut app = app();
    set(&mut app, POS, "fixture:forge");
    let ore = content().item("fixture:stone").unwrap();
    let ore = ore.state(&[("ore", "fixture:iron")]).unwrap();
    edit::<Slots>(&mut app, |slots| {
        for (group, stack) in [
            ("input", ItemStack::new(ore, 5)),
            ("fuel", stack("fixture:log", 7)),
        ] {
            let group = slots.group_mut(group).unwrap();
            assert_eq!(group.insert(content(), stack), None);
        }
    });
    // Until it's some way into one.
    for _ in 0..100_000 {
        app.update();
        if part::<RecipeProgress>(&app, POS).ticks >= 5 {
            break;
        }
    }
    let was = (
        part::<Slots>(&app, POS),
        part::<Burning>(&app, POS),
        part::<EnergyBuffer>(&app, POS),
        part::<RecipeProgress>(&app, POS),
    );
    assert!(was.1.is_lit() && was.3.recipe.is_some(), "{was:?}");
    // Nothing more runs until it's compared.
    let running = app.world_mut().remove_resource::<TimeUpdateStrategy>();
    app.insert_resource(TimeUpdateStrategy::ManualDuration(
        std::time::Duration::ZERO,
    ));

    let miner = player(&mut app, 1000.0, GameMode::Survival);
    strike(&mut app, miner, 100.0);
    assert!(get(&mut app, POS).is_air());
    assert_eq!(lying(&mut app), []);
    let [taken] = &carried(&app, miner)[..] else {
        panic!("one forge");
    };
    let saved = save_stack(content(), taken).unwrap();
    let back = load_stack(content(), &saved, "a test").unwrap().unwrap();
    assert_eq!(&back, taken);
    let about = &taken.data.packed.as_ref().unwrap().about;
    assert!(about.items.iter().any(|inside| inside.item == ore));
    assert!(about.working, "one more has gone in");
    assert!(about.own, "its fire");

    // The one read back is the one put down.
    let mut inventory = app.world_mut().get_mut::<Inventory>(miner).unwrap();
    *inventory = Inventory::new();
    inventory.add(content(), back);
    place(&mut app, miner);
    assert_eq!(part::<Slots>(&app, POS), was.0);
    assert_eq!(part::<Burning>(&app, POS), was.1);
    assert_eq!(part::<EnergyBuffer>(&app, POS), was.2);
    let now = part::<RecipeProgress>(&app, POS);
    let how_far = |of: &RecipeProgress| (of.recipe.clone(), of.ticks, of.total);
    assert_eq!(how_far(&now), how_far(&was.3));
    assert_eq!(carried(&app, miner), []);
    // And it's to be saved with its chunk.
    let saved = &app.world().get::<SavedParts>(entity(&app, POS)).unwrap().0;
    assert!(saved.contains_key("recipe") && saved.contains_key("slots"));

    // It carries on from there: one ingot, for the ore it had taken.
    let count = |app: &App, group: &str| {
        let slots = part::<Slots>(app, POS);
        slots.group(group).unwrap().total()
    };
    let left = count(&app, "input");
    app.insert_resource(running.unwrap());
    for _ in 0..100_000 {
        app.update();
        if count(&app, "output") > 0 {
            break;
        }
        let now = part::<RecipeProgress>(&app, POS);
        assert!(now.ticks >= was.3.ticks, "it began again");
    }
    let next = u64::from(part::<RecipeProgress>(&app, POS).recipe.is_some());
    assert_eq!(
        (count(&app, "output"), count(&app, "input") + next),
        (1, left)
    );
}

/// What belongs to where a block stands stays there, or there'd be two of a
/// pipe's fluid, which its network spills; and what isn't worth keeping one
/// apart for goes only beside something that is.
#[test]
fn some_parts_dont_make_it_loaded() {
    let mut app = app();
    app.register_block_entity_part::<PipeFluid>()
        .register_block_entity_part::<BlockedFaces>();
    set(&mut app, POS, "fixture:pipe");
    let packs = |app: &mut App| {
        let state = get(app, POS);
        pack(app.world(), POS, state)
    };
    let pipe = entity(&app, POS);
    let water = defaria_core::fluid::FluidAmount {
        fluid: "fixture:water".into(),
        amount: 300,
    };
    let mut pipe = app.world_mut().entity_mut(pipe);
    pipe.insert((PipeFluid(vec![water]), BlockedFaces(1)));
    assert_eq!(packs(&mut app), None);

    set(&mut app, POS, "fixture:forge");
    let ash = Burning {
        total: 10,
        heat: 1,
        ..Burning::default()
    };
    let forge = entity(&app, POS);
    let status = MachineStatus::of("Waiting");
    app.world_mut().entity_mut(forge).insert((ash, status));
    assert_eq!(packs(&mut app), None);
    edit::<EnergyBuffer>(&mut app, |energy| energy.stored = 5);
    let packed = packs(&mut app).expect("it's charged");
    let parts: Vec<&str> = packed.contents.parts.keys().map(String::as_str).collect();
    assert_eq!(parts, ["burning", "energy", "status"]);
}

/// Hits on a block too heavy to carry don't wear the tool, as those on it
/// did while it was light enough.
#[test]
fn blocked_hits_dont_wear_the_tool() {
    let mut app = app();
    let miner = player(&mut app, 50.0, GameMode::Survival);
    let mut inventory = app.world_mut().get_mut::<Inventory>(miner).unwrap();
    inventory.add(content(), stack("fixture:pickaxe", 1));
    let pickaxe = inventory.entries()[0].clone();
    set(&mut app, POS, "fixture:crate");
    let mine = |app: &mut App| {
        let hit = IncomingHit {
            item: Some(pickaxe.item),
            copy: pickaxe.data.copy,
            ..hit(app, miner, 0.1)
        };
        app.world_mut().resource_mut::<Hits>().next.push(hit);
        app.update();
        carried(app, miner)[0].data.wear
    };
    let worn = mine(&mut app);
    assert!(worn > 0);
    let stone = stack("fixture:stone", 1).weight(content());
    put(
        &mut app,
        stack("fixture:stone", (60.0 / stone).ceil() as u32),
    );
    assert_eq!((mine(&mut app), mine(&mut app)), (worn, worn));
}

/// A tank's fluid and a battery's charge go with them, and weigh what they
/// do.
#[test]
fn fluid_and_charge_go_along() {
    let mut app = app();
    let miner = player(&mut app, 10_000.0, GameMode::Survival);
    set(&mut app, POS, "fixture:tank");
    edit::<Tanks>(&mut app, |tanks| {
        assert_eq!(tanks.0[0].fill("fixture:water", 3500), 3500);
    });
    app.update();
    strike(&mut app, miner, 100.0);
    let tank = carried(&app, miner).remove(0);
    let empty = stack("fixture:tank", 1).weight(content());
    assert!(tank.weight(content()) > empty);
    place(&mut app, miner);
    let tanks = part::<Tanks>(&app, POS);
    assert_eq!(tanks.total("fixture:water"), 3500);

    let mut app = self::app();
    let miner = player(&mut app, 10_000.0, GameMode::Survival);
    set(&mut app, POS, "fixture:battery");
    edit::<EnergyBuffer>(&mut app, |energy| energy.stored = 1234);
    strike(&mut app, miner, 100.0);
    let about = &carried(&app, miner)[0].data.packed.clone().unwrap().about;
    assert_eq!(about.energy, 1234);
    place(&mut app, miner);
    assert_eq!(part::<EnergyBuffer>(&app, POS).stored, 1234);
}

/// What holds nothing is a plain item, which stacks.
#[test]
fn empty_crates_stack() {
    let mut app = app();
    let miner = player(&mut app, 1000.0, GameMode::Survival);
    for _ in 0..2 {
        set(&mut app, POS, "fixture:crate");
        strike(&mut app, miner, 100.0);
    }
    assert_eq!(carried(&app, miner), [stack("fixture:crate", 2)]);
}

/// A crate with something in it goes on keeping what it was told to, and an
/// empty one is as plain as any other.
#[test]
fn a_crate_keeps_to_what_its_told() {
    use defaria_core::machine::{Keep, Orders};
    let mut app = app();
    let by = player(&mut app, 1000.0, GameMode::Survival);
    let keep = Keep {
        most: Some(5),
        ..default()
    };
    let tell = |app: &mut App| {
        set(app, POS, "fixture:store");
        edit::<Orders>(app, |orders| {
            orders.keep.insert("items".into(), keep.clone());
        });
    };
    tell(&mut app);
    put(&mut app, stack("fixture:stone", 3));
    strike(&mut app, by, 100.0);
    place(&mut app, by);
    assert_eq!(part::<Orders>(&app, POS).keep["items"], keep);

    let mut app = self::app();
    let by = player(&mut app, 1000.0, GameMode::Survival);
    tell(&mut app);
    strike(&mut app, by, 100.0);
    set(&mut app, POS, "fixture:store");
    strike(&mut app, by, 100.0);
    assert_eq!(carried(&app, by), [stack("fixture:store", 2)]);
}

/// A crate that's too heavy with what's in it can't be started on: a hit
/// does no damage and costs nothing, and says what it weighs and what
/// there's room for. One a tube fills while it's being mined is as it was
/// from then on, and gives way again once it's lighter.
#[test]
fn a_crate_too_heavy_to_carry_cant_be_started_on() {
    let mut app = app();
    let miner = player(&mut app, 20.0, GameMode::Survival);
    let stone = stack("fixture:stone", 1).weight(content());
    let too_many = (25.0 / stone).ceil() as u32;
    set(&mut app, POS, "fixture:crate");
    put(&mut app, stack("fixture:stone", too_many));
    strike(&mut app, miner, 0.5);
    let damage = |app: &mut App| {
        let damage = move |voxels: Voxels| voxels.damage(POS)[0];
        app.world_mut().run_system_once(damage).unwrap()
    };
    assert_eq!(damage(&mut app), 0);
    let hits = std::mem::take(&mut *app.world_mut().resource_mut::<Hits>());
    let [Blocked::TooHeavy { weight, room }] = hits.blocked[..] else {
        panic!("{:?}", hits.blocked);
    };
    let all = 3.0 + stone * too_many as f32;
    assert!((weight - all).abs() < 0.01 && (room - 20.0).abs() < 0.01);
    assert_eq!(hits.landed, 0, "nothing wears");

    // Light enough: it takes damage.
    edit::<Slots>(&mut app, |slots| {
        slots.0[0].slots.fill(None);
    });
    strike(&mut app, miner, 0.5);
    let partway = damage(&mut app);
    assert!(partway > 0);
    // Filled before the hit that would break it.
    put(&mut app, stack("fixture:stone", too_many));
    strike(&mut app, miner, 100.0);
    assert_eq!(damage(&mut app), partway);
    assert!(carried(&app, miner).is_empty());
    let hits = std::mem::take(&mut *app.world_mut().resource_mut::<Hits>());
    assert_eq!((hits.landed, hits.blocked.len()), (1, 1));
    assert_eq!(part::<Slots>(&app, POS).total(), u64::from(too_many));
    // And emptied again.
    edit::<Slots>(&mut app, |slots| {
        slots.0[0].take(0, too_many - 1);
    });
    strike(&mut app, miner, 100.0);
    let about = &carried(&app, miner)[0].data.packed.clone().unwrap().about;
    assert_eq!(about.count(), 1);
}

/// A full stack of empty crates does not have to fit another one:
/// the loaded crate takes its own entry.
#[test]
fn a_loaded_crate_fits_beside_a_full_stack_of_empty_ones() {
    let mut app = app();
    let miner = player(&mut app, f32::MAX, GameMode::Survival);
    let empty = stack("fixture:crate", u32::MAX);
    let mut inventory = app.world_mut().get_mut::<Inventory>(miner).unwrap();
    assert!(inventory.add(content(), empty.clone()).is_none());
    set(&mut app, POS, "fixture:crate");
    put(&mut app, stack("fixture:stone", 1));
    strike(&mut app, miner, 0.5);
    let hits = app.world().resource::<Hits>();
    assert_eq!(hits.landed, 1);
    assert!(hits.blocked.is_empty());
    strike(&mut app, miner, 100.0);
    let items = carried(&app, miner);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0], empty);
    assert!(items[1].is_loaded());
}

/// Two players breaking a crate on one frame get one crate between them,
/// and what reaches it once it's broken spills.
#[test]
fn a_crate_is_only_taken_once() {
    let mut app = app();
    let [a, b] = [0, 1].map(|_| player(&mut app, 1000.0, GameMode::Survival));
    set(&mut app, POS, "fixture:crate");
    put(&mut app, stack("fixture:stone", 9));
    let hits = [a, b].map(|by| hit(&mut app, by, 100.0));
    app.world_mut().resource_mut::<Hits>().next.extend(hits);
    // Between the break and the end of the frame.
    app.add_systems(
        Update,
        (|index: Res<BlockEntities>, mut slots: Query<&mut Slots>| {
            if let Some(mut slots) = index.get(POS).and_then(|e| slots.get_mut(e).ok()) {
                assert_eq!(slots.total(), 0, "it's been emptied");
                slots.0[0].insert(content(), stack("fixture:glass", 2));
            }
        })
        .after(defaria_core::mining::MiningSystems)
        .before(crate::block_entity::BlockEntitySystems),
    );
    app.update();
    let all = [carried(&app, a), carried(&app, b)].concat();
    assert_eq!(all.len(), 1);
    let about = &all[0].data.packed.as_ref().unwrap().about;
    assert_eq!(about.count(), 9);
    assert_eq!(lying(&mut app), [stack("fixture:glass", 2)]);
}

/// In creative a crate with things in it is taken up too, and an empty one
/// gives nothing, as ever.
#[test]
fn creative_takes_up_only_whats_loaded() {
    let mut app = app();
    let miner = player(&mut app, f32::MAX, GameMode::Creative);
    set(&mut app, POS, "fixture:crate");
    strike(&mut app, miner, f32::INFINITY);
    assert_eq!(carried(&app, miner), []);
    set(&mut app, POS, "fixture:crate");
    put(&mut app, stack("fixture:stone", 9));
    strike(&mut app, miner, f32::INFINITY);
    assert_eq!(carried(&app, miner).len(), 1);
    assert_eq!(lying(&mut app), []);
}

/// One that breaks into something else spills what it holds, as before.
#[test]
fn what_gives_no_item_of_its_own_spills() {
    let mut app = app();
    let miner = player(&mut app, 1000.0, GameMode::Survival);
    set(&mut app, POS, "test:bin");
    put(&mut app, stack("fixture:stone", 9));
    strike(&mut app, miner, 100.0);
    assert_eq!(carried(&app, miner), [stack("fixture:planks", 2)]);
    assert_eq!(lying(&mut app), [stack("fixture:stone", 9)]);
}

/// A crate placed with things in it that's gone again before its block
/// entity's made leaves them, as the item it was.
#[test]
fn contents_with_no_block_to_go_in_drop() {
    let mut app = app();
    let miner = player(&mut app, 1000.0, GameMode::Survival);
    set(&mut app, POS, "fixture:crate");
    put(&mut app, stack("fixture:stone", 9));
    strike(&mut app, miner, 100.0);
    let loaded = carried(&app, miner).remove(0);
    let crate_ = content().default_state("fixture:crate").unwrap();
    let placed = &mut app.world_mut().resource_mut::<PlacedContents>().0;
    placed.insert(POS, loaded.clone());
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            assert!(voxels.set(POS, crate_));
            assert!(voxels.set(POS, BlockState::AIR));
        })
        .unwrap();
    app.update();
    assert_eq!(lying(&mut app), [loaded]);
}

/// Only what's not as it is in a new one is kept, and a new block's own
/// data is one of the things that can change.
#[test]
fn a_blocks_own_data_goes_along() {
    let content = test_content(&[(
        "blocks/counter.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:lamp" },
             block_entity: { data: { count: 0 } } }"#,
    )]);
    let state = content.default_state("test:counter").unwrap();
    let mut app = world_app(content).plugins(BlockEntityPlugin).build();
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(POS, state)))
        .unwrap();
    app.update();
    assert_eq!(pack(app.world(), POS, state), None);
    let changed = Value::Int(3);
    edit::<crate::block_entity::BlockData>(&mut app, |data| {
        data.0.insert("count".into(), changed.clone());
    });
    let packed = pack(app.world(), POS, state).unwrap();
    let data = packed.contents.parts["data"].value.as_table().unwrap();
    assert_eq!(data["count"], changed);
    let about = &packed.about;
    assert!(about.is_bare() && !about.working && !about.sides);
    assert!(about.own, "but there's something");
    empty(app.world_mut(), POS, state);
    assert_eq!(pack(app.world(), POS, state), None);
}

/// What a script breaks with its drops lies there with what it held, and
/// nothing of it spills besides.
#[test]
fn what_scripts_break_drops_with_whats_in_it() {
    let mut app = app();
    set(&mut app, POS, "fixture:crate");
    put(&mut app, stack("fixture:glass", 12));
    let state = get(&mut app, POS);
    app.world_mut()
        .run_system_once(move |mut commands: Commands, mut voxels: Voxels| {
            crate::dropped_item::drop_block(&mut commands, content(), POS, state, &mut 1);
            assert!(voxels.set(POS, BlockState::AIR));
        })
        .unwrap();
    app.update();
    let [crate_] = &lying(&mut app)[..] else {
        panic!("only the crate");
    };
    let about = &crate_.data.packed.as_ref().unwrap().about;
    assert_eq!((about.count(), about.items.len()), (12, 1));
}

/// One placed as what it stands on is broken, on the same frame, lies there
/// with what's in it, and there's no other.
#[test]
fn one_placed_on_a_block_being_broken_is_the_only_one() {
    let mut app = app();
    let (below, state) = (
        POS - IVec3::Y,
        content().default_state("test:shelf").unwrap(),
    );
    set(&mut app, below, "fixture:stone");
    set(&mut app, POS, "test:shelf");
    put(&mut app, stack("fixture:glass", 12));
    let packed = pack(app.world(), POS, state);
    let mut full = stack("test:shelf", 1);
    full.data.packed = packed;
    app.world_mut().run_system_once(clear).unwrap();
    app.update();
    app.update();
    for item in lying_entities(&mut app) {
        app.world_mut().despawn(item);
    }

    let miner = player(&mut app, 1000.0, GameMode::Survival);
    let hit = IncomingHit {
        pos: below,
        state: block_state("fixture:stone"),
        ..hit(&mut app, miner, 100.0)
    };
    app.world_mut().resource_mut::<Hits>().next.push(hit);
    let placed = &mut app.world_mut().resource_mut::<PlacedContents>().0;
    placed.insert(POS, full.clone());
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| assert!(voxels.set(POS, state)))
        .unwrap();
    app.update();
    app.update();
    assert!(get(&mut app, below).is_air() && get(&mut app, POS).is_air());
    let theirs = carried(&app, miner);
    assert!(
        theirs.iter().all(|stack| stack.item != full.item),
        "{theirs:?}"
    );
    assert_eq!(lying(&mut app), [full]);
}

/// One a script breaks on the frame it's placed, with its drops, is the only
/// one: it lies there as it was.
#[test]
fn one_a_script_breaks_as_its_placed_is_the_only_one() {
    let mut app = app();
    let miner = player(&mut app, 1000.0, GameMode::Survival);
    set(&mut app, POS, "fixture:crate");
    put(&mut app, stack("fixture:stone", 9));
    strike(&mut app, miner, 100.0);
    let loaded = carried(&app, miner).remove(0);
    let state = block_state("fixture:crate");
    let placed = &mut app.world_mut().resource_mut::<PlacedContents>().0;
    placed.insert(POS, loaded.clone());
    app.world_mut()
        .run_system_once(move |mut commands: Commands, mut voxels: Voxels| {
            assert!(voxels.set(POS, state));
            crate::dropped_item::drop_block(&mut commands, content(), POS, state, &mut 1);
            assert!(voxels.set(POS, BlockState::AIR));
        })
        .unwrap();
    app.update();
    assert_eq!(lying(&mut app), [loaded]);
}

/// A block with something in it that breaks as what it rested on goes, mined
/// or not, lies there with that in it; one with nothing is the miner's, or
/// gone. In creative it's never the miner's.
#[test]
fn what_rested_on_a_block_keeps_whats_in_it() {
    let below = POS - IVec3::Y;
    use GameMode::{Creative, Survival};
    for (mined, mode, charge) in [
        (true, Survival, 1234),
        (true, Creative, 1234),
        (false, Survival, 1234),
        (true, Survival, 0),
        (true, Creative, 0),
        (false, Survival, 0),
    ] {
        let mut app = app();
        set(&mut app, below, "fixture:stone");
        set(&mut app, POS, "test:cell");
        edit::<EnergyBuffer>(&mut app, |energy| energy.stored = charge);
        let miner = player(&mut app, 1000.0, mode);
        if mined {
            let hit = IncomingHit {
                pos: below,
                state: block_state("fixture:stone"),
                ..hit(&mut app, miner, 100.0)
            };
            app.world_mut().resource_mut::<Hits>().next.push(hit);
        } else {
            let clear = move |mut voxels: Voxels| assert!(voxels.set(below, BlockState::AIR));
            app.world_mut().run_system_once(clear).unwrap();
        }
        app.update();
        app.update();
        assert!(get(&mut app, POS).is_air());
        let charges: Vec<u64> = (lying(&mut app).iter())
            .map(|stack| stack.data.packed.as_ref().unwrap().about.energy)
            .collect();
        let expected: &[u64] = if charge > 0 { &[charge] } else { &[] };
        assert_eq!(charges, expected, "{mined} {mode:?}");
        let cell = stack("test:cell", 1).item;
        let theirs = carried(&app, miner).iter().any(|has| has.item == cell);
        let gives = mined && charge == 0 && mode == Survival;
        assert_eq!(theirs, gives, "{mined} {mode:?} {charge}");
    }
}

/// An empty one that `drops_unsupported` is left lying if whoever mined what
/// it rested on can't carry it too.
#[test]
fn what_rested_on_a_block_is_left_if_it_doesnt_fit() {
    let below = POS - IVec3::Y;
    let mut app = app();
    set(&mut app, below, "fixture:stone");
    set(&mut app, POS, "test:shelf");
    let stone = stack("fixture:stone", 1);
    let room = stone.weight(content()) + 0.1;
    let miner = player(&mut app, room, GameMode::Survival);
    let hit = IncomingHit {
        pos: below,
        state: block_state("fixture:stone"),
        ..hit(&mut app, miner, 100.0)
    };
    app.world_mut().resource_mut::<Hits>().next.push(hit);
    app.update();
    app.update();
    assert_eq!(carried(&app, miner), [stone]);
    assert_eq!(lying(&mut app), [stack("test:shelf", 1)]);
}

/// Clears the block at [`POS`].
fn clear(mut voxels: Voxels) {
    voxels.set(POS, BlockState::AIR);
}

fn block_state(id: &str) -> BlockState {
    content().default_state(id).unwrap()
}

fn lying_entities(app: &mut App) -> Vec<Entity> {
    let mut items = app
        .world_mut()
        .query_filtered::<Entity, With<DroppedItem>>();
    items.iter(app.world()).collect()
}
