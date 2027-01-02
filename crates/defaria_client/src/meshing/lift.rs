//! A passenger's last look at the pad. Mesh the ship alone, using the
//! blocks and light the client already has, and lift that copy locally.
//! No simulation, ray to the sky or height limit.
use super::{draw_order::MovingCube, *};
use crate::{
    cables::{Strung, hear_of_cables},
    fly_camera::{FlyCamera, place_the_camera},
    hand::Hand,
    hotbar_ui::HotbarRoot,
    net::{ChunkReceived, FromServer, PlanetVisit, ToServer},
    pause::{AllowsPause, NotePaused, Paused},
    readouts::HudCorner,
    session::GameState,
    ship_outline::ShipOutline,
    ui::{TextField, UiScreen, UiTheme, button, screen::StaysOnEscape, text_field},
};
use bevy::{
    platform::collections::{HashMap, HashSet},
    transform::TransformSystems,
};
use defaria_core::{
    content::BlockState,
    net::{ClientMessage, ServerMessage},
    player::face_the_look,
    ship::find,
    world::{VoxelBlock, Voxels},
};

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            lift.before(RemeshChunks),
            let_go.after(hear_of_cables),
            rise.after(NotePaused),
            validate,
        )
            .chain(),
    )
    .add_systems(Last, finish_arrival)
    .add_systems(
        PostUpdate,
        (hide_hud, watch, move_cubes)
            .after(place_the_camera)
            // The shot is set against the player's body, which this turns.
            .after(face_the_look)
            .before(TransformSystems::Propagate),
    );
}

#[derive(Component, Reflect)]
#[reflect(Component)]
struct Lift {
    removed: Vec<IVec3>,
    // Meshes and camera probes are relative to this corner.
    corner: IVec3,
    center: Vec3,
    offset: Vec3,
    rise: f32,
    eye_limit: f32,
    elapsed: f32,
    seconds: f32,
    visit: u32,
    holding: bool,
    arriving: bool,
    caption: Entity,
}

/// The cables of a ship that lifts off aren't drawn with it: those to poles
/// it leaves are gone, and it has its own again once it lands.
fn let_go(leaving: Query<&Lift, Added<Lift>>, strung: Option<ResMut<Strung>>) {
    let Some(mut strung) = strung else { return };
    for ship in &leaving {
        let removed: HashSet<IVec3> = ship.removed.iter().copied().collect();
        let aboard = |&(end, _): &(IVec3, BlockState)| removed.contains(&end);
        if (strung.cables.iter()).any(|cable| cable.ends.iter().any(aboard)) {
            (strung.cables).retain(|cable| !cable.ends.iter().any(aboard));
        }
    }
}

fn lift(
    tints: Option<Res<crate::lighting::placed::Tints>>,
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    mut received: MessageReader<ChunkReceived>,
    flights: Query<(Entity, &Lift)>,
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
    visits: Res<PlanetVisit>,
) {
    // A final edit to an old chunk can arrive after the launch on
    // the other stream. Keep the hull out of that visit alone.
    if let Ok((_, flight)) = flights.single()
        && visits.chunks == Some(flight.visit.wrapping_sub(1))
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
    // A passenger can leave again before their first view settles.
    // Take only the latest departure on the ordered control stream.
    let Some(FromServer(ServerMessage::LiftOff {
        control,
        to,
        seconds,
        visit,
    })) = messages
        .read()
        .filter(|m| matches!(m.0, ServerMessage::LiftOff { .. }))
        .last()
    else {
        return;
    };
    for (entity, flight) in &flights {
        commands.entity(flight.caption).despawn();
        commands.entity(entity).despawn();
    }
    outline.hide();
    // A passenger may have a pack or chat open when the pilot launches.
    for screen in &screens {
        commands.entity(screen).try_despawn();
    }
    // The bulk stream may already be on the new planet. Never
    // lift a copy out of the wrong terrain in that case, or on rejoin.
    let control = control.filter(|_| visits.chunks == Some(visit.wrapping_sub(1)));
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
            children![caption_text(&theme, format!("{title}   ·   {name}"))],
        ))
        .id();
    let center = (max - min + 1).as_vec3() / 2.;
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
                corner: min,
                center,
                offset,
                rise,
                eye_limit,
                elapsed: 0.,
                seconds: seconds.max(0.01),
                visit: *visit,
                holding: false,
                arriving: false,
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
        let built = Neighborhood::gather_tinted(around, |step| {
            tints.as_ref()?.get(ChunkCoord(coord.0 + step))
        })
        .build(&content, &faces.index);
        let entity = commands
            .spawn((
                Transform::from_translation((coord.origin() - min).as_vec3()),
                Visibility::default(),
                ChildOf(flight),
            ))
            .id();
        show_meshes(
            &mut commands,
            (entity, None),
            built,
            None,
            &mut meshes,
            &material,
        );
    }
}

fn caption_text(theme: &UiTheme, title: String) -> impl Bundle {
    (
        Text::new(title),
        theme.title_font(),
        TextColor(theme.text),
        BackgroundColor(theme.panel),
        Node {
            padding: UiRect::axes(px(20), px(10)),
            border_radius: BorderRadius::MAX,
            ..default()
        },
    )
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
    let center = (max - min + 1).as_vec3() / 2.;
    let blocked = |local| solid(min + local);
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
            .find(|&y| blocked(IVec3::new(eye.x.floor() as i32, y, eye.z.floor() as i32)))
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
                        !blocked(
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
    assert!(limit < 8.);
    let (_, _, offset) = frame(&[min, max], min, max, 6, |p| p.x == 68);
    assert!(offset.x < 0.);
    let far = IVec3::new(9_000_000, -9_000_000, 9_000_000);
    assert_eq!(
        frame(&[min + far, max + far], min + far, max + far, 6, |p| (p
            - far)
            .x
            == 68)
        .2,
        offset
    );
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
    visits: Res<PlanetVisit>,
    origin: crate::origin::Origin,
    time: Res<Time>,
    paused: Res<Paused>,
    mut captions: Query<&mut Visibility, With<AllowsPause>>,
    mut statuses: Query<&mut Text, With<Status>>,
    theme: Res<UiTheme>,
    mut flights: Query<(Entity, &mut Lift, &mut Transform)>,
) {
    for (entity, mut lift, mut pose) in &mut flights {
        for FromServer(message) in messages.read() {
            if let ServerMessage::LandingBlocked {
                visit,
                suggested,
                aim,
            } = message
                && *visit == lift.visit
                && !lift.arriving
            {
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
        }
        // The destination can take longer to load than the flight.
        // Never draw the departing hull or aim at its old coordinates
        // against the next planet's terrain, even when chunks lead.
        if !lift.arriving && lift.reached(visits.chunks) {
            lift.arriving = true;
            lift.offset = Vec3::ZERO;
            commands.entity(entity).despawn_children();
            commands
                .entity(lift.caption)
                .despawn_children()
                .with_child(caption_text(&theme, "Arriving…".into()));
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
        pose.translation = (lift.corner - origin.offset()).as_vec3() + Vec3::Y * lift.rise * t * t;
    }
}

// The pieces' glass is put in order by where the pieces are now, not by
// the chunks they're copies of.
fn move_cubes(
    mut commands: Commands,
    flights: Query<(&Lift, &Transform, &Children)>,
    pieces: Query<(&Transform, &ChunkParts)>,
) {
    for (lift, pose, children) in &flights {
        for (piece, parts) in pieces.iter_many(children).flatten() {
            let corner = pose.translation + piece.translation;
            commands.entity(parts.translucent).insert(MovingCube {
                middle: corner + CHUNK_SIZE as f32 / 2.,
                whole: pose.translation + lift.center,
            });
        }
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
    origin: crate::origin::Origin,
    flights: Query<(&Lift, &Transform, Option<&Children>), Without<FlyCamera>>,
    pieces: Query<(&Transform, &ChunkParts), Without<FlyCamera>>,
    mut glass: Query<(&TranslucentFaces, &Mesh3d, &mut SortedFrom)>,
    mut meshes: ResMut<Assets<Mesh>>,
    players: Query<&Transform, (With<LocalPlayer>, Without<FlyCamera>)>,
    mut cameras: Query<&mut Transform, With<FlyCamera>>,
) {
    let (Ok((lift, pose, children)), Ok(player)) = (flights.single(), players.single()) else {
        return;
    };
    if lift.offset == Vec3::ZERO {
        return;
    }
    let center = lift.center + pose.translation;
    let base = (lift.corner - origin.offset()).as_vec3();
    let mut eye = lift.center + lift.offset + (pose.translation - base) * FOLLOW;
    eye.y = eye.y.min(lift.eye_limit);
    eye += base;
    // These pieces aren't stationary chunks. Sort glass from the shot
    // camera relative to the rising piece, not from the pilot's eyes.
    for &child in children.into_iter().flatten() {
        if let Ok((piece, parts)) = pieces.get(child)
            && let Ok((faces, mesh, mut sorted)) = glass.get_mut(parts.translucent)
            && faces.needs_sorting()
        {
            let local = eye - pose.translation - piece.translation;
            let at = local.floor().as_ivec3();
            if sorted.0 != Some(at)
                && let Some(mut mesh) = meshes.get_mut(&mesh.0)
            {
                mesh.insert_indices(faces.indices_from(local));
                sorted.0 = Some(at);
            }
        }
    }
    let view = Transform::from_translation(eye).looking_at(center, Vec3::Y);
    for mut camera in &mut cameras {
        *camera = GlobalTransform::from(view).reparented_to(&GlobalTransform::from(*player));
    }
}

impl Lift {
    // Another transfer can supersede the flight during loading.
    fn reached(&self, visit: Option<u32>) -> bool {
        visit.is_some_and(|v| v.wrapping_sub(self.visit) < (1 << 31))
    }
}

// Meshing can still unsettle the view in PostUpdate. Keep the screen
// (and input lock) until the destination is ready around the passenger.
fn finish_arrival(
    mut commands: Commands,
    visits: Res<PlanetVisit>,
    status: Res<StreamingStatus>,
    flights: Query<(Entity, &Lift)>,
) {
    if visits.changing() || !status.settled {
        return;
    }
    for (entity, lift) in &flights {
        if lift.reached(visits.planet) {
            commands.entity(lift.caption).despawn();
            commands.entity(entity).despawn();
        }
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
fn a_ships_glass_is_ordered_by_where_the_ship_is() {
    let mut app = App::new();
    app.add_systems(Update, move_cubes);
    let glass = app.world_mut().spawn_empty().id();
    let parts = ChunkParts {
        cutout: Entity::PLACEHOLDER,
        translucent: glass,
    };
    let lift = Lift {
        removed: vec![],
        corner: IVec3::ZERO,
        center: Vec3::splat(3.),
        offset: Vec3::ZERO,
        rise: 0.,
        eye_limit: 0.,
        elapsed: 0.,
        seconds: 1.,
        visit: 0,
        holding: false,
        arriving: false,
        caption: Entity::PLACEHOLDER,
    };
    // The ship's corner is 5 blocks along in this piece's chunk.
    let piece = (Transform::from_xyz(-5., 0., 0.), parts);
    let flight = app
        .world_mut()
        .spawn((lift, Transform::default(), children![piece]))
        .id();
    for up in [0., 2.5] {
        app.world_mut()
            .get_mut::<Transform>(flight)
            .unwrap()
            .translation = Vec3::new(20., 70. + up, 0.);
        app.update();
        assert_eq!(
            app.world().get::<MovingCube>(glass),
            Some(&MovingCube {
                middle: Vec3::new(23., 78. + up, 8.),
                whole: Vec3::new(23., 73. + up, 3.),
            })
        );
    }
}

#[test]
fn the_next_visit_needs_both_streams_even_on_rejoin() {
    let (mut app, mut server) = crate::net::tests::client();
    app.init_resource::<Paused>()
        .init_resource::<UiTheme>()
        .add_systems(Update, rise)
        .add_systems(Last, finish_arrival);

    let planet = |visit| ServerMessage::Planet {
        id: "example:port".into(),
        visit,
    };
    let chunks = |visit| ServerMessage::ChunksOf { visit };
    let ready = || ServerMessage::Settled(Some(IVec3::ZERO));
    // A reconnect starts at visit zero. Repeat the same planet and
    // coordinates, so neither identifies the destination by itself.
    for visit in 0..4 {
        let caption = app.world_mut().spawn(Visibility::default()).id();
        let flight = app
            .world_mut()
            .spawn((
                Transform::default(),
                Lift {
                    visit,
                    removed: vec![],
                    caption,
                    elapsed: 0.,
                    seconds: 1.,
                    offset: Vec3::X,
                    rise: 0.,
                    eye_limit: 0.,
                    corner: IVec3::ZERO,
                    center: Vec3::ZERO,
                    holding: false,
                    arriving: false,
                },
            ))
            .id();
        let copy = app.world_mut().spawn(ChildOf(flight)).id();
        app.update();
        assert!(app.world().get_entity(copy).is_ok());
        match visit {
            0 => {
                server.send(chunks(visit));
                server.send(ready());
                app.update();
                assert!(app.world().get_entity(copy).is_err());
                assert_eq!(app.world().get::<Lift>(flight).unwrap().offset, Vec3::ZERO);
                server.send(planet(visit));
            }
            1 => {
                server.send(planet(visit));
                app.update();
                assert!(app.world().get_entity(copy).is_ok());
                server.send(chunks(visit));
                app.update();
                assert!(app.world().get_entity(copy).is_err());
                server.send(ready());
            }
            2 => {
                server.send(planet(visit));
                server.send(chunks(visit));
                server.send(ready());
            }
            _ => {
                server.send(planet(visit));
                server.send(chunks(visit));
                app.update();
                server.send(planet(visit + 1));
                server.send(chunks(visit + 1));
                server.send(ready());
            }
        }
        assert!(app.world().get_entity(caption).is_ok());
        app.update();
        assert!(app.world().get_entity(caption).is_err());
        assert!(app.world().get_entity(flight).is_err());
    }
}
