//! Using things: right click, as a [`UseAction`] the player takes.
//!
//! One system reads right click (`input::using`): while playing, with
//! the cursor locked (the click that locks it uses nothing), it gives the
//! local player a [`Use`] for the frame, with whether Shift is held (it
//! sneaks past what a block or item does when used, to place) and the
//! block under the crosshair. Gameplay acts on the use, never on the
//! mouse, so a player that isn't this game's (a server's) uses things
//! the same way.
//!
//! What a use does is decided in one place, the order of [`UseStep`]:
//! each step runs only while the use is unclaimed, and claims it
//! ([`UseAction::claim`]) if it's the step's, so nothing after it acts on
//! it too. In order, picking up the dropped item under the crosshair,
//! putting down the item in hand (with Shift, one that places no block),
//! the wrench (an item's action, in hand), a fluid container in hand, a block's script's `on_use`,
//! reading a block that holds a clue, a machine's screen or a ship's, an item's script's `on_use`, eating the food in
//! hand, putting on what's worn, and last placing the block in hand.
//!
//! Some uses last while right click is held (eating): [`HoldingUse`] is
//! whether it is, which the client sends as it changes.

use bevy::prelude::*;

use crate::block_edit::Hit;

pub struct UseActionPlugin;

impl Plugin for UseActionPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<UseAction>()
            .register_type::<HoldingUse>()
            .configure_sets(
                Update,
                // Each step after the input only while a use is unclaimed,
                // checked as the step comes up, so none runs after a claim.
                (
                    UseStep::Input,
                    UseStep::PickUp.run_if(pending),
                    UseStep::Lay.run_if(pending),
                    UseStep::Wrench.run_if(pending),
                    UseStep::Container.run_if(pending),
                    UseStep::Block.run_if(pending),
                    UseStep::Read.run_if(pending),
                    UseStep::Screen.run_if(pending),
                    UseStep::Item.run_if(pending),
                    UseStep::Food.run_if(pending),
                    UseStep::Wear.run_if(pending),
                    UseStep::Place.run_if(pending),
                )
                    .chain_ignore_deferred()
                    .in_set(UseSystems),
            );
    }
}

/// Everything that reads or acts on [`UseAction`]s.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct UseSystems;

/// The steps of [`UseSystems`], in order of precedence: each acts on a
/// use only if no step before it claimed it.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UseStep {
    /// Right click becomes a [`Use`] (`input::using`).
    Input,
    /// The dropped item under the crosshair, in front of any block, is
    /// picked up (`dropped_item`; see [`crate::dropped_item`]).
    PickUp,
    /// With Shift, the item in hand is put down where it's aimed
    /// (`laid_item`), if it places no block and it can lie there.
    Lay,
    /// The wrench in hand (`wrench`): every use with it in hand is its,
    /// but those that put it down.
    Wrench,
    /// A fluid container in hand (`fluid_container`).
    Container,
    /// A block whose script has `on_use` (`script::using`).
    Block,
    /// A block a clue's `read` matches is read, finding the clue
    /// (`clue`).
    Read,
    /// A machine's screen opens (`machine::screen`), or a ship's, from its
    /// pad's controls (`ship`), or a gravestone gives back what it holds
    /// (`grave`).
    Screen,
    /// An item whose script has `on_use` (`script::using`), or one that
    /// teaches recipes, analysed (`recipe_knowledge`); an item is never
    /// both.
    Item,
    /// Food in hand starts being eaten (`food`), while the player could
    /// eat it.
    Food,
    /// Something to wear in hand is put on (`worn`).
    Wear,
    /// The block in hand is placed (`block_edit`). It claims every use,
    /// so none outlasts its frame.
    Place,
}

/// A player using what's under its crosshair or in its hand this frame,
/// until a [`UseStep`] claims it.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq)]
#[reflect(Component)]
#[require(HoldingUse)]
pub struct UseAction(pub Option<Use>);

/// Whether the player holds the use button (right click), for uses that
/// last while it's held: for the local player, pressed while playing
/// with the cursor locked.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct HoldingUse(pub bool);

impl UseAction {
    /// A use this frame that no step has claimed yet.
    pub fn pending(&self) -> Option<Use> {
        self.0
    }

    /// Takes the use, so no later step acts on it.
    pub fn claim(&mut self) {
        self.0 = None;
    }
}

/// One use: a right click, as it was made.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Use {
    /// The player's eyes: where it aims from.
    pub eyes: crate::player::EyePose,
    /// The block under the crosshair (`block_edit::crosshair_target`), if
    /// any.
    pub target: Option<Hit>,
    /// Shift is held: the player sneaks past what a block does when used
    /// (a machine's screen, a script's `on_use`), pours rather than takes
    /// with a fluid container, or puts down what's in their hand.
    pub sneak: bool,
    /// The client had a dropped item under the crosshair. The use is on
    /// the item then even if the server finds none: it was just collected
    /// or taken, and what's in hand isn't placed or used in its stead.
    pub on_item: bool,
}

/// Whether some player has a use no step has claimed yet.
fn pending(actions: Query<&UseAction>) -> bool {
    actions.iter().any(|action| action.pending().is_some())
}
