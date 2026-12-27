//! A passenger's last look at the pad. Mesh the ship alone, using the
//! blocks and light the client already has, and lift that copy locally.
//! No simulation, ray to the sky or height limit.
use super::*;
use crate::{
    fly_camera::{FlyCamera, place_the_camera},
    hand::Hand,
    hotbar_ui::HotbarRoot,
    net::{ChunkReceived, ChunksOfVisit, FromServer, ToServer},
    pause::{AllowsPause, NotePaused, Paused},
    readouts::HudCorner,
    session::GameState,
    ship_outline::ShipOutline,
    ui::{TextField, UiScreen, UiTheme, button, screen::StaysOnEscape, text_field},
};
use bevy::{platform::collections::HashMap, transform::TransformSystems};
use defaria_core::{
    content::BlockState,
    net::{ClientMessage, ServerMessage},
    ship::find,
    world::{VoxelBlock, Voxels},
};

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (lift.before(RemeshChunks), rise.after(NotePaused), validate).chain(),
    )
    .add_systems(
        PostUpdate,
        (hide_hud, watch)
            .after(place_the_camera)
            .before(TransformSystems::Propagate),
    );
}

#[derive(Component, Reflect)]
#[reflect(Component)]
struct Lift {
    removed: Vec<IVec3>,
    center: Vec3,
    offset: Vec3,
    rise: f32,
    eye_limit: f32,
    elapsed: f32,
    seconds: f32,
    visit: u32,
    announced: Option<u32>,
    holding: bool,
    caption: Entity,
}

fn lift(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    mut received: MessageReader<ChunkReceived>,
    flights: Query<&Lift>,
    mut outline: ResMut<ShipOutline>,
    screens: Query<
        Entity,
        (
            With<UiScreen>,
            Without<StaysOnEscape>,
            Without<crate::pause::PauseMenu>,
        ),
    >,
    mut voxels: Voxels,
    content: Res<Content>,
    map: Res<ChunkMap>,
    lights: Query<&ChunkLight>,
    faces: Res<ModelFaces>,
    mut meshes: ResMut<Assets<Mesh>>,
    material: Res<BlockMaterial>,
    theme: Res<UiTheme>,
    chunks: Res<ChunksOfVisit>,
) {
    // A final edit to an old chunk can arrive after the launch on
    // the other stream. Keep the hull out of that visit alone.
    if let Ok(flight) = flights.single()
        && chunks.0 == Some(flight.visit.wrapping_sub(1))
        && !received.is_empty()
    {
        let changed: bevy::platform::collections::HashSet<_> =
            received.read().map(|c| c.0).collect();
        for &pos in &flight.removed {
            if changed.contains(&ChunkCoord::split(pos).0.0) {
                voxels.set(pos, BlockState::AIR);
            }
        }
    } else {
        received.clear();
    }
    for FromServer(message) in messages.read() {
        let ServerMessage::LiftOff {
            control,
            to,
            seconds,
            visit,
        } = message
        else {
            continue;
        };
        outline.hide();
        // A passenger may have a pack or chat open when the pilot launches.
        for screen in &screens {
            commands.entity(screen).try_despawn();
        }
        // The bulk stream may already be on the new planet. Never
        // lift a copy out of the wrong terrain in that case, or on rejoin.
        let control = control.filter(|_| chunks.0 == Some(visit.wrapping_sub(1)));
        let layout = control.map_or_else(Default::default, |pos| {
            find(&content, pos, |p| voxels.get(p))
        });
        let at = layout.blocks.first().copied().unwrap_or_default();
        let mut pieces = HashMap::<ChunkCoord, Chunk>::new();
        let (mut min, mut max) = (at, at);
        for &pos in &layout.blocks {
            let (coord, local) = ChunkCoord::split(pos);
            let piece = pieces.entry(coord).or_default();
            min = min.min(pos);
            max = max.max(pos);
            match voxels.block(pos) {
                Some(VoxelBlock::One(state)) => piece.set_at(local, state),
                Some(VoxelBlock::Halves(halves)) => {
                    piece.set_halves_at(local, voxels.get(pos).unwrap(), halves)
                }
                None => continue,
            }
            voxels.set(pos, BlockState::AIR);
        }
        let name = content
            .planets
            .iter()
            .find(|p| p.id == *to)
            .map_or(to.as_str(), |p| &p.name);
        let title = if control.is_some() {
            "Lift-off"
        } else {
            "In transit"
        };
        let caption = commands
            .spawn((
                UiScreen,
                StaysOnEscape,
                AllowsPause,
                DespawnOnExit(GameState::Playing),
                Node {
                    position_type: PositionType::Absolute,
                    top: percent(9),
                    width: percent(100),
                    align_items: AlignItems::Center,
                    flex_direction: FlexDirection::Column,
                    row_gap: px(12),
                    ..default()
                },
                children![(
                    Text::new(format!("{title}   ·   {name}")),
                    theme.title_font(),
                    TextColor(theme.text),
                    BackgroundColor(theme.panel),
                    Node {
                        padding: UiRect::axes(px(20), px(10)),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    }
                )],
            ))
            .id();
        let center = (min + max + 1).as_vec3() / 2.;
        let extent = if pieces.is_empty() {
            0
        } else {
            (max - min + 1).max_element()
        };
        let (rise, eye_limit, offset) = frame(&layout.blocks, min, max, extent, |p| {
            voxels.get(p).is_some_and(|s| !s.is_air())
        });
        let flight = commands
            .spawn((
                Lift {
                    removed: layout.blocks,
                    center,
                    offset,
                    rise,
                    eye_limit,
                    elapsed: 0.,
                    seconds: seconds.max(0.01),
                    visit: *visit,
                    announced: None,
                    holding: false,
                    caption,
                },
                Transform::default(),
                Visibility::default(),
                DespawnOnExit(GameState::Playing),
            ))
            .id();
        for coord in pieces.keys() {
            let around = |step| {
                let coord = ChunkCoord(coord.0 + step);
                Some((pieces.get(&coord)?, lights.get(map.get(coord)?).ok()?))
            };
            let built = Neighborhood::gather(around).build(&content, &faces.index);
            let entity = commands
                .spawn((
                    Transform::from_translation(coord.origin().as_vec3()),
                    Visibility::default(),
                    ChildOf(flight),
                ))
                .id();
            show_meshes(&mut commands, entity, built, None, &mut meshes, &material);
        }
    }
}

// Only shorten the camera shot. A roof never stops travel. Inspect
// just the short stretch of the shot already loaded on this client.
fn frame(
    blocks: &[IVec3],
    min: IVec3,
    max: IVec3,
    extent: i32,
    solid: impl Fn(IVec3) -> bool,
) -> (f32, f32, Vec3) {
    let steps = 2 * extent;
    // The hull is already omitted from the local view. Probe only
    // exposed tops, including a wing lower than the top of the cabin.
    let occupied: bevy::platform::collections::HashSet<_> = blocks.iter().copied().collect();
    let mut room = None;
    for &block in blocks {
        for dy in 0..room.unwrap_or(steps) {
            let above = block + IVec3::Y * (dy + 1);
            if occupied.contains(&above) {
                break;
            }
            if solid(above) {
                room = Some(dy);
                break;
            }
        }
    }
    let rise = room.map_or(steps as f32, |n| (n as f32 - 0.1).max(0.));
    let center = (min + max + 1).as_vec3() / 2.;
    // Try the other corners when a nearby wall hides the ship.
    // Probe the start, middle and end of the shot at half-block steps.
    let mut best = (rise, 0., Vec3::ZERO);
    let mut most = 0;
    for (x, z) in [
        (1.1, 1.45),
        (-1.1, 1.45),
        (1.1, -1.45),
        (-1.1, -1.45),
        (0., 1.8),
        (0., -1.8),
        (1.8, 0.),
        (-1.8, 0.),
    ] {
        let offset = Vec3::new(x, 0.65, z) * extent as f32;
        let eye = center + offset;
        let top = (eye.y + rise * FOLLOW + 0.3).ceil() as i32;
        let limit = (center.y.floor() as i32..=top)
            .find(|&y| solid(IVec3::new(eye.x.floor() as i32, y, eye.z.floor() as i32)))
            .map_or(f32::MAX, |y| y as f32 - 0.3);
        let samples = extent * 4;
        let clear = [0., 0.5, 1.]
            .into_iter()
            .map(|t| {
                let up = Vec3::Y * t * rise;
                let mut end = eye + up * FOLLOW;
                end.y = end.y.min(limit);
                (1..=samples)
                    .take_while(|&i| {
                        !solid(
                            (center + up)
                                .lerp(end, i as f32 / samples as f32)
                                .floor()
                                .as_ivec3(),
                        )
                    })
                    .count()
            })
            .min()
            .unwrap();
        if clear > most {
            // In an enclosed bay stay on this side of the nearest wall.
            let distance = clear as f32 / samples as f32;
            best = (rise, limit, offset * distance);
            most = clear;
        }
        if clear == samples as usize {
            break;
        }
    }
    best
}

const FOLLOW: f32 = 0.55;

#[test]
fn an_overhang_only_shortens_the_shot() {
    let min = IVec3::new(62, 70, 88);
    let max = IVec3::new(66, 75, 93);
    assert_eq!(frame(&[min, max], min, max, 6, |_| false).0, 12.);
    let (rise, limit, _) = frame(&[min, max], min, max, 6, |p| p.y == 78);
    assert!(rise > 1. && rise < 2.);
    assert!(limit < 78.);
    let (_, _, offset) = frame(&[min, max], min, max, 6, |p| p.x == 68);
    assert!(offset.x < 0.);
    let (_, _, offset) = frame(&[min, max], min, max, 6, |p| p.x == 60 || p.x == 68);
    assert_eq!(offset.x, 0.);
    assert!(offset.z.abs() > 10.);
    let wing = IVec3::new(66, 72, 92);
    let (rise, _, _) = frame(&[min, max, wing], min, max, 6, |p| p == wing + 2 * IVec3::Y);
    assert!(rise > 0. && rise < 1.);
}

fn rise(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    chunks: Res<ChunksOfVisit>,
    time: Res<Time>,
    paused: Res<Paused>,
    mut captions: Query<&mut Visibility, With<AllowsPause>>,
    mut statuses: Query<&mut Text, With<Status>>,

    theme: Res<UiTheme>,
    mut flights: Query<(Entity, &mut Lift, &mut Transform)>,
) {
    for (entity, mut lift, mut pose) in &mut flights {
        for FromServer(message) in messages.read() {
            match message {
                ServerMessage::Planet { visit, .. } => lift.announced = Some(*visit),
                ServerMessage::LandingBlocked {
                    visit,
                    suggested,
                    aim,
                } if *visit == lift.visit => {
                    let status = format!(
                        "Landing blocked near {} {} {}. Waiting for room or a new site.",
                        aim.x, aim.y, aim.z
                    );
                    if lift.holding {
                        for mut text in &mut statuses {
                            text.0 = status.clone();
                        }
                        continue;
                    }
                    lift.holding = true;
                    commands.entity(lift.caption).with_children(|panel| {
                        panel.spawn((
                            Status,
                            Text::new(status),
                            theme.text_font(),
                            TextColor(theme.text),
                            BackgroundColor(theme.panel),
                        ));
                        panel.spawn((
                            Alternative(*suggested),
                            text_field(&theme, 300., "X Y Z or leave blank for default", 32),
                        ));
                        panel
                            .spawn((Retry, button(&theme, "Try this site")))
                            .observe(retry);
                    });
                }
                _ => {}
            }
        }
        if lift.arrived(chunks.0) {
            commands.entity(lift.caption).despawn();
            commands.entity(entity).despawn();
            continue;
        }
        if let Ok(mut caption) = captions.get_mut(lift.caption) {
            caption.set_if_neq(if paused.0 {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            });
        }
        if paused.0 {
            continue;
        }
        lift.elapsed += time.delta_secs();
        let t = (lift.elapsed / lift.seconds).min(1.);
        pose.translation.y = lift.rise * t * t;
    }
}

// The view is outside the ship. The hotbar and readouts set their own
// visibility every Update. The hand needs restoring after the shot.
fn hide_hud(
    flights: Query<(), With<Lift>>,
    mut hud: Query<
        (&mut Visibility, Has<Hand>),
        Or<(With<Hand>, With<HotbarRoot>, With<HudCorner>)>,
    >,
    mut active: Local<bool>,
) {
    let now = !flights.is_empty();
    if now || *active {
        for (mut visibility, hand) in &mut hud {
            if now {
                visibility.set_if_neq(Visibility::Hidden);
            } else if hand {
                visibility.set_if_neq(Visibility::Inherited);
            }
        }
    }
    *active = now;
}
fn watch(
    flights: Query<(&Lift, &Transform), Without<FlyCamera>>,
    players: Query<&Transform, (With<LocalPlayer>, Without<FlyCamera>)>,
    mut cameras: Query<&mut Transform, With<FlyCamera>>,
) {
    let (Ok((lift, pose)), Ok(player)) = (flights.single(), players.single()) else {
        return;
    };
    if lift.offset == Vec3::ZERO {
        return;
    }
    let center = lift.center + pose.translation;
    let mut eye = lift.center + lift.offset + pose.translation * FOLLOW;
    eye.y = eye.y.min(lift.eye_limit);
    let view = Transform::from_translation(eye).looking_at(center, Vec3::Y);
    for mut camera in &mut cameras {
        *camera = GlobalTransform::from(view).reparented_to(&GlobalTransform::from(*player));
    }
}

impl Lift {
    fn arrived(&self, chunks: Option<u32>) -> bool {
        self.announced.is_some_and(|visit| {
            Some(visit) == chunks && visit.wrapping_sub(self.visit) < (1 << 31)
        })
    }
}

#[derive(Component)]
struct Alternative(IVec3);

#[derive(Component)]
struct Retry;
#[derive(Component)]
struct Status;

fn validate(
    mut commands: Commands,
    fields: Query<(&Alternative, &TextField), Changed<TextField>>,
    buttons: Query<Entity, With<Retry>>,
) {
    if let (Ok((default, field)), Ok(button)) = (fields.single(), buttons.single()) {
        if crate::ship_screen::launch::point(&field.value, default.0).is_some() {
            commands
                .entity(button)
                .remove::<bevy::ui::InteractionDisabled>();
        } else {
            commands
                .entity(button)
                .insert(bevy::ui::InteractionDisabled);
        }
    }
}

fn retry(
    _: On<bevy::ui_widgets::Activate>,
    fields: Query<(&Alternative, &TextField)>,
    mut messages: MessageWriter<ToServer>,
) {
    if let Ok((default, field)) = fields.single()
        && let Some(aim) = crate::ship_screen::launch::point(&field.value, default.0)
    {
        messages.write(ToServer(ClientMessage::LandNear(aim)));
    }
}

#[test]
fn the_next_visit_needs_both_streams_even_on_rejoin() {
    for visit in [0u32, 1, u32::MAX] {
        let mut lift = Lift {
            visit,
            announced: None,
            removed: vec![],
            caption: Entity::PLACEHOLDER,
            elapsed: 0.,
            seconds: 1.,
            offset: Vec3::ZERO,
            rise: 0.,
            eye_limit: 0.,
            center: Vec3::ZERO,
            holding: false,
        };
        let old = Some(visit.wrapping_sub(1));
        assert!(!lift.arrived(Some(visit)));
        lift.announced = old;
        assert!(!lift.arrived(old));
        assert!(!lift.arrived(Some(visit)));
        lift.announced = Some(visit);
        assert!(!lift.arrived(old));
        assert!(!lift.arrived(None));
        assert!(lift.arrived(Some(visit)));
    }
}
