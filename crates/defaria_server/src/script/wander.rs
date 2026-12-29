//! Temporary wandering entities. Scripts choose the poses, the distances
//! and what makes a good resting place. Only the server chooses a path.
use bevy::{math::DVec3, prelude::*};
use defaria_core::{
    content::{BlockBox, BlockState, Content, matcher},
    physics::Body,
    player::Player,
    replication::{Kind, Part, Replicated, Rig},
    script::api::matcher_from_lua,
    world::Voxels,
};
use mlua::{Error, Table, Vector};

// Bound the work a script can add to every tick and to a client's first snapshot.
const MAX_ACTIVE: usize = 32;

#[derive(Resource, Default)]
pub(super) struct Population(Vec<Entity>);

#[derive(Component, Reflect)]
#[reflect(Component)]
struct Wanderer {
    home: IVec3,
    from: IVec3,
    to: IVec3,
    last: IVec3,
    progress: f32,
    radius: i32,
    speed: f32,
    shy: f32,
    release: f32,
    startled: bool,
    transition: f32,
    wait: f32,
    chance: f32,
    rest: f32,
    linger: f32,
    preferred: Vec<BlockState>,
    seed: u32,
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<Population>()
        .register_type::<Wanderer>()
        .register_type::<WanderPose>()
        .add_systems(FixedUpdate, wander.run_if(any_with_component::<Wanderer>));
}

fn room(voxels: &Voxels, content: &Content, pos: IVec3) -> bool {
    voxels
        .get_with_fluid(pos)
        .is_some_and(|(s, fluid)| s.is_air() && fluid.is_none())
        && voxels
            .get(pos - IVec3::Y)
            .is_some_and(|s| content.state(s).collision.contains(&BlockBox::FULL))
}

/// The server's absolute pose. Only the client rounds it to a Transform,
/// after subtracting the floating origin.
#[derive(Component, Reflect, Debug)]
#[reflect(Component)]
pub struct WanderPose {
    pub feet: DVec3,
    pub extension: f32,
}

fn center(pos: IVec3) -> DVec3 {
    pos.as_dvec3() + DVec3::new(0.5, 0., 0.5)
}

fn part(table: Table) -> mlua::Result<Part> {
    let vector = |name: &str, bound: f32| -> mlua::Result<Vec3> {
        let v = table.raw_get::<Vector>(name)?;
        let v = Vec3::new(v.x(), v.y(), v.z());
        if !v.is_finite() || v.abs().max_element() > bound {
            return Err(Error::runtime(format!("invalid part {name}")));
        }
        Ok(v)
    };
    let rotation = |name| -> mlua::Result<Quat> {
        let v = vector(name, 360.)?;
        Ok(Quat::from_euler(
            EulerRot::YXZ,
            v.y.to_radians(),
            v.x.to_radians(),
            v.z.to_radians(),
        ))
    };
    Ok(Part {
        size: vector("size", 1.)?,
        rest: vector("rest", 1.)?,
        moving: vector("moving", 1.)?,
        rotation: rotation("rotation")?,
        turn: rotation("turn")?,
    })
}

impl Population {
    pub(super) fn spawn(
        &mut self,
        commands: &mut Commands,
        voxels: &Voxels,
        content: &Content,
        pos: IVec3,
        options: Table,
        ticks: u64,
    ) -> mlua::Result<bool> {
        self.0.retain(|&e| commands.get_entity(e).is_ok());
        if self.0.len() >= MAX_ACTIVE || !room(voxels, content, pos) {
            return Ok(false);
        }
        let item = content
            .default_item(&options.raw_get::<String>("item")?)
            .ok_or_else(|| Error::runtime("unknown wanderer item"))?;
        let parts: Table = options.raw_get("parts")?;
        if !(1..=Rig::MAX_PARTS).contains(&parts.raw_len()) {
            return Err(Error::runtime("a wanderer needs 1 to 12 parts"));
        }
        let rig = (1..=parts.raw_len())
            .map(|i| part(parts.raw_get(i)?))
            .collect::<mlua::Result<Vec<_>>>()?;
        let number = |name: &str, low: f32, high: f32| -> mlua::Result<f32> {
            let n = options.raw_get::<f32>(name)?;
            if !(low..=high).contains(&n) {
                return Err(Error::runtime(format!(
                    "wanderer {name} must be between {low} and {high}"
                )));
            }
            Ok(n)
        };
        let shy = number("shy", 0., 64.)?;
        let near = matcher_from_lua(options.raw_get("near")?)?;
        let preferred = matcher::block_states(&near, "", content).map_err(Error::runtime)?;
        let radius = number("radius", 1., 64.)?;
        if radius.fract() != 0. {
            return Err(Error::runtime("wanderer radius must be whole"));
        }
        let wanderer = Wanderer {
            home: pos,
            from: pos,
            to: pos,
            last: pos,
            progress: 0.,
            radius: radius as i32,
            speed: number("speed", 0.01, 8.)?,
            shy,
            release: number("release", shy, 64.)?,
            startled: false,
            transition: number("transition", 0.01, 60.)?,
            wait: 0.,
            chance: number("chance", 0., 1.)?,
            rest: number("rest", 0., 600.)?,
            linger: number("linger", 0., 600.)?,
            preferred,
            seed: ticks as u32 ^ pos.x as u32 ^ (pos.z as u32).rotate_left(16),
        };
        self.0.push(
            commands
                .spawn((
                    wanderer,
                    Replicated(Kind::Wanderer(item)),
                    Rig::try_from(rig).map_err(Error::runtime)?,
                    WanderPose {
                        feet: center(pos),
                        extension: 0.,
                    },
                ))
                .id(),
        );
        Ok(true)
    }
}

const SIDES: [IVec3; 4] = [IVec3::X, IVec3::Z, IVec3::NEG_X, IVec3::NEG_Z];

impl Wanderer {
    fn roll(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        self.seed >> 16
    }

    fn next(&mut self, open: impl Fn(IVec3) -> bool) -> IVec3 {
        let start = self.roll() as usize;
        let mut back = self.from;
        for i in 0..4 {
            let pos = self.from + SIDES[(i + start) % 4];
            if (pos - self.home).length_squared() <= self.radius * self.radius && open(pos) {
                if pos != self.last {
                    return pos;
                }
                back = pos;
            }
        }
        back
    }

    // A roll at an arrival, independent of the choice of direction.
    // Only the floor in plain sight and faces sharing this air cell count.
    fn pause(&mut self, block: impl Fn(IVec3) -> Option<BlockState>) -> f32 {
        if self.roll() as f32 >= self.chance * 65536. {
            return 0.;
        }
        let near = SIDES
            .into_iter()
            .chain([IVec3::NEG_Y])
            .filter_map(|dir| block(self.from + dir))
            .any(|s| self.preferred.binary_search(&s).is_ok());
        if near { self.linger } else { self.rest }
    }
}

fn wander(
    mut commands: Commands,
    time: Res<Time>,
    voxels: Voxels,
    content: Res<Content>,
    players: Query<&Body, With<Player>>,
    mut all: Query<(Entity, &mut Wanderer, &mut WanderPose)>,
) {
    let dt = time.delta_secs();
    let open = |pos| room(&voxels, &content, pos);
    for (id, mut w, mut pose) in &mut all {
        if players.is_empty() || !open(w.from) || !open(w.to) {
            commands.entity(id).despawn();
            continue;
        }
        let range = f64::from(if w.startled { w.release } else { w.shy });
        w.startled = players
            .iter()
            .any(|p| pose.feet.distance_squared(p.position) <= range * range);
        if w.startled || w.wait > 0. {
            pose.extension = (pose.extension - dt / w.transition).max(0.);
            w.wait = (w.wait - dt).max(0.);
            continue;
        }
        if w.from == w.to {
            w.to = w.next(open);
            if w.from == w.to {
                w.wait = w.rest;
                continue;
            }
        }
        pose.extension = (pose.extension + dt / w.transition).min(1.);
        if pose.extension < 1. {
            continue;
        }
        w.progress = (w.progress + dt * w.speed).min(1.);
        pose.feet = center(w.from).lerp(center(w.to), f64::from(w.progress));
        if w.progress >= 1. {
            w.last = w.from;
            w.from = w.to;
            w.progress = 0.;
            w.wait = w.pause(|pos| voxels.get(pos));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{
        content::fixture,
        testing::{chunk_app, insert_chunk},
        world::Chunk,
    };
    use std::time::Duration;

    // The only way forward has either a preferred floor or the same
    // material buried under it. A wall blocks the next step.
    fn stop_length(exposed: bool, chance: f32) -> usize {
        let content = fixture().clone();
        let floor = content.default_state("fixture:stone").unwrap();
        let preferred = content.default_state("fixture:glass").unwrap();
        let mut app = chunk_app(content, Duration::from_millis(50));
        plugin(&mut app);
        let mut chunk = Chunk::default();
        for x in 3..=5 {
            chunk.set(x, 1, 2, floor);
        }
        chunk.set(4, usize::from(exposed), 2, preferred);
        chunk.set(5, 2, 2, floor);
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        let player = app
            .world_mut()
            .spawn((
                Player::default(),
                Body::new(DVec3::new(10., 2., 2.), defaria_core::player::SIZE, 0.),
            ))
            .id();
        let pos = IVec3::new(3, 2, 2);
        let w = Wanderer {
            home: pos,
            from: pos,
            to: pos,
            last: pos,
            progress: 0.,
            radius: 3,
            speed: 2.,
            shy: 1.,
            release: 2.,
            startled: false,
            transition: 0.1,
            wait: 0.,
            rest: 0.3,
            linger: 0.7,
            preferred: vec![preferred],
            chance,
            seed: 0,
        };
        let entity = app
            .world_mut()
            .spawn((
                w,
                WanderPose {
                    feet: center(pos),
                    extension: 0.,
                },
            ))
            .id();
        let mut stopped = 0;
        let mut returned = false;
        for _ in 0..60 {
            app.update();
            let p = app.world().get::<WanderPose>(entity).unwrap().feet;
            assert!((3.5..=4.5).contains(&p.x));
            assert_eq!((p.y, p.z), (2., 2.5));
            let body = app.world().get::<Wanderer>(entity).unwrap();
            if body.from != pos {
                if body.progress > 0. {
                    returned = true;
                    break;
                }
                stopped += 1;
            }
        }
        assert!(returned);
        app.world_mut().despawn(player);
        app.update();
        assert!(app.world().get_entity(entity).is_err());
        stopped
    }

    #[test]
    fn only_an_exposed_match_extends_a_stop() {
        let short = stop_length(false, 1.);
        let long = stop_length(true, 1.);
        assert!(short > 3 && long > short + 5, "{short} vs {long}");
        assert!(stop_length(true, 0.) <= 1);
    }
}
