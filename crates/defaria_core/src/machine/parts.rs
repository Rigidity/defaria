//! The components a machine's block entity has, besides the server's
//! ports: an [`EnergyBuffer`], [`Tanks`] and [`Slots`], each from its
//! block's `machine`, [`MachineStatus`], [`MachineSpeed`] and [`MachineActive`]. All but the
//! active flag (which is worked out from the voxel's state) are saved with
//! the block entity.

use std::collections::BTreeMap;

use bevy::prelude::*;

use crate::{
    block_entity::{BlockEntityPart, Taking, Value},
    content::{BlockState, Content, EnergySpec, SlotGroupSpec, TankSpec},
    identity::is_format,
    inventory::{
        ItemStack, packed,
        saved::{load_stack, save_stack},
    },
};

/// Default limits on both item count and weight in a slot. A
/// unique item (see `docs/modding.md`), or one with something packed in it
/// ([`packed`]), takes a slot of its own, one to a slot.
pub const SLOT_SIZE: u32 = 100;

/// Whether a machine is working. Its solver or script sets it, and the
/// engine puts the voxel in the block's `active_state` while it's true,
/// and back to the defaults when it's false (see
/// [`Machine::active`](crate::content::Machine)). Not saved: it's read
/// from the voxel's state when the block entity is made.
#[derive(
    Component,
    Reflect,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[reflect(Component)]
pub struct MachineActive(pub bool);

impl BlockEntityPart for MachineActive {
    const KEY: &'static str = "active";
    const SAVED: bool = false;

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        let machine = content.machine(state)?;
        Some(Self(
            machine.active != machine.idle && state == machine.active,
        ))
    }

    fn save(&self, _: &Content) -> Value {
        Value::Bool(self.0)
    }

    fn load(_: &Value, _: u32, state: BlockState, content: &Content) -> Option<Self> {
        Self::new(state, content)
    }
}

/// The longest a machine's [`MachineStatus`] is, in characters: what fits
/// beside the machine's name without making its screen wider.
pub const MAX_STATUS: usize = 40;

/// What a machine's script says it's doing (`m:set_status`), which its
/// screen shows: empty for nothing. Only machines with a script have one.
#[derive(
    Component, Reflect, Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct MachineStatus(pub String);

impl MachineStatus {
    /// `text` on one line, without characters that show nothing themselves,
    /// cut to [`MAX_STATUS`] characters.
    pub fn of(text: &str) -> Self {
        let text: String = text.chars().filter(|&c| !is_format(c)).collect();
        let words: Vec<&str> = text
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .collect();
        let line: String = words.join(" ").chars().take(MAX_STATUS).collect();
        Self(line.trim_end().into())
    }
}

impl BlockEntityPart for MachineStatus {
    const KEY: &'static str = "status";

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        content.machine(state)?;
        content.block_of(state).script.as_ref()?;
        Some(Self::default())
    }

    fn save(&self, _: &Content) -> Value {
        Value::Text(self.0.clone())
    }

    fn load(value: &Value, _: u32, state: BlockState, content: &Content) -> Option<Self> {
        let new = Self::new(state, content)?;
        Some(match value {
            Value::Text(text) => Self::of(text),
            _ => new,
        })
    }

    /// Its script says it again as it runs.
    fn taking(&self) -> Taking {
        Taking::Along
    }
}

/// The fastest a script may run its machine, as a number of times its
/// usual speed: it runs that many ticks' work on each network tick.
pub const MAX_SPEED: f32 = 10.0;

/// How fast a machine's script has it working (`m:set_speed`), in
/// thousandths of its usual speed. It changes how often the machine works,
/// never what a tick of its work takes or makes: at a quarter speed it
/// works on one network tick in four, and at one and a half on some twice
/// ([`MachineSpeed::ticks`]). So a recipe's progress still counts whole
/// ticks of work, and each item costs the same energy at any speed. Only
/// machines with a script and recipes or fuel to burn have one.
#[derive(
    Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct MachineSpeed(u32);

impl Default for MachineSpeed {
    fn default() -> Self {
        Self(Self::USUAL)
    }
}

impl MachineSpeed {
    const USUAL: u32 = 1000;

    /// `speed` times as fast as usual, to a thousandth; `None` unless it's
    /// from 0 (stopped) to [`MAX_SPEED`].
    pub fn of(speed: f64) -> Option<Self> {
        (0.0..=f64::from(MAX_SPEED))
            .contains(&speed)
            .then(|| Self((speed * f64::from(Self::USUAL)).round() as u32))
    }

    /// How many times as fast as usual.
    pub fn factor(self) -> f64 {
        f64::from(self.0) / f64::from(Self::USUAL)
    }

    /// Whether it's stopped: a speed of 0.
    pub fn is_stopped(self) -> bool {
        self.0 == 0
    }

    /// Seconds for this many ticks of work at the current speed, rounded
    /// up, or no estimate while stopped.
    pub fn seconds_for(self, ticks: u32) -> Option<u64> {
        let rate = u64::from(self.0) * u64::from(crate::network::TICKS_PER_SECOND);
        (!self.is_stopped()).then(|| (u64::from(ticks) * u64::from(Self::USUAL)).div_ceil(rate))
    }

    /// How many ticks' work it does on network tick `tick`: spread evenly,
    /// so any thousand ticks in a row add up to its speed exactly.
    pub fn ticks(self, tick: u64) -> u32 {
        let usual = u64::from(Self::USUAL);
        let (tick, speed) = (tick % usual, u64::from(self.0));
        (speed * (tick + 1) / usual - speed * tick / usual) as u32
    }
}

impl BlockEntityPart for MachineSpeed {
    const KEY: &'static str = "speed";

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        let machine = content.machine(state)?;
        content.block_of(state).script.as_ref()?;
        (machine.recipes.is_some() || machine.burns.is_some()).then(Self::default)
    }

    fn save(&self, _: &Content) -> Value {
        Value::Int(self.0.into())
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        let new = Self::new(state, content)?;
        let saved = (version == 1).then(|| value.as_int()).flatten();
        Some(
            saved
                .and_then(|speed| Self::of(speed as f64 / f64::from(Self::USUAL)))
                .unwrap_or(new),
        )
    }

    /// Speed travels with a loaded machine. An empty one can stack and
    /// its script can set the speed again on placement.
    fn taking(&self) -> Taking {
        Taking::Along
    }
}

/// The energy a machine holds, in joules, and how fast (in watts) it may take
/// and give it, make it and use it. Only `stored` is saved; the rest comes
/// from the block.
#[derive(
    Component,
    Reflect,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[reflect(Component)]
pub struct EnergyBuffer {
    pub stored: u64,
    pub capacity: u64,
    /// The most it takes in a second.
    pub max_in: u64,
    /// The most it gives in a second.
    pub max_out: u64,
    /// What it makes on its own in a second (a creative generator).
    pub generate: u64,
    /// The most its script may make in a second (see
    /// `docs/scripting.md`).
    pub max_generate: u64,
    /// What it uses up in a second while it works (a powered lamp).
    pub uses: u64,
}

impl EnergyBuffer {
    fn of(spec: &EnergySpec) -> Self {
        Self {
            stored: 0,
            capacity: spec.capacity,
            max_in: spec.max_in,
            max_out: spec.max_out,
            generate: spec.generate,
            max_generate: spec.max_generate,
            uses: spec.uses,
        }
    }

    /// How much more it holds.
    pub fn room(&self) -> u64 {
        self.capacity.saturating_sub(self.stored)
    }

    /// Puts up to `amount` in, as much as there's room for, and returns how
    /// much went in. Rates are the caller's to apply.
    pub fn fill(&mut self, amount: u64) -> u64 {
        let taken = amount.min(self.room());
        self.stored += taken;
        taken
    }

    /// Takes up to `amount` out, and returns how much came out.
    pub fn drain(&mut self, amount: u64) -> u64 {
        let given = amount.min(self.stored);
        self.stored -= given;
        given
    }

    /// Takes the sizes of `spec`, keeping what's stored (even over a
    /// smaller capacity: nothing's lost, it just takes no more).
    pub fn follow(&mut self, spec: &EnergySpec) {
        let new = Self {
            stored: self.stored,
            ..Self::of(spec)
        };
        *self = new;
    }
}

impl BlockEntityPart for EnergyBuffer {
    const KEY: &'static str = "energy";

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        content.machine(state)?.energy.as_ref().map(Self::of)
    }

    fn save(&self, _: &Content) -> Value {
        Value::Int(self.stored.min(i64::MAX as u64) as i64)
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        if version != 1 {
            return None;
        }
        let stored = u64::try_from(value.as_int()?).ok()?;
        Some(Self {
            stored,
            ..Self::new(state, content)?
        })
    }
}

/// A slower-burning job can use this fire again after the hot job.
#[derive(Reflect, Debug, Clone, PartialEq, Eq)]
pub struct PausedFire {
    pub left: u32,
    pub total: u32,
    pub heat: u32,
    pub stored: u64,
}

/// The fuel a machine that burns (a `burns` machine) is burning: how many
/// network ticks of it are left, of how many it burns in all. Saved, so
/// a half-burnt log goes on burning after a reload.
#[derive(
    Component, Reflect, Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Burning {
    pub left: u32,
    pub total: u32,
    /// Heat of this fire and the energy still in its buffer.
    pub heat: u32,
    /// Uncredited fraction of one burn tick in a small buffer.
    #[serde(skip)]
    pub pending: u64,
    /// Cooler fires interrupted by hotter jobs, in increasing heat order.
    #[serde(skip)]
    pub paused: Vec<PausedFire>,
}

impl Burning {
    /// Empty, extinguished fires cannot start even a free first tick.
    pub fn available_heat(&self, stored: u64) -> u32 {
        if self.is_lit() || stored > 0 || self.pending > 0 {
            self.heat
        } else {
            0
        }
    }

    /// Whether it has fuel burning.
    pub fn is_lit(&self) -> bool {
        self.left > 0
    }

    /// How much of its fuel is left, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            self.left as f32 / self.total as f32
        }
    }
}

impl BlockEntityPart for Burning {
    const KEY: &'static str = "burning";
    const VERSION: u32 = 2;

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        content
            .machine(state)?
            .burns
            .as_ref()
            .map(|_| Self::default())
    }

    fn save(&self, _: &Content) -> Value {
        let mut table = BTreeMap::new();
        if self.pending > 0 {
            table.insert("pending".into(), Value::Int(self.pending as i64));
        }
        if self.is_lit() || self.heat > 0 {
            table.insert("left".into(), Value::Int(self.left.into()));
            table.insert("total".into(), Value::Int(self.total.into()));
            table.insert("heat".into(), Value::Int(self.heat.into()));
        }
        if !self.paused.is_empty() {
            let paused = self
                .paused
                .iter()
                .map(|fire| {
                    Value::Table(BTreeMap::from([
                        ("left".into(), Value::Int(fire.left.into())),
                        ("total".into(), Value::Int(fire.total.into())),
                        ("heat".into(), Value::Int(fire.heat.into())),
                        ("stored".into(), Value::Int(fire.stored as i64)),
                    ]))
                })
                .collect();
            table.insert("paused".into(), Value::List(paused));
        }
        Value::Table(table)
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        if !matches!(version, 1 | 2) {
            return None;
        }
        let mut fire = Self::new(state, content)?;
        let table = value.as_table()?;
        let number =
            |t: &BTreeMap<String, Value>, key: &str| u32::try_from(t.get(key)?.as_int()?).ok();
        if let (Some(left), Some(total)) = (number(table, "left"), number(table, "total"))
            && left <= total
        {
            fire.left = left;
            fire.total = total;
            // Older saves recorded no fuel identity. Keep their burning
            // time available to ordinary recipes.
            if version == 2 {
                fire.heat = number(table, "heat")?;
            }
        }
        if version == 2
            && let Some(pending) = table.get("pending")
        {
            fire.pending = u64::try_from(pending.as_int()?).ok()?;
        }
        if version == 2
            && let Some(Value::List(saved)) = table.get("paused")
        {
            for entry in saved {
                let t = entry.as_table()?;
                let total = number(t, "total")?;
                fire.paused.push(PausedFire {
                    left: number(t, "left")?.min(total),
                    total,
                    heat: number(t, "heat")?,
                    stored: u64::try_from(t.get("stored")?.as_int()?).ok()?,
                });
            }
        }
        Some(fire)
    }

    /// Ash, with nothing left to burn, stays with only what's in the rest.
    fn taking(&self) -> Taking {
        match self.is_lit() || self.pending > 0 || !self.paused.is_empty() {
            true => Taking::Taken,
            false => Taking::Along,
        }
    }
}

/// A machine's fluid tanks, in order of name.
#[derive(
    Component, Reflect, Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Tanks(pub Vec<Tank>);

/// One tank: some amount of one fluid, in [`FULL_FLUID`] units
/// (thousandths of a block, as the world counts fluid).
///
/// [`FULL_FLUID`]: crate::content::FULL_FLUID
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Tank {
    pub name: String,
    /// The fluid's block id, or `None` while it's empty.
    pub fluid: Option<String>,
    pub amount: u64,
    pub capacity: u64,
    /// The fluids it takes, by block id; empty for any.
    pub accepts: Vec<String>,
}

impl Tank {
    fn of(spec: &TankSpec) -> Self {
        Self {
            name: spec.name.clone(),
            fluid: None,
            amount: 0,
            capacity: spec.capacity,
            accepts: spec.accepts.clone(),
        }
    }

    /// Whether it takes `fluid` now: one it accepts, and the one it holds
    /// if it isn't empty.
    pub fn takes(&self, fluid: &str) -> bool {
        (self.accepts.is_empty() || self.accepts.iter().any(|f| f == fluid))
            && self.fluid.as_deref().is_none_or(|own| own == fluid)
    }

    /// How much more it holds.
    pub fn room(&self) -> u64 {
        self.capacity.saturating_sub(self.amount)
    }

    /// Puts up to `amount` of `fluid` in, if it takes it, and returns how
    /// much went in.
    pub fn fill(&mut self, fluid: &str, amount: u64) -> u64 {
        if !self.takes(fluid) {
            return 0;
        }
        let taken = amount.min(self.room());
        if taken > 0 {
            self.amount += taken;
            self.fluid = Some(fluid.to_string());
        }
        taken
    }

    /// Takes up to `amount` out, and returns how much came out (of the
    /// fluid it held). Empty, it holds no fluid.
    pub fn drain(&mut self, amount: u64) -> u64 {
        let given = amount.min(self.amount);
        self.amount -= given;
        if self.amount == 0 {
            self.fluid = None;
        }
        given
    }
}

impl Tanks {
    fn of(specs: &[TankSpec]) -> Self {
        Self(specs.iter().map(Tank::of).collect())
    }

    pub fn get(&self, name: &str) -> Option<&Tank> {
        self.0.iter().find(|tank| tank.name == name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Tank> {
        self.0.iter_mut().find(|tank| tank.name == name)
    }

    /// How much of `fluid` it holds in all its tanks.
    pub fn total(&self, fluid: &str) -> u64 {
        self.0
            .iter()
            .filter(|tank| tank.fluid.as_deref() == Some(fluid))
            .map(|tank| tank.amount)
            .sum()
    }

    /// Takes the sizes and fluids of `specs`, keeping what's in each tank.
    pub fn follow(&mut self, specs: &[TankSpec]) {
        let mut new = Self::of(specs);
        for tank in &mut new.0 {
            if let Some(old) = self.get(&tank.name) {
                tank.fluid = old.fluid.clone();
                tank.amount = old.amount;
            }
        }
        *self = new;
    }
}

impl BlockEntityPart for Tanks {
    const KEY: &'static str = "tanks";

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        let machine = content.machine(state)?;
        (!machine.tanks.is_empty()).then(|| Self::of(&machine.tanks))
    }

    /// Each tank that isn't empty, by name: `{ fluid, amount }`.
    fn save(&self, _: &Content) -> Value {
        Value::Table(
            self.0
                .iter()
                .filter_map(|tank| {
                    let fluid = tank.fluid.clone()?;
                    let value = Value::Table(BTreeMap::from([
                        ("fluid".to_string(), Value::Text(fluid)),
                        (
                            "amount".to_string(),
                            Value::Int(tank.amount.min(i64::MAX as u64) as i64),
                        ),
                    ]));
                    Some((tank.name.clone(), value))
                })
                .collect(),
        )
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        if version != 1 {
            return None;
        }
        let saved = value.as_table()?;
        let mut tanks = Self::new(state, content)?;
        for (name, value) in saved {
            let Some(tank) = tanks.get_mut(name) else {
                warn!("a machine's tank `{name}` isn't there any more; its fluid is lost");
                continue;
            };
            let value = value.as_table()?;
            let Some(Value::Text(fluid)) = value.get("fluid") else {
                return None;
            };
            tank.fluid = Some(fluid.clone());
            tank.amount = u64::try_from(value.get("amount")?.as_int()?).ok()?;
        }
        Some(tanks)
    }
}

/// A machine's item slots, in groups, in order of name.
#[derive(
    Component, Reflect, Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Slots(pub Vec<SlotGroup>);

/// A named group of slots, each empty or holding some of one item.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SlotGroup {
    pub name: String,
    pub slots: Vec<Option<ItemStack>>,
    /// Count and weight limit on each slot. One that already holds more
    /// (its block's changed) keeps them.
    pub size: u32,
    /// How many [levels](packed::levels) of containers go in: its machine's
    /// `nesting`, less the machine itself.
    pub nesting: u32,
    /// Whether items with something packed in them go in: not where it
    /// would be used up with them, as a recipe's ingredient or fuel.
    pub loaded: bool,
}

/// Whether `stack` is more containers deep than the `nesting` of a slot
/// group ([`SlotGroup::nesting`]) lets in.
pub fn too_deep(content: &Content, stack: &ItemStack, nesting: u32) -> bool {
    packed::levels(content, stack) > nesting
}

impl SlotGroup {
    fn of(spec: &SlotGroupSpec) -> Self {
        Self {
            name: spec.name.clone(),
            slots: vec![None; spec.count as usize],
            size: spec.size,
            nesting: spec.nesting,
            loaded: spec.loaded,
        }
    }

    /// How many of `stack`'s item one of its slots holds: none of what's
    /// too many containers deep, or holds something it can't take.
    pub fn slot_size(&self, content: &Content, stack: &ItemStack) -> u32 {
        if too_deep(content, stack, self.nesting) || (stack.is_loaded() && !self.loaded) {
            return 0;
        }
        Self::capacity(content, stack, self.size)
    }

    /// Applied by both the recipe checker and live transfers. Even an
    /// oversized item fits alone. Match the pack's rounding tolerance.
    pub(crate) fn capacity(content: &Content, stack: &ItemStack, size: u32) -> u32 {
        if stack.is_alone(content) {
            return 1;
        }
        let weight = stack.weight_each(content);
        if weight <= 1.0 {
            return size;
        }
        let by_weight = (size as f32 * (1.0 + 1e-6) / weight).floor() as u32;
        by_weight.max(1).min(size)
    }

    /// Puts as much of `stack` in as fits: onto slots holding the same
    /// kind first, then into empty ones, in order. Returns what didn't
    /// fit, if anything.
    pub fn insert(&mut self, content: &Content, mut stack: ItemStack) -> Option<ItemStack> {
        let size = self.slot_size(content, &stack);
        for slot in self.slots.iter_mut().flatten() {
            if stack.count == 0 {
                break;
            }
            if slot.same_kind(&stack) {
                let moved = stack.count.min(size.saturating_sub(slot.count));
                slot.count += moved;
                stack.count -= moved;
            }
        }
        for slot in &mut self.slots {
            if stack.count == 0 {
                break;
            }
            if slot.is_none() && size > 0 {
                let moved = stack.count.min(size);
                *slot = Some(ItemStack {
                    count: moved,
                    ..stack.clone()
                });
                stack.count -= moved;
            }
        }
        (stack.count > 0).then_some(stack)
    }

    /// How many of `stack`'s kind would go in.
    pub fn room_for(&self, content: &Content, stack: &ItemStack) -> u32 {
        let size = self.slot_size(content, stack);
        self.slots
            .iter()
            .map(|slot| match slot {
                None => size,
                Some(there) if there.same_kind(stack) => size.saturating_sub(there.count),
                Some(_) => 0,
            })
            .fold(0u32, u32::saturating_add)
    }

    /// Takes up to `count` out of slot `index`, and returns what came out.
    pub fn take(&mut self, index: usize, count: u32) -> Option<ItemStack> {
        let slot = self.slots.get_mut(index)?;
        let there = slot.as_mut()?;
        let taken = count.min(there.count);
        if taken == 0 {
            return None;
        }
        there.count -= taken;
        let out = ItemStack {
            count: taken,
            ..there.clone()
        };
        if there.count == 0 {
            *slot = None;
        }
        Some(out)
    }

    /// Restores only what was just taken from this slot, before any
    /// insertions. Even old stacks above the current limit must be
    /// restored in full if a transfer was refused.
    pub fn put_back(&mut self, index: usize, stack: ItemStack) {
        match &mut self.slots[index] {
            Some(there) => {
                debug_assert!(there.same_kind(&stack));
                there.count += stack.count;
            }
            empty => *empty = Some(stack),
        }
    }

    /// How many items of every kind it holds, in all.
    pub fn total(&self) -> u64 {
        self.slots.iter().flatten().map(|s| s.count as u64).sum()
    }
}

impl Slots {
    /// Try the groups in recipe order. Return what none could take.
    pub fn insert_into(
        &mut self,
        content: &Content,
        groups: &[usize],
        mut stack: ItemStack,
    ) -> Option<ItemStack> {
        for &group in groups {
            stack = self.0[group].insert(content, stack)?;
        }
        Some(stack)
    }

    pub(crate) fn of(specs: &[SlotGroupSpec]) -> Self {
        Self(specs.iter().map(SlotGroup::of).collect())
    }

    pub fn group(&self, name: &str) -> Option<&SlotGroup> {
        self.0.iter().find(|group| group.name == name)
    }

    pub fn group_mut(&mut self, name: &str) -> Option<&mut SlotGroup> {
        self.0.iter_mut().find(|group| group.name == name)
    }

    /// How many items of every kind it holds, in all.
    pub fn total(&self) -> u64 {
        self.0.iter().map(SlotGroup::total).sum()
    }
}

impl BlockEntityPart for Slots {
    const KEY: &'static str = "slots";
    /// 2 added the fluid a container in a slot holds; 3 a unique item's
    /// data.
    const VERSION: u32 = 3;

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        let machine = content.machine(state)?;
        (!machine.slots.is_empty()).then(|| Self::of(&machine.slots))
    }

    /// Each group by name: a list of its slots, each `{}` when empty or
    /// `{ item, count }`, the item by its saved name, with `fluid` and
    /// `amount` for a fluid container holding some, and what else
    /// [`save_stack`] says.
    fn save(&self, content: &Content) -> Value {
        let slot = |slot: &Option<ItemStack>| {
            (slot.as_ref())
                .and_then(|stack| save_stack(content, stack))
                .unwrap_or_else(|| Value::Table(BTreeMap::new()))
        };
        Value::Table(
            self.0
                .iter()
                .map(|group| {
                    let slots = group.slots.iter().map(slot).collect();
                    (group.name.clone(), Value::List(slots))
                })
                .collect(),
        )
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        if version != Self::VERSION {
            return None;
        }
        let mut slots = Self::new(state, content)?;
        for (name, value) in value.as_table()? {
            let Value::List(saved) = value else {
                return None;
            };
            let Some(group) = slots.group_mut(name) else {
                warn!("a machine's slot group `{name}` isn't there any more; its items are lost");
                continue;
            };
            for (slot, saved) in group.slots.iter_mut().zip(saved) {
                *slot = load_stack(content, saved, "a machine's slot")?;
            }
            if saved.len() > group.slots.len() {
                warn!("a machine's slot group `{name}` has fewer slots now; the rest are lost");
            }
        }
        Some(slots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Work is spread evenly over the ticks, and adds up to the speed
    /// exactly over any thousand of them.
    #[test]
    fn a_speed_spreads_its_work_evenly() {
        let ticks = |speed: f64, n: u64| -> Vec<u32> {
            let speed = MachineSpeed::of(speed).unwrap();
            (0..n).map(|tick| speed.ticks(tick)).collect()
        };
        assert_eq!(ticks(1.0, 5), [1; 5]);
        assert_eq!(ticks(0.0, 5), [0; 5]);
        assert_eq!(ticks(10.0, 5), [10; 5]);
        assert_eq!(ticks(0.25, 8), [0, 0, 0, 1, 0, 0, 0, 1]);
        assert_eq!(ticks(0.75, 4), [0, 1, 1, 1]);
        assert_eq!(ticks(1.5, 4), [1, 2, 1, 2]);
        for thousandths in [1, 333, 750, 999, 1001, 1500, 7777] {
            let speed = MachineSpeed(thousandths);
            for from in [0, 1, 517, 123_456_789] {
                let work: u32 = (from..from + 1000).map(|tick| speed.ticks(tick)).sum();
                assert_eq!(work, thousandths, "from {from}");
            }
        }
    }

    #[test]
    fn a_speed_is_from_stopped_to_the_most() {
        assert_eq!(MachineSpeed::of(1.0), Some(MachineSpeed::default()));
        assert!(MachineSpeed::of(0.0).unwrap().is_stopped());
        assert_eq!(MachineSpeed::of(0.3333).unwrap().factor(), 0.333);
        assert!(MachineSpeed::of(f64::from(MAX_SPEED)).is_some());
        for wrong in [-0.1, 10.1, f64::NAN, f64::INFINITY] {
            assert_eq!(MachineSpeed::of(wrong), None, "{wrong}");
        }
    }
}
