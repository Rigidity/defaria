//! Portable energy uses the unique item's saved table for whole joules.
//! One joule delivered costs one wear unit. Charging never repairs a cell.
use crate::{
    block_entity::Value,
    content::{Content, ItemState},
    inventory::ItemStack,
    worn::Worn,
};
use bevy::prelude::Reflect;

pub const CHARGE: &str = "stored_joules";
pub const CAPACITY: &str = "cell_capacity";
/// What a tool draws from its cell while it works, in watts, as a stat of it.
pub const WORK_WATTS: &str = "work_watts";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub charge: u32,
    pub capacity: u32,
    pub life: crate::durability::Durability,
}

impl Cell {
    pub fn read(content: &Content, stack: &ItemStack) -> Option<Self> {
        let life = crate::durability::durability(content, stack)?;
        let charge = match stack.data.table.as_ref().and_then(|data| data.get(CHARGE)) {
            Some(Value::Int(j)) => (*j).clamp(0, u32::MAX as i64) as u32,
            _ => 0,
        };
        Self::at(content, stack.item, life, charge)
    }

    pub fn at(
        content: &Content,
        item: ItemState,
        life: crate::durability::Durability,
        charge: u32,
    ) -> Option<Self> {
        let rated = content.item_state(item)?.stat(CAPACITY)? as u32;
        let capacity =
            (u64::from(rated) * u64::from(life.left)).div_ceil(u64::from(life.most)) as u32;
        Some(Self {
            charge: charge.min(capacity),
            capacity,
            life,
        })
    }
}

fn store(stack: &mut ItemStack, joules: u32) {
    let table = stack.data.table.get_or_insert_with(Default::default);
    if joules == 0 {
        table.remove(CHARGE);
        if table.is_empty() {
            stack.data.table = None;
        }
    } else {
        table.insert(CHARGE.into(), Value::Int(joules.into()));
    }
}

pub fn charge(content: &Content, stack: &mut ItemStack, available: u64) -> u64 {
    let Some(cell) = Cell::read(content, stack) else {
        return 0;
    };
    let added = available.min(u64::from(cell.capacity - cell.charge));
    if added > 0 {
        store(stack, cell.charge + added as u32);
    }
    added
}

/// A charger may have delivered energy since the player grabbed the slot.
/// Accept only a forward charge change, keeping every other visible field.
pub fn charged_since(content: &Content, current: &ItemStack, seen: &ItemStack) -> bool {
    let (Some(now), Some(before)) = (Cell::read(content, current), Cell::read(content, seen))
    else {
        return false;
    };
    if now.charge <= before.charge || current.data.copy != seen.data.copy {
        return false;
    }
    let mut updated = seen.clone();
    store(&mut updated, now.charge);
    current.looks_like(&updated)
}

pub fn supply<'a>(content: &Content, worn: &'a Worn) -> Option<(&'a ItemStack, Cell)> {
    worn.0
        .values()
        .find_map(|s| Some((s, Cell::read(content, s)?)))
}

pub fn spend(content: &Content, worn: &mut Worn, cost: u32) -> bool {
    let Some((s, cell)) = worn
        .0
        .values_mut()
        .find_map(|s| Cell::read(content, s).map(|c| (s, c)))
    else {
        return false;
    };
    if cell.charge < cost {
        return false;
    }
    s.data.wear = s.data.wear.saturating_add(cost).min(cell.life.most);
    store(s, cell.charge - cost);
    true
}

pub fn hit_cost(content: &Content, item: Option<ItemState>, seconds: f32) -> u32 {
    item.and_then(|id| content.item_state(id)?.stat(WORK_WATTS))
        .map_or(0, |watts| (watts * seconds).ceil() as u32)
}

/// Shared movement tuning for one input step. Only the server debits the cell.
#[derive(Debug, Clone, Copy, PartialEq, Reflect, serde::Serialize, serde::Deserialize)]
pub struct Lift {
    pub acceleration: f64,
    pub speed: f64,
    pub descent: f64,
    pub watts: u32,
    pub available: u32,
}

impl Lift {
    pub fn payment(self, credit: u32) -> Option<(u32, u32)> {
        let (cost, next) = debit(self.watts, credit);
        (cost <= self.available).then_some((cost, next))
    }
}

// Prepay the first partial joule. Even a series of single-tick
// presses pays the same total as sustained thrust.
fn debit(watts: u32, credit: u32) -> (u32, u32) {
    let hz = crate::physics::STEP_HZ;
    let needed = i64::from(watts) - i64::from(credit);
    let cost = (needed.max(0) as u64).div_ceil(hz);
    (cost as u32, ((cost * hz) as i64 - needed) as u32)
}

/// The lift that what's worn gives.
pub fn lift(content: &Content, worn: &Worn) -> Option<Lift> {
    lift_of(content, supply(content, worn)?.0)
}

/// The lift `stack` gives once it's worn.
pub fn lift_of(content: &Content, stack: &ItemStack) -> Option<Lift> {
    let cell = Cell::read(content, stack)?;
    let state = content.item_state(stack.item)?;
    let watts = state.stat("lift_watts")? as u32;
    let lift = Lift {
        acceleration: state.stat("lift_acceleration")?.into(),
        speed: state.stat("lift_speed")?.into(),
        descent: state.stat("landing_speed")?.into(),
        watts,
        available: cell.charge,
    };
    (watts > 0 && lift.acceleration > 0. && lift.speed > 0. && lift.descent > 0.).then_some(lift)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grabbing_a_charging_cell_tolerates_only_added_joules() {
        let content = crate::content::fixture();
        let mut seen = ItemStack::new(content.default_item("fixture:flight_pack").unwrap(), 1);
        let mut current = seen.clone();
        charge(content, &mut current, 20);
        assert!(charged_since(content, &current, &seen));
        charge(content, &mut seen, 10);
        assert!(charged_since(content, &current, &seen));
        assert!(!charged_since(content, &seen, &current));
        current.data.copy = Some(4);
        assert!(!charged_since(content, &current, &seen));
        current.data.copy = None;
        current.data.wear += 1;
        assert!(!charged_since(content, &current, &seen));
        current.data.wear -= 1;
        current
            .data
            .table
            .as_mut()
            .unwrap()
            .insert("other".into(), Value::Int(1));
        assert!(!charged_since(content, &current, &seen));
    }

    #[test]
    fn thrust_pays_the_exact_watts_over_a_second() {
        for watts in [1, 59, 60, 2000, u32::MAX] {
            let (mut credit, mut total) = (0, 0);
            for _ in 0..crate::physics::STEP_HZ {
                let (cost, next) = debit(watts, credit);
                total += cost;
                credit = next;
            }
            assert_eq!((total, credit), (watts, 0));
        }
    }
}
