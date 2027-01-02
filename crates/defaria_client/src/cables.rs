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
    voxel_material::BlockTiles,
};
use defaria_core::{
    block_edit::crosshair_target,
    content::{BlockState, Content, Spans},
    light::{ChunkLight, Light, SkyLight},
    line_view::Cable,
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

/// How a conduit in `state` holds cables, if it does.
fn spans(content: &Content, state: BlockState) -> Option<Spans> {
    content.conduit(state)?.spans
}

/// Where the ends of `cable` hang, in the world, and how: as the first
/// says.
fn ends(content: &Content, cable: &Cable) -> Option<([DVec3; 2], Spans)> {
    let [a, b] = cable.ends;
    let (here, there) = (spans(content, a.1)?, spans(content, b.1)?);
    let at = |pos: IVec3, spans: Spans| pos.as_dvec3() + spans.at.as_dvec3();
    Some(([at(a.0, here), at(b.0, there)], here))
}

/// The colour of a block: the middle of its textures' colours.
fn color_of(content: &Content, tiles: &[Vec<u8>], state: BlockState) -> LinearRgba {
    let texels = (content.state(state).faces.iter())
        .filter_map(|face| tiles.get(face.layer as usize))
        .flat_map(|tile| tile.as_chunks::<4>().0)
        .filter(|texel| texel[3] > 127);
    let (sum, count) = texels.fold((Vec3::ZERO, 0.0), |(sum, count), &[r, g, b, _]| {
        let color = Color::srgb_u8(r, g, b).to_linear().to_vec3();
        (sum + color, count + 1.0)
    });
    match count > 0.0 {
        true => LinearRgba::from_vec3(sum / count),
        false => LinearRgba::gray(0.3),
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
            let color = color_of(&content, &tiles.0, cable.ends[0].1);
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
/// ahead: in the colour of trouble where it wouldn't reach.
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
    let Some(here) = voxels.get(from).and_then(|state| spans(&content, state)) else {
        return;
    };
    let eyes = eyes.transform();
    let target = crosshair_target(&eyes, &content, &voxels)
        .and_then(|hit| Some((hit.block, spans(&content, voxels.get(hit.block)?)?)))
        .filter(|(pos, _)| *pos != from);
    let start = from.as_dvec3() + here.at.as_dvec3();
    let end = match target {
        Some((pos, there)) => pos.as_dvec3() + there.at.as_dvec3(),
        None => eyes.translation + eyes.forward().as_dvec3() * AHEAD,
    };
    let color = match start.distance(end) <= here.reach.into() {
        true => theme.energy,
        false => theme.missing,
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
}
