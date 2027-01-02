//! The cables strung between power poles, as the server says where they
//! are ([`ServerMessage::Cables`]): each hangs between its ends, as thick
//! and slack and in the colour their `spans` say, lit by the light halfway
//! along it. While the player has a pole picked with a wrench, a line goes
//! from it to where they look.

use bevy::{
    asset::RenderAssetUsages,
    gizmos::config::{GizmoConfig, GizmoConfigGroup, GizmoLineConfig},
    math::DVec3,
    mesh::{Indices, PrimitiveTopology},
    platform::collections::HashSet,
    prelude::*,
};

use crate::{
    crosshair::BlockOutlineSystems,
    fly_camera::FlyCameraSystems,
    fog::{ChunkFog, FOG_START},
    lighting::{
        placed::{Sample, Tints},
        sampled_color,
    },
    net::FromServer,
    origin::{Anchor, Origin},
    session::GameState,
    ui::UiTheme,
    voxel_material::{BlockTiles, mean_color},
};
use defaria_core::{
    block_edit::crosshair_target,
    cables::{Cable, can_string},
    content::{BlockState, Content, Spans},
    light::{ChunkLight, Light, SkyLight},
    net::ServerMessage,
    player::{Eyes, LocalPlayer},
    world::{ChunkCoord, ChunkMap, Voxels},
};

pub struct CablesPlugin;

impl Plugin for CablesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Strung>()
            .insert_gizmo_config(
                Stringing,
                GizmoConfig {
                    line: GizmoLineConfig {
                        width: 4.0,
                        ..default()
                    },
                    depth_bias: -1.0,
                    ..default()
                },
            )
            .add_systems(OnExit(GameState::Playing), forget)
            .add_systems(
                Update,
                (
                    (hear_of_cables, hang_cables, light_cables).chain(),
                    show_picked
                        .in_set(BlockOutlineSystems)
                        .after(FlyCameraSystems)
                        .after(hear_of_cables),
                ),
            );
    }
}

/// The line from a pole that's picked to where the player looks.
#[derive(Reflect, GizmoConfigGroup, Debug, Clone, Copy, Default)]
pub struct Stringing;

/// The cables near the player, and the pole they've picked with a wrench.
#[derive(Resource, Debug, Default, PartialEq)]
pub struct Strung {
    pub cables: Vec<Cable>,
    pub picked: Option<IVec3>,
}

/// One that's drawn.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct Hanging(pub Cable);

fn forget(mut strung: ResMut<Strung>) {
    *strung = default();
}

pub(crate) fn hear_of_cables(mut messages: MessageReader<FromServer>, mut strung: ResMut<Strung>) {
    for FromServer(message) in messages.read() {
        match message {
            ServerMessage::Cables { cables, picked } => {
                strung.set_if_neq(Strung {
                    cables: cables.clone(),
                    picked: *picked,
                });
            }
            // Another planet's are to come.
            ServerMessage::ChunksOf { .. } => {
                strung.set_if_neq(default());
            }
            _ => {}
        }
    }
}

/// Where the ends of `cable` hang, in the world, and how each says it
/// looks.
fn ends(content: &Content, cable: &Cable) -> Option<([DVec3; 2], [Spans; 2])> {
    let [a, b] = cable.ends;
    let spans = [content.spans(a.1)?, content.spans(b.1)?];
    Some(([spans[0].hangs_at(a.0), spans[1].hangs_at(b.0)], spans))
}

/// How slack and how thick a cable between two is: halfway between them.
fn slack([a, b]: &[Spans; 2]) -> f32 {
    (a.sag + b.sag) / 2.0
}

fn thickness([a, b]: &[Spans; 2]) -> f32 {
    (a.thickness + b.thickness) / 2.0
}

/// The colour of one: halfway between theirs. Black before the block
/// textures have loaded.
fn color(tiles: &[Vec<u8>], spans: &[Spans; 2]) -> LinearRgba {
    let [a, b] = spans.map(|spans| mean_color(tiles, [spans.texture]));
    a.zip(b).map_or(LinearRgba::BLACK, |(a, b)| a.mix(&b, 0.5))
}

impl Strung {
    /// How many cables the conduit at `pos` holds.
    fn count_at(&self, pos: IVec3) -> usize {
        let on = |cable: &&Cable| cable.ends.iter().any(|&(end, _)| end == pos);
        self.cables.iter().filter(on).count()
    }

    /// The colour of a line between the tops of two masts: that of trouble
    /// where no cable can go, and dim where there's one already.
    fn picked_color(
        &self,
        content: &Content,
        theme: &UiTheme,
        voxel: impl Fn(IVec3) -> Option<BlockState>,
        ends: [(IVec3, BlockState); 2],
    ) -> Color {
        let [(from, _), (to, _)] = ends;
        if self.joins(content, &voxel, from, to) {
            return theme.text_dim;
        }
        match can_string(content, voxel, |pos| self.count_at(pos), ends) {
            Ok(()) => theme.energy,
            Err(_) => theme.missing,
        }
    }

    /// Whether a cable's strung between the masts whose tops are at `from`
    /// and `to`.
    fn joins(
        &self,
        content: &Content,
        voxel: impl Fn(IVec3) -> Option<BlockState>,
        from: IVec3,
        to: IVec3,
    ) -> bool {
        self.cables.iter().any(|cable| {
            let tops = (cable.ends).map(|(pos, _)| content.mast_top(pos, &voxel));
            tops == [from, to] || tops == [to, from]
        })
    }

    /// The points along the cable between the conduits at `from` and `to`,
    /// if one's strung there.
    pub fn between(
        &self,
        content: &Content,
        origin: &Origin,
        from: IVec3,
        to: IVec3,
    ) -> Option<Vec<Vec3>> {
        let cable = (self.cables.iter()).find(|cable| {
            let ends = cable.ends.map(|(pos, _)| pos);
            ends == [from, to] || ends == [to, from]
        })?;
        let ([a, b], spans) = ends(content, cable)?;
        let mut points = curve(origin.local(a), origin.local(b), slack(&spans));
        if cable.ends[0].0 == to {
            points.reverse();
        }
        Some(points)
    }
}

/// The points along a cable from `from` to `to`, hanging `sag` of its
/// length below straight in the middle.
fn curve(from: Vec3, to: Vec3, sag: f32) -> Vec<Vec3> {
    let length = from.distance(to);
    let parts = (length / 1.5).ceil().clamp(4.0, 16.0) as usize;
    (0..=parts)
        .map(|i| {
            let t = i as f32 / parts as f32;
            from.lerp(to, t) - Vec3::Y * sag * length * 4.0 * t * (1.0 - t)
        })
        .collect()
}

/// A square tube `thick` across along `points`, darker underneath.
fn tube(points: &[Vec3], thick: f32, color: LinearRgba) -> Mesh {
    let (mut positions, mut normals, mut colors) = (Vec::new(), Vec::new(), Vec::new());
    let mut indices: Vec<u32> = Vec::new();
    for ends in points.windows(2) {
        let along = (ends[1] - ends[0]).normalize_or(Vec3::X);
        let side = along.cross(Vec3::Y).normalize_or(Vec3::Z);
        let up = side.cross(along);
        for (out, across, shade) in [
            (up, side, 1.0),
            (side, -up, 0.8),
            (-up, -side, 0.55),
            (-side, up, 0.8),
        ] {
            let first = positions.len() as u32;
            for (end, way) in [(0, -1.0), (1, -1.0), (1, 1.0), (0, 1.0)] {
                positions.push(ends[end] + (out + across * way) * thick * 0.5);
                normals.push(out);
                let [r, g, b] = (color.to_vec3() * shade).to_array();
                colors.push([r, g, b, 1.0]);
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// Draws the cables there are now, and no others.
fn hang_cables(
    mut commands: Commands,
    content: Res<Content>,
    strung: Res<Strung>,
    tiles: Res<BlockTiles>,
    hanging: Query<(Entity, &Hanging)>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let again = content.is_changed() || tiles.is_changed();
    if !(strung.is_changed() || again) {
        return;
    }
    let wanted: HashSet<Cable> = strung.cables.iter().copied().collect();
    let mut there: HashSet<Cable> = HashSet::default();
    for (entity, hanging) in &hanging {
        if again || !wanted.contains(&hanging.0) {
            commands.entity(entity).despawn();
        } else {
            there.insert(hanging.0);
        }
    }
    let (mut meshes, mut materials) = (meshes, materials);
    for &cable in strung.cables.iter().filter(|&cable| !there.contains(cable)) {
        let Some(([from, to], spans)) = ends(&content, &cable) else {
            continue;
        };
        let middle = (from + to) / 2.0;
        let mut entity = commands.spawn((
            Name::new("Cable"),
            Hanging(cable),
            Anchor(middle),
            Transform::default(),
            Visibility::default(),
            DespawnOnExit(GameState::Playing),
        ));
        if let (Some(meshes), Some(materials)) = (&mut meshes, &mut materials) {
            let points = curve(
                (from - middle).as_vec3(),
                (to - middle).as_vec3(),
                slack(&spans),
            );
            let color = color(&tiles.0, &spans);
            entity.insert((
                Mesh3d(meshes.add(tube(&points, thickness(&spans), color))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    unlit: true,
                    // The fog's falloff tints StandardMaterial up close:
                    // they fade into it instead (`light_cables`).
                    fog_enabled: false,
                    double_sided: true,
                    cull_mode: None,
                    ..default()
                })),
            ));
        }
    }
}

/// How much of a cable shows through the fog, `offset` from the eyes.
fn shows(fog: &ChunkFog, offset: Vec3) -> f32 {
    let depth = fog.shape.depth(offset) / fog.scale.max(f32::EPSILON);
    1.0 - ((depth - FOG_START) / (1.0 - FOG_START)).clamp(0.0, 1.0)
}

/// Lights each by the brightest of the light at its middle and its ends,
/// and fades those far off into the fog.
fn light_cables(
    fog: Option<Res<ChunkFog>>,
    eyes: Option<Single<Eyes, With<LocalPlayer>>>,
    tints: Option<Res<Tints>>,
    sky: Option<Res<SkyLight>>,
    content: Res<Content>,
    map: Res<ChunkMap>,
    chunks: Query<&ChunkLight>,
    cables: Query<(&Hanging, &MeshMaterial3d<StandardMaterial>)>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(mut materials) = materials else {
        return;
    };
    let sky = sky.map_or(Color::WHITE, |sky| sky.0).to_linear();
    let eyes = eyes.map(|eyes| eyes.transform().translation);
    for (hanging, material) in &cables {
        let Some(([from, to], _)) = ends(&content, &hanging.0) else {
            continue;
        };
        let light = [from, (from + to) / 2.0, to]
            .into_iter()
            .filter_map(|at| {
                let (coord, local) = ChunkCoord::split(at.floor().as_ivec3());
                let light = chunks.get(map.get(coord)?).ok()?.at(local);
                let tints = tints.as_ref().and_then(|tints| tints.get(coord));
                Some(Sample::at(light, tints, local))
            })
            .reduce(Sample::max)
            .unwrap_or(Light::new(15, [0; 3]).into());
        let shown = match (&fog, eyes) {
            (Some(fog), Some(eyes)) => shows(fog, ((from + to) / 2.0 - eyes).as_vec3()),
            _ => 1.0,
        };
        let color = sampled_color(sky, light).with_alpha(shown);
        let handle = &material.0;
        if (materials.get(handle)).is_some_and(|material| material.base_color != color)
            && let Some(mut material) = materials.get_mut(handle)
        {
            material.base_color = color;
            material.alpha_mode = match shown < 1.0 {
                true => AlphaMode::Blend,
                false => AlphaMode::Opaque,
            };
        }
    }
}

/// How far ahead the line from a picked pole goes where there's none to
/// string it to.
const AHEAD: f64 = 3.0;

/// The line from the pole that's picked to the one looked at, or to just
/// ahead, in the colour that says whether a cable can go there
/// ([`Strung::picked_color`]).
fn show_picked(
    origin: Origin,
    content: Res<Content>,
    theme: Res<UiTheme>,
    voxels: Voxels,
    strung: Res<Strung>,
    eyes: Option<Single<Eyes, With<LocalPlayer>>>,
    mut gizmos: Gizmos<Stringing>,
) {
    let (Some(picked), Some(eyes)) = (strung.picked, eyes) else {
        return;
    };
    // Its mast may have grown since: the cable goes to its top.
    let from = content.mast_top(picked, |pos| voxels.get(pos));
    let pole = |pos: IVec3| {
        let state = voxels.get(pos)?;
        Some((state, content.spans(state)?))
    };
    let Some((state, here)) = pole(from) else {
        return;
    };
    let eyes = eyes.transform();
    let target = crosshair_target(&eyes, &content, &voxels)
        .map(|hit| content.mast_top(hit.block, |pos| voxels.get(pos)))
        .filter(|&pos| pos != from)
        .and_then(|pos| Some((pos, pole(pos)?)));
    let start = here.hangs_at(from);
    let (end, sag, color) = match target {
        Some((pos, (other, there))) => {
            let ends = [(from, state), (pos, other)];
            let color = strung.picked_color(&content, &theme, |pos| voxels.get(pos), ends);
            (there.hangs_at(pos), slack(&[here, there]), color)
        }
        None => (
            eyes.translation + eyes.forward().as_dvec3() * AHEAD,
            here.sag,
            theme.energy,
        ),
    };
    let points = curve(origin.local(start), origin.local(end), sag);
    gizmos.linestrip(points, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cable hangs from both its ends, lowest in the middle by its sag.
    #[test]
    fn a_cable_sags_between_its_ends() {
        let (from, to) = (Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0));
        let points = curve(from, to, 0.05);
        assert_eq!((points[0], *points.last().unwrap()), (from, to));
        let lowest = points.iter().map(|point| point.y).fold(0.0, f32::min);
        assert!((lowest + 1.0).abs() < 0.05, "{lowest}");
        assert!(points.windows(2).all(|ends| ends[1].x > ends[0].x));
    }

    /// A cable's in the colour its poles' `spans` name, halfway between
    /// those of two that differ, whatever their blocks look like.
    #[test]
    fn a_cable_is_the_color_its_poles_say() {
        let content = defaria_core::content::fixture();
        let pole = |metal: &str| {
            let metal = [("metal", metal)];
            let state = content.block_state("fixture:power_pole", &metal).unwrap();
            content.spans(state).unwrap()
        };
        let (copper, gold) = (pole("fixture:copper"), pole("fixture:gold"));
        assert_ne!(copper.texture, gold.texture);
        let mut tiles = vec![vec![0; 4]; content.textures.len()];
        tiles[copper.texture as usize] = vec![255, 0, 0, 255];
        tiles[gold.texture as usize] = vec![0, 0, 255, 255];
        let red = color(&tiles, &[copper, copper]);
        assert_eq!(red, LinearRgba::rgb(1.0, 0.0, 0.0));
        let [one, other] = [[copper, gold], [gold, copper]].map(|ends| color(&tiles, &ends));
        assert_eq!(one, LinearRgba::rgb(0.5, 0.0, 0.5));
        assert_eq!(one, other);
    }

    /// Two poles are joined by a cable between any of the poles of their
    /// masts, whichever end is which.
    #[test]
    fn a_cable_joins_the_tops_of_its_masts() {
        let content = defaria_core::content::fixture();
        let pole = defaria_core::content::block("power_pole");
        let (here, there) = (IVec3::ZERO, IVec3::new(8, 0, 0));
        let strung = Strung {
            cables: vec![Cable {
                ends: [(here, pole), (there, pole)],
            }],
            picked: None,
        };
        // A second pole on the one here.
        let voxel = |pos: IVec3| {
            let up = [here, here + IVec3::Y, there].contains(&pos);
            Some(if up { pole } else { BlockState::AIR })
        };
        let top = here + IVec3::Y;
        assert!(strung.joins(content, voxel, top, there));
        assert!(strung.joins(content, voxel, there, top));
        assert!(!strung.joins(content, voxel, top, there + IVec3::Y));
    }

    /// A cable followed from either end has the same points, from there.
    #[test]
    fn a_cable_is_followed_from_either_end() {
        use bevy::ecs::system::RunSystemOnce;
        let pole = defaria_core::content::block("power_pole");
        let (a, b) = (IVec3::ZERO, IVec3::new(8, 2, 0));
        let strung = Strung {
            cables: vec![Cable {
                ends: [(a, pole), (b, pole)],
            }],
            picked: None,
        };
        let [there, back, none] = World::new()
            .run_system_once(move |origin: Origin| {
                let content = defaria_core::content::fixture();
                [(a, b), (b, a), (a, b + IVec3::X)]
                    .map(|(from, to)| strung.between(content, &origin, from, to))
            })
            .unwrap();
        let (there, mut back) = (there.unwrap(), back.unwrap());
        assert!(there[0].x < 1.0 && there.last().unwrap().x > 8.0);
        back.reverse();
        assert_eq!(there, back);
        assert_eq!(none, None);
    }

    /// Cables that are there stay as another's strung, and are hung again in
    /// their own colour once the textures have loaded.
    #[test]
    fn cables_are_hung_again_only_when_they_look_different() {
        let pole = defaria_core::content::block("power_pole");
        let cable = |x: i32| Cable {
            ends: [(IVec3::ZERO, pole), (IVec3::X * x, pole)],
        };
        let mut app = App::new();
        app.insert_resource(defaria_core::content::fixture().clone())
            .insert_resource(Strung {
                cables: vec![cable(5)],
                picked: None,
            })
            .init_resource::<BlockTiles>()
            .add_systems(Update, hang_cables);
        let hung = |app: &mut App| -> Vec<(i32, Entity)> {
            app.update();
            let world = app.world_mut();
            let mut hanging = world.query::<(Entity, &Hanging)>();
            let mut hung: Vec<_> = (hanging.iter(world))
                .map(|(entity, hanging)| (hanging.0.ends[1].0.x, entity))
                .collect();
            hung.sort();
            hung
        };
        let first = hung(&mut app);
        assert_eq!(first.len(), 1);
        let mut strung = app.world_mut().resource_mut::<Strung>();
        strung.cables.push(cable(8));
        let both = hung(&mut app);
        assert_eq!((both.len(), both[0]), (2, first[0]));
        app.world_mut().resource_mut::<BlockTiles>().set_changed();
        let again = hung(&mut app);
        assert_eq!(again.len(), 2);
        assert!(
            again
                .iter()
                .all(|(_, entity)| both.iter().all(|(_, was)| was != entity))
        );
    }

    /// Cables fade into the fog as the land does, and are gone at its edge.
    #[test]
    fn cables_fade_into_the_fog() {
        let fog = ChunkFog {
            scale: 0.5,
            ..default()
        };
        let at = |part: f32| shows(&fog, Vec3::X * fog.shape.sideways * fog.scale * part);
        assert_eq!((at(0.0), at(FOG_START)), (1.0, 1.0));
        let half = at((1.0 + FOG_START) / 2.0);
        assert!((half - 0.5).abs() < 1e-3, "{half}");
        assert!(at(1.0) < 1e-3 && at(2.0) == 0.0);
    }

    /// The line from a picked pole says whether using the wrench strings a
    /// cable: not to one that's full, too far or behind a wall.
    #[test]
    fn a_picked_poles_line_says_where_a_cable_can_go() {
        let content = defaria_core::content::fixture();
        let theme = UiTheme::of(content.theme.as_ref().unwrap());
        let pole = defaria_core::content::block("power_pole");
        let stone = defaria_core::content::block("stone");
        let most = content.spans(pole).unwrap().most as i32;
        let at = |x: i32, z: i32| IVec3::new(x, 0, z);
        let color = |strung: &Strung, to: IVec3, wall: Option<IVec3>| {
            let voxel = |pos: IVec3| {
                Some(if Some(pos) == wall {
                    stone
                } else {
                    BlockState::AIR
                })
            };
            strung.picked_color(content, &theme, voxel, [(at(0, 0), pole), (to, pole)])
        };
        let cables = |count: i32, from: IVec3| Strung {
            cables: (1..=count)
                .map(|i| Cable {
                    ends: [(from + IVec3::Z * i, pole), (from, pole)],
                })
                .collect(),
            picked: None,
        };
        let none = Strung::default();
        assert_eq!(color(&none, at(8, 0), None), theme.energy);
        assert_eq!(color(&none, at(8, 0), Some(at(4, 0))), theme.missing);
        assert_eq!(color(&none, at(200, 0), None), theme.missing);
        for end in [at(0, 0), at(8, 0)] {
            assert_eq!(color(&cables(most - 1, end), at(8, 0), None), theme.energy);
            assert_eq!(color(&cables(most, end), at(8, 0), None), theme.missing);
        }
        assert_eq!(
            color(&cables(most, at(0, 0)), at(0, 1), None),
            theme.text_dim
        );
    }

    /// Another planet's are forgotten at once.
    #[test]
    fn another_planets_cables_go() {
        let mut app = App::new();
        app.add_message::<FromServer>()
            .init_resource::<Strung>()
            .add_systems(Update, hear_of_cables);
        let pole = defaria_core::content::block("power_pole");
        let cable = Cable {
            ends: [(IVec3::ZERO, pole), (IVec3::X * 8, pole)],
        };
        let told = ServerMessage::Cables {
            cables: vec![cable],
            picked: Some(IVec3::ZERO),
        };
        app.world_mut().write_message(FromServer(told));
        app.update();
        assert_eq!(app.world().resource::<Strung>().cables, [cable]);
        app.world_mut()
            .write_message(FromServer(ServerMessage::ChunksOf { visit: 2 }));
        app.update();
        assert_eq!(*app.world().resource::<Strung>(), default());
    }
}
