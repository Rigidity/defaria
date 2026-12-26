//! Players collecting the dropped items they walk near, where their rules
//! have a `pickup` (`content::player`): as much of each as they can carry,
//! the nearest player first.
//!
//! An item within reach that a player threw, or couldn't carry all of, is
//! left by them ([`LeftBy`]): they don't collect it again until they've
//! been out of its reach (and, thrown, the rules' `delay` has passed too).
//! So what's thrown away stays thrown away, at the player's own feet too,
//! and what doesn't fit isn't tried for over and over, nor topped up from
//! as they make room beside it. Using it picks it up all the same.

use bevy::{math::DVec3, prelude::*};

use super::{DroppedItem, take};
use crate::stats::Dead;
use defaria_core::{
    block_edit::clear_between, content::Content, effect::SoundAt, inventory::Inventory,
    physics::Body, player::Player, world::Voxels,
};

/// The players who left a dropped item lying, and don't collect it by
/// being near it yet. Not saved: they've been away from it since.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
#[reflect(Component)]
pub struct LeftBy(Vec<Left>);

#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
struct Left {
    player: Entity,
    /// Seconds more it's left, wherever they go.
    wait: f32,
    /// Whether they've been out of its reach since.
    away: bool,
}

impl Left {
    fn new(player: Entity, wait: f32) -> Self {
        Self {
            player,
            wait,
            away: false,
        }
    }
}

impl LeftBy {
    /// An item `player` threw, left for at least `wait` seconds.
    pub fn thrower(player: Entity, wait: f32) -> Self {
        Self(vec![Left::new(player, wait)])
    }

    fn has(&self, player: Entity) -> bool {
        self.0.iter().any(|left| left.player == player)
    }

    fn leave(&mut self, new: Left) {
        match self.0.iter_mut().find(|left| left.player == new.player) {
            Some(left) => {
                left.wait = left.wait.max(new.wait);
                left.away &= new.away;
            }
            None => self.0.push(new),
        }
    }

    /// Left by those who left `other` too, which merges into it.
    pub(super) fn also(&mut self, other: &LeftBy) {
        for &left in &other.0 {
            self.leave(left);
        }
    }
}

/// Players collect the items near them.
pub(super) fn collect(
    time: Res<Time>,
    content: Res<Content>,
    mut commands: Commands,
    mut sounds: MessageWriter<SoundAt>,
    mut players: Query<
        (Entity, &Body, &mut Inventory, Has<Dead>),
        (With<Player>, Without<DroppedItem>),
    >,
    mut items: Query<(Entity, &Body, &mut DroppedItem, &mut LeftBy)>,
    voxels: Voxels,
) {
    let Some(pickup) = content.player_rules().pickup else {
        return;
    };
    let reach = f64::from(pickup.reach);
    for (entity, item_body, mut item, mut left) in &mut items {
        if item.stack.count == 0 {
            continue;
        }
        let distance = |body: &Body| body.aabb().distance(&item_body.aabb());
        if !left.0.is_empty() {
            left.0.retain_mut(|left| {
                left.wait -= time.delta_secs();
                left.away |=
                    !(players.get(left.player)).is_ok_and(|(_, body, ..)| distance(body) <= reach);
                left.wait > 0.0 || !left.away
            });
        }
        let mut near: Vec<(f64, Entity)> = players
            .iter()
            .filter(|&(player, _, _, dead)| !dead && !left.has(player))
            .map(|(player, body, ..)| (distance(body), player))
            .filter(|&(distance, _)| distance <= reach)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, player) in near {
            let Ok((_, body, mut inventory, _)) = players.get_mut(player) else {
                continue;
            };
            if !in_the_open(body, item_body, &content, &voxels) {
                continue;
            }
            let at = item_body.position;
            take(&content, &mut inventory, &mut item, at, &mut sounds);
            if item.stack.count == 0 {
                commands.entity(entity).despawn();
                break;
            }
            left.leave(Left::new(player, 0.0));
        }
    }
}

/// Whether nothing solid is between a player's body and an item, from the
/// nearest part of the body or the top of it (over the edge of a ledge the
/// player stands on): items don't come through walls.
fn in_the_open(body: &Body, item: &Body, content: &Content, voxels: &Voxels) -> bool {
    let (body, item) = (body.aabb(), item.aabb());
    let middle = (item.min + item.max) / 2.0;
    let nearest = middle.clamp(body.min, body.max);
    let top = DVec3::new(
        (body.min.x + body.max.x) / 2.0,
        body.max.y,
        (body.min.z + body.max.z) / 2.0,
    );
    [nearest, top]
        .into_iter()
        .any(|from| clear_between(from.as_vec3(), middle.as_vec3(), content, voxels))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two items a player left, merged: they wait the longer time, and
    /// for the player to leave again if they hadn't left either yet.
    #[test]
    fn merging_two_a_player_left_waits_for_both() {
        let player = Entity::PLACEHOLDER;
        let left = |wait, away| LeftBy(vec![Left { player, wait, away }]);
        for (mut into, other) in [
            (left(0.3, true), left(1.0, false)),
            (left(1.0, false), left(0.3, true)),
        ] {
            into.also(&other);
            assert_eq!(into, left(1.0, false));
        }
    }
}
