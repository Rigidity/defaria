//! The field of view widens while the player sprints or flies:
//! [`SPRINT_WIDENING`] sprinting, times [`FLYING_WIDENING`] flying, a hint
//! of speed rather than a rush. The widening eases to its target over
//! [`ViewTuning`](defaria_core::feel::ViewTuning)'s `widening_response`, so it swells and settles over a
//! few tenths of a second. It's kept per physics step and
//! drawn between steps, like the player's position.
//!
//! It scales the [`EyeView`]'s projection from the player's `field_of_view`,
//! by as much of the widening as their `speed_widening` says (both in
//! `settings::Settings`), so it changes what the player sees but not what
//! they aim at.

use bevy::prelude::*;

use crate::{fly_camera::EyeView, settings::PlayerSettings};
use defaria_core::{
    feel::{FEEL, ease},
    player::{Player, PlayerMovement},
    settings::Settings,
};

/// How much wider the view is while sprinting.
pub const SPRINT_WIDENING: f64 = FEEL.view.sprint_widening;
/// How much wider the view is while flying.
pub const FLYING_WIDENING: f64 = FEEL.view.flying_widening;

pub struct FovPlugin;

impl Plugin for FovPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerSettings>()
            .add_observer(give_the_player_a_widening)
            .add_systems(FixedUpdate, ease_widening.after(PlayerMovement))
            .add_systems(
                RunFixedMainLoop,
                widen_the_view.in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
            );
    }
}

/// How much wider than the player's field of view the view is, now and before the last
/// physics step.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct Widening {
    pub scale: f64,
    pub previous_scale: f64,
}

impl Default for Widening {
    fn default() -> Self {
        Self {
            scale: 1.0,
            previous_scale: 1.0,
        }
    }
}

impl Widening {
    /// The field of view in radians, `fraction` of the way through the
    /// step after the last one, as `settings` have it.
    pub fn fov(&self, settings: &Settings, fraction: f64) -> f32 {
        let scale = self.previous_scale + (self.scale - self.previous_scale) * fraction;
        let widening = (scale as f32 - 1.0) * settings.speed_widening;
        settings.field_of_view.to_radians() * (1.0 + widening)
    }
}

/// The widening the player's movement calls for.
pub fn target(player: &Player) -> f64 {
    let mut target = 1.0;
    if player.flying {
        target *= FLYING_WIDENING;
    }
    if player.sprinting {
        target *= SPRINT_WIDENING;
    }
    target
}

fn give_the_player_a_widening(add: On<Add<Player>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert_if_new(Widening::default());
}

/// After each physics step: eases the widening towards the player's.
fn ease_widening(time: Res<Time>, mut players: Query<(&Player, &mut Widening)>) {
    let ease = ease(FEEL.view.widening_response, time.delta_secs_f64());
    for (player, mut widening) in &mut players {
        widening.previous_scale = widening.scale;
        widening.scale += (target(player) - widening.scale) * ease;
    }
}

/// Sets each eye view's field of view from the player it's the eyes of
/// (its nearest ancestor with a [`Widening`]), between the last two
/// physics steps.
fn widen_the_view(
    time: Res<Time<Fixed>>,
    settings: Res<PlayerSettings>,
    players: Query<&Widening>,
    parents: Query<&ChildOf>,
    mut views: Query<(Entity, &mut Projection), With<EyeView>>,
) {
    let fraction = time.overstep_fraction_f64();
    for (view, mut projection) in &mut views {
        let Some(widening) = parents
            .iter_ancestors(view)
            .find_map(|ancestor| players.get(ancestor).ok())
        else {
            continue;
        };
        if let Projection::Perspective(perspective) = &mut *projection {
            let fov = widening.fov(&settings.0, fraction);
            // Only on a change, so the camera isn't marked changed
            // every frame.
            if perspective.fov != fov {
                perspective.fov = fov;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly_camera::{FOV, give_the_player_a_camera};
    use bevy::math::DVec3;
    use defaria_core::player::tests::{FRAME, app, floor, hold, run, spawn};

    fn fov(app: &App, view: Entity) -> f32 {
        match app.world().get::<Projection>(view).unwrap() {
            Projection::Perspective(perspective) => perspective.fov.to_degrees(),
            _ => unreachable!(),
        }
    }

    fn setup() -> (App, Entity, Entity) {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        app.add_plugins(FovPlugin)
            .add_observer(give_the_player_a_camera);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        // The eye view the game gives the local player, under its camera.
        let view = app
            .world_mut()
            .query_filtered::<Entity, With<EyeView>>()
            .single(app.world())
            .unwrap();
        (app, player, view)
    }

    /// Walking keeps the view as it is; sprinting widens it, easing in
    /// over a few tenths of a second, and stopping eases it back.
    #[test]
    fn sprinting_widens_the_view() {
        let (mut app, _, view) = setup();
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 1.0);
        assert!((fov(&app, view) - FOV).abs() < 1e-4, "{}", fov(&app, view));

        hold(&mut app, &[KeyCode::KeyW, KeyCode::KeyF]);
        run(&mut app, 0.05);
        let partway = fov(&app, view);
        assert!(
            FOV < partway && partway < FOV * SPRINT_WIDENING as f32 - 0.1,
            "{partway}"
        );
        run(&mut app, 1.0);
        let wide = FOV * SPRINT_WIDENING as f32;
        assert!((fov(&app, view) - wide).abs() < 1e-2, "{}", fov(&app, view));

        hold(&mut app, &[]);
        run(&mut app, 1.0);
        assert!((fov(&app, view) - FOV).abs() < 1e-2, "{}", fov(&app, view));
    }

    /// Flying widens the view a little, and sprinting while flying more.
    #[test]
    fn flying_widens_the_view() {
        let (mut app, player, view) = setup();
        app.world_mut().get_mut::<Player>(player).unwrap().flying = true;
        run(&mut app, 1.0);
        let flying = FOV * FLYING_WIDENING as f32;
        assert!(
            (fov(&app, view) - flying).abs() < 1e-2,
            "{}",
            fov(&app, view)
        );

        hold(&mut app, &[KeyCode::KeyW, KeyCode::KeyF]);
        run(&mut app, 1.0);
        assert!(app.world().get::<Player>(player).unwrap().flying);
        let both = FOV * (FLYING_WIDENING * SPRINT_WIDENING) as f32;
        assert!((fov(&app, view) - both).abs() < 1e-2, "{}", fov(&app, view));
    }

    #[test]
    fn targets() {
        let mut player = Player::default();
        assert_eq!(target(&player), 1.0);
        player.sprinting = true;
        assert_eq!(target(&player), SPRINT_WIDENING);
        player.flying = true;
        assert_eq!(target(&player), SPRINT_WIDENING * FLYING_WIDENING);
    }

    /// The player's field of view is where it widens from, by as much as
    /// they've asked for, and changes at once with the setting.
    #[test]
    fn the_view_widens_as_the_settings_say() {
        let (mut app, _, view) = setup();
        let set = |app: &mut App, field_of_view: f32, speed_widening: f32| {
            app.insert_resource(PlayerSettings(Settings {
                field_of_view,
                speed_widening,
                ..default()
            }));
            app.update();
            fov(app, view)
        };
        assert!((set(&mut app, 90.0, 1.0) - 90.0).abs() < 1e-3);
        let wide = Widening {
            scale: 1.2,
            previous_scale: 1.2,
        };
        let widened = |speed_widening: f32| {
            let settings = Settings {
                field_of_view: 90.0,
                speed_widening,
                ..default()
            };
            wide.fov(&settings, 0.5).to_degrees()
        };
        assert!((widened(1.0) - 108.0).abs() < 1e-3);
        assert!((widened(0.5) - 99.0).abs() < 1e-3);
        assert!((widened(0.0) - 90.0).abs() < 1e-3);
    }
}
