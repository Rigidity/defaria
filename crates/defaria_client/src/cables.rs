//! The cables strung between power poles, as the server says where they
//! are ([`ServerMessage::Cables`]): each hangs between its ends, as thick
//! and slack as their `spans` say, in the colour of the pole's textures,
//! lit by the light halfway along it. While the player has a pole picked
//! with a wrench, a line goes from it to where they look.

use bevy::{
    asset::RenderAssetUsages,
    gizmos::config::{GizmoConfig, GizmoConfigGroup, GizmoLineConfig},
    math::DVec3,
    mesh::{Indices, PrimitiveTopology},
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
    content::{BlockState, Content, Spans},
    light::{ChunkLight, Light, SkyLight},
    line_view::{Cable, in_the_way},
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

fn hear_of_cables(mut messages: MessageReader<FromServer>, mut strung: ResMut<Strung>) {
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

/// Where the ends of `cable` hang, in the world, and how: as the first
/// says.
fn ends(content: &Content, cable: &Cable) -> Option<([DVec3; 2], Spans)> {
    let [a, b] = cable.ends;
    let (here, there) = (content.spans(a.1)?, content.spans(b.1)?);
    Some(([here.hangs_at(a.0), there.hangs_at(b.0)], here))
}

impl Strung {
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
        let mut points = curve(origin.local(a), origin.local(b), spans.sag);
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
    let mut there: Vec<Cable> = Vec::new();
    for (entity, hanging) in &hanging {
        if again || !strung.cables.contains(&hanging.0) {
            commands.entity(entity).despawn();
        } else {
            there.push(hanging.0);
        }
    }
    let (mut meshes, mut materials) = (meshes, materials);
    for &cable in strung.cables.iter().filter(|cable| !there.contains(cable)) {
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
                spans.sag,
            );
            let faces = &content.state(cable.ends[0].1).faces;
            let color = mean_color(&tiles.0, faces.iter()).unwrap_or(LinearRgba::BLACK);
            entity.insert((
                Mesh3d(meshes.add(tube(&points, spans.thickness, color))),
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
/// ahead. It's in the colour of trouble where no cable can go, and dim where
/// there's one already, which using the wrench takes down.
fn show_picked(
    origin: Origin,
    content: Res<Content>,
    theme: Res<UiTheme>,
    voxels: Voxels,
    strung: Res<Strung>,
    eyes: Option<Single<Eyes, With<LocalPlayer>>>,
    mut gizmos: Gizmos<Stringing>,
) {
    let (Some(from), Some(eyes)) = (strung.picked, eyes) else {
        return;
    };
    let spans = |pos: IVec3| content.spans(voxels.get(pos)?);
    let Some(here) = spans(from) else {
        return;
    };
    let eyes = eyes.transform();
    let target = crosshair_target(&eyes, &content, &voxels)
        .map(|hit| content.mast_top(hit.block, |pos| voxels.get(pos)))
        .filter(|&pos| pos != from)
        .and_then(|pos| Some((pos, spans(pos)?)));
    let start = here.hangs_at(from);
    let voxel = |pos| voxels.get(pos);
    let (end, color) = match target {
        Some((pos, there)) => {
            let end = there.hangs_at(pos);
            let reaches = start.distance(end) <= here.reach_to(&there).into();
            let color = if strung.joins(&content, voxel, from, pos) {
                theme.text_dim
            } else if reaches && in_the_way(&content, voxel, (from, start), (pos, end)).is_none() {
                theme.energy
            } else {
                theme.missing
            };
            (end, color)
        }
        None => (
            eyes.translation + eyes.forward().as_dvec3() * AHEAD,
            theme.energy,
        ),
    };
    let points = curve(origin.local(start), origin.local(end), here.sag);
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
