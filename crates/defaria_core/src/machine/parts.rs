//! The components a machine's block entity has, besides the server's
//! ports: an [`EnergyBuffer`], [`Tanks`] and [`Slots`], each from its
//! block's `machine`, [`MachineStatus`] and [`MachineActive`]. All but the
//! active flag (which is worked out from the voxel's state) are saved with
//! the block entity.

use std::collections::BTreeMap;

use bevy::prelude::*;

use crate::{
    block_entity::{BlockEntityPart, Taking, Value},
    content::{BlockState, Content, EnergySpec, SlotGroupSpec, TankSpec},
    identity::is_format,
    inventory::{
        Inventory, ItemStack, packed,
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

/// The most kinds of item a slot group with a `max_weight` holds, whatever
/// they weigh: far more than anyone would put in one by hand, but a limit on
/// what a crate full of the lightest things costs to save, send and search.
pub const MAX_KINDS: usize = 1000;

/// A named group of slots, each empty or holding some of one item.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SlotGroup {
    pub name: String,
    pub slots: Vec<Option<ItemStack>>,
    /// Count and weight limit on each slot. One that already holds more
    /// (its block's changed) keeps them. For a group with a `max_weight`,
    /// that.
    pub size: u32,
    /// Set for a group with no number of slots of its own, that all it holds
    /// together may weigh this much, as in a player's inventory: a slot for
    /// each kind, added as they come. What's taken out leaves its slot
    /// empty, so that the others keep theirs, until something else goes in
    /// it; empty ones at the end go.
    pub max_weight: Option<u32>,
    /// How many [levels](packed::levels) of containers go in: its machine's
    /// `nesting`, less the machine itself.
    pub nesting: u32,
    /// Whether items with something packed in them go in: not where it
    /// would be used up with them, as a recipe's ingredient or fuel.
    pub loaded: bool,
    /// Whether only items as they're made go in ([`ItemStack::is_plain`]):
    /// a recipe's ingredients, whose wear or fluid what it makes wouldn't
    /// have.
    pub plain: bool,
}

/// How full a [`SlotGroup`] is, to ask about many items without weighing it
/// again for each ([`SlotGroup::load`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Load {
    /// Worked out only for a group with a `max_weight`, as `kinds` is.
    weight: f32,
    /// How many of its slots have something in them.
    kinds: usize,
}

/// Whether `stack` is more containers deep than the `nesting` of a slot
/// group ([`SlotGroup::nesting`]) lets in.
pub fn too_deep(content: &Content, stack: &ItemStack, nesting: u32) -> bool {
    packed::levels(content, stack) > nesting
}

/// How many of `stack` go in an empty group limited to `max` in weight.
pub fn most_by_weight(content: &Content, stack: &ItemStack, max: u32) -> u32 {
    let whole = Inventory::spare_of(max as f32, 0.0);
    Inventory::room_in(Some(whole), stack.weight_each(content))
}

impl SlotGroup {
    fn of(spec: &SlotGroupSpec) -> Self {
        Self {
            name: spec.name.clone(),
            slots: vec![None; spec.count as usize],
            size: spec.size,
            max_weight: spec.max_weight,
            nesting: spec.nesting,
            loaded: spec.loaded,
            plain: spec.plain,
        }
    }

    /// How many of `stack`'s item one of its slots holds: none of what's
    /// too many containers deep, or holds something it can't take.
    pub fn slot_size(&self, content: &Content, stack: &ItemStack) -> u32 {
        if too_deep(content, stack, self.nesting)
            || (stack.is_loaded() && !self.loaded)
            || (self.plain && !stack.is_plain())
        {
            return 0;
        }
        match self.max_weight {
            Some(max) => {
                let room = most_by_weight(content, stack, max);
                room.min(if stack.is_alone(content) { 1 } else { u32::MAX })
            }
            None => Self::capacity(content, stack, self.size),
        }
    }

    /// What all it holds weighs.
    pub fn weight(&self, content: &Content) -> f32 {
        // Many alike would each round the same way.
        let weights = self.slots.iter().flatten();
        let weights = weights.map(|stack| f64::from(stack.weight(content)));
        weights.sum::<f64>() as f32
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
        if self.max_weight.is_some() {
            return self.insert_by_weight(content, stack);
        }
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

    /// [`SlotGroup::insert`] into a group with a `max_weight`.
    fn insert_by_weight(&mut self, content: &Content, mut stack: ItemStack) -> Option<ItemStack> {
        let mut going = stack.count.min(self.room_for(content, &stack));
        stack.count -= going;
        let alone = stack.is_alone(content);
        let mut there = self.slots.iter_mut().flatten();
        if !alone && let Some(there) = there.find(|there| there.same_kind(&stack)) {
            there.count += going;
            going = 0;
        }
        while going > 0 {
            let count = if alone { 1 } else { going };
            let new = Some(ItemStack {
                count,
                ..stack.clone()
            });
            match self.slots.iter_mut().find(|slot| slot.is_none()) {
                Some(slot) => *slot = new,
                None => self.slots.push(new),
            }
            going -= count;
        }
        (stack.count > 0).then_some(stack)
    }

    /// How full it is now.
    pub fn load(&self, content: &Content) -> Load {
        match self.max_weight {
            Some(_) => Load {
                weight: self.weight(content),
                kinds: self.slots.iter().flatten().count(),
            },
            None => Load::default(),
        }
    }

    /// [`SlotGroup::room_for`] in a group whose items may weigh `max`.
    fn room_by_weight(&self, content: &Content, stack: &ItemStack, max: u32, load: Load) -> u32 {
        let spare = Inventory::spare_of(max as f32, load.weight);
        let room = Inventory::room_in(Some(spare), stack.weight_each(content));
        if room == 0 || self.slot_size(content, stack) == 0 {
            return 0;
        }
        let free = MAX_KINDS.saturating_sub(load.kinds);
        if stack.is_alone(content) {
            return room.min(free as u32);
        }
        match (self.slots.iter().flatten()).find(|there| there.same_kind(stack)) {
            Some(there) => room.min(u32::MAX - there.count),
            None if free == 0 => 0,
            None => room,
        }
    }

    /// How many of `stack`'s kind would go in.
    pub fn room_for(&self, content: &Content, stack: &ItemStack) -> u32 {
        self.room_beside(content, stack, self.load(content))
    }

    /// [`SlotGroup::room_for`], given how full it is.
    pub fn room_beside(&self, content: &Content, stack: &ItemStack, load: Load) -> u32 {
        if let Some(max) = self.max_weight {
            return self.room_by_weight(content, stack, max, load);
        }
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
        self.drop_empty_end();
        Some(out)
    }

    /// Without the empty slots after its last item, for a group that adds
    /// slots as it needs them.
    fn drop_empty_end(&mut self) {
        if self.max_weight.is_some() {
            let used = self.slots.iter().rposition(Option::is_some);
            self.slots.truncate(used.map_or(0, |last| last + 1));
        }
    }

    /// Puts `saved` slots in, as they were: whatever they hold, even if it's
    /// more than would go in now. For a group that adds slots as it needs
    /// them, each kind in one slot and no empty ones, so those saved when it
    /// had a number of slots come out the same.
    fn restore(&mut self, content: &Content, saved: Vec<Option<ItemStack>>) {
        if self.max_weight.is_none() {
            if saved.len() > self.slots.len() {
                warn!(
                    "a machine's slot group `{}` has fewer slots now; the rest are lost",
                    self.name
                );
            }
            for (slot, saved) in self.slots.iter_mut().zip(saved) {
                *slot = saved;
            }
            return;
        }
        self.slots.clear();
        for stack in saved.into_iter().flatten() {
            // Asked first: what's by itself is like none of the rest, and
            // there may be a thousand.
            let alone = stack.is_alone(content);
            let mut there = self.slots.iter_mut().flatten();
            let same = (!alone).then(|| there.find(|there| there.same_kind(&stack)));
            match same
                .flatten()
                .and_then(|there| Some((there.count.checked_add(stack.count)?, there)))
            {
                Some((count, there)) => there.count = count,
                None => self.slots.push(Some(stack)),
            }
        }
    }

    /// Restores only what was just taken from this slot, before any
    /// insertions. Even old stacks above the current limit must be
    /// restored in full if a transfer was refused.
    pub fn put_back(&mut self, index: usize, stack: ItemStack) {
        if self.max_weight.is_some() && index >= self.slots.len() {
            self.slots.resize(index + 1, None);
        }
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

    fn preserves(&self, value: &Value, content: &Content) -> bool {
        let (Some(saved), Value::Table(restored)) = (value.as_table(), self.save(content)) else {
            return false;
        };
        saved.iter().all(|(name, slots)| {
            let (Value::List(before), Some(Value::List(after))) = (slots, restored.get(name))
            else {
                return false;
            };
            if self.group(name).is_some_and(|g| g.max_weight.is_some()) {
                // Weight-limited groups compact the gaps left by withdrawals.
                before
                    .iter()
                    .filter(|v| !matches!(v, Value::Table(t) if t.is_empty()))
                    .eq(after)
            } else {
                after.starts_with(before)
            }
        })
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
            let saved = (saved.iter())
                .map(|saved| load_stack(content, saved, "a machine's slot"))
                .collect::<Option<_>>()?;
            group.restore(content, saved);
        }
        Some(slots)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ship_can_restore_a_bin_with_gaps_but_not_missing_cargo() {
        use crate::content::{block, fixture};
        let content = fixture();
        let state = block("bin");
        let mut bin = Slots::new(state, content).unwrap();
        let group = &mut bin.0[0];
        for name in ["fixture:stone", "fixture:crate"] {
            assert!(
                group
                    .insert(content, ItemStack::one(content.default_item(name).unwrap()))
                    .is_none()
            );
        }
        group.take(0, 1).unwrap();
        assert!(group.slots[0].is_none());
        let saved = bin.save(content);
        let mut loaded = Slots::load(&saved, Slots::VERSION, state, content).unwrap();
        assert!(loaded.preserves(&saved, content));
        loaded.0[0].take(0, 1).unwrap();
        assert!(!loaded.preserves(&saved, content));
    }
}
