use std::{path::Path, sync::OnceLock, time::Duration};

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use super::*;
use crate::{
    block_entity::{BlockEntities, BlockEntityPlugin},
    connections::ConnectionsPlugin,
    machine::MachinePlugin,
    network::{NetworkClock, NetworkCorePlugin, energy::EnergyPlugin},
    recipe::RecipePlugin,
    testing::{HOME, move_loader, world_app},
};
use defaria_core::{
    block_entity::BlockEntityPart,
    content::{BlockState, ItemState, block, block_with, fixture},
    inventory::ItemStack,
    recipe::RecipeStatus,
    testing::{temp_folder, test_content},
    world::{ChunkMap, Voxels},
};

/// Where the furnace goes, by [`HOME`].
const POS: IVec3 = IVec3::new(8, 40, 8);
/// Where the player goes, so the furnace's chunk unloads.
const FAR: Vec3 = Vec3::new(8.0, 40.0, -16.0 * 100.0);

fn app(folder: Option<&Path>, settings: CatchUpSettings) -> App {
    let mut app = world_app(fixture().clone())
        .plugins((
            BlockEntityPlugin,
            ConnectionsPlugin,
            NetworkCorePlugin,
            MachinePlugin,
            EnergyPlugin,
            RecipePlugin,
            CatchUpPlugin,
        ))
        .resource(settings)
        // A fixed step a frame, so no frame holds two network ticks and
        // a loaded run's ticks can be counted exactly.
        .resource(TimeUpdateStrategy::ManualDuration(Duration::from_micros(
            15_625,
        )))
        .folder(folder)
        .build();
    app.update();
    app
}

fn set(app: &mut App, voxels: &[(IVec3, BlockState)]) {
    let voxels = voxels.to_vec();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    app.update();
    app.update();
}

fn ore() -> ItemState {
    fixture()
        .item("fixture:stone")
        .unwrap()
        .state(&[("rock", "fixture:stone"), ("ore", "fixture:iron")])
        .unwrap()
}

fn entity(app: &App, pos: IVec3) -> Entity {
    app.world().resource::<BlockEntities>().get(pos).unwrap()
}

/// An electric furnace on its own at [`POS`], with `ores` iron ores in
/// and a full buffer: it smelts on what it holds, with no network.
fn furnace(app: &mut App, ores: u32) {
    set(app, &[(POS, block("electric_furnace"))]);
    let e = entity(app, POS);
    let mut slots = app.world_mut().get_mut::<Slots>(e).unwrap();
    let left = (slots.group_mut("input").unwrap()).insert(fixture(), ItemStack::new(ore(), ores));
    assert!(left.is_none());
    let mut energy = app.world_mut().get_mut::<EnergyBuffer>(e).unwrap();
    energy.stored = energy.capacity;
}

/// What the machine at `pos` holds and how far its recipe has got.
fn parts(app: &App, pos: IVec3) -> (RecipeProgress, Slots, EnergyBuffer) {
    let e = entity(app, pos);
    let world = app.world();
    (
        world.get::<RecipeProgress>(e).unwrap().clone(),
        world.get::<Slots>(e).unwrap().clone(),
        *world.get::<EnergyBuffer>(e).unwrap(),
    )
}

/// Runs exactly `n` network ticks.
fn ticks(app: &mut App, n: u64) {
    let until = app.world().resource::<NetworkClock>().ticks + n;
    while app.world().resource::<NetworkClock>().ticks < until {
        app.update();
    }
    assert_eq!(app.world().resource::<NetworkClock>().ticks, until);
}

/// As the machine's chunk loading `missed` ticks behind the world's time
/// would, with time standing still so nothing else runs: catches it up.
fn load_behind(app: &mut App, pos: IVec3, missed: u64) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    app.update();
    let now = 1_000_000;
    app.world_mut().resource_mut::<WorldTime>().ticks = now;
    let chunk = (app.world().resource::<ChunkMap>())
        .get(ChunkCoord::split(pos).0)
        .unwrap();
    app.world_mut()
        .entity_mut(chunk)
        .insert(SimulatedUntil(now - missed));
    for _ in 0..3 {
        app.update();
    }
}

#[test]
fn a_ship_waits_for_the_destinations_missed_ticks() {
    use crate::{ship::Site, simulation::Frozen};
    let mut app = app(None, default());
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    app.update();
    let site = Site::new(POS, 1, &[POS]).0;
    let chunk = app
        .world()
        .resource::<ChunkMap>()
        .get(ChunkCoord::split(POS).0)
        .unwrap();
    assert!(site.loaded(app.world()));
    app.world_mut()
        .entity_mut(chunk)
        .insert(Frozen { since: 0 });
    assert!(!site.loaded(app.world()));
    app.world_mut().resource_mut::<WorldTime>().ticks = 1_000_000;
    app.world_mut()
        .entity_mut(chunk)
        .remove::<(Frozen, SimulatedUntil)>()
        .insert(SimulatedUntil(0));
    assert!(!site.loaded(app.world()));
    app.update();
    assert!(site.loaded(app.world()));
    furnace(&mut app, 10);
    let before = parts(&app, POS);
    app.update();
    assert_eq!(parts(&app, POS), before);
}

/// A furnace with ore and energy that missed some time comes back with
/// exactly what it would have made running loaded that long: its slots,
/// its energy and its recipe's progress. Part way through an ore, and
/// long enough that its buffer runs dry.
#[test]
fn a_furnace_catches_up_exactly_as_it_would_have_run() {
    for (missed, dry) in [(207, false), (30 * u64::from(TICKS_PER_SECOND), true)] {
        let mut loaded = app(None, default());
        furnace(&mut loaded, 10);
        ticks(&mut loaded, missed);

        let mut behind = app(None, default());
        furnace(&mut behind, 10);
        load_behind(&mut behind, POS, missed);

        let (progress, slots, energy) = parts(&behind, POS);
        assert_eq!(
            (progress.clone(), slots.clone(), energy),
            parts(&loaded, POS),
            "{missed} ticks"
        );
        assert!(slots.0[1].total() > 0, "{slots:?}");
        assert!(slots.0[0].total() > 0, "{slots:?}");
        let ran_dry = progress.status == RecipeStatus::NoEnergy;
        assert_eq!(ran_dry, dry, "{missed} ticks: {progress:?}");
        if !dry {
            assert!(progress.ticks > 0);
        }
    }
}

/// Everything a machine has, for comparing two runs.
fn everything(
    app: &App,
    pos: IVec3,
) -> (
    Option<RecipeProgress>,
    Option<Slots>,
    Option<Tanks>,
    Option<EnergyBuffer>,
) {
    let e = entity(app, pos);
    let world = app.world();
    (
        world.get::<RecipeProgress>(e).cloned(),
        world.get::<Slots>(e).cloned(),
        world.get::<Tanks>(e).cloned(),
        world.get::<EnergyBuffer>(e).copied(),
    )
}

/// Runs a machine `setup` makes, alone at [`POS`], `missed` ticks loaded
/// and caught up on `missed` ticks, and checks they end the same.
fn compare(name: &str, missed: u64, setup: impl Fn(&mut App)) {
    let mut loaded = app(None, default());
    setup(&mut loaded);
    ticks(&mut loaded, missed);
    let mut behind = app(None, default());
    setup(&mut behind);
    load_behind(&mut behind, POS, missed);
    assert_eq!(
        everything(&behind, POS),
        everything(&loaded, POS),
        "{name}, {missed} ticks"
    );
}

/// A creative generator fills its own buffer as it would have loaded.
#[test]
fn a_generator_catches_up() {
    for missed in [37, 2000] {
        compare("creative generator", missed, |app| {
            set(app, &[(POS, block("creative_generator"))]);
            let e = entity(app, POS);
            app.world_mut().get_mut::<EnergyBuffer>(e).unwrap().stored = 0;
        });
    }
}

/// A powered lamp alone pays for its light from its buffer until it's
/// dry, as it would have loaded.
#[test]
fn a_lamp_catches_up() {
    for missed in [47, 2000] {
        compare("powered lamp", missed, |app| {
            set(app, &[(POS, block("powered_lamp"))]);
            let e = entity(app, POS);
            let mut energy = app.world_mut().get_mut::<EnergyBuffer>(e).unwrap();
            energy.stored = energy.capacity.min(150);
        });
    }
}

/// A combustion generator burning logs into its own buffer catches up
/// as it would have run: part way through a log, and long enough that
/// its buffer fills and it stops with logs left.
#[test]
fn a_fuel_generator_catches_up() {
    for missed in [93, 60 * u64::from(TICKS_PER_SECOND)] {
        compare("combustion generator", missed, |app| {
            set(app, &[(POS, block("combustion_generator"))]);
            let e = entity(app, POS);
            let log = fixture().default_item("fixture:log").unwrap();
            let mut slots = app.world_mut().get_mut::<Slots>(e).unwrap();
            let left = (slots.group_mut("fuel").unwrap()).insert(fixture(), ItemStack::new(log, 3));
            assert!(left.is_none());
        });
    }
}

/// What's made up is capped: a furnace that missed far longer than the
/// cap makes what the cap's worth would.
#[test]
fn catching_up_is_capped() {
    let cap = CatchUpSettings { max_seconds: 10 };
    let mut loaded = app(None, cap);
    furnace(&mut loaded, 10);
    ticks(&mut loaded, 10 * u64::from(TICKS_PER_SECOND));

    let mut behind = app(None, cap);
    furnace(&mut behind, 10);
    load_behind(&mut behind, POS, 1_000 * u64::from(TICKS_PER_SECOND));
    assert_eq!(parts(&behind, POS), parts(&loaded, POS));
}

/// A machine on a network doesn't catch up: what it would have been
/// given or taken depends on chunks that may not have run.
#[test]
fn a_networked_machine_doesnt_catch_up() {
    let mut app = app(None, default());
    // Its back (north, as it faces south by default) joins a wire.
    let facing_south = block_with("electric_furnace", &[("facing", "south")]);
    set(&mut app, &[(POS, facing_south)]);
    furnace(&mut app, 10);
    set(
        &mut app,
        &[(POS, facing_south), (POS - IVec3::Z, block("wire"))],
    );
    let ports = app.world().get::<Ports>(entity(&app, POS)).unwrap();
    assert!(ports.0.iter().any(|link| link.network.is_some()));
    let before = parts(&app, POS);
    load_behind(&mut app, POS, 600);
    assert_eq!(parts(&app, POS), before);
}

/// A far furnace without a chunk loader has its ingots when the player
/// comes back: its chunk saved how far it had run, and makes up the rest
/// as it loads.
#[test]
fn a_far_furnace_has_its_ingots_when_you_come_back() {
    let folder = temp_folder("catch-up-furnace");
    let mut app = app(Some(&folder), default());
    furnace(&mut app, 5);
    move_loader(&mut app, FAR);
    assert!(app.world().resource::<BlockEntities>().get(POS).is_none());
    // A minute passes while it's away.
    app.world_mut().resource_mut::<WorldTime>().ticks += 60 * u64::from(TICKS_PER_SECOND);
    move_loader(&mut app, HOME);
    for _ in 0..3 {
        app.update();
    }
    let (progress, slots, _) = parts(&app, POS);
    assert_eq!(slots.0[0].total(), 0, "{slots:?}");
    assert_eq!(slots.0[1].total(), 5, "{slots:?}");
    assert_eq!(progress.recipe, None);
}

/// The fixture, and mod `test`: a press, whose recipe takes a tick and a
/// joule, a mill, whose recipe takes lava and gives what chance decides, and
/// a stove, which only burns, with wisps, which burn for a tick.
fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let machine = |machine: &str| {
            format!(
                r#"{{ model: "fixture:cube", textures: {{ all: "fixture:machine_side" }},
                     machine: {{ {machine} }} }}"#
            )
        };
        let item = |stats: &str| {
            format!(r#"{{ name: "Thing", texture: "fixture:glass", stats: {{ {stats} }} }}"#)
        };
        test_content(&[
            (
                "blocks/press.json5",
                &machine(
                    r#"slots: { input: 1, output: 1 }, energy: { capacity: 1, generate: 20 }, recipes: "pressing""#,
                ),
            ),
            (
                "blocks/mill.json5",
                &machine(
                    r#"slots: { input: 1, output: 2 }, tanks: { input: { capacity: 4 } }, energy: { capacity: 40, generate: 20 }, recipes: "milling""#,
                ),
            ),
            (
                "blocks/stove.json5",
                &machine(
                    r#"slots: { fuel: 1 }, energy: { capacity: 150 }, burns: { stat: "fuel", power: 100 }"#,
                ),
            ),
            ("items/blank.json5", &item("")),
            ("items/coin.json5", &item("")),
            ("items/wisp.json5", &item("fuel: 0.05")),
            (
                "recipes/coin.json5",
                r#"{ tags: ["pressing"], inputs: [{ item: "blank" }, { energy: 1 }],
                     outputs: [{ item: "coin" }], time: 0.05 }"#,
            ),
            (
                "recipes/grist.json5",
                r#"{ tags: ["milling"], inputs: [{ item: "blank" }, { fluid: "fixture:lava", amount: 0.1 }, { energy: 10 }],
                     outputs: [{ item: "coin", count: [1, 3] }, { item: "wisp", chance: 0.5 }],
                     time: 0.2 }"#,
            ),
        ])
    })
}

fn item(id: &str) -> ItemState {
    content().default_item(id).unwrap()
}

/// A machine's parts on their own, with no world.
#[derive(Debug, Clone, PartialEq)]
struct Loose {
    state: BlockState,
    progress: Option<RecipeProgress>,
    slots: Option<Slots>,
    tanks: Option<Tanks>,
    energy: Option<EnergyBuffer>,
    burning: Option<Burning>,
    orders: Option<Orders>,
}

impl Loose {
    fn new(id: &str) -> Self {
        let state = content().default_state(id).unwrap();
        Self {
            state,
            progress: RecipeProgress::new(state, content()),
            slots: Slots::new(state, content()),
            tanks: Tanks::new(state, content()),
            energy: EnergyBuffer::new(state, content()),
            burning: Burning::new(state, content()),
            orders: Orders::new(state, content()),
        }
    }

    /// Puts `count` of `item` in the slot group `group`, if there's one.
    fn put(&mut self, group: &str, item: ItemState, count: u32) {
        let slots = self.slots.as_mut().and_then(|slots| slots.group_mut(group));
        if let Some(group) = slots.filter(|_| count > 0) {
            let refused = group.insert(content(), ItemStack::new(item, count));
            assert!(refused.is_none());
        }
    }

    /// How many items the slot group `group` holds.
    fn count(&mut self, group: &str) -> u64 {
        let slots = self.slots.as_mut().unwrap();
        slots.group_mut(group).unwrap().total()
    }

    fn fill_energy(&mut self) {
        let energy = self.energy.as_mut().unwrap();
        energy.stored = energy.capacity;
    }

    fn alone(&mut self) -> Alone<'_> {
        let burns = content().machine(self.state).unwrap().burns.as_ref();
        Alone {
            orders: self.orders.as_ref(),
            progress: self.progress.as_mut(),
            slots: self.slots.as_mut(),
            energy: self.energy.as_mut(),
            tanks: self.tanks.as_mut(),
            burner: burns.zip(self.burning.as_mut()),
        }
    }

    /// [`run`]s it for `ticks`, and returns how many it ran.
    fn run(&mut self, ticks: u64, rng: &mut u64, stops: bool) -> u64 {
        run(content(), ticks, self.alone(), rng, stops)
    }
}

/// Machines that can't go on, or can't for long: with nothing to do, or
/// stuck part way for want of energy or room. Each with its name and how
/// its recipe ends up.
fn stuck_machines() -> [(&'static str, Loose, Option<RecipeStatus>); 8] {
    let (ore, log) = (ore(), item("fixture:log"));
    let empty = Loose::new("fixture:electric_furnace");
    let mut no_power = empty.clone();
    no_power.put("input", ore, 5);
    let mut runs_dry = no_power.clone();
    runs_dry.energy.as_mut().unwrap().stored = 40;
    let mut full = no_power.clone();
    full.fill_energy();
    full.put("output", log, 100);
    let mut no_fuel = Loose::new("fixture:forge");
    no_fuel.put("input", ore, 5);
    let mut generator = Loose::new("fixture:combustion_generator");
    generator.put("fuel", log, 3);
    generator.fill_energy();
    let mut stove = Loose::new("test:stove");
    stove.put("fuel", log, 3);
    stove.fill_energy();
    let mut dark = Loose::new("fixture:powered_lamp");
    dark.energy.as_mut().unwrap().stored = 0;
    [
        ("empty", empty, Some(RecipeStatus::Idle)),
        ("no power", no_power, Some(RecipeStatus::NoEnergy)),
        ("runs dry", runs_dry, Some(RecipeStatus::NoEnergy)),
        ("full", full, Some(RecipeStatus::OutputFull)),
        ("no fuel", no_fuel, Some(RecipeStatus::NoEnergy)),
        ("full generator", generator, Some(RecipeStatus::OutputFull)),
        ("full stove", stove, None),
        ("dark lamp", dark, None),
    ]
}

const HOUR: u64 = 3600 * TICKS_PER_SECOND as u64;

/// [`run_alone`] stops a [`ROUND`] after the last thing to happen, so an
/// hour of a machine that can't go on costs little.
#[test]
fn a_machine_that_cant_go_on_stops_early() {
    for (name, machine, status) in stuck_machines() {
        let mut after = machine.clone();
        let ran = after.run(HOUR, &mut 0, true);
        // The most any of them has left to do is a second or so.
        let most = u64::from(ROUND + 2 * TICKS_PER_SECOND);
        assert!(ran <= most, "{name}: {ran}");
        assert_eq!(after.progress.as_ref().map(|p| p.status), status, "{name}");
        let mut whole = machine;
        assert_eq!(whole.run(3 * most, &mut 0, false), 3 * most);
        assert_eq!(after, whole, "{name}");
    }
}

/// What an hour's catching up costs machines that can't go on.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_an_hours_catch_up() {
    for (name, machine, _) in stuck_machines() {
        let mut machines = vec![machine; 20];
        let started = std::time::Instant::now();
        for machine in &mut machines {
            run_alone(content(), HOUR, machine.alone(), &mut 0);
        }
        let each = started.elapsed().as_secs_f64() * 1e6 / machines.len() as f64;
        println!("{name}: {each:.1} us");
    }
}

/// A recipe that starts and finishes within a tick leaves its machine as it
/// was, but for its slots: it isn't taken for one that can't go on, whether
/// its joule comes every tick or every second.
#[test]
fn a_recipe_a_tick_long_catches_up_in_full() {
    for generate in [u64::from(TICKS_PER_SECOND), 1] {
        let mut press = Loose::new("test:press");
        press.put("input", item("test:blank"), 100);
        press.energy.as_mut().unwrap().generate = generate;
        run_alone(content(), HOUR, press.alone(), &mut 0);
        assert_eq!(press.count("output"), 100, "{generate} W");
        assert_eq!(press.count("input"), 0, "{generate} W");
    }
}

/// Leaving out what can't matter changes nothing: machines of every kind,
/// holding anything and with rates down to a joule a second, end just as
/// they do run in full on every tick.
#[test]
fn stopping_early_ends_as_every_tick_does() {
    use defaria_core::perlin::splitmix64;
    let mut dice = 5;
    let mut pick = |n: u64| splitmix64(&mut dice) % n;
    let (ore, log) = (ore(), item("fixture:log"));
    let (blank, wisp) = (item("test:blank"), item("test:wisp"));
    let machines = [
        ("fixture:electric_furnace", ore, log),
        ("fixture:forge", ore, log),
        ("fixture:combustion_generator", ore, log),
        ("fixture:powered_lamp", ore, log),
        ("fixture:creative_generator", ore, log),
        ("test:press", blank, log),
        ("test:mill", blank, log),
        ("test:stove", ore, wisp),
    ]
    .map(|(id, input, fuel)| (Loose::new(id), input, fuel));
    let (mut early, mut rolled) = (0, 0);
    for round in 0..200 {
        let (machine, input, fuel) = &machines[pick(8) as usize];
        let mut machine = machine.clone();
        let small = pick(2) == 0;
        for (name, item) in [("input", *input), ("fuel", *fuel)] {
            let room = machine
                .slots
                .as_ref()
                .and_then(|slots| slots.group(name))
                .map_or(0, |group| group.room_for(content(), &ItemStack::one(item)));
            let most = if small { room.min(3) } else { room };
            machine.put(name, item, pick(u64::from(most) + 1) as u32);
        }
        if pick(3) == 0 {
            machine.put("output", log, 100);
        }
        for tank in machine.tanks.iter_mut().flat_map(|tanks| &mut tanks.0) {
            tank.fill("fixture:lava", pick(5000));
        }
        if let Some(energy) = &mut machine.energy {
            energy.capacity = energy.capacity.min(1 + pick(3000));
            energy.stored = pick(energy.capacity + 1);
            energy.generate = [0, 0, 1, 7, 100][pick(5) as usize];
            energy.uses = [0, 0, 1, 7, 100][pick(5) as usize];
        }
        let ticks = 1 + pick(5000);
        let mut whole = machine.clone();
        let (mut rng, mut whole_rng) = (round, round);
        let ran = machine.run(ticks, &mut rng, true);
        whole.run(ticks, &mut whole_rng, false);
        assert_eq!((&machine, rng), (&whole, whole_rng), "round {round}");
        early += u32::from(ran < ticks);
        rolled += u32::from(rng != round);
    }
    assert!((20..180).contains(&early), "some stop, some don't: {early}");
    assert!(rolled > 5, "outputs by chance: {rolled}");
}

/// A chunk that unloads again on the very frame it catches up (the player
/// passing by at the edge of their range) keeps what it made: its save
/// has it.
#[test]
fn passing_by_keeps_the_missed_time() {
    use crate::streaming::ChunkLoader;
    use defaria_core::streaming::StreamingSettings;

    let folder = temp_folder("catch-up-pass-by");
    let mut app = app(Some(&folder), default());
    app.world_mut()
        .resource_mut::<StreamingSettings>()
        .unloads_per_frame = 100_000;
    furnace(&mut app, 5);
    move_loader(&mut app, FAR);
    app.world_mut().resource_mut::<WorldTime>().ticks += 60 * u64::from(TICKS_PER_SECOND);
    let walk_to = |app: &mut App, to: Vec3| {
        let mut loaders = app.world_mut().query::<(&mut Transform, &ChunkLoader)>();
        for (mut transform, loader) in loaders.iter_mut(app.world_mut()) {
            if loader.drawn {
                transform.translation = to;
            }
        }
    };
    // Back only until the furnace's chunk spawns, and straight away again.
    walk_to(&mut app, HOME);
    let mut frames = 0;
    while app.world().resource::<BlockEntities>().get(POS).is_none() {
        app.update();
        frames += 1;
        assert!(frames < 5000, "never loaded");
    }
    walk_to(&mut app, FAR);
    let mut frames = 0;
    while app.world().resource::<BlockEntities>().get(POS).is_some() {
        app.update();
        frames += 1;
        assert!(frames < 5000, "never unloaded");
    }
    move_loader(&mut app, HOME);
    for _ in 0..3 {
        app.update();
    }
    let (progress, slots, _) = parts(&app, POS);
    assert_eq!(slots.0[0].total(), 0, "{slots:?} {progress:?}");
    assert_eq!(slots.0[1].total(), 5, "{slots:?}");
}

/// Stopping the game on the frame a chunk loaded behind, or just after,
/// doesn't lose its catching up: it's saved caught up.
#[test]
fn stopping_as_a_chunk_loads_behind_keeps_the_missed_time() {
    for extra in 0..3 {
        let folder = temp_folder("catch-up-exit");
        {
            let mut app = app(Some(&folder), default());
            furnace(&mut app, 5);
            move_loader(&mut app, FAR);
            app.world_mut().resource_mut::<WorldTime>().ticks += 60 * u64::from(TICKS_PER_SECOND);
            let mut loaders = app
                .world_mut()
                .query::<(&mut Transform, &crate::streaming::ChunkLoader)>();
            for (mut transform, loader) in loaders.iter_mut(app.world_mut()) {
                if loader.drawn {
                    transform.translation = HOME;
                }
            }
            let mut frames = 0;
            while app.world().resource::<BlockEntities>().get(POS).is_none() {
                app.update();
                frames += 1;
                assert!(frames < 5000, "never loaded");
            }
            for _ in 0..extra {
                app.update();
            }
            app.world_mut().write_message(AppExit::Success);
            app.update();
        }
        let mut app = app(Some(&folder), default());
        for _ in 0..3 {
            app.update();
        }
        let (_, slots, _) = parts(&app, POS);
        assert_eq!(slots.0[0].total(), 0, "{extra} frames: {slots:?}");
        assert_eq!(slots.0[1].total(), 5, "{extra} frames: {slots:?}");
    }
}

/// A machine that's told what to make goes on with it, and one that isn't
/// makes nothing.
#[test]
fn a_machine_catches_up_on_what_its_told_to_make() {
    let planks = content().item("fixture:planks").unwrap();
    let oak = planks.state(&[("wood", "fixture:oak")]).unwrap();
    let mut machine = Loose::new("fixture:assembler");
    machine.put("input", oak, 4);
    machine.fill_energy();
    let mut told = machine.clone();
    told.orders.as_mut().unwrap().make = vec!["fixture:sticks[wood=fixture:oak]".into()];
    for (machine, sticks) in [(&mut machine, 0), (&mut told, 8)] {
        run_alone(content(), HOUR, machine.alone(), &mut 0);
        assert_eq!(machine.count("output"), sticks);
    }
}
