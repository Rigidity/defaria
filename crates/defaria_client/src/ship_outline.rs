//! The outline of the ship on a launch pad: around its outside, to show
//! what would lift, and, seen through what's in front of it, around what's
//! wrong (gaps in its cabin, blocks in the way).
//!
//! What's inside the ship isn't outlined: a crate or a torch in the cabin
//! lifts because the ship does, and its lines would show through the hull's
//! corners ([`outside`]).
//!
//! The ship's screen (`ship_screen`) turns it on and off. It follows the
//! ship as it's built, by the client's own look at it (`ship::find`), and
//! stays once the screen closes, until the player walks away.

use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};

use crate::{crosshair::BlockOutlineSystems, fly_camera::FlyCameraSystems, session::GameState};
use defaria_core::{
    content::{Content, Direction},
    player::LocalPlayer,
    ship::find,
    world::Voxels,
};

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
                ShipShape,
                GizmoConfig {
                    line: GizmoLineConfig {
                        joints: JOINTS,
                        ..default()
                    },
                    ..default()
                },
            )
            .insert_gizmo_config(
                ShipProblems,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 4.0,
                        joints: JOINTS,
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

/// Lines are flat strips of the screen, so where two meet at an angle
/// there'd be a notch between their ends: filled in round.
const JOINTS: GizmoLineJoint = GizmoLineJoint::Round(4);

/// The lines around a ship.
#[derive(Reflect, GizmoConfigGroup, Debug, Clone, Copy, Default)]
pub struct ShipShape;

/// The lines around what's wrong with a ship.
#[derive(Reflect, GizmoConfigGroup, Debug, Clone, Copy, Default)]
pub struct ShipProblems;

/// The ship outlined now, if any.
#[derive(Resource, Debug, Clone, Default)]
pub struct ShipOutline {
    /// The controls it's found from.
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
    /// Where two lines meet at an angle, and a little way along each.
    corners: Vec<[Vec3; 3]>,
}

impl Lines {
    /// Around these blocks, with nothing below the height `floor`: what's
    /// under them hides lines along their bottom.
    fn around(blocks: &HashSet<IVec3>, floor: f32, color: Color) -> Self {
        let mut lines = edges(blocks);
        for (from, to) in &mut lines {
            (from.y, to.y) = (from.y.max(floor), to.y.max(floor));
        }
        let corners = corners(&lines);
        Self {
            color,
            lines,
            corners,
        }
    }

    fn draw<Group: GizmoConfigGroup>(&self, gizmos: &mut Gizmos<Group>) {
        for &(from, to) in &self.lines {
            gizmos.line(from, to, self.color);
        }
        for &corner in &self.corners {
            gizmos.linestrip(corner, self.color);
        }
    }
}

impl ShipOutline {
    /// Outlines the ship on the pad whose controls are at `at`.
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
/// pad's controls go or the player's far from it.
fn follow_ship(
    origin: crate::origin::Origin,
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
    if outline.due > 0.0 && !origin.shifted() {
        return;
    }
    outline.due = EVERY;
    let there = voxels
        .get(at)
        .is_some_and(|state| content.is_launch_control(state));
    if !there
        || player
            .translation
            .distance((at - origin.offset()).as_vec3())
            > FAR
    {
        outline.hide();
        return;
    }
    let layout = find(&content, at, |pos| voxels.get(pos));
    // Just over the pad's top.
    let floor = layout
        .pad
        .map_or(f32::MIN, |pad| (pad.min.y - origin.offset().y) as f32 + OUT);
    let pad = layout.pad.and_then(|pad| content.launch_pad(pad.block));
    let (Some(ship), Some(problem)) = (
        pad.map(|pad| pad.ship_color),
        pad.map(|pad| pad.problem_color),
    ) else {
        (outline.ship, outline.problems) = default();
        return;
    };
    // A torch isn't part of its shape, inside or out.
    let has_shape = |pos: &IVec3| {
        (voxels.get(*pos)).is_some_and(|state| !content.state(state).collision.is_empty())
    };
    let hull = layout.blocks.iter().copied().filter(has_shape);
    let shape = outside(
        hull.chain(layout.gaps.iter().copied())
            .map(|p| p - origin.offset()),
    );
    outline.ship = Lines::around(&shape, floor, ship);
    let wrong = [layout.gaps, layout.in_the_way].concat();
    outline.problems = Lines::around(
        &wrong.into_iter().map(|p| p - origin.offset()).collect(),
        f32::MIN,
        problem,
    );
}

fn draw_ship(
    outline: Res<ShipOutline>,
    mut shape: Gizmos<ShipShape>,
    mut problems: Gizmos<ShipProblems>,
) {
    outline.ship.draw(&mut shape);
    outline.problems.draw(&mut problems);
}

/// These blocks and every voxel closed in by them: all that can't be
/// reached from around them, a side at a time.
fn outside(blocks: impl Iterator<Item = IVec3>) -> HashSet<IVec3> {
    let blocks: HashSet<IVec3> = blocks.collect();
    let Some((min, max)) = blocks.iter().fold(None, |bounds, &pos| {
        let (min, max) = bounds.unwrap_or((pos, pos));
        Some((pos.min(min), pos.max(max)))
    }) else {
        return blocks;
    };
    // A voxel of air all round.
    let (min, size) = (min - IVec3::ONE, max - min + IVec3::splat(3));
    let index = |pos: IVec3| (pos.x + size.x * (pos.y + size.y * pos.z)) as usize;
    let mut filled = vec![true; size.element_product() as usize];
    filled[0] = false;
    let mut reached = vec![IVec3::ZERO];
    while let Some(pos) = reached.pop() {
        for side in Direction::ALL {
            let pos = pos + side.normal();
            if pos.cmpge(IVec3::ZERO).all()
                && pos.cmplt(size).all()
                && filled[index(pos)]
                && !blocks.contains(&(min + pos))
            {
                filled[index(pos)] = false;
                reached.push(pos);
            }
        }
    }
    (0..size.z)
        .flat_map(|z| (0..size.y).flat_map(move |y| (0..size.x).map(move |x| IVec3::new(x, y, z))))
        .filter(|&pos| filled[index(pos)])
        .map(|pos| min + pos)
        .collect()
}

/// How far out from the blocks their lines are, so they aren't hidden in
/// their faces.
const OUT: f32 = 0.01;

/// The edges of these blocks taken together, as whole voxels grown by
/// [`OUT`] all round: a line for each voxel's length of them, ending where
/// those it meets do. (But for the tiny steps, twice [`OUT`] long, where
/// blocks touch only at a point.)
fn edges(blocks: &HashSet<IVec3>) -> Vec<(Vec3, Vec3)> {
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    let shows = |&&block: &&IVec3| {
        (Direction::ALL.iter()).any(|side| !blocks.contains(&(block + side.normal())))
    };
    for &block in blocks.iter().filter(shows) {
        for axis in 0..3 {
            let [along, u, v] = [0, 1, 2].map(|i| IVec3::AXES[(axis + i) % 3]);
            for corner in [block, block + u, block + v, block + u + v] {
                if !seen.insert((corner, axis)) {
                    continue;
                }
                // The four voxels around the line, going round it, here and
                // a voxel back and on along it.
                let around = [IVec3::ZERO, -u, -u - v, -v];
                let filled =
                    |at: i32| around.map(|step| blocks.contains(&(corner + step + along * at)));
                let here = filled(0);
                // The surface folds out round one on its own, and in at an
                // empty one with both beside it filled: two of those, where
                // two blocks only touch along the line.
                for i in 0..4 {
                    let folds = match here[i] {
                        true => here.iter().filter(|&&filled| filled).count() == 1,
                        false => here[(i + 1) % 4] && here[(i + 3) % 4],
                    };
                    if !folds {
                        continue;
                    }
                    // Away from the one filled, or into the one that's not.
                    let to = around[i].as_vec3() * 2.0 + (u + v).as_vec3();
                    let out = if here[i] { -to } else { to };
                    let line = corner.as_vec3() + out * OUT;
                    let ends = [-1, 1].map(|at| past_end(here[i], i, filled(at)));
                    lines.push((
                        line - along.as_vec3() * ends[0],
                        line + along.as_vec3() * (1.0 + ends[1]),
                    ));
                }
            }
        }
    }
    lines
}

/// How far a line goes past the end of its voxel's length, where the four
/// voxels around it go on as `next`: `filled` is whether the one that folds
/// the surface, `next[i]`'s, is a block. To where the grown blocks' surface
/// turns away, short of that where it turns in on the line, and just there
/// if the line goes on.
fn past_end(filled: bool, i: usize, next: [bool; 4]) -> f32 {
    let beside = [next[(i + 1) % 4], next[(i + 3) % 4]];
    let others = beside[0] || beside[1] || next[(i + 2) % 4];
    match (filled, next[i]) {
        // Something round it starts.
        (true, _) if others => -OUT,
        // The block ends.
        (true, false) => OUT,
        // Its hollow is filled.
        (false, true) => -OUT,
        // Its sides end.
        (false, false) if beside.contains(&false) => OUT,
        _ => 0.0,
    }
}

/// Where these lines meet at an angle, each pair of them.
fn corners(lines: &[(Vec3, Vec3)]) -> Vec<[Vec3; 3]> {
    /// Along each line: long enough to have a direction on the screen.
    const ARM: f32 = 0.05;
    let mut ends: HashMap<IVec3, Vec<(Vec3, Vec3)>> = HashMap::default();
    for &(from, to) in lines {
        for (end, other) in [(from, to), (to, from)] {
            // Well within `OUT`, and well over what adding up rounds off.
            let key = (end * 500.0).round().as_ivec3();
            let arm = (other - end).normalize() * ARM;
            ends.entry(key).or_default().push((end, arm));
        }
    }
    let mut corners = Vec::new();
    for ends in ends.values() {
        for (i, &(at, one)) in ends.iter().enumerate() {
            for &(_, other) in &ends[i + 1..] {
                // Not one line going on.
                if one.dot(other).abs() < 1e-4 {
                    corners.push([at + one, at, at + other]);
                }
            }
        }
    }
    corners
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges_of(blocks: &[IVec3]) -> Vec<(Vec3, Vec3)> {
        edges(&blocks.iter().copied().collect())
    }

    /// Every voxel of a box, both corners included.
    fn filled(min: IVec3, max: IVec3) -> impl Iterator<Item = IVec3> {
        (min.x..=max.x).flat_map(move |x| {
            (min.y..=max.y).flat_map(move |y| (min.z..=max.z).map(move |z| IVec3::new(x, y, z)))
        })
    }

    #[test]
    fn a_block_has_twelve_edges_and_two_joined_no_more() {
        assert!(edges_of(&[]).is_empty());
        assert_eq!(edges_of(&[IVec3::ZERO]).len(), 12);
        // Its long sides are two lines each, and nothing's drawn where they
        // meet.
        assert_eq!(edges_of(&[IVec3::ZERO, IVec3::X]).len(), 16);
        let bend = edges_of(&[IVec3::ZERO, IVec3::X, IVec3::Z]);
        let inner = (Vec3::new(1.0, 0.0, 1.0), Vec3::new(1.0, 1.0, 1.0));
        assert!(
            (bend.iter())
                .any(|(from, to)| from.distance(inner.0) < 0.02 && to.distance(inner.1) < 0.02)
        );
        // Two only touching along an edge keep theirs.
        assert_eq!(edges_of(&[IVec3::ZERO, IVec3::new(1, 1, 0)]).len(), 24);
    }

    #[test]
    fn lines_stand_out_from_the_block() {
        for (from, to) in edges_of(&[IVec3::ZERO]) {
            let middle = (from + to) / 2.0;
            let outside = (middle - Vec3::splat(0.5)).abs().max_element();
            assert!(outside > 0.5, "{from} {to}");
        }
    }

    /// Every line's ends are other lines' too, on blocks that turn out, in
    /// and both: with a gap, corners look cut off.
    #[test]
    fn lines_meet_at_their_corners() {
        let at = |x, y, z| IVec3::new(x, y, z);
        let shapes: [&[IVec3]; 6] = [
            &[at(0, 0, 0)],
            &[at(0, 0, 0), at(1, 0, 0), at(0, 0, 1)],
            // A corner every way: three arms from one block.
            &[at(0, 0, 0), at(1, 0, 0), at(0, 1, 0), at(0, 0, 1)],
            // A step up on a floor.
            &[
                at(0, 0, 0),
                at(1, 0, 0),
                at(0, 0, 1),
                at(1, 0, 1),
                at(0, 1, 0),
            ],
            // Two thrusters under a floor, touching along an edge.
            &[
                at(0, 1, 0),
                at(1, 1, 0),
                at(0, 1, 1),
                at(1, 1, 1),
                at(0, 0, 0),
                at(1, 0, 1),
            ],
            // A pillar in the middle of one.
            &[
                at(0, 0, 0),
                at(1, 0, 0),
                at(2, 0, 0),
                at(0, 0, 1),
                at(1, 0, 1),
                at(2, 0, 1),
                at(0, 0, 2),
                at(1, 0, 2),
                at(2, 0, 2),
                at(1, 1, 1),
            ],
        ];
        for blocks in shapes {
            let lines = edges_of(blocks);
            let ends: Vec<Vec3> = lines.iter().flat_map(|&(from, to)| [from, to]).collect();
            for &end in &ends {
                let meeting = (ends.iter()).filter(|other| other.distance(end) < 1e-4);
                assert!(meeting.count() >= 2, "{end} meets nothing: {blocks:?}");
            }
            // And each corner is filled in.
            let corners = corners(&lines);
            let turns = ends.iter().filter(|&&end| {
                let ways = (lines.iter()).filter_map(|&(from, to)| {
                    let near = |at: Vec3| at.distance(end) < 1e-4;
                    (near(from) || near(to)).then(|| (to - from).abs().max_position())
                });
                ways.collect::<HashSet<_>>().len() > 1
            });
            for end in turns {
                assert!(corners.iter().any(|corner| corner[1].distance(*end) < 1e-4));
            }
        }
        // A block's eight, three pairs of lines at each.
        assert_eq!(corners(&edges_of(&[IVec3::ZERO])).len(), 24);
    }

    /// Standing on a pad, a ship's bottom edges are over it, not in it, and
    /// still meet the lines up from them.
    #[test]
    fn lines_along_the_pad_are_over_it() {
        let blocks: HashSet<IVec3> = filled(IVec3::Y, IVec3::new(2, 2, 1)).collect();
        let pad = 1.0;
        let sunk = Lines::around(&blocks, f32::MIN, Color::WHITE);
        let ship = Lines::around(&blocks, pad + OUT, Color::WHITE);
        let lowest = |lines: &Lines| {
            let ends = lines.lines.iter().flat_map(|(from, to)| [from.y, to.y]);
            ends.fold(f32::MAX, f32::min)
        };
        assert!(lowest(&sunk) < pad);
        assert!(lowest(&ship) > pad);
        assert_eq!(ship.lines.len(), sunk.lines.len());
        assert_eq!(ship.corners.len(), sunk.corners.len());
    }

    /// What's inside a closed hull makes no lines, whichever corner it's in.
    #[test]
    fn nothing_inside_is_outlined() {
        let (min, max) = (IVec3::ZERO, IVec3::new(4, 3, 4));
        let solid: HashSet<IVec3> = filled(min, max).collect();
        let room = |pos: &IVec3| pos.cmpgt(min).all() && pos.cmplt(max).all();
        let hull: Vec<IVec3> = filled(min, max).filter(|pos| !room(pos)).collect();
        assert_eq!(outside(hull.iter().copied()), solid);
        for inside in filled(min, max).filter(room) {
            assert_eq!(outside(hull.iter().copied().chain([inside])), solid);
        }
        // With a way in, what's in there is outside.
        let open = hull
            .iter()
            .copied()
            .filter(|pos| *pos != IVec3::new(2, 3, 2));
        assert_eq!(outside(open).len(), hull.len() - 1);
        assert!(outside(std::iter::empty()).is_empty());
    }
}
