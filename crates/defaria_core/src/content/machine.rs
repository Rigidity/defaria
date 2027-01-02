//! Machines as content: a block's `machine` field, baked per state. Each
//! state gets its ports (on which faces, which network kind, what role),
//! with the faces turned by the state's `rotate` and the relative ones
//! (`front`, ...) resolved from its `facing` property, and the sizes of
//! its energy buffer, tanks and slot groups, which can come from its
//! materials. The `machine` plugin gives machines' block entities the
//! components that hold what's in them. See "Machines" in
//! `docs/modding.md`.

use std::{collections::BTreeMap, sync::Arc};

use super::{
    BlockState, Content, Direction, FULL_FLUID, Irrigation, Property, Recipe,
    bake::{Mix, fluids_named, rotation, title_case},
    check_namespace,
    matcher::{block_states, item_states},
    offset_of, qualify,
    schema::{Attribute, MachineDef, MachineRecipesDef, PortFace, PortRole, Solver},
};
use crate::{content::ItemState, inventory::packed::MAX_NESTING, machine::SLOT_SIZE};

/// The most slots a group may have.
pub const MAX_SLOTS: u32 = 256;

/// The most of an item a slot may hold.
pub const MAX_SLOT_SIZE: u32 = 10_000;

/// The furthest a pump may reach, in blocks: it looks through more voxels
/// the further it does, every tick it draws.
pub const MAX_PUMP_REACH: u32 = 32;

/// A machine block state, baked: what its block entity holds and where
/// conduits join it.
#[derive(Debug, Clone, PartialEq)]
pub struct Machine {
    pub irrigation: Option<Irrigation>,
    /// At most one per face and network kind.
    pub ports: Vec<MachinePort>,
    /// World direction of each local face, for settings that turn with the machine.
    pub sides: [Direction; 6],
    /// Local face of each port in the block's default state, in definition
    /// order. A fixed face and a relative one may turn differently.
    pub(crate) sources: Vec<Direction>,
    pub energy: Option<EnergySpec>,
    /// In order of name.
    pub tanks: Vec<TankSpec>,
    /// In order of name.
    pub slots: Vec<SlotGroupSpec>,
    /// This state with the block's `active_state` values: the state it's
    /// in while it works. Itself for a block without `active_state`.
    pub active: BlockState,
    /// This state with those properties back at their defaults: the state
    /// it's in when it stops.
    pub idle: BlockState,
    /// The item ports' filters, which [`MachinePort::filter`] indexes.
    pub filters: Vec<ItemFilter>,
    /// For a creative machine, the item it keeps a slot group full of.
    pub emits: Option<Emits>,
    /// The recipes it runs, if it's a recipe machine.
    pub recipes: Option<MachineRecipes>,
    /// The side it faces, in this state: its `facing` property's value.
    pub front: Option<Direction>,
    /// What a scripted machine can mine into its slots.
    pub drill: Option<Drill>,
    /// Slot group charged from this machine’s energy buffer.
    pub charges: Option<usize>,
    /// It draws fluid from the world in front of it.
    pub pump: Option<Pump>,
    /// It pours fluid into the world in front of it.
    pub outlet: Option<FluidMover>,
    /// It shows a tank by its properties.
    pub gauge: Option<Gauge>,
    /// It burns items for energy.
    pub burns: Option<Burns>,
    /// The sound it makes while it works, looped, by its index in
    /// [`Content::sounds`].
    pub sound: Option<u32>,
}

/// A machine's `burns`: what it burns, its slot group, and what it makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Burns {
    /// Which stat gives a fuel's heat level.
    pub heat_stat: Option<String>,
    /// The stat of an item (or the block it places) that says it burns
    /// here, and for how many seconds (see [`Content::burn_seconds`]).
    pub stat: String,
    /// An index into [`Machine::slots`].
    pub slots: usize,
    /// Watts while it burns.
    pub power: u64,
}

/// The bounds and cost of one scripted extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drill {
    /// The block states it can take, each with its exact block item.
    pub targets: Arc<BTreeMap<BlockState, ItemState>>,
    pub radius: i32,
    pub depth: i32,
    pub energy: u64,
    /// An index into [`Machine::slots`].
    pub slots: usize,
}

/// A pump: what it draws, and from how far.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pump {
    pub mover: FluidMover,
    /// How many blocks from the voxel in front of it it reaches, along the
    /// axes, added up.
    pub reach: u32,
}

/// A pump's or an outlet's rate and tank.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FluidMover {
    /// Blocks of fluid a second.
    pub rate: f32,
    /// An index into [`Machine::tanks`].
    pub tank: usize,
}

/// A machine's `gauge`: the tank it shows, and the properties (indices
/// into its block's properties) it sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gauge {
    /// An index into [`Machine::tanks`].
    pub tank: usize,
    /// A property whose values are `0` up to some number.
    pub level: Option<usize>,
    /// A property whose values are fluids' names.
    pub fluid: Option<usize>,
}

/// What a recipe machine runs, and where it takes inputs from and puts
/// outputs: indices into [`Machine::slots`] and [`Machine::tanks`].
#[derive(Debug, Clone, PartialEq)]
pub struct MachineRecipes {
    /// It runs the recipes with any of these tags, such as `smelting`.
    pub tags: Vec<String>,
    pub input_slots: Vec<usize>,
    pub input_tanks: Vec<usize>,
    pub output_slots: Vec<usize>,
    pub output_tanks: Vec<usize>,
    /// How many times as fast as a recipe says it runs it.
    pub speed: f32,
    /// How many times the energy a recipe takes it uses.
    pub energy: f32,
    /// The watts it uses while it runs a recipe that takes no energy.
    pub power: u32,
    /// Whether the player chooses what it makes
    /// ([`Orders::make`](crate::machine::Orders)).
    pub choose: bool,
    /// How many times what that takes of each item tubes bring at most.
    pub ahead: u32,
}

impl Default for MachineRecipes {
    fn default() -> Self {
        Self {
            tags: Vec::new(),
            input_slots: Vec::new(),
            input_tanks: Vec::new(),
            output_slots: Vec::new(),
            output_tanks: Vec::new(),
            speed: 1.0,
            energy: 1.0,
            power: 0,
            choose: false,
            ahead: 1,
        }
    }
}

impl Burns {
    /// Missing or negative heat is ordinary fuel, level zero.
    pub fn heat(&self, content: &Content, item: ItemState) -> u32 {
        self.heat_stat
            .as_deref()
            .and_then(|name| content.item_state(item)?.stat(name))
            .unwrap_or_default() as u32
    }
}

impl MachineRecipes {
    /// How many network ticks it takes to run `recipe`, at least 1.
    pub fn ticks(&self, recipe: &Recipe) -> u32 {
        (f64::from(recipe.ticks) / f64::from(self.speed))
            .round()
            .max(1.0) as u32
    }

    /// The energy it uses to run `recipe`, over its time.
    pub fn uses(&self, recipe: &Recipe) -> u64 {
        if self.power > 0 && recipe.uses() == 0 && recipe.generates() == 0 {
            let second = u64::from(crate::network::TICKS_PER_SECOND);
            return (u64::from(self.power) * u64::from(self.ticks(recipe))).div_ceil(second);
        }
        (recipe.uses() as f64 * f64::from(self.energy)).round() as u64
    }
}

/// The items an item port passes: the item states its `filter`, a
/// [matcher](super::matcher), matches, sorted. Worked out once every
/// item is in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemFilter {
    pub items: Vec<ItemState>,
}

impl ItemFilter {
    /// Whether `item` passes.
    pub fn passes(&self, item: ItemState) -> bool {
        self.items.binary_search(&item).is_ok()
    }
}

/// A creative machine's endless supply: a slot group kept full of one
/// item, out of nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emits {
    /// The item's id; it's emitted in its default state.
    pub item: String,
    /// The slot group, an index into [`Machine::slots`].
    pub slots: usize,
}

/// A face of a machine that conduits of one network kind join.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachinePort {
    /// The side, in the world: turned and resolved for this state.
    pub face: Direction,
    /// The network kind, an index into [`Content::networks`].
    pub network: usize,
    pub role: PortRole,
    /// For a fluid port, its tank, an index into [`Machine::tanks`].
    pub tank: Option<usize>,
    /// For an item port, its slot group, an index into [`Machine::slots`].
    pub slots: Option<usize>,
    /// For an item port with a filter, an index into [`Machine::filters`].
    pub filter: Option<usize>,
}

/// A machine's energy buffer, in joules, rates in watts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnergySpec {
    pub capacity: u64,
    /// The most it takes in a second.
    pub max_in: u64,
    /// The most it gives in a second.
    pub max_out: u64,
    /// What it makes on its own in a second.
    pub generate: u64,
    /// The most its script may make in a second.
    pub max_generate: u64,
    /// What it uses up in a second while it works.
    pub uses: u64,
}

/// One of a machine's tanks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TankSpec {
    pub name: String,
    /// In [`FULL_FLUID`] units: thousandths of a block.
    pub capacity: u64,
    /// The ids of the fluid blocks it takes; empty for any.
    pub accepts: Vec<String>,
    /// What its screen calls it, if not its name in title case.
    pub label: Option<String>,
}

impl TankSpec {
    /// What its machine's screen calls it.
    pub fn display_name(&self) -> String {
        self.label.clone().unwrap_or_else(|| title_case(&self.name))
    }
}

/// A named group of a machine's item slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotGroupSpec {
    pub name: String,
    /// None for one with a `max_weight`.
    pub count: u32,
    /// How many of one item each of its slots holds.
    pub size: u32,
    /// What all in it may weigh, if that's its limit rather than its slots:
    /// it has as many of those as it needs.
    pub max_weight: Option<u32>,
    /// What its screen calls it, if not its name in title case.
    pub label: Option<String>,
    /// How many levels of containers go in it.
    pub nesting: u32,
    /// Whether items with something packed in them go in it.
    pub loaded: bool,
    /// Whether only items as they're made go in it
    /// ([`ItemStack::is_plain`](crate::inventory::ItemStack::is_plain)).
    pub plain: bool,
    /// Whether it only keeps items: tubes fill it last, and the player
    /// says what they bring it ([`Keep`](crate::machine::Keep)).
    pub storage: bool,
}

impl SlotGroupSpec {
    /// What its machine's screen calls it.
    pub fn display_name(&self) -> String {
        self.label.clone().unwrap_or_else(|| title_case(&self.name))
    }
}

impl Machine {
    /// Its port on network kind `kind` on its `face`, if it has one.
    pub fn port(&self, kind: usize, face: Direction) -> Option<&MachinePort> {
        self.ports
            .iter()
            .find(|port| port.network == kind && port.face == face)
    }

    /// The index of its tank called `name`.
    pub fn tank(&self, name: &str) -> Option<usize> {
        self.tanks.iter().position(|tank| tank.name == name)
    }

    /// The index of its slot group called `name`.
    pub fn slot_group(&self, name: &str) -> Option<usize> {
        self.slots.iter().position(|group| group.name == name)
    }

    /// The state it should be in, working or not.
    pub fn state(&self, active: bool) -> BlockState {
        if active { self.active } else { self.idle }
    }
}

impl Content {
    /// What `state` is as a machine, if it's one.
    pub fn machine(&self, state: BlockState) -> Option<&Machine> {
        self.state(state).machine.as_deref()
    }

    /// The sound `state` makes, looped, if it's a machine with a `sound`
    /// in its active state: working.
    pub fn running_sound(&self, state: BlockState) -> Option<u32> {
        let machine = self.machine(state)?;
        (machine.active == state && machine.active != machine.idle)
            .then_some(machine.sound)
            .flatten()
    }

    /// Whether `state` has a port on network kind `kind` on its `side`, so
    /// conduits of that kind join it there and it's on their network.
    pub fn has_port(&self, state: BlockState, kind: usize, side: Direction) -> bool {
        self.machine(state)
            .is_some_and(|machine| machine.port(kind, side).is_some())
    }
}

/// The side `face` names on a block facing `facing`: `front` is the facing
/// side, and `left` and `right` are the block's own, looking out of its
/// front. A block facing up or down has west on its left, as one facing
/// north does.
pub fn resolve_face(face: PortFace, facing: Option<Direction>) -> Option<Direction> {
    let left_of = |front: Direction| match front {
        Direction::North | Direction::Up | Direction::Down => Direction::West,
        Direction::West => Direction::South,
        Direction::South => Direction::East,
        Direction::East => Direction::North,
    };
    Some(match face {
        PortFace::Up => Direction::Up,
        PortFace::Down => Direction::Down,
        PortFace::North => Direction::North,
        PortFace::South => Direction::South,
        PortFace::East => Direction::East,
        PortFace::West => Direction::West,
        PortFace::Front => facing?,
        PortFace::Back => facing?.opposite(),
        PortFace::Left => left_of(facing?),
        PortFace::Right => left_of(facing?).opposite(),
    })
}

fn relative(face: PortFace) -> bool {
    matches!(
        face,
        PortFace::Front | PortFace::Back | PortFace::Left | PortFace::Right
    )
}

/// A tank to bake per state: its name, capacity, the fluids it takes and
/// its label.
type TankMix = (String, Mix, Vec<String>, Option<String>);

/// A block's `machine`, checked against its properties, to bake per
/// state.
pub(super) struct MachineMix {
    ports: Vec<PortMix>,
    energy: Option<[Mix; 6]>,
    tanks: Vec<TankMix>,
    slots: Vec<SlotGroupSpec>,
    /// Property index and value index of each `active_state` value.
    active: Vec<(usize, usize)>,
    /// The `facing` property's index, if it names one.
    facing: Option<usize>,
    recipes: Option<MachineRecipes>,
    filters: Vec<ItemFilter>,
    emits: Option<Emits>,
    drill: Option<Drill>,
    charges: Option<usize>,
    irrigation: Option<Irrigation>,
    pump: Option<Pump>,
    outlet: Option<FluidMover>,
    gauge: Option<Gauge>,
    burns: Option<Burns>,
    sound: Option<u32>,
}

struct PortMix {
    faces: Vec<PortFace>,
    network: usize,
    role: PortRole,
    tank: Option<usize>,
    slots: Option<usize>,
    filter: Option<usize>,
}

impl MachineMix {
    /// `loads_while_active`: whether its block's `loads_chunks` says so.
    pub(super) fn new(
        def: &MachineDef,
        loads_while_active: bool,
        namespace: &str,
        properties: &[Property],
        content: &Content,
    ) -> Result<Self, String> {
        let mix = |field: &str, stat: &str, def| {
            Mix::new(
                &format!("machine.{field}"),
                stat,
                def,
                properties,
                None,
                content,
            )
        };
        let energy = def
            .energy
            .as_ref()
            .map(|energy| {
                Ok::<_, String>([
                    mix("energy.capacity", "capacity", &energy.capacity)?,
                    mix("energy.max_in", "max_in", &energy.max_in)?,
                    mix("energy.max_out", "max_out", &energy.max_out)?,
                    mix("energy.generate", "generate", &energy.generate)?,
                    mix("energy.max_generate", "max_generate", &energy.max_generate)?,
                    mix("energy.use", "use", &energy.uses)?,
                ])
            })
            .transpose()?;
        let mut tanks = Vec::new();
        for (name, tank) in &def.tanks {
            check_namespace(name).map_err(|error| format!("machine tank name {error}"))?;
            let capacity = mix(
                &format!("tanks.{name}.capacity"),
                "capacity",
                &tank.capacity,
            )?;
            let accepts = (tank.accepts.as_ref()).map_or(&[][..], |accepts| accepts.values());
            let accepts = fluids_named(accepts, namespace, content)
                .map_err(|error| format!("machine tank `{name}` accepts: {error}"))?;
            tanks.push((name.clone(), capacity, accepts, tank.label.clone()));
        }
        if def.irrigation.is_some() && tanks.len() != 1 {
            return Err("machine `irrigation` needs exactly one tank".into());
        }
        let nesting = def.nesting.unwrap_or(MAX_NESTING);
        if nesting == 0 || nesting > MAX_NESTING {
            return Err(format!(
                "machine `nesting` is {nesting}; it must be 1 to {MAX_NESTING}"
            ));
        }
        if def.nesting.is_some() && def.slots.is_empty() {
            return Err("a machine's `nesting` is of its `slots`, and it has none".into());
        }
        let mut slots = Vec::new();
        for (name, group) in &def.slots {
            check_namespace(name).map_err(|error| format!("machine slot group name {error}"))?;
            if let Some(max) = group.max_weight {
                if group.count.is_some() || group.size.is_some() {
                    return Err(format!(
                        "machine slot group `{name}` has a `max_weight`, which is its only limit; \
                         leave out `count` and `size`"
                    ));
                }
                if max == 0 || max > MAX_SLOT_SIZE {
                    return Err(format!(
                        "machine slot group `{name}` has a `max_weight` of {max}; give it 1 to \
                         {MAX_SLOT_SIZE}"
                    ));
                }
                slots.push(SlotGroupSpec {
                    name: name.clone(),
                    count: 0,
                    size: max,
                    max_weight: Some(max),
                    label: group.label.clone(),
                    nesting: nesting - 1,
                    loaded: true,
                    plain: false,
                    storage: group.storage,
                });
                continue;
            }
            let count = group.count.ok_or_else(|| {
                format!("machine slot group `{name}` needs a `count` of slots or a `max_weight`")
            })?;
            if count == 0 || count > MAX_SLOTS {
                return Err(format!(
                    "machine slot group `{name}` has {count} slots; give it 1 to {MAX_SLOTS}"
                ));
            }
            let size = group.size.unwrap_or(SLOT_SIZE);
            if size == 0 || size > MAX_SLOT_SIZE {
                return Err(format!(
                    "machine slot group `{name}` has slots of `size` {size}; give it 1 to \
                     {MAX_SLOT_SIZE}"
                ));
            }
            slots.push(SlotGroupSpec {
                name: name.clone(),
                count,
                size,
                max_weight: None,
                label: group.label.clone(),
                nesting: nesting - 1,
                loaded: true,
                plain: false,
                storage: group.storage,
            });
        }

        let mut ports = Vec::new();
        let mut filters = Vec::new();
        for (i, port) in def.ports.iter().enumerate() {
            let at = |error: String| format!("machine port {}: {error}", i + 1);
            if port.faces.is_empty() {
                return Err(at("`faces` is empty".into()));
            }
            let id = qualify(&port.network, namespace).map_err(at)?;
            let network = content
                .network(&id)
                .ok_or_else(|| at(format!("no network kind `{id}`")))?;
            let solver = content.networks[network].solver;
            if !port.role.fits(solver) {
                let roles = match solver {
                    Solver::Energy => "`produce`, `consume` or `store`",
                    Solver::Fluid | Solver::Item => "`input`, `output` or `store`",
                };
                return Err(at(format!(
                    "`{id}` is a {} network, whose ports {roles}, not `{}`",
                    solver_name(solver),
                    port.role.name()
                )));
            }
            if solver == Solver::Energy && energy.is_none() {
                return Err(at(
                    "a port on an energy network needs the machine's `energy`".into(),
                ));
            }
            if port.tank.is_some() && solver != Solver::Fluid {
                return Err(at("only a port on a fluid network has a `tank`".into()));
            }
            if port.slots.is_some() && solver != Solver::Item {
                return Err(at("only a port on an item network has `slots`".into()));
            }
            if port.filter.is_some() && solver != Solver::Item {
                return Err(at("only a port on an item network has a `filter`".into()));
            }
            let names: Vec<&str> = tanks.iter().map(|(name, ..)| name.as_str()).collect();
            let tank = (solver == Solver::Fluid)
                .then(|| pick("tank", "tanks", port.tank.as_deref(), &names))
                .transpose()
                .map_err(at)?;
            let names: Vec<&str> = slots.iter().map(|group| group.name.as_str()).collect();
            let group = (solver == Solver::Item)
                .then(|| pick("slot group", "slots", port.slots.as_deref(), &names))
                .transpose()
                .map_err(at)?;
            // Filled in once every item is in (`bake_machine_items`).
            let filter = port.filter.as_ref().map(|_| {
                filters.push(ItemFilter::default());
                filters.len() - 1
            });
            ports.push(PortMix {
                faces: port.faces.clone(),
                network,
                role: port.role,
                tank,
                slots: group,
                filter,
            });
        }

        let facing = match &def.facing {
            Some(name) => {
                let p = properties
                    .iter()
                    .position(|property| &property.name == name)
                    .ok_or_else(|| {
                        format!("machine `facing` names `{name}`, which isn't a property")
                    })?;
                if let Some(value) = properties[p]
                    .values
                    .iter()
                    .find(|value| direction(value).is_none())
                {
                    return Err(format!(
                        "machine `facing`: `{name}` has value `{value}`, which isn't a side \
                         (`up`, `north`, ...)"
                    ));
                }
                Some(p)
            }
            None => None,
        };
        if facing.is_none() {
            if def
                .ports
                .iter()
                .any(|port| port.faces.iter().any(|&f| relative(f)))
            {
                return Err(
                    "machine ports with `front`, `back`, `left` or `right` need the \
                            machine's `facing`: the property it faces by"
                        .into(),
                );
            }
            if def.pump.is_some() || def.outlet.is_some() {
                return Err(
                    "a machine's `pump` or `outlet` needs its `facing`: the property it faces by"
                        .into(),
                );
            }
        }
        let tank_names: Vec<&str> = tanks.iter().map(|(name, ..)| name.as_str()).collect();
        let mover = |what: &str, rate: f32, tank: Option<&str>| {
            if !(rate.is_finite() && rate > 0.0) {
                return Err(format!(
                    "machine `{what}.rate` is {rate}; it must be over 0"
                ));
            }
            let tank = pick("tank", "tanks", tank, &tank_names)
                .map_err(|error| format!("machine `{what}` {error}"))?;
            Ok(FluidMover { rate, tank })
        };
        let pump = (def.pump.as_ref())
            .map(|pump| {
                if pump.reach > MAX_PUMP_REACH {
                    return Err(format!(
                        "machine `pump.reach` is {}; it must be at most {MAX_PUMP_REACH}",
                        pump.reach
                    ));
                }
                Ok(Pump {
                    mover: mover("pump", pump.rate, pump.tank.as_deref())?,
                    reach: pump.reach,
                })
            })
            .transpose()?;
        let charges = def
            .charges
            .as_deref()
            .map(|group| {
                let names: Vec<&str> = slots.iter().map(|g| g.name.as_str()).collect();
                pick("slot group", "slots", Some(group), &names)
                    .map_err(|e| format!("machine `charges` {e}"))
            })
            .transpose()?;
        let drill = def
            .drill
            .as_ref()
            .map(|drill| {
                if drill.radius > 2 || !(1..=32).contains(&drill.depth) {
                    return Err(
                        "machine `drill` needs a radius of 0 to 2 and a depth of 1 to 32"
                            .to_string(),
                    );
                }
                if drill.energy == 0 || energy.is_none() {
                    return Err(
                        "machine `drill` needs an energy buffer and a positive energy cost".into(),
                    );
                }
                let names: Vec<&str> = slots.iter().map(|group| group.name.as_str()).collect();
                Ok(Drill {
                    targets: Arc::default(),
                    radius: drill.radius as i32,
                    depth: drill.depth as i32,
                    energy: drill.energy.into(),
                    slots: pick("slot group", "slots", drill.slots.as_deref(), &names)
                        .map_err(|error| format!("machine `drill` {error}"))?,
                })
            })
            .transpose()?;
        let outlet = (def.outlet.as_ref())
            .map(|outlet| mover("outlet", outlet.rate, outlet.tank.as_deref()))
            .transpose()?;
        let gauge = def
            .gauge
            .as_ref()
            .map(|gauge| {
                let tank = pick("tank", "tanks", gauge.tank.as_deref(), &tank_names)
                    .map_err(|error| format!("machine `gauge` {error}"))?;
                let property = |field: &str, name: &Option<String>| {
                    name.as_ref()
                        .map(|name| {
                            properties
                                .iter()
                                .position(|property| &property.name == name)
                                .ok_or_else(|| {
                                    format!("machine `gauge.{field}` names `{name}`, which isn't a property")
                                })
                        })
                        .transpose()
                };
                let level = property("level", &gauge.level)?;
                let fluid = property("fluid", &gauge.fluid)?;
                if let Some(p) = level
                    && let Some(value) = properties[p]
                        .values
                        .iter()
                        .find(|value| value.parse::<u64>().is_err())
                {
                    return Err(format!(
                        "machine `gauge.level`: `{}` has value `{value}`, which isn't a number",
                        properties[p].name
                    ));
                }
                if let Some(p) = fluid
                    && !properties[p].fluids
                {
                    return Err(format!(
                        "machine `gauge.fluid`: `{}` isn't a property of `fluids`",
                        properties[p].name
                    ));
                }
                if level.is_none() && fluid.is_none() {
                    return Err("machine `gauge` sets nothing: give it `level` or `fluid`".into());
                }
                Ok(Gauge { tank, level, fluid })
            })
            .transpose()?;

        let mut active = Vec::new();
        for (name, value) in &def.active_state {
            let p = properties
                .iter()
                .position(|property| &property.name == name)
                .ok_or_else(|| {
                    format!("machine `active_state` sets `{name}`, which isn't a property")
                })?;
            let v = properties[p]
                .values
                .iter()
                .position(|v| v == value)
                .ok_or_else(|| {
                    format!("machine `active_state` sets `{name}` to `{value}`, which isn't one of its values")
                })?;
            // The idle state has every `active_state` property at its
            // default, its first value.
            if v == 0 {
                return Err(format!(
                    "machine `active_state` sets `{name}` to `{value}`, its default, so it would \
                     look the same idle"
                ));
            }
            active.push((p, v));
        }
        if active.is_empty() && loads_while_active {
            return Err(
                "`loads_chunks.while_active` needs the machine to have an `active_state`, to \
                 show that it loads"
                    .into(),
            );
        }
        let sound = (def.sound.as_ref())
            .map(|sound| {
                if active.is_empty() {
                    return Err("a machine's `sound` plays while it works, so it needs an \
                         `active_state` to show it"
                        .to_string());
                }
                crate::content::sound::sound_ref("machine.sound", sound, namespace, content)
            })
            .transpose()?;

        let recipes = def
            .recipes
            .as_ref()
            .map(|recipes| machine_recipes(recipes, def, &tanks, &slots))
            .transpose()?;

        let emits = def
            .emits
            .as_ref()
            .map(|emits| {
                let names: Vec<&str> = slots.iter().map(|group| group.name.as_str()).collect();
                Ok::<_, String>(Emits {
                    item: qualify(&emits.item, namespace)
                        .map_err(|error| format!("machine `emits`: {error}"))?,
                    slots: pick("slot group", "slots", emits.slots.as_deref(), &names)
                        .map_err(|error| format!("machine `emits` {error}"))?,
                })
            })
            .transpose()?;

        let burns = def
            .burns
            .as_ref()
            .map(|burns| {
                if energy.is_none() {
                    return Err(
                        "a machine's `burns` needs its `energy`: the buffer it burns into".into(),
                    );
                }
                // At least a watt a network tick, so every tick of it makes
                // some.
                let least = crate::network::TICKS_PER_SECOND;
                if burns.power < least {
                    return Err(format!(
                        "machine `burns.power` is {}; it must be at least {least}",
                        burns.power
                    ));
                }
                // Every block has these, whole or cut, so they say nothing
                // of what burns.
                if ["hardness", "weight"].contains(&burns.stat.as_str()) {
                    return Err(format!(
                        "machine `burns.stat` is `{}`, which every item has; name one of their \
                         `stats`",
                        burns.stat
                    ));
                }
                let names: Vec<&str> = slots.iter().map(|group| group.name.as_str()).collect();
                Ok(Burns {
                    stat: burns.stat.clone(),
                    heat_stat: burns.heat_stat.clone(),
                    slots: pick("slot group", "slots", burns.slots.as_deref(), &names)
                        .map_err(|error| format!("machine `burns` {error}"))?,
                    power: burns.power.into(),
                })
            })
            .transpose()?;

        if let (Some(burns), Some(recipes)) = (&burns, &recipes)
            && (recipes.input_slots.contains(&burns.slots)
                || recipes.output_slots.contains(&burns.slots))
        {
            return Err(format!(
                "machine `burns` burns from slot group `{}`, which its recipes take from or \
                 put in: give the fuel a group of its own",
                slots[burns.slots].name
            ));
        }
        // Recipes and fires go by slots: which are free, and what's in each.
        let worked = (recipes.iter())
            .flat_map(|recipes| recipes.input_slots.iter().chain(&recipes.output_slots))
            .chain(burns.iter().map(|burns| &burns.slots));
        for &group in worked {
            if slots[group].max_weight.is_some() {
                return Err(format!(
                    "machine slot group `{}` has a `max_weight`, but its recipes or fuel use it; \
                     give it a `count`",
                    slots[group].name
                ));
            }
        }
        let busy = (recipes.iter())
            .flat_map(|recipes| recipes.input_slots.iter().chain(&recipes.output_slots))
            .chain(burns.iter().map(|burns| &burns.slots))
            .chain(&charges);
        for &group in busy {
            if slots[group].storage {
                return Err(format!(
                    "machine slot group `{}` is `storage`, but its recipes, fuel or charging use it",
                    slots[group].name
                ));
            }
        }
        // What's packed in an item would go with it.
        let used_up = (recipes.iter().flat_map(|recipes| &recipes.input_slots))
            .chain(burns.iter().map(|burns| &burns.slots));
        for &group in used_up {
            slots[group].loaded = false;
        }
        // And so would its wear, or what fills it.
        for &group in recipes.iter().flat_map(|recipes| &recipes.input_slots) {
            slots[group].plain = true;
        }

        Ok(MachineMix {
            irrigation: def.irrigation,
            ports,
            energy,
            tanks,
            slots,
            active,
            facing,
            recipes,
            filters,
            emits,
            drill,
            charges,
            pump,
            outlet,
            gauge,
            burns,
            sound,
        })
    }

    /// The machine of the state with these value indices, turned by
    /// `rotate`, among the block's states from `first_state`.
    pub(super) fn value(
        &self,
        properties: &[Property],
        index: &[usize],
        rotate: Option<[i32; 3]>,
        first_state: u16,
        content: &Content,
    ) -> Result<Machine, String> {
        let rotation = rotation(rotate.unwrap_or([0; 3]))?;
        let turn = |side: Direction| {
            Direction::from_normal((rotation * side.normal().as_vec3()).round().as_ivec3())
                .expect("a quarter turn keeps a side a side")
        };
        let facing = self
            .facing
            .map(|p| direction(&properties[p].values[index[p]]).expect("checked in new"));
        let mut ports: Vec<MachinePort> = Vec::new();
        for port in &self.ports {
            for &face in &port.faces {
                let side = if relative(face) {
                    resolve_face(face, facing).expect("facing checked in new")
                } else {
                    turn(resolve_face(face, None).expect("an absolute side"))
                };
                if ports
                    .iter()
                    .any(|other| other.network == port.network && other.face == side)
                {
                    return Err(format!(
                        "machine has two ports on `{}` on its {} face",
                        content.networks[port.network].id,
                        side.name()
                    ));
                }
                ports.push(MachinePort {
                    face: side,
                    network: port.network,
                    role: port.role,
                    tank: port.tank,
                    slots: port.slots,
                    filter: port.filter,
                });
            }
        }
        let round = |value: f32| value.round() as u64;
        let energy = self.energy.as_ref().map(
            |[capacity, max_in, max_out, generate, max_generate, uses]| {
                let value = |mix: &Mix| round(mix.value(properties, index, content));
                EnergySpec {
                    capacity: value(capacity),
                    max_in: value(max_in),
                    max_out: value(max_out),
                    generate: value(generate),
                    max_generate: value(max_generate),
                    uses: value(uses),
                }
            },
        );
        let tanks = self
            .tanks
            .iter()
            .map(|(name, capacity, accepts, label)| TankSpec {
                name: name.clone(),
                capacity: round(capacity.value(properties, index, content) * FULL_FLUID as f32),
                accepts: accepts.clone(),
                label: label.clone(),
            })
            .collect();
        let state = |index: &[usize]| BlockState(first_state + offset_of(properties, index) as u16);
        let mut active = index.to_vec();
        let mut idle = index.to_vec();
        for &(p, v) in &self.active {
            active[p] = v;
            // A property's default is its first value.
            idle[p] = 0;
        }
        if let (Some(burns), Some(energy)) = (&self.burns, &energy) {
            let tick = burns
                .power
                .div_ceil(crate::network::TICKS_PER_SECOND.into());
            if energy.capacity < tick {
                return Err(format!(
                    "machine `energy.capacity` of {} holds less than a network tick of its \
                     `burns.power` ({tick})",
                    energy.capacity
                ));
            }
        }
        if self.charges.is_some() && energy.as_ref().is_none_or(|energy| energy.max_in == 0) {
            return Err("machine `charges` needs an energy buffer with positive max_in".into());
        }
        if let (Some(drill), Some(energy)) = (&self.drill, &energy)
            && drill.energy > energy.capacity
        {
            return Err("machine `drill.energy` exceeds its `energy.capacity`".into());
        }
        // Relative ports follow facing even on blocks without a rotated model.
        let sides = if let Some(front) = facing {
            let left = resolve_face(PortFace::Left, facing).unwrap();
            let top = Direction::from_normal(front.normal().cross(left.normal())).unwrap();
            [
                top,
                top.opposite(),
                front,
                front.opposite(),
                left.opposite(),
                left,
            ]
        } else {
            Direction::ALL.map(turn)
        };
        Ok(Machine {
            irrigation: self.irrigation,
            ports,
            sides,
            sources: Vec::new(),
            energy,
            tanks,
            slots: self.slots.clone(),
            active: state(&active),
            idle: state(&idle),
            recipes: self.recipes.clone(),
            filters: self.filters.clone(),
            emits: self.emits.clone(),
            front: facing,
            drill: self.drill.clone(),
            charges: self.charges,
            pump: self.pump,
            outlet: self.outlet,
            gauge: self.gauge,
            burns: self.burns.clone(),
            sound: self.sound,
        })
    }
}

/// A machine's `recipes`, its slot groups and tanks found by name.
fn machine_recipes(
    def: &MachineRecipesDef,
    machine: &MachineDef,
    tanks: &[TankMix],
    slots: &[SlotGroupSpec],
) -> Result<MachineRecipes, String> {
    if def.tags.is_empty() {
        return Err("machine `recipes` names no recipe tags".into());
    }
    for tag in &def.tags {
        check_namespace(tag).map_err(|error| format!("machine recipe tag {error}"))?;
    }
    let uses = machine.energy.as_ref().map(|energy| &energy.uses);
    if uses.is_some_and(|uses| !matches!(uses, Attribute::Fixed(n) if *n == 0.0)) {
        return Err(
            "a recipe machine draws its recipes' energy itself; leave out `energy.use`".into(),
        );
    }
    let find = |names: &Option<Vec<String>>, default: &str| {
        let mut found_slots = Vec::new();
        let mut found_tanks = Vec::new();
        let (names, explicit) = match names {
            Some(names) => (names.clone(), true),
            None => (vec![default.to_string()], false),
        };
        for (i, name) in names.iter().enumerate() {
            if names[..i].contains(name) {
                return Err(format!("machine `recipes` names `{name}` twice"));
            }
            let group = slots.iter().position(|group| &group.name == name);
            let tank = tanks.iter().position(|(tank, ..)| tank == name);
            if explicit && group.is_none() && tank.is_none() {
                return Err(format!(
                    "machine `recipes` names `{name}`, which isn't one of its slot groups or tanks"
                ));
            }
            found_slots.extend(group);
            found_tanks.extend(tank);
        }
        Ok((found_slots, found_tanks))
    };
    let speed = def.speed.unwrap_or(1.0);
    if !(speed.is_finite() && speed > 0.0) {
        return Err(format!(
            "machine `recipes.speed` is {speed}; it must be over 0"
        ));
    }
    let energy = def.energy.unwrap_or(1.0);
    if !(energy.is_finite() && energy >= 0.0) {
        return Err(format!(
            "machine `recipes.energy` is {energy}; it must be at least 0"
        ));
    }
    let power = def.power.unwrap_or(0);
    if power > 0 && machine.energy.is_none() {
        return Err("machine `recipes.power` needs its `energy`: the buffer it's paid from".into());
    }
    if def.ahead.is_some() && !def.choose {
        return Err("machine `recipes.ahead` needs `choose: true`".into());
    }
    let ahead = def.ahead.unwrap_or(1);
    if ahead == 0 {
        return Err("machine `recipes.ahead` is 0; it must be at least 1".into());
    }
    let (input_slots, input_tanks) = find(&def.inputs, "input")?;
    let (output_slots, output_tanks) = find(&def.outputs, "output")?;
    Ok(MachineRecipes {
        tags: def.tags.clone(),
        input_slots,
        input_tanks,
        output_slots,
        output_tanks,
        speed,
        energy,
        power,
        choose: def.choose,
        ahead,
    })
}

/// The index of the tank or slot group a port names in `names`, or the
/// only one.
fn pick(what: &str, field: &str, named: Option<&str>, names: &[&str]) -> Result<usize, String> {
    match named {
        Some(name) => names
            .iter()
            .position(|n| *n == name)
            .ok_or_else(|| format!("names {what} `{name}`, which the machine doesn't have")),
        None if names.len() == 1 => Ok(0),
        None if names.is_empty() => Err(format!(
            "the machine has no {field} for it to use; give it `{field}`"
        )),
        None => Err(format!(
            "the machine has {} {field}; say which with `{}`",
            names.len(),
            if field == "tanks" { "tank" } else { "slots" }
        )),
    }
}

/// Works out the item port filters of the machine of the block at
/// `index` in [`Content::blocks`] (see [`ItemFilter`]), and checks that
/// what its `emits` names is an item. Run once every item has loaded,
/// since items load after blocks, and that some item has the stat its
/// `burns` names. An error leaves a filter passing nothing.
pub(super) fn bake_machine_items(
    def: &MachineDef,
    index: usize,
    namespace: &str,
    content: &mut Content,
) -> Result<(), String> {
    if let Some(emits) = &def.emits
        && let Ok(id) = qualify(&emits.item, namespace)
        && content.item(&id).is_none()
    {
        return Err(format!(
            "machine `emits.item` names `{id}`, which isn't an item"
        ));
    }
    if let Some(burns) = &def.burns
        && !(0..content.item_states.len()).any(|item| {
            content
                .burn_seconds(&burns.stat, ItemState(item as u32))
                .is_some()
        })
    {
        return Err(format!(
            "machine `burns.stat` names `{}`, a stat no item has",
            burns.stat
        ));
    }
    let mut filters = Vec::new();
    for (i, port) in def.ports.iter().enumerate() {
        if let Some(filter) = &port.filter {
            let items = item_states(filter, namespace, content)
                .map_err(|error| format!("machine port {}: `filter`: {error}", i + 1))?;
            filters.push(ItemFilter { items });
        }
    }
    let mut targets = BTreeMap::new();
    if let Some(drill) = &def.drill {
        let matched = block_states(&drill.blocks, namespace, content)
            .map_err(|error| format!("machine `drill.blocks`: {error}"))?;
        // One inverse lookup per definition, shared across all its states.
        // Break ties like item_for_block: the first exact match wins.
        // Don't substitute a later variant if that drop has another id.
        for (i, item) in content.item_states.iter().enumerate() {
            let Some(state) = item.block else { continue };
            if matched.binary_search(&state).is_err() {
                continue;
            }
            let block = content.block_of(state);
            if block.mineable
                && !block.has_block_entity()
                && block.script.is_none()
                && content.state(state).drops.is_none()
            {
                targets.entry(state).or_insert(ItemState(i as u32));
            }
        }
        targets.retain(|&state, item| {
            content.item_of(*item).unwrap().id == content.block_of(state).id
        });
        if targets.is_empty() {
            return Err("machine `drill.blocks` matches no mineable, unscripted plain block that drops itself".into());
        }
    } else if filters.is_empty() {
        return Ok(());
    }
    let targets = Arc::new(targets);
    let block = &content.blocks[index];
    let states = block.first_state as usize..(block.first_state + block.state_count) as usize;
    for state in &mut content.states[states] {
        if let Some(machine) = &mut state.machine {
            machine.filters = filters.clone();
            if let Some(drill) = &mut machine.drill {
                drill.targets = targets.clone();
            }
        }
    }
    Ok(())
}

fn solver_name(solver: Solver) -> &'static str {
    match solver {
        Solver::Energy => "energy",
        Solver::Fluid => "fluid",
        Solver::Item => "item",
    }
}

fn direction(name: &str) -> Option<Direction> {
    Direction::from_name(name)
}

#[cfg(test)]
mod tests;
