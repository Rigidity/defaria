//! What a player does that costs it (a stat's `activity`, such as
//! hunger's): seconds sprinting, jumps and seconds mining, counted as
//! they happen, until `tick_stats` takes them once a second. Sprinting
//! and jumping are followed after each physics step the server takes
//! for the player (`server::movement`), mining each frame.

use bevy::prelude::*;

use defaria_core::{mining::Mining, physics::Body, player::Player};

/// The slowest a sprinting player moves and still counts as sprinting,
/// in blocks a second: sprint held against a wall costs nothing.
const MOVING: f64 = 0.5;

/// What a player has done since its stats last changed.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct Exertion {
    /// Seconds sprinting.
    pub sprinting: f32,
    /// Jumps.
    pub jumps: u32,
    /// Seconds mining a block.
    pub mining: f32,
}

impl Exertion {
    /// Follows the player through a physics step of `dt` seconds that
    /// started on the ground or not (`was_on_ground`) and left it as
    /// `body` and `player` are.
    pub fn after_step(&mut self, dt: f64, was_on_ground: bool, body: &Body, player: &Player) {
        if player.flying {
            return;
        }
        if player.sprinting && body.velocity.xz().length() > MOVING {
            self.sprinting += dt as f32;
        }
        // Off the ground and going up: walking off an edge goes down, and
        // stepping up a slab doesn't leave the ground.
        if was_on_ground && !body.on_ground && body.velocity.y > 0.0 {
            self.jumps += 1;
        }
    }

    /// What it counted, starting again from nothing.
    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

/// Counts the time each player spends mining a block.
pub(super) fn count_mining(time: Res<Time>, mut players: Query<(&Mining, &mut Exertion)>) {
    for (mining, mut exertion) in &mut players {
        if mining.holding && mining.target.is_some() {
            exertion.mining += time.delta_secs();
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::math::DVec3;

    use super::*;

    fn body(on_ground: bool, velocity: DVec3) -> Body {
        let mut body = Body::new(DVec3::ZERO, defaria_core::player::SIZE, 0.5);
        body.on_ground = on_ground;
        body.velocity = velocity;
        body
    }

    /// Sprinting counts while moving; a jump counts as the player leaves
    /// the ground going up, not walking off an edge; flying counts
    /// nothing.
    #[test]
    fn sprinting_and_jumps_count() {
        let mut exertion = Exertion::default();
        let sprinting = Player {
            sprinting: true,
            ..default()
        };
        let running = body(true, DVec3::new(5.0, 0.0, 0.0));
        exertion.after_step(0.05, true, &running, &sprinting);
        exertion.after_step(0.05, true, &body(true, DVec3::ZERO), &sprinting);
        exertion.after_step(0.05, true, &running, &Player::default());
        assert!((exertion.sprinting - 0.05).abs() < 1e-6, "{exertion:?}");

        let walker = Player::default();
        exertion.after_step(0.05, true, &body(false, DVec3::new(0.0, 8.0, 0.0)), &walker);
        exertion.after_step(
            0.05,
            false,
            &body(false, DVec3::new(0.0, 7.0, 0.0)),
            &walker,
        );
        exertion.after_step(
            0.05,
            true,
            &body(false, DVec3::new(0.0, -1.0, 0.0)),
            &walker,
        );
        assert_eq!(exertion.jumps, 1);

        let flying = Player {
            flying: true,
            sprinting: true,
            ..default()
        };
        exertion.after_step(0.05, true, &body(false, DVec3::new(5.0, 8.0, 0.0)), &flying);
        assert_eq!(exertion.take().jumps, 1);
        assert_eq!(exertion, Exertion::default());
    }
}
