//! The outline of the ship on a launch pad: around everything that would
//! lift, and around what's wrong with it (gaps in its cabin, blocks in the
//! way), seen through what's in front.
//!
//! The ship's screen (`ship_screen`) turns it on and off. It follows the
//! ship as it's built, by the client's own look at it (`ship::find`), and
//! stays once the screen closes, until the player walks away.

use bevy::{platform::collections::HashSet, prelude::*};

use crate::{crosshair::BlockOutlineSystems, fly_camera::FlyCameraSystems, session::GameState};
use defaria_core::{content::Content, player::LocalPlayer, ship::find, world::Voxels};

/// Seconds between one look at the ship and the next.
const EVERY: f32 = 0.25;
/// How far from where it was turned on the player goes before the outline
/// does, in blocks.
const FAR: f32 = 64.0;

pub struct ShipOutlinePlugin;

impl Plugin for ShipOutlinePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShipOutline>()
            .insert_gizmo_config(
                ShipProblems,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 4.0,
                        ..default()
                    },
                    // In front of everything.
                    depth_bias: -1.0,
                    ..default()
                },
            )
            .add_systems(OnExit(GameState::Playing), forget_outline)
            .add_systems(
                Update,
                (follow_ship, draw_ship)
                    .chain()
                    .in_set(BlockOutlineSystems)
                    .after(FlyCameraSystems),
            );
    }
}

/// The lines around what's wrong with a ship.
#[derive(Reflect, GizmoConfigGroup, Debug, Clone, Copy, Default)]
pub struct ShipProblems;

/// The ship outlined now, if any.
#[derive(Resource, Debug, Clone, Default)]
pub struct ShipOutline {
    /// The seat or pad it's found from.
    at: Option<IVec3>,
    /// Seconds until it's looked at again.
    due: f32,
    pub ship: Lines,
    pub problems: Lines,
}

/// Lines of one colour, in world space.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lines {
    pub color: Color,
    pub lines: Vec<(Vec3, Vec3)>,
}

impl ShipOutline {
    /// Outlines the ship on the pad, or under the seat, at `at`.
    pub fn show(&mut self, at: IVec3) {
        *self = Self {
            at: Some(at),
            ..default()
        };
    }

    pub fn hide(&mut self) {
        *self = Self::default();
    }

    pub fn shown(&self) -> bool {
        self.at.is_some()
    }
}

fn forget_outline(mut outline: ResMut<ShipOutline>) {
    outline.hide();
}

/// Finds the outlined ship again every so often, and forgets it once its
/// pad or seat goes or the player's far from it.
fn follow_ship(
    time: Res<Time>,
    content: Res<Content>,
    voxels: Voxels,
    player: Option<Single<&Transform, With<LocalPlayer>>>,
    mut outline: ResMut<ShipOutline>,
) {
    let (Some(at), Some(player)) = (outline.at, player) else {
        return;
    };
    outline.due -= time.delta_secs();
    if outline.due > 0.0 {
        return;
    }
    outline.due = EVERY;
    let there = voxels
        .get(at)
        .is_some_and(|state| content.shows_ship(state));
    if !there || player.translation.distance(at.as_vec3()) > FAR {
        outline.hide();
        return;
    }
    let layout = find(&content, at, |pos| voxels.get(pos));
    let pad = layout.pad.and_then(|pad| content.launch_pad(pad.block));
    let (Some(ship), Some(problem)) = (
        pad.map(|pad| pad.ship_color),
        pad.map(|pad| pad.problem_color),
    ) else {
        (outline.ship, outline.problems) = default();
        return;
    };
    outline.ship = Lines {
        color: ship,
        lines: edges(&layout.blocks),
    };
    let wrong: Vec<IVec3> = [layout.gaps, layout.in_the_way].concat();
    outline.problems = Lines {
        color: problem,
        lines: edges(&wrong),
    };
}

fn draw_ship(outline: Res<ShipOutline>, mut gizmos: Gizmos, mut problems: Gizmos<ShipProblems>) {
    for &(from, to) in &outline.ship.lines {
        gizmos.line(from, to, outline.ship.color);
    }
    for &(from, to) in &outline.problems.lines {
        problems.line(from, to, outline.problems.color);
    }
}

/// The edges of these blocks taken together, as whole voxels: every line
/// where their surface folds, a little out from it, so it isn't hidden in
/// their faces.
fn edges(blocks: &[IVec3]) -> Vec<(Vec3, Vec3)> {
    let blocks: HashSet<IVec3> = blocks.iter().copied().collect();
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    for &block in &blocks {
        for axis in 0..3 {
            let [along, u, v] = [0, 1, 2].map(|i| IVec3::AXES[(axis + i) % 3]);
            for corner in [block, block + u, block + v, block + u + v] {
                if !seen.insert((corner, axis)) {
                    continue;
                }
                // The four voxels around the line, going round it.
                let around = [IVec3::ZERO, -u, -u - v, -v];
                let filled = around.map(|step| blocks.contains(&(corner + step)));
                let folds = match filled.iter().filter(|&&filled| filled).count() {
                    0 | 4 => false,
                    2 => filled[0] == filled[2],
                    _ => true,
                };
                if !folds {
                    continue;
                }
                let out: Vec3 = around
                    .iter()
                    .zip(filled)
                    .map(|(&step, filled)| {
                        // From the line to the middle of that voxel.
                        let to = step.as_vec3() + (u + v).as_vec3() / 2.0;
                        if filled { -to } else { to }
                    })
                    .sum();
                let from = corner.as_vec3() + out.normalize_or_zero() * 0.01;
                lines.push((from, from + along.as_vec3()));
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_has_twelve_edges_and_two_joined_no_more() {
        assert!(edges(&[]).is_empty());
        assert_eq!(edges(&[IVec3::ZERO]).len(), 12);
        // Its long sides are two lines each, and nothing's drawn where they
        // meet.
        assert_eq!(edges(&[IVec3::ZERO, IVec3::X]).len(), 16);
        let bend = [IVec3::ZERO, IVec3::X, IVec3::Z];
        let inner = (Vec3::new(1.0, 0.0, 1.0), Vec3::new(1.0, 1.0, 1.0));
        assert!(
            edges(&bend)
                .iter()
                .any(|(from, to)| { from.distance(inner.0) < 0.02 && to.distance(inner.1) < 0.02 })
        );
        // Two only touching along an edge.
        assert_eq!(edges(&[IVec3::ZERO, IVec3::new(1, 1, 0)]).len(), 23);
    }

    #[test]
    fn lines_stand_out_from_the_block() {
        for (from, to) in edges(&[IVec3::ZERO]) {
            let middle = (from + to) / 2.0;
            let outside = (middle - Vec3::splat(0.5)).abs().max_element();
            assert!(outside > 0.5, "{from} {to}");
        }
    }
}
