//! The dropped item under the local player's crosshair
//! ([`defaria_core::dropped_item::targeted_item`]): the nearest item
//! replica its ray meets, before the block it hits. It's outlined, in
//! place of the block, and right click picks it up: the server takes it
//! (`defaria_server::dropped_item`). The use still goes to the server, as
//! every use does; this side notes in its [`UseStep::PickUp`] that it's
//! on an item ([`UseOnItem`]), so it doesn't predict placing a block
//! over it (`edit_prediction`).

use bevy::{
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};

use crate::{
    crosshair::BlockOutlineSystems,
    fly_camera::FlyCameraSystems,
    replication::{DrawnPose, Replica},
};
use defaria_core::{
    block_edit::crosshair_target,
    content::Content,
    dropped_item::{item_box, targeted_item},
    player::{Eyes, LocalPlayer},
    replication::Kind,
    use_action::{UseAction, UseStep},
    world::Voxels,
};

pub struct ItemTargetPlugin;

impl Plugin for ItemTargetPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TargetedItem>()
            .init_resource::<UseOnItem>()
            .register_type::<TargetedItem>()
            .add_systems(
                Update,
                (
                    target_items
                        .after(FlyCameraSystems)
                        .before(BlockOutlineSystems),
                    outline_the_item.after(target_items),
                    note_a_use_on_an_item.in_set(UseStep::PickUp),
                ),
            );
    }
}

/// The item replica under the local player's crosshair, if any.
#[derive(Resource, Reflect, Debug, Default, Clone, Copy, PartialEq)]
#[reflect(Resource)]
pub struct TargetedItem(pub Option<Entity>);

/// Whether this frame's use is on a dropped item, which the server will
/// pick up: set at [`UseStep::PickUp`], which runs whenever there's a use,
/// for the steps after it.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UseOnItem(pub bool);

/// The dropped items drawn, and where their feet are.
fn lying<'a>(
    replicas: &'a Query<(Entity, &Replica, &DrawnPose)>,
) -> impl Iterator<Item = (Entity, bevy::math::DVec3)> + 'a {
    replicas
        .iter()
        .filter(|(_, replica, _)| matches!(replica.kind, Kind::Item(_)))
        .map(|(entity, _, pose)| (entity, pose.0.feet))
}

/// Finds the item under the crosshair this frame.
fn target_items(
    eyes: Option<Single<Eyes, With<LocalPlayer>>>,
    content: Res<Content>,
    voxels: Voxels,
    replicas: Query<(Entity, &Replica, &DrawnPose)>,
    mut targeted: ResMut<TargetedItem>,
) {
    let found = eyes.and_then(|eyes| {
        let eyes = eyes.transform();
        let block = crosshair_target(&eyes, &content, &voxels);
        targeted_item(&eyes, block.as_ref(), lying(&replicas))
    });
    targeted.set_if_neq(TargetedItem(found));
}

/// Outlines the targeted item's box while the cursor is locked.
fn outline_the_item(
    mut gizmos: Gizmos,
    cursor: Option<Single<&CursorOptions, With<PrimaryWindow>>>,
    targeted: Res<TargetedItem>,
    poses: Query<&DrawnPose>,
) {
    if cursor.is_none_or(|cursor| cursor.grab_mode == CursorGrabMode::None) {
        return;
    }
    let Some(pose) = targeted.0.and_then(|item| poses.get(item).ok()) else {
        return;
    };
    let aabb = item_box(pose.0.feet);
    let (min, max) = (aabb.min.as_vec3(), aabb.max.as_vec3());
    let out = Vec3::splat(0.004);
    gizmos.cube(
        Transform::from_translation((min + max) / 2.0).with_scale(max - min + out * 2.0),
        Color::srgba(0.05, 0.05, 0.05, 0.8),
    );
}

/// Notes whether the local player's use is on an item, as the server
/// will find it (`defaria_server::dropped_item`).
fn note_a_use_on_an_item(
    players: Query<&UseAction, With<LocalPlayer>>,
    replicas: Query<(Entity, &Replica, &DrawnPose)>,
    mut on_item: ResMut<UseOnItem>,
) {
    let found = players
        .iter()
        .filter_map(|action| action.pending())
        .any(|using| targeted_item(&using.eyes, using.target.as_ref(), lying(&replicas)).is_some());
    on_item.set_if_neq(UseOnItem(found));
}

#[cfg(test)]
mod tests {
    use bevy::math::DVec3;

    use super::*;
    use defaria_core::{
        content::fixture,
        replication::Pose,
        use_action::{Use, UseActionPlugin},
    };

    /// A use aimed at an item replica is noted as one, and left for the
    /// server; one aimed past it isn't.
    #[test]
    fn a_use_on_an_item_is_noted() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, UseActionPlugin))
            .init_resource::<UseOnItem>()
            .add_systems(Update, note_a_use_on_an_item.in_set(UseStep::PickUp));
        let item = fixture().default_item("fixture:stone").unwrap();
        app.world_mut().spawn((
            Replica {
                id: 1,
                kind: Kind::Item(item),
            },
            DrawnPose(Pose {
                feet: DVec3::new(0.0, 0.0, -2.0),
                look: default(),
                crouched: false,
                swimming: false,
            }),
        ));
        let player = app
            .world_mut()
            .spawn((LocalPlayer, UseAction::default()))
            .id();
        let use_toward = |app: &mut App, at: Vec3| {
            app.world_mut().get_mut::<UseAction>(player).unwrap().0 = Some(Use {
                eyes: Transform::from_xyz(0.0, 1.6, 0.0).looking_at(at, Vec3::Y),
                target: None,
                sneak: false,
            });
            app.update();
            let left = app.world().get::<UseAction>(player).unwrap().0.is_some();
            (app.world().resource::<UseOnItem>().0, left)
        };
        assert_eq!(
            use_toward(&mut app, Vec3::new(0.0, 0.1, -2.0)),
            (true, true)
        );
        assert_eq!(
            use_toward(&mut app, Vec3::new(3.0, 0.1, -2.0)),
            (false, true)
        );
    }
}
