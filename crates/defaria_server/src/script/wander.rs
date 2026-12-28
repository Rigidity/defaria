//! Temporary wandering entities. Scripts choose the poses, the distances
//! and what makes a good resting place. Only the server chooses a path.
use bevy::prelude::*;
use defaria_core::{
    content::{BlockBox, BlockState, Content, matcher},
    player::Player,
    replication::{Extension, Kind, Part, Replicated, Rig},
    script::api::matcher_from_lua,
    world::Voxels,
};
use mlua::{Error, Table, Vector};

// Bound the work a script can add to every tick and to a client's first snapshot.
const MAX_ACTIVE: usize = 32;
const MAX_PARTS: usize = 12;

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

fn center(pos: IVec3) -> Vec3 {
    pos.as_vec3() + Vec3::new(0.5, 0., 0.5)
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
    let size = vector("size", 1.)?;
    if size.min_element() < 0.001 {
        return Err(Error::runtime("invalid part size"));
    }
    Ok(Part {
        size,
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
        if !(1..=MAX_PARTS).contains(&parts.raw_len()) {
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
                    Rig(rig),
                    Extension::default(),
                    Transform::from_translation(center(pos)),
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
    players: Query<&Transform, With<Player>>,
    mut all: Query<(Entity, &mut Wanderer, &mut Transform, &mut Extension), Without<Player>>,
) {
    let dt = time.delta_secs();
    let open = |pos| room(&voxels, &content, pos);
    for (id, mut w, mut at, mut extension) in &mut all {
        if players.is_empty() || !open(w.from) || !open(w.to) {
            commands.entity(id).despawn();
            continue;
        }
        let range = if w.startled { w.release } else { w.shy };
        w.startled = players
            .iter()
            .any(|p| at.translation.distance_squared(p.translation) <= range * range);
        if w.startled || w.wait > 0. {
            extension.0 = (extension.0 - dt / w.transition).max(0.);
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
        extension.0 = (extension.0 + dt / w.transition).min(1.);
        if extension.0 < 1. {
            continue;
        }
        w.progress = (w.progress + dt * w.speed).min(1.);
        at.translation = center(w.from).lerp(center(w.to), w.progress);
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

    #[test]
    fn a_wanderer_stays_on_its_ledge_and_leaves_with_the_last_player() {
        let content = fixture().clone();
        let floor = content.default_state("fixture:stone").unwrap();
        let mut app = chunk_app(content, Duration::from_millis(50));
        plugin(&mut app);
        let mut chunk = Chunk::default();
        for x in 2..=7 {
            chunk.set(x, 0, 2, floor);
        }
        chunk.set(5, 1, 2, floor);
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        let player = app
            .world_mut()
            .spawn((Player::default(), Transform::from_xyz(10., 1., 2.)))
            .id();
        let pos = IVec3::new(3, 1, 2);
        let mut w = Wanderer {
            home: pos,
            from: pos,
            to: pos,
            last: pos,
            progress: 0.,
            radius: 3,
            speed: 3.,
            shy: 1.,
            release: 2.,
            startled: false,
            transition: 0.1,
            wait: 0.,
            chance: 0.5,
            rest: 0.3,
            linger: 0.7,
            preferred: vec![floor],
            seed: 0,
        };
        let mut saw_rest = false;
        for seed in 0..32 {
            w.seed = seed;
            let buried = w.pause(|at| (at == pos - IVec3::Y * 2).then_some(floor));
            w.seed = seed;
            let exposed = w.pause(|at| (at == pos + IVec3::X).then_some(floor));
            if buried != 0. {
                assert_eq!((buried, exposed), (0.3, 0.7));
                saw_rest = true;
            } else {
                assert_eq!(exposed, 0.);
            }
        }
        assert!(saw_rest);
        let entity = app
            .world_mut()
            .spawn((
                w,
                Extension::default(),
                Transform::from_translation(center(pos)),
            ))
            .id();
        let mut moved = false;
        for _ in 0..100 {
            app.update();
            let p = app.world().get::<Transform>(entity).unwrap().translation;
            assert!((2.5..=4.5).contains(&p.x));
            assert_eq!((p.y, p.z), (1., 2.5));
            moved |= p.x != 3.5;
        }
        assert!(moved);
        app.world_mut().despawn(player);
        app.update();
        assert!(app.world().get_entity(entity).is_err());
    }
}
