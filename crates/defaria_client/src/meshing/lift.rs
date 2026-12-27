//! A passenger's last look at the pad. Mesh the ship alone, using the
//! blocks and light the client already has, and lift that copy locally.
//! No simulation, ray to the sky or height limit.
use super::*;
use crate::{
    fly_camera::{FlyCamera, place_the_camera},
    hand::Hand,
    hotbar_ui::HotbarRoot,
    net::{ChunksOfVisit, FromServer, ToServer},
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
    center: Vec3,
    extent: f32,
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
    mut outline: ResMut<ShipOutline>,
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
        // The bulk stream may already be on the new planet. Never
        // lift a copy out of the wrong terrain in that case, or on rejoin.
        let control = control.filter(|_| chunks.0 == Some(visit.wrapping_sub(1)));
        let layout = control.map_or_else(Default::default, |pos| {
            find(&content, pos, |p| voxels.get(p))
        });
        let at = control.unwrap_or_default();
        let mut pieces = HashMap::<ChunkCoord, Chunk>::new();
        let (mut min, mut max) = (at, at);
        for pos in layout.blocks {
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
        let flight = commands
            .spawn((
                Lift {
                    center: (min + max + 1).as_vec3() / 2.,
                    extent: if pieces.is_empty() {
                        0.
                    } else {
                        (max - min + 1).max_element() as f32
                    },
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
        pose.translation.y = lift.extent * 2. * t * t;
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
    if lift.extent == 0. {
        return;
    }
    let center = lift.center + pose.translation;
    let eye = lift.center + Vec3::new(1.1, 0.65, 1.45) * lift.extent + pose.translation * 0.55;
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
            caption: Entity::PLACEHOLDER,
            elapsed: 0.,
            seconds: 1.,
            extent: 0.,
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
