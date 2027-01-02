//! Machines' parts, as both sides know them: what a machine's block
//! entity keeps ([`EnergyBuffer`], [`Tanks`], [`Slots`], [`Burning`],
//! [`MachineActive`], and what a player has told it, [`Orders`]),
//! which the client is sent for a machine's screen, and [`exchange`],
//! moving items between a machine and the player. Giving machines their
//! parts and keeping them up to date is the server's
//! (`defaria_server::machine`).

pub mod exchange;
mod orders;
mod parts;
pub mod sides;

pub use orders::{CRAFTS_AHEAD, Keep, MAX_NAMED, Order, Orders};
pub use parts::{
    Burning, EnergyBuffer, Load, MAX_KINDS, MAX_STATUS, MachineActive, MachineStatus, PausedFire,
    SLOT_SIZE, SlotGroup, Slots, Tank, Tanks, most_by_weight, too_deep,
};

/// Whether `machine` has a screen: slots, tanks or recipes. Its energy
/// shows on the screen of one that has, but on its own isn't worth taking
/// right click from placing.
pub fn has_screen(machine: &crate::content::Machine) -> bool {
    !machine.slots.is_empty() || !machine.tanks.is_empty() || machine.recipes.is_some()
}
