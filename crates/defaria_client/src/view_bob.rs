//! View bobbing: the view sways with each step while the player walks. It
//! sways side to side and bobs once a step, with a little roll and nod,
//! more the faster the player walks, and settles when the player stops,
//! jumps or flies.
//!
//! It counts distance walked in steps (`walked`, [`ViewTuning`]'s
//! `steps_per_block`), and eases the sway's size towards how fast the
//! player walks on the ground, full at walking speed. At each step the
//! view lifts and nods down, smoothly, and it's level between steps,
//! swaying to one side and rolling with it on one step and to the other
//! on the next.
//! Both are kept per physics step and drawn between steps like the
//! player's position. Every number is in [`FEEL`]'s `view`.
//!
//! The sway moves the [`EyeView`], the camera that draws the view, and not
//! the player or its eyes, so it never changes what the player aims at or
//! where the world loads.

use std::f64::consts::PI;

use bevy::{math::DVec3, prelude::*};

use crate::{fly_camera::EyeView, settings::PlayerSettings};
use defaria_core::{
    feel::{FEEL, ViewTuning, ease},
    physics::Body,
    player::{Player, PlayerMovement},
};

/// The view's numbers.
const VIEW: ViewTuning = FEEL.view;
/// The sway's size at walking speed and above.
const MAX_AMOUNT: f64 = 1.0;

pub struct ViewBobPlugin;

impl Plugin for ViewBobPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerSettings>()
            .add_observer(give_the_player_a_bob)
            .add_systems(FixedUpdate, count_steps.after(PlayerMovement))
            .add_systems(
                RunFixedMainLoop,
                sway_the_view.in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
            );
    }
}

/// How far the player has walked and how much the view sways, now and
/// before the last physics step.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct ViewBob {
    /// Steps walked: `steps_per_block` for every block.
    pub walked: f64,
    pub previous_walked: f64,
    /// The sway's size, from nothing up to [`MAX_AMOUNT`] (full).
    pub amount: f64,
    pub previous_amount: f64,
}

impl ViewBob {
    /// The sway, `fraction` of the way through the step after the last
    /// one, `share` of it: where the eye view goes relative to the eyes.
    pub fn sway(&self, fraction: f64, share: f64) -> Transform {
        let walked = self.previous_walked + (self.walked - self.previous_walked) * fraction;
        let amount = self.previous_amount + (self.amount - self.previous_amount) * fraction;
        sway(walked, amount * share)
    }

    /// Stops the sway at once, for a player put somewhere new.
    pub fn settle(&mut self) {
        self.amount = 0.0;
        self.previous_amount = 0.0;
    }
}

/// The sway, `amount` big, `walked` along: a move and turn of what's
/// seen, in view space, so the camera moves and turns the other way.
pub fn sway(walked: f64, amount: f64) -> Transform {
    // The phase runs backwards. Wrapped, as `walked` only grows. The lift
    // and nod are cos², smooth through each step. What's seen moves the
    // other way: the view lifts, so the world dips.
    let phase = -walked.rem_euclid(2.0) * PI;
    let dip = phase.cos().powi(2) * amount;
    let offset = DVec3::new(
        phase.sin() * amount * VIEW.bob_side,
        -dip * VIEW.bob_lift,
        0.0,
    );
    let roll = (phase.sin() * amount * VIEW.bob_roll).to_radians();
    let nod = (dip * VIEW.bob_nod).to_radians();
    let view = Isometry3d::new(
        offset.as_vec3(),
        Quat::from_rotation_z(roll as f32) * Quat::from_rotation_x(nod as f32),
    );
    Transform::from_isometry(view.inverse())
}

fn give_the_player_a_bob(add: On<Add<Player>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert_if_new(ViewBob::default());
}

/// After each physics step: adds the steps walked, and eases the sway
/// towards the player's speed on the ground as a share of walking speed.
/// In the air, flying included, it eases to nothing.
fn count_steps(time: Res<Time>, mut players: Query<(&Body, &mut ViewBob)>) {
    let ease = ease(VIEW.bob_response, time.delta_secs_f64());
    for (body, mut bob) in &mut players {
        bob.previous_walked = bob.walked;
        bob.previous_amount = bob.amount;
        let moved = (body.position - body.previous).with_y(0.0).length();
        bob.walked += moved * VIEW.steps_per_block;
        let target = if body.on_ground {
            let speed = body.velocity.with_y(0.0).length() / FEEL.moving.walk.speed;
            speed.min(MAX_AMOUNT)
        } else {
            0.0
        };
        bob.amount += (target - bob.amount) * ease;
    }
}

/// Sways each eye view, by as much as the player's `view_bob` setting says,
/// by the player it's the eyes of (its nearest
/// ancestor with a [`ViewBob`]), between the last two physics steps.
fn sway_the_view(
    time: Res<Time<Fixed>>,
    settings: Res<PlayerSettings>,
    players: Query<&ViewBob>,
    parents: Query<&ChildOf>,
    mut views: Query<(Entity, &mut Transform), With<EyeView>>,
) {
    let fraction = time.overstep_fraction_f64();
    for (view, mut transform) in &mut views {
        if let Some(bob) = parents
            .iter_ancestors(view)
            .find_map(|ancestor| players.get(ancestor).ok())
        {
            *transform = bob.sway(fraction, settings.0.view_bob.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly_camera::give_the_player_a_camera;
    use defaria_core::{
        physics::STEP,
        player::tests::{FRAME, app, floor, hold, run, spawn},
    };

    /// The [`EyeView`] the game gives the local player, under its camera.
    fn eye_view(app: &mut App) -> Entity {
        app.world_mut()
            .query_filtered::<Entity, With<EyeView>>()
            .single(app.world())
            .unwrap()
    }

    /// Standing still, nothing sways.
    #[test]
    fn standing_still_doesnt_sway() {
        assert_eq!(sway(3.7, 0.0), Transform::IDENTITY);
    }

    /// At full sway the eyes bob up `bob_lift` at each whole step and are
    /// level between steps, where they sway `bob_side` to one side on one
    /// step and the other on the next.
    #[test]
    fn the_view_bobs_each_step_and_sways_side_to_side() {
        let amount = MAX_AMOUNT;
        let step = sway(0.0, amount).translation;
        let mid_left = sway(0.5, amount).translation;
        let next_step = sway(1.0, amount).translation;
        let mid_right = sway(1.5, amount).translation;
        for at in [step, next_step] {
            assert!((at.y - VIEW.bob_lift as f32).abs() < 1e-4, "{at}");
            assert!(at.x.abs() < 1e-4, "{at}");
        }
        for mid in [mid_left, mid_right] {
            assert!(mid.y.abs() < 1e-3, "{mid}");
            assert!((mid.x.abs() - VIEW.bob_side as f32).abs() < 1e-3, "{mid}");
        }
        assert!(mid_left.x * mid_right.x < 0.0, "{mid_left} {mid_right}");
    }

    /// Between steps the view rolls `bob_roll` one way, then the other; at
    /// each step it nods down `bob_nod`.
    #[test]
    fn the_view_rolls_side_to_side_and_nods_down() {
        let amount = MAX_AMOUNT;
        let right = |walked: f64| sway(walked, amount).rotation * Vec3::X;
        let forward = |walked: f64| sway(walked, amount).rotation * Vec3::NEG_Z;
        let roll = (VIEW.bob_roll as f32).to_radians().sin();
        let (left, right_side) = (right(0.5).y, right(1.5).y);
        assert!((left.abs() - roll).abs() < 1e-5, "{left}");
        assert!((right_side.abs() - roll).abs() < 1e-5, "{right_side}");
        assert!(left * right_side < 0.0, "{left} {right_side}");
        // It rolls with the sideways sway: both come from the same swing,
        // so the camera's sideways shift and its tilt share a sign.
        for walked in [0.5, 1.5] {
            let shift = sway(walked, amount).translation.x;
            assert!(shift * right(walked).y > 0.0, "{walked}");
        }
        let nod = (VIEW.bob_nod as f32).to_radians().sin();
        for walked in [0.0, 1.0, 2.0] {
            let down = forward(walked).y;
            assert!((down + nod).abs() < 1e-5, "{walked}: {down}");
        }
        // The nod never tips the view up.
        for tenth in 0..20 {
            let walked = f64::from(tenth) / 10.0;
            assert!(forward(walked).y <= 1e-7, "{walked}");
        }
    }

    /// Between physics steps, the sway is drawn part of the way from the
    /// last step's to the new one's.
    #[test]
    fn the_sway_is_drawn_between_steps() {
        let bob = ViewBob {
            walked: 0.4,
            previous_walked: 0.2,
            amount: 1.0,
            previous_amount: 0.5,
        };
        assert_eq!(bob.sway(0.5, 1.0), sway(0.3, 0.75));

        let mut app = app(IVec3::new(8, 8, 8), STEP / 2, floor(4));
        app.add_plugins(ViewBobPlugin)
            .add_observer(give_the_player_a_camera);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        let view = eye_view(&mut app);
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 0.5);
        let mut halfway = 0;
        for _ in 0..4 {
            run(&mut app, STEP.as_secs_f64() / 2.0);
            let bob = *app.world().get::<ViewBob>(player).unwrap();
            let drawn = *app.world().get::<Transform>(view).unwrap();
            if drawn.translation.distance(bob.sway(0.5, 1.0).translation) < 1e-6 {
                halfway += 1;
            }
            assert_ne!(bob.walked, bob.previous_walked);
        }
        // Every other frame has no step, so it's drawn half way.
        assert_eq!(halfway, 2);
    }

    /// Walking makes the view sway without moving the eyes; stopping
    /// settles it; flying never sways.
    #[test]
    fn walking_sways_and_stopping_settles() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        app.add_plugins(ViewBobPlugin)
            .add_observer(give_the_player_a_camera);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        let view = eye_view(&mut app);
        run(&mut app, 0.2);
        let sway = |app: &App| *app.world().get::<Transform>(view).unwrap();
        assert_eq!(sway(&app), Transform::IDENTITY);

        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 1.0);
        let bob = *app.world().get::<ViewBob>(player).unwrap();
        assert!((bob.amount - MAX_AMOUNT).abs() < 1e-2, "{bob:?}");
        // About 4.6 blocks a second, after getting up to speed.
        assert!((1.5..2.6).contains(&bob.walked), "{bob:?}");
        assert_ne!(sway(&app), Transform::IDENTITY);
        // Not for a player who doesn't want it to.
        app.world_mut().resource_mut::<PlayerSettings>().0.view_bob = 0.0;
        run(&mut app, 0.1);
        assert_eq!(sway(&app), Transform::IDENTITY);
        app.world_mut().resource_mut::<PlayerSettings>().0.view_bob = 1.0;
        run(&mut app, 0.1);
        assert_ne!(sway(&app), Transform::IDENTITY);
        // The eyes, which the player aims from, don't sway.
        let eyes = defaria_core::player::tests::eye(&app, player);
        let body = app.world().get::<Body>(player).unwrap();
        let expected = (body.previous + DVec3::Y * defaria_core::player::EYE_HEIGHT).as_vec3();
        assert!(eyes.distance(expected) < 1e-5, "{eyes:?}");
        let look = *app
            .world()
            .get::<defaria_core::player::Look>(player)
            .unwrap();
        assert_eq!(look, defaria_core::player::Look::default());

        hold(&mut app, &[]);
        run(&mut app, 1.0);
        let bob = *app.world().get::<ViewBob>(player).unwrap();
        assert!(bob.amount < 1e-2, "{bob:?}");

        app.world_mut().get_mut::<Player>(player).unwrap().flying = true;
        hold(&mut app, &[KeyCode::Space]);
        run(&mut app, 0.2);
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 1.0);
        let bob = *app.world().get::<ViewBob>(player).unwrap();
        assert!(app.world().get::<Player>(player).unwrap().flying);
        assert!(bob.amount < 1e-3, "flying: {bob:?}");
    }

    /// Sprinting bobs faster, not bigger: walking already sways as much as
    /// it can, and each bob is a step, so covering more ground takes more of
    /// them.
    #[test]
    fn sprinting_bobs_faster() {
        let walked = |keys: &[KeyCode]| {
            let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
            app.add_plugins(ViewBobPlugin);
            let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
            hold(&mut app, keys);
            run(&mut app, 1.0);
            *app.world().get::<ViewBob>(player).unwrap()
        };
        let walking = walked(&[KeyCode::KeyW]);
        let sprinting = walked(&[KeyCode::KeyW, KeyCode::KeyF]);
        assert!((walking.amount - MAX_AMOUNT).abs() < 1e-2, "{walking:?}");
        assert!(
            (sprinting.amount - MAX_AMOUNT).abs() < 1e-2,
            "{sprinting:?}"
        );
        assert!(
            sprinting.walked > walking.walked * 1.2,
            "{sprinting:?} vs {walking:?}"
        );
    }

    /// Sneaking walks slower, so it sways less: its share of walking
    /// speed.
    #[test]
    fn sneaking_sways_less() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        app.add_plugins(ViewBobPlugin);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        hold(&mut app, &[KeyCode::KeyW, KeyCode::ShiftLeft]);
        run(&mut app, 1.5);
        let bob = *app.world().get::<ViewBob>(player).unwrap();
        let expected = FEEL.moving.sneak;
        assert!((bob.amount - expected).abs() < 1e-3, "{bob:?}");
    }

    /// Leaving the ground, the sway fades over `bob_response`.
    #[test]
    fn jumping_fades_the_sway() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        app.add_plugins(ViewBobPlugin);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 1.0);
        let before = app.world().get::<ViewBob>(player).unwrap().amount;
        assert!((before - MAX_AMOUNT).abs() < 1e-2, "{before}");
        hold(&mut app, &[KeyCode::KeyW, KeyCode::Space]);
        run(&mut app, 0.05);
        assert!(!app.world().get::<Body>(player).unwrap().on_ground);
        let after = app.world().get::<ViewBob>(player).unwrap().amount;
        let expected = before * (1.0 - ease(VIEW.bob_response, 0.05));
        assert!((after - expected).abs() < 1e-6, "{after}");
    }
}
