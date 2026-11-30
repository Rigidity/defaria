//! Where players start, and putting them places.
//!
//! A new player, and one who respawns, starts at the start's column
//! (`player::start_pose`) on the ground: they're [`PlaceOnGround`] until
//! the chunks around the column have loaded, then put on the highest
//! surface there with room to stand (or on the water, if that's what's
//! highest), so nobody starts in the air or inside a hill. Until then
//! their falls don't count. A player put somewhere else meanwhile (a
//! `tp`, a scenario's `camera`) stays there instead.
//!
//! [`put_player`] is how the server moves a player at once: their body,
//! eyes and fall start afresh there, and their client is told.

use bevy::{math::DVec3, prelude::*};

use crate::{
    server::{PlayerInputs, ReceiveSystems, TurnClient},
    stats::fall::Fall,
};
use defaria_core::{
    fluid::FluidView,
    physics::{Aabb, Body, Shapes, WorldShapes, collides},
    player::{EYE_HEIGHT, Look, Player, SIZE},
};

/// How far above where a player is the ground is looked for, in blocks.
pub const SEARCH_UP: i32 = 96;
/// How far below.
pub const SEARCH_DOWN: i32 = 160;

pub struct SpawnPlugin;

impl Plugin for SpawnPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<PlaceOnGround>().add_systems(
            PreUpdate,
            place_on_ground.in_set(SpawnSystems).after(ReceiveSystems),
        );
    }
}

/// Where players waiting for the ground are put on it, in `PreUpdate`,
/// after their inputs are stepped.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpawnSystems;

/// A player to put on the ground below (or above) where they are, once
/// it's loaded.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct PlaceOnGround;

/// Puts a player's feet at `feet` at once, standing (and `flying` or
/// not), facing `look` if one's given: their fall starts afresh, they
/// stop waiting for the ground, and their client is told where they are
/// (and which way they look) next.
pub fn put_player(entity: &mut EntityWorldMut, feet: DVec3, flying: bool, look: Option<Look>) {
    if let Some(mut body) = entity.get_mut::<Body>() {
        body.teleport(feet);
        body.velocity = DVec3::ZERO;
    }
    if let Some(mut transform) = entity.get_mut::<Transform>() {
        transform.translation = feet.as_vec3();
    }
    if let Some(mut player) = entity.get_mut::<Player>() {
        player.flying = flying;
        player.eye_height = EYE_HEIGHT;
        player.previous_eye_height = EYE_HEIGHT;
        player.drawn_eye_height = EYE_HEIGHT;
    }
    if let Some(mut fall) = entity.get_mut::<Fall>() {
        fall.reset();
    }
    if let Some(mut inputs) = entity.get_mut::<PlayerInputs>() {
        inputs.moved_now();
    }
    if let Some(look) = look {
        if let Some(mut turned) = entity.get_mut::<Look>() {
            *turned = look;
        }
        entity.insert(TurnClient(look));
    }
    entity.remove::<PlaceOnGround>();
}

/// What's below (or above) a place, for a player to stand on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ground {
    /// Feet here stand on it.
    At(DVec3),
    /// Some of the column isn't loaded yet.
    Loading,
    /// Nothing to stand on within reach.
    Nowhere,
}

/// The ground in the column of `feet`: the highest place within
/// [`SEARCH_UP`] above and [`SEARCH_DOWN`] below where a player stands
/// with room, on a block or on the top of a fluid. If `feet` are in
/// something (a hill, the sea), it looks up out of it first.
pub fn find_ground(shapes: &impl Shapes, is_fluid: impl Fn(IVec3) -> bool, feet: DVec3) -> Ground {
    let column = |y: i32| IVec3::new(feet.x.floor() as i32, y, feet.z.floor() as i32);
    let room = |at: DVec3| {
        let half = DVec3::new(SIZE.x / 2.0, 0.0, SIZE.z / 2.0);
        let body = Aabb::new(at - half, at + half + DVec3::Y * SIZE.y);
        !collides(body, shapes)
            && !(0..=SIZE.y.ceil() as i32).any(|up| is_fluid(column(at.y.floor() as i32 + up)))
    };
    let start = feet.y.floor() as i32;
    // Up out of whatever the feet are in, to where there's room.
    let mut top = start;
    loop {
        if top > start + SEARCH_UP {
            return Ground::Nowhere;
        }
        if (0..=SIZE.y.ceil() as i32).any(|up| shapes.shape(column(top + up)).is_none()) {
            return Ground::Loading;
        }
        if room(DVec3::new(feet.x, top as f64, feet.z)) {
            break;
        }
        top += 1;
    }
    // Then down to the first thing to stand on.
    for y in (start - SEARCH_DOWN..=top).rev() {
        let block = column(y);
        let Some(shape) = shapes.shape(block) else {
            return Ground::Loading;
        };
        if is_fluid(block) {
            return Ground::At(DVec3::new(feet.x, (y + 1) as f64, feet.z));
        }
        let Some(surface) = shape
            .iter()
            .map(|b| Aabb::of_block(block, b).max.y)
            .reduce(f64::max)
        else {
            continue;
        };
        let at = DVec3::new(feet.x, surface, feet.z);
        if room(at) {
            return Ground::At(at);
        }
    }
    Ground::Nowhere
}

/// Puts each player waiting for the ground on it once it's loaded; until
/// then, their falls don't count.
fn place_on_ground(
    mut commands: Commands,
    shapes: WorldShapes,
    fluids: FluidView,
    mut players: Query<(Entity, &Body, Option<&mut Fall>), With<PlaceOnGround>>,
) {
    for (entity, body, fall) in &mut players {
        if let Some(mut fall) = fall {
            fall.reset();
        }
        let is_fluid = |pos: IVec3| fluids.surface(pos).is_some();
        match find_ground(&shapes, is_fluid, body.position) {
            Ground::At(feet) => {
                commands
                    .entity(entity)
                    .queue(move |mut entity: EntityWorldMut| {
                        put_player(&mut entity, feet, false, None);
                    });
            }
            Ground::Loading => {}
            Ground::Nowhere => {
                warn!("no ground to start on near {}", body.position);
                commands.entity(entity).remove::<PlaceOnGround>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use bevy::platform::collections::HashMap;
    use defaria_core::content::BlockBox;

    use super::*;

    /// A column of the world: the blocks in it that are solid, the ones
    /// that are fluid, and from how high up it's loaded (`None`, all of
    /// it).
    #[derive(Default)]
    struct Column {
        solid: HashMap<i32, BlockBox>,
        fluid: Vec<i32>,
        loaded_below: Option<i32>,
    }

    impl Shapes for Column {
        fn shape(&self, block: IVec3) -> Option<Cow<'_, [BlockBox]>> {
            if self.loaded_below.is_some_and(|top| block.y >= top) {
                return None;
            }
            Some(match (block.x, block.z, self.solid.get(&block.y)) {
                (0, 0, Some(b)) => Cow::Owned(vec![*b]),
                _ => Cow::Borrowed(&[]),
            })
        }
    }

    impl Column {
        fn ground(&self, feet_y: f64) -> Ground {
            let is_fluid = |pos: IVec3| pos.x == 0 && pos.z == 0 && self.fluid.contains(&pos.y);
            find_ground(self, is_fluid, DVec3::new(0.5, feet_y, 0.5))
        }

        fn with_solid(mut self, ys: impl IntoIterator<Item = i32>) -> Self {
            for y in ys {
                self.solid.insert(y, BlockBox::FULL);
            }
            self
        }
    }

    fn at(y: f64) -> Ground {
        Ground::At(DVec3::new(0.5, y, 0.5))
    }

    /// High in the air, the ground is the top of what's below.
    #[test]
    fn from_the_air_down_to_the_ground() {
        let column = Column::default().with_solid(0..15);
        assert_eq!(column.ground(54.4), at(15.0));
    }

    /// Inside a hill, the ground is its top, not a cave below.
    #[test]
    fn from_inside_a_hill_up_to_its_top() {
        let column = Column::default().with_solid((0..10).chain(13..40));
        assert_eq!(column.ground(20.0), at(40.0));
    }

    /// Over a slab, on the slab.
    #[test]
    fn on_a_slab() {
        let mut column = Column::default().with_solid(0..10);
        column.solid.insert(
            10,
            BlockBox {
                min: Vec3::ZERO,
                max: Vec3::new(1.0, 0.5, 1.0),
            },
        );
        assert_eq!(column.ground(30.0), at(10.5));
    }

    /// Over the sea, on its top, whether the start is above it or in it.
    #[test]
    fn on_the_waters_top() {
        let column = Column {
            fluid: (5..20).collect(),
            ..default()
        }
        .with_solid(0..5);
        assert_eq!(column.ground(54.0), at(20.0));
        assert_eq!(column.ground(10.0), at(20.0));
    }

    /// Not loaded yet: wait.
    #[test]
    fn waits_for_the_column_to_load() {
        let column = Column {
            loaded_below: Some(100),
            ..default()
        }
        .with_solid(0..15);
        assert_eq!(column.ground(54.4), at(15.0), "loaded where it looks");
        let column = Column {
            loaded_below: Some(40),
            ..default()
        };
        assert_eq!(column.ground(54.4), Ground::Loading);
        let column = Column::default().with_solid(-500..-400);
        assert_eq!(column.ground(54.4), Ground::Nowhere);
    }
}
