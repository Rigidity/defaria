//! The commands that act on this process's game directly rather than
//! through the server: `camera`, which puts the client's player
//! somewhere (as the mouse and keys move it), `lookups`, which times
//! reading the server's voxels here, `reload-mods`, which loads the
//! mods again as editing them does in the windowed game,
//! `player-light`, which puts a light in the player's hand, `light`,
//! which puts one anywhere, `distant-land`, which draws that many
//! levels of distant land, and `gallery`, which opens the widget gallery. The scene-building ones (`fill`,
//! `give`, ...) and the `fluids` and `network` reports are server
//! commands (`defaria_server::command`), which the runner sends.

use bevy::prelude::*;

use super::{memory, runner::ScriptRunner, script::Command};
use defaria_client::{
    dynamic_light::{DynamicLight, HeldLight, held_light},
    view_bob::ViewBob,
};
use defaria_core::{
    physics::Body,
    player::{EYE_HEIGHT, LocalPlayer, Look, MAX_PITCH, Player, Teleported, put_eyes},
};

/// Applies this frame's `camera`, `lookups`, `reload-mods`,
/// `player-light` and `light` commands. A mistake in one
/// (no camera, a box too big) fails the run.
pub(super) fn apply_world_commands(world: &mut World) {
    let commands = std::mem::take(&mut world.resource_mut::<ScriptRunner>().world_commands);
    for command in commands {
        let result = match command {
            Command::Camera {
                position,
                yaw,
                pitch,
            } => world
                .run_system_cached_with(place_camera, (position, yaw, pitch))
                .map_err(|error| error.to_string())
                .and_then(|result| result),
            Command::Lookups { min, max } => {
                let frame = world.resource::<bevy::diagnostic::FrameCount>().0;
                match crate::integrated::with_server(world, |server| {
                    server
                        .run_system_cached_with(memory::measure_lookups, (min, max))
                        .map_err(|error| error.to_string())
                        .and_then(|result| result)
                }) {
                    Some(Ok(cost)) => {
                        println!("[frame {frame}] {cost}");
                        Ok(())
                    }
                    Some(Err(error)) => Err(error),
                    None => Err(
                        "lookups: there's no server in this process stepped with the client \
                         (none, or one on its own thread)"
                            .into(),
                    ),
                }
            }
            Command::ReloadMods => crate::mod_reload::reload_mods(world)
                .map_err(|error| format!("reload-mods: {error}")),
            Command::PlayerLight(levels) => world
                .run_system_cached_with(hold_light, levels)
                .map_err(|error| error.to_string())
                .and_then(|result| result),
            Command::Light(light) => world
                .run_system_cached_with(place_light, light)
                .map_err(|error| error.to_string()),
            Command::DistantLand(levels) => {
                world.insert_resource(defaria_client::far::FarOverride(levels));
                Ok(())
            }
            #[cfg(feature = "dev")]
            Command::Gallery => {
                world.trigger(defaria_client::ui::gallery::OpenGallery);
                Ok(())
            }
            #[cfg(not(feature = "dev"))]
            Command::Gallery => Err("gallery: only dev builds have it".into()),
            _ => Ok(()),
        };
        if let Err(error) = result {
            error!("{error}");
            world.write_message(AppExit::error());
        }
    }
}

/// Puts a light of `levels` in the local player's hand, at its eyes, in
/// place of any it held, or takes it away.
fn hold_light(
    In(levels): In<Option<Vec3>>,
    mut commands: Commands,
    player: Query<Entity, With<LocalPlayer>>,
    held: Query<Entity, With<HeldLight>>,
) -> Result<(), String> {
    let player = player
        .single()
        .map_err(|error| format!("player-light: {error}"))?;
    for light in &held {
        commands.entity(light).despawn();
    }
    if let Some(levels) = levels {
        commands.spawn((held_light(levels), ChildOf(player)));
    }
    Ok(())
}

/// A light a scenario put somewhere (`light`).
#[derive(Component)]
struct PlacedLight;

/// Puts a light of `levels` at `position`, or takes every placed one away.
fn place_light(
    In(light): In<Option<(bevy::math::DVec3, Vec3)>>,
    mut commands: Commands,
    placed: Query<Entity, With<PlacedLight>>,
) {
    let Some((position, levels)) = light else {
        for light in &placed {
            commands.entity(light).despawn();
        }
        return;
    };
    commands.spawn((
        Name::new("Placed Light"),
        PlacedLight,
        DynamicLight { levels, on: true },
        defaria_client::origin::Anchor(position),
        Transform::default(),
        DespawnOnExit(defaria_client::session::GameState::Playing),
    ));
}

/// Puts the local player's eyes at `position`, looking along `yaw` and
/// `pitch`, flying, so the view stays put.
fn place_camera(
    In((position, yaw, pitch)): In<(bevy::math::DVec3, f32, f32)>,
    mut commands: Commands,
    mut players: Query<
        (
            Entity,
            &mut Look,
            &mut Transform,
            &mut Player,
            &mut Body,
            Option<&mut ViewBob>,
        ),
        With<LocalPlayer>,
    >,
) -> Result<(), String> {
    let (entity, mut look, mut transform, mut player, mut body, bob) = players
        .single_mut()
        .map_err(|error| format!("camera: {error}"))?;
    // The body turns to face the look as the frame is drawn.
    *look = Look {
        yaw: yaw.to_radians(),
        pitch: pitch.to_radians().clamp(-MAX_PITCH, MAX_PITCH),
    };
    player.flying = true;
    player.eye_height = EYE_HEIGHT;
    player.previous_eye_height = EYE_HEIGHT;
    player.drawn_eye_height = EYE_HEIGHT;
    if let Some(mut bob) = bob {
        bob.settle();
    }
    put_eyes(position, EYE_HEIGHT, &mut body, &mut transform);
    // The server puts it there too, with its next input.
    commands.entity(entity).insert(Teleported);
    Ok(())
}

#[cfg(test)]
mod tests;
