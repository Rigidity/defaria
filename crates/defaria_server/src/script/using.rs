//! Right click on scripted blocks and with scripted items, as uses of them
//! (see `use_action`): a block whose script defines `on_use` is used
//! instead of placing against it (unless the player sneaks with something
//! in hand), and an item whose script defines `on_use` is used instead of
//! placed. Each claims the use, so nothing after it acts on it, and sends
//! a [`BlockUsed`] or [`ItemUsed`] for [`hooks`](super::hooks) to call the
//! hook on the next tick.
//!
//! Using a block is [`UseStep::Block`], after the wrench and before
//! machine screens (so a scripted machine's `on_use` replaces its
//! screen); using an item is [`UseStep::Item`], after every block use, so
//! a block that does something when used (a machine's screen) comes
//! before the item in hand. Shift and right click with a scripted item puts
//! it down where it can lie (`laid_item`), before any of these, unless it
//! `uses_shift` or is aimed at a block that's used.

use bevy::prelude::*;

use super::{BlockUsed, ItemUsed, ScriptIndex, api::PlayerView};
use defaria_core::{
    content::{BlockState, Content, Direction},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar, held},
    identity::PlayerId,
    inventory::{Inventory, model::Held},
    mining::wielded,
    player::Player,
    use_action::{Use, UseAction, UseStep},
    world::Voxels,
};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            use_scripted_block.in_set(UseStep::Block),
            use_scripted_item.in_set(UseStep::Item),
        )
            // Left out in apps with no content, such as the scripts' tests.
            .run_if(resource_exists::<Content>),
    );
}

/// What a script sees of the player making `using`.
fn view(
    id: Option<&PlayerId>,
    using: Use,
    mode: Option<&GameMode>,
    walker: Option<&Player>,
) -> PlayerView {
    PlayerView {
        id: id.copied(),
        pos: using.eyes.translation.as_vec3(),
        look: *using.eyes.forward(),
        mode: mode.copied().unwrap_or_default(),
        sneaking: walker.is_some_and(|walker| walker.sneaking),
        target: using
            .target
            .map(|hit| (hit.block, Direction::from_normal(hit.normal))),
    }
}

/// Whether a block in `state` does something when it's used, so that Shift
/// is what gets a click past it: it opens a screen, or its script defines
/// `on_use`.
pub fn is_used(content: &Content, scripts: Option<&ScriptIndex>, state: BlockState) -> bool {
    content.opens_on_use(state) || scripts.is_some_and(|scripts| scripts.is_usable(content, state))
}

/// Uses the block a player uses if its script defines `on_use`,
/// claiming the use; sneaking with something in hand passes it by, to
/// place against it.
pub fn use_scripted_block(
    mut players: Query<(
        Option<&PlayerId>,
        &mut UseAction,
        &Hotbar,
        &ActiveSlot,
        Option<&GameMode>,
        Option<&Player>,
    )>,
    content: Res<Content>,
    scripts: Option<Res<ScriptIndex>>,
    voxels: Voxels,
    mut uses: MessageWriter<BlockUsed>,
) {
    let Some(scripts) = scripts else {
        return;
    };
    for (id, mut action, hotbar, active, mode, walker) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        let Some(hit) = using.target else {
            continue;
        };
        if using.sneak && hotbar.item(*active).is_some() {
            continue;
        }
        if !voxels
            .get(hit.block)
            .is_some_and(|state| scripts.is_usable(&content, state))
        {
            continue;
        }
        action.claim();
        uses.write(BlockUsed {
            pos: hit.block,
            player: Some(view(id, using, mode, walker)),
        });
    }
}

/// Uses the item in a player's hand if they have one and its script
/// defines `on_use`, claiming the use, when nothing used the block under
/// the crosshair. A broken tool does nothing until it's repaired.
pub fn use_scripted_item(
    mut players: Query<(
        Entity,
        Option<&PlayerId>,
        &mut UseAction,
        &Hotbar,
        &ActiveSlot,
        Option<&Inventory>,
        Option<&GameMode>,
        Option<&Player>,
    )>,
    content: Res<Content>,
    scripts: Option<Res<ScriptIndex>>,
    mut uses: MessageWriter<ItemUsed>,
) {
    let Some(scripts) = scripts else {
        return;
    };
    for (entity, id, mut action, hotbar, active, inventory, mode, walker) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        let playing = mode.copied().unwrap_or_default();
        let in_hand = held(hotbar, *active, inventory, playing);
        let Some(Held { item, copy }) = in_hand else {
            continue;
        };
        let broken = !playing.is_creative() && wielded(&content, inventory, in_hand).is_none();
        if broken || scripts.item_use(&content, item).is_none() {
            continue;
        }
        action.claim();
        uses.write(ItemUsed {
            player: entity,
            item,
            copy,
            view: view(id, using, mode, walker),
        });
    }
}
