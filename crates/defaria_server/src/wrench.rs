//! The wrench: right click with it on a conduit (a wire, pipe or tube) to
//! block one of its faces, so it never joins what's next to it there, and
//! again to open it.
//!
//! The face is the one aimed at: on one of the conduit's arms, the side
//! that arm reaches out to (so clicking the arm between two pipes parts
//! them); on its core, or a conduit drawn as a whole block, the face
//! clicked (so a side can be closed before anything is put next to it).
//! Which side an arm reaches is its part's: the one connection its `when`
//! needs joined ([`Target::reach`]), bends drawn by the neighbours
//! included, so the wrench never guesses from the boxes' shapes.
//! Aimed at another block's face (a machine's port) where a conduit next
//! to it has its face blocked, it opens that face again, since the arm
//! that was there to click is gone; where the conduit is joined to it, it
//! blocks that face, so a joint with no arm to click (a wire lying on the
//! machine it's joined to) can be parted too.
//!
//! A conduit that holds cables (a power pole) is strung with it instead: a
//! click picks it, and a click on another strings or takes down the cable
//! between the two ([`use_pole`]), and a notice says what came of it. Its
//! faces take Shift.
//!
//! An item does this when its file says `action: "wrench"`. The faces are
//! kept in the conduit's block entity, as [`BlockedFaces`] (a part this
//! plugin adds), which `connections` reads, so the connection properties, the arms drawn and
//! the networks all follow. A wrench places nothing. Its use comes first
//! ([`UseStep::Wrench`]): with a wrench in hand, right click on any block
//! is the wrench's. Sneaking on a machine with item or fluid ports opens
//! its side settings instead of toggling the adjacent connection, and on
//! what's neither such a machine nor a conduit it puts the wrench down
//! ([`laid_item`](crate::laid_item)).

use bevy::prelude::*;

use crate::{
    block_entity::{BlockEntities, RegisterBlockEntityPart},
    connections::{Blocked, BlockedFaces},
    network::{
        Networks,
        spans::{PickedPole, SpanEdits, Used, use_pole},
    },
    server::{Connection, sides::OpenSides},
};
use defaria_core::{
    block_edit::{Hit, WorldRay, ray_box, target_at},
    cables::Refused,
    content::{BlockState, Content, Direction, ItemAction, Target},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    net::ServerMessage,
    player::Eyes,
    use_action::{UseAction, UseStep},
    world::Voxels,
};

pub struct WrenchPlugin;

impl Plugin for WrenchPlugin {
    fn build(&self, app: &mut App) {
        app.register_block_entity_part::<BlockedFaces>()
            .register_required_components::<Connection, PickedPole>()
            .init_resource::<Networks>()
            .init_resource::<SpanEdits>()
            .add_systems(Update, use_wrench.in_set(UseStep::Wrench));
    }
}

/// Whether `item`, in the hand, is a wrench.
fn is_wrench(content: &Content, hotbar: &Hotbar, active: ActiveSlot) -> bool {
    hotbar
        .item(active)
        .and_then(|item| content.item_state(item))
        .is_some_and(|info| content.items[info.item].action == Some(ItemAction::Wrench))
}

/// The side of a block with `target` (what the crosshair picks in it, see
/// [`target_at`]) a wrench aimed along `ray` at `hit` works on: the side
/// the part of the box it hits first reaches (an arm's), or, for a box
/// whose part reaches none (a core, a whole block), the face it went in
/// through. `None` if the ray started inside the block.
pub fn wrench_side(target: &Target, ray: WorldRay, hit: Hit) -> Option<Direction> {
    let face = Direction::from_normal(hit.normal)?;
    let local = (ray.origin - hit.block.as_dvec3()).as_vec3();
    let first = target
        .boxes
        .iter()
        .enumerate()
        .filter_map(|(i, b)| ray_box(local, *ray.direction, b).map(|(t, _)| (t, i)))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    Some(first.and_then(|(_, i)| target.reach(i)).unwrap_or(face))
}

/// A conduit's blocked faces with `side` turned: blocked if it was open,
/// opened if it was blocked. `None` when that leaves every face open, as a
/// conduit then has no [`BlockedFaces`].
pub fn turned(faces: Option<BlockedFaces>, side: Direction) -> Option<BlockedFaces> {
    let mut faces = faces.unwrap_or_default();
    faces.toggle(side);
    (!faces.is_empty()).then_some(faces)
}

/// The conduit face a wrench aimed along `ray` at `hit` turns: one of the
/// conduit's own ([`wrench_side`]), or, on another block, the face of the
/// conduit next to the face clicked, if that's blocked (it can only be
/// opened from there) or joined to that block (a wire lying on a machine,
/// whose joint has no arm to click). On a conduit's open face toward another conduit
/// that has blocked its face back, it's that one's, so a face blocked
/// between two conduits opens from either.
fn wrench_target(
    content: &Content,
    voxels: &Voxels,
    blocked: impl Fn(IVec3) -> BlockedFaces,
    ray: WorldRay,
    hit: Hit,
) -> Option<(IVec3, Direction)> {
    let state = voxels.get(hit.block)?;
    if content.block_of(state).is_conduit() {
        let side = wrench_side(&target_at(content, voxels, hit.block), ray, hit)?;
        let next = hit.block + side.normal();
        let across = voxels
            .get(next)
            .is_some_and(|state| content.block_of(state).is_conduit());
        if !blocked(hit.block).has(side) && across && blocked(next).has(side.opposite()) {
            return Some((next, side.opposite()));
        }
        return Some((hit.block, side));
    }
    let face = Direction::from_normal(hit.normal)?;
    let next = hit.block + face.normal();
    let side = face.opposite();
    let conduit = voxels.get(next)?;
    (content.block_of(conduit).is_conduit()
        && (blocked(next).has(side) || content.joined(conduit, side)))
    .then_some((next, side))
}

/// The view can turn between physics inputs. Use the aim at the instant
/// of the click, but always check the ray from the server's eye position.
fn aimed_at(
    origin: bevy::math::DVec3,
    aim: Quat,
    content: &Content,
    voxels: &Voxels,
) -> Option<Hit> {
    if !aim.is_finite() || !aim.is_normalized() {
        return None;
    }
    let eyes = defaria_core::player::EyePose {
        translation: origin,
        rotation: aim.normalize(),
    };
    defaria_core::block_edit::crosshair_target(&eyes, content, voxels)
}

/// What the player's told of a wrench used on `pole`.
fn words(used: Used, pole: String, name: impl Fn(BlockState) -> String) -> (String, String) {
    let refused = |why: String| format!("Can't string a cable: {why}");
    let title = match used {
        Used::Picked => "Use the wrench on another to string or take down a cable".into(),
        Used::PickedInstead { apart, reach } => format!(
            "{} blocks from the last, and it reaches {reach}. This one's picked now",
            apart.ceil()
        ),
        Used::Dropped => "Not picked any more".into(),
        Used::Strung => "Cable strung".into(),
        Used::TakenDown => "Cable taken down".into(),
        Used::Refused(Refused::DontJoin) => refused("they don't join".into()),
        Used::Refused(Refused::TooFar { apart, reach }) => refused(format!(
            "{} blocks apart, and it reaches {reach}",
            apart.ceil()
        )),
        Used::Refused(Refused::Full { most, .. }) => {
            refused(format!("one of them holds {most} already"))
        }
        Used::Refused(Refused::InTheWay(_, state)) => {
            refused(format!("{} is in the way", name(state)))
        }
    };
    (pole, title)
}

/// Blocks or opens the face of the conduit that the wrench is aimed at
/// ([`wrench_target`]), on a use. It claims every use on a block while in
/// hand, whether it turns a face or not.
fn use_wrench(
    mut commands: Commands,
    mut players: Query<(
        &mut UseAction,
        &Hotbar,
        &ActiveSlot,
        Option<(
            &mut Connection,
            Eyes,
            &Inventory,
            &GameMode,
            &mut PickedPole,
        )>,
    )>,
    networks: Res<Networks>,
    mut cables: ResMut<SpanEdits>,
    content: Res<Content>,
    voxels: Voxels,
    index: Res<BlockEntities>,
    blocked: Blocked,
) {
    for (mut action, hotbar, active, player) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        if !is_wrench(&content, hotbar, *active) {
            continue;
        }
        let Some(hit) = using.target else {
            continue;
        };
        action.claim();
        if using.sneak
            && let Some(state) = voxels.get(hit.block)
            && content
                .machine(state)
                .is_some_and(|m| m.side_kinds().next().is_some())
        {
            if let Some((mut connection, eyes, inventory, mode, _)) = player
                && defaria_core::hotbar::holds_wrench(&content, hotbar, *active, inventory, *mode)
                && let Some(entity) = index.get(hit.block)
                && let Some(target) = aimed_at(
                    eyes.transform().translation,
                    using.eyes.rotation,
                    &content,
                    &voxels,
                )
                && target.block == hit.block
                && let Some(side) = Direction::from_normal(target.normal)
                && !connection
                    .sides
                    .as_ref()
                    .is_some_and(|open| open.entity == entity)
            {
                connection.close_machine();
                connection.ship = None;
                connection.sides = Some(OpenSides {
                    pos: hit.block,
                    entity,
                    last: None,
                });
                connection.send(ServerMessage::OpenScreen {
                    pos: hit.block,
                    state,
                    side: Some(side),
                });
            }
            continue;
        }
        let is_pole = (voxels.get(hit.block)).is_some_and(|state| content.spans(state).is_some());
        if is_pole
            && !using.sneak
            && let Some((mut connection, eyes, inventory, mode, mut picked)) = player
        {
            // Only one they can reach: a cable is often someone else's.
            let eyes = eyes.transform().translation;
            let aimed = aimed_at(eyes, using.eyes.rotation, &content, &voxels);
            if aimed.is_none_or(|aimed| aimed.block != hit.block) {
                continue;
            }
            if !defaria_core::hotbar::holds_wrench(&content, hotbar, *active, inventory, *mode) {
                continue;
            }
            let used = use_pole(
                &networks,
                &mut cables,
                &content,
                |pos| voxels.get(pos),
                &mut picked.0,
                hit.block,
            );
            let name = |state| content.state(state).name.clone();
            let pole = voxels.get(hit.block).map(name).unwrap_or_default();
            let (heading, title) = words(used, pole, name);
            connection.send(ServerMessage::Notice {
                heading,
                title,
                replaces: true,
            });
            continue;
        }
        let ray = WorldRay::new(using.eyes.translation, using.eyes.forward());
        let at = |pos| blocked.at(pos);
        let Some((pos, side)) = wrench_target(&content, &voxels, at, ray, hit) else {
            continue;
        };
        let Some(entity) = index.get(pos) else {
            continue;
        };
        // Taken off whole, still blocked, so what's around it is put right.
        match turned(Some(blocked.at(pos)), side) {
            Some(faces) => commands.entity(entity).insert(faces),
            None => commands.entity(entity).remove::<BlockedFaces>(),
        };
    }
}

#[cfg(test)]
mod tests;
