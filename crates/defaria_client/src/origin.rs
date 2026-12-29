//! Floating origin for one client's view. Voxels, poses and network
//! messages stay absolute. Convert only after subtracting a nearby whole
//! number of blocks, so Transform and GPU math keep their fractional bits.
//! Children (camera, hand, chunk meshes, lamps) inherit their root's shift.

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*, transform::TransformSystems};
use defaria_core::player::{DrawnFeet, LocalPlayer, PlacePlayers};

pub struct OriginPlugin;

impl Plugin for OriginPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RenderOrigin>()
            .add_systems(
                RunFixedMainLoop,
                recenter
                    .after(PlacePlayers)
                    .after(crate::prediction::draw_correction)
                    .in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
            )
            .add_systems(
                PostUpdate,
                place_anchors.before(TransformSystems::Propagate),
            );
    }
}

#[derive(Resource, Debug, Default)]
struct RenderOrigin {
    now: IVec3,
    previous: IVec3,
}

/// Draws the world around `now`, having just shifted there from `previous`.
#[cfg(test)]
pub fn draw_around(world: &mut World, now: IVec3, previous: IVec3) {
    world.insert_resource(RenderOrigin { now, previous });
}

/// Systems shared with previews and standalone plugins use zero when
/// there's no floating camera.
#[derive(SystemParam)]
pub struct Origin<'w>(Option<Res<'w, RenderOrigin>>);

impl Origin<'_> {
    pub fn shifted(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|origin| origin.now != origin.previous)
    }

    pub fn offset(&self) -> IVec3 {
        self.0.as_ref().map_or(IVec3::ZERO, |origin| origin.now)
    }

    pub fn local(&self, world: DVec3) -> Vec3 {
        (world - self.offset().as_dvec3()).as_vec3()
    }

    pub fn voxel(&self, local: Vec3) -> IVec3 {
        self.offset() + local.floor().as_ivec3()
    }

    pub fn world(&self, local: Vec3) -> DVec3 {
        self.offset().as_dvec3() + local.as_dvec3()
    }

    /// In Update, GlobalTransform still belongs to the last frame.
    pub fn previous(&self, global: &GlobalTransform) -> DVec3 {
        self.0
            .as_ref()
            .map_or(IVec3::ZERO, |origin| origin.previous)
            .as_dvec3()
            + global.translation().as_dvec3()
    }
}

/// A stationary root, placed afresh from the world on each shift. Never
/// accumulate rounded frame-to-frame deltas on terrain.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct Anchor(pub DVec3);

fn place_anchors(
    origin: Res<RenderOrigin>,
    mut anchors: Query<(Ref<Anchor>, &mut Transform), Without<ChildOf>>,
) {
    for (anchor, mut transform) in &mut anchors {
        if origin.now != origin.previous || anchor.is_changed() {
            transform.translation = (anchor.0 - origin.now.as_dvec3()).as_vec3();
        }
    }
}

fn recenter(
    mut origin: ResMut<RenderOrigin>,
    mut player: Query<(&DrawnFeet, &mut Transform), With<LocalPlayer>>,
    mut moving: Query<
        &mut Transform,
        (
            Without<LocalPlayer>,
            Or<(
                With<crate::particles::Particle>,
                With<crate::rain::Raindrop>,
            )>,
        ),
    >,
) {
    origin.previous = origin.now;
    let Ok((feet, mut transform)) = player.single_mut() else {
        return;
    };
    // Leave room to move either way after a shift. Rounding each axis
    // independently avoids shifting the others on a long vertical flight.
    for axis in 0..3 {
        if (feet.0[axis] - f64::from(origin.now[axis])).abs() >= 128.0 {
            origin.now[axis] = (feet.0[axis] / 32.0).round() as i32 * 32;
        }
    }
    transform.translation = (feet.0 - origin.now.as_dvec3()).as_vec3();
    if origin.now != origin.previous {
        let delta = (origin.previous - origin.now).as_vec3();
        for mut at in &mut moving {
            at.translation += delta;
        }
    }
}
