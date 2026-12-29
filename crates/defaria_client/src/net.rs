//! The client's side of its connection to a server (see
//! `defaria_core::net`).
//!
//! The server sends the chunks around the player, and the client keeps
//! copies of them to draw, collide with and aim at; it marks the ones whose
//! neighbours haven't arrived [`AwaitingNeighbours`], so they aren't drawn
//! yet. It also sends the player's own state (inventory, game mode,
//! mining), which the client puts on the local player, and, as it joins,
//! where the player looked when they were saved.
//!
//! The client sends what the local player does (its movement is
//! `prediction`'s): a use (right click), holding the break button, and its
//! hotbar. Features send anything else (moving items, the game mode) as
//! [`ToServer`] messages, and read what they need of the server's as
//! [`FromServer`] ones.

use bevy::{platform::collections::HashSet, prelude::*};

use crate::session::GameState;
use defaria_core::{
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    mending::MendClock,
    mining::Mining,
    net::{ClientLink, ClientMessage, PlayerState, ServerMessage},
    player::{EYE_HEIGHT, LocalPlayer, Look},
    streaming::{StreamingSettings, StreamingStatus},
    use_action::{HoldingUse, UseAction},
    world::{AwaitingNeighbours, Chunk, ChunkCoord, ChunkMap, spawn_chunk},
};

/// On a chunk the server says is under the land, loaded only in the box
/// around the player: out of sight from above the land (see `fog`).
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct UnderTheLand;

pub struct ClientNetPlugin;

impl Plugin for ClientNetPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<StreamingStatus>()
            .init_resource::<StreamingSettings>()
            .init_resource::<Joined>()
            .init_resource::<ServerSettled>()
            .init_resource::<PlanetVisit>()
            .add_message::<ToServer>()
            .add_message::<FromServer>()
            .add_message::<ChunkReceived>()
            .add_observer(give_the_player_mining)
            .add_systems(OnExit(GameState::Playing), forget_the_server)
            .add_systems(
                PreUpdate,
                (receive, update_awaiting, leave_when_the_server_goes)
                    .chain()
                    .in_set(ReceiveSystems)
                    // Joining from the menu, the connection is in place a
                    // frame before the world (and the local player) is:
                    // what the server sends waits for it.
                    .run_if(not(in_state(GameState::Menu))),
            )
            .add_systems(
                PostUpdate,
                (send_intents, send_messages).chain().in_set(SendSystems),
            );
    }
}

/// Where what the server sent is applied, in `PreUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReceiveSystems;

/// Where what the client does is sent, in `PostUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SendSystems;

/// The connection to the server.
#[derive(Resource)]
pub struct ServerConnection(pub ClientLink);

/// A message for the server, sent at the end of the frame.
#[derive(Message, Debug, Clone)]
pub struct ToServer(pub ClientMessage);

/// A chunk arrived or changed from the server this frame (once its
/// `Chunk` is in place).
#[derive(Message, Debug, Clone, Copy)]
pub struct ChunkReceived(pub IVec3);

/// A message from the server that features act on (screens): everything
/// but chunks and the player's state, which this module applies.
#[derive(Message, Debug, Clone)]
pub struct FromServer(pub ServerMessage);

/// Control and chunks can arrive in either order. The terrain is ready
/// to open up only when both streams are on the same visit.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PlanetVisit {
    pub planet: Option<u32>,
    pub chunks: Option<u32>,
}

impl PlanetVisit {
    pub fn changing(&self) -> bool {
        self.planet != self.chunks
    }
}

/// The hotbar and slot in hand the client and server last agreed on, once
/// the player's first state has arrived. Both change them: the client as
/// the player picks, and the server on collection, mining or a command. The
/// client counts and sends its own changes, and takes the server's once
/// it's heard of them all ([`PlayerState::hand`]), so a state crossing the
/// client's change on its way doesn't undo it, and the two always end up
/// the same.
#[derive(Resource, Debug, Default)]
pub struct Joined {
    hand: Option<(Hotbar, ActiveSlot)>,
    /// How many changes the client has sent.
    changes: u32,
}

impl Joined {
    /// Whether the player's first state has arrived from the server: the
    /// client has joined the world.
    pub fn has_joined(&self) -> bool {
        self.hand.is_some()
    }
}

/// Around which chunk the server last said everything is loaded and
/// sent, if it has. The client's [`StreamingStatus`] starts from it each
/// frame, settled only while that's the chunk the local player's eyes are
/// in (drawing then unsettles it while chunks wait to be meshed).
#[derive(Resource, Debug, Default)]
struct ServerSettled(Option<IVec3>);

/// The chunk a player's eyes are in, worked out as the server's chunk
/// loader (a child of the player at eye height) works out its own.
fn eye_chunk(body: &defaria_core::physics::Body) -> IVec3 {
    let eyes = body.position + bevy::math::DVec3::Y * EYE_HEIGHT;
    ChunkCoord::split(eyes.floor().as_ivec3()).0.0
}

/// A world left: the next one's server starts afresh.
fn forget_the_server(
    mut joined: ResMut<Joined>,
    mut settled: ResMut<ServerSettled>,
    mut visit: ResMut<PlanetVisit>,
    mut messages: ResMut<Messages<FromServer>>,
) {
    *joined = Joined::default();
    *settled = ServerSettled::default();
    *visit = PlanetVisit::default();
    // What it sent and hasn't been read yet is its world's, not the next's
    // (playing again at once, as a mods reload does).
    messages.clear();
}

/// A server that went (it stopped, or the network failed) leaves the
/// world for the menu.
fn leave_when_the_server_goes(
    connection: Option<Res<ServerConnection>>,
    state: Option<Res<State<GameState>>>,
    next: Option<ResMut<NextState<GameState>>>,
) {
    let (Some(connection), Some(state), Some(mut next)) = (connection, state, next) else {
        return;
    };
    if connection.0.is_closed() && *state.get() == GameState::Playing {
        warn!("the server went");
        next.set(GameState::Menu);
    }
}

/// The local player mines with the button it holds; the server says how
/// far along it is.
fn give_the_player_mining(add: On<Add<LocalPlayer>>, mut commands: Commands) {
    commands.entity(add.entity).insert_if_new(Mining::default());
}

/// Applies what the server sent: chunks arrive, change and go, and the
/// player's state; the rest goes on as [`FromServer`] messages.
fn receive(
    mut commands: Commands,
    connection: Option<ResMut<ServerConnection>>,
    mut map: ResMut<ChunkMap>,
    mut status: ResMut<StreamingStatus>,
    mut settled: ResMut<ServerSettled>,
    mut visit: ResMut<PlanetVisit>,
    mut joined: ResMut<Joined>,
    mut touched: Local<HashSet<IVec3>>,
    mut player: Query<
        (
            Entity,
            Option<&mut Hotbar>,
            Option<&mut ActiveSlot>,
            Option<&mut Mining>,
            &defaria_core::physics::Body,
        ),
        With<LocalPlayer>,
    >,
    mut looks: Query<&mut Look, With<LocalPlayer>>,
    mut forward: MessageWriter<FromServer>,
    mut received: MessageWriter<ChunkReceived>,
) {
    let Some(mut connection) = connection else {
        return;
    };
    for message in connection.0.receive() {
        match message {
            ServerMessage::Planet { visit: of, .. } => {
                visit.planet = Some(of);
                forward.write(FromServer(message));
            }
            ServerMessage::ChunksOf { visit: of } => {
                visit.chunks = Some(of);
                settled.0 = None;
                forward.write(FromServer(message));
            }
            ServerMessage::Chunk {
                coord,
                chunk,
                light,
                under_the_land,
            } => {
                if let Some(old) = map.remove(coord) {
                    commands.entity(old).despawn();
                }
                let entity = spawn_chunk(
                    &mut commands,
                    &mut map,
                    coord,
                    chunk,
                    (
                        light,
                        crate::origin::Anchor(coord.origin().as_dvec3()),
                        DespawnOnExit(GameState::Playing),
                    ),
                );
                if under_the_land {
                    commands.entity(entity).insert(UnderTheLand);
                }
                touched.insert(coord.0);
                received.write(ChunkReceived(coord.0));
            }
            ServerMessage::ChunkChanged {
                coord,
                chunk,
                light,
            } => {
                if let Some(entity) = map.get(coord) {
                    commands.entity(entity).insert(chunk);
                    if let Some(light) = light {
                        commands.entity(entity).insert(light);
                    }
                    received.write(ChunkReceived(coord.0));
                }
            }
            ServerMessage::LightChanged { coord, light } => {
                if let Some(entity) = map.get(coord) {
                    commands.entity(entity).insert(light);
                }
            }
            ServerMessage::UnderTheLand(coord) => {
                if let Some(entity) = map.get(coord) {
                    commands.entity(entity).insert(UnderTheLand);
                }
            }
            ServerMessage::Unload(coord) => {
                if let Some(entity) = map.remove(coord) {
                    commands.entity(entity).despawn();
                }
                touched.insert(coord.0);
            }
            ServerMessage::Settled(now) => settled.0 = now,
            ServerMessage::PlayerState(state) => {
                let Ok((entity, hotbar, active, mining, _)) = player.single_mut() else {
                    continue;
                };
                apply_state(
                    &mut commands,
                    entity,
                    state,
                    hotbar,
                    active,
                    mining,
                    &mut joined,
                );
            }
            ServerMessage::Look(turned) => {
                if let Ok(mut look) = looks.single_mut() {
                    *look = turned;
                }
            }
            ServerMessage::Damage { pos, damage } => {
                let (coord, local) = ChunkCoord::split(pos);
                if let Some(entity) = map.get(coord) {
                    // After whatever this frame's messages put there. It
                    // redraws nothing but the cracks.
                    commands
                        .entity(entity)
                        .queue(move |mut entity: EntityWorldMut| {
                            let clock = MendClock::new(entity.resource(), entity.resource());
                            if let Some(mut chunk) = entity.get_mut::<Chunk>() {
                                chunk
                                    .bypass_change_detection()
                                    .leave_damage_at(local, damage, &clock);
                            }
                        });
                }
            }
            other => {
                forward.write(FromServer(other));
            }
        }
    }
    status.loaded_chunks = map.len();
    status.settled = !visit.changing()
        && settled.0.is_some_and(|around| {
            player
                .single()
                .is_ok_and(|(.., body)| eye_chunk(body) == around)
        });
    commands.insert_resource(Touched(std::mem::take(&mut *touched)));
}

/// The chunks that arrived or went this frame.
#[derive(Resource, Debug, Default)]
struct Touched(HashSet<IVec3>);

/// Puts the server's state of the player on the local player: what it
/// carries, its game mode, and its hotbar and slot in hand, unless the
/// client has changed those since.
fn apply_state(
    commands: &mut Commands,
    entity: Entity,
    state: PlayerState,
    hotbar: Option<Mut<Hotbar>>,
    active: Option<Mut<ActiveSlot>>,
    mining: Option<Mut<Mining>>,
    joined: &mut Joined,
) {
    let PlayerState {
        inventory,
        hotbar: new_hotbar,
        active: new_active,
        hand,
        game_mode,
        worn,
    } = state;
    commands.entity(entity).insert((inventory, worn));
    // Only a change of it is one: menus list everything again for it.
    commands.queue(move |world: &mut World| {
        if world.get::<GameMode>(entity) != Some(&game_mode)
            && let Ok(mut player) = world.get_entity_mut(entity)
        {
            player.insert(game_mode);
        }
    });
    match (hotbar, active) {
        (Some(mut hotbar), Some(mut active)) => {
            // Its newest change is on its way, or about to be sent.
            let unsent = (joined.hand.as_ref())
                .is_some_and(|(known, slot)| (known, slot) != (&*hotbar, &*active));
            if hand != joined.changes || unsent {
                return;
            }
            // The server switched tools as it landed a hit: the hand
            // swings with it.
            if let Some(mut mining) = mining
                && mining.holding
                && joined.hand.is_some()
                && *active != new_active
            {
                mining.wait = 0.0;
            }
            hotbar.set_if_neq(new_hotbar.clone());
            active.set_if_neq(new_active);
        }
        _ => {
            commands
                .entity(entity)
                .insert((new_hotbar.clone(), new_active));
        }
    }
    joined.hand = Some((new_hotbar, new_active));
}

/// Marks the chunks around those that arrived or went as awaiting their
/// neighbours, or not, by whether all 26 around each are here.
fn update_awaiting(mut commands: Commands, map: Res<ChunkMap>, touched: Option<Res<Touched>>) {
    let Some(touched) = touched else {
        return;
    };
    let candidates: HashSet<IVec3> = touched
        .0
        .iter()
        .flat_map(|&coord| ChunkCoord(coord).neighbours().map(|c| c.0).chain([coord]))
        .collect();
    for coord in candidates {
        let Some(entity) = map.get(ChunkCoord(coord)) else {
            continue;
        };
        let complete = ChunkCoord(coord)
            .neighbours()
            .all(|neighbour| map.get(neighbour).is_some());
        if complete {
            commands.entity(entity).remove::<AwaitingNeighbours>();
        } else {
            commands.entity(entity).insert(AwaitingNeighbours);
        }
    }
    commands.remove_resource::<Touched>();
}

/// Sends what the local player does: a use (which the server's steps act
/// on, so the client's is claimed here), holding the break button, and
/// its hotbar when they change.
fn send_intents(
    mut connection: Option<ResMut<ServerConnection>>,
    mut joined: ResMut<Joined>,
    mut edits: Option<ResMut<crate::edit_prediction::PredictedEdits>>,
    prediction: Option<Res<crate::prediction::Prediction>>,
    mut player: Query<
        (
            &mut UseAction,
            &HoldingUse,
            Option<Ref<Mining>>,
            Option<(&Hotbar, &ActiveSlot)>,
        ),
        With<LocalPlayer>,
    >,
    mut last_holding: Local<bool>,
    mut last_holding_use: Local<bool>,
) {
    let (Some(connection), Ok((mut action, holding_use, mining, hand))) =
        (&mut connection, player.single_mut())
    else {
        return;
    };
    if let Some(using) = action.pending() {
        let edit = edits.as_mut().and_then(|edits| edits.this_use.take());
        let tick = prediction
            .as_ref()
            .map_or(0, |prediction| prediction.tick());
        connection.0.send(ClientMessage::Use { using, tick, edit });
        action.claim();
    }
    let holding = mining.is_some_and(|mining| mining.holding);
    if holding != *last_holding {
        *last_holding = holding;
        connection.0.send(ClientMessage::Mining(holding));
    }
    if holding_use.0 != *last_holding_use {
        *last_holding_use = holding_use.0;
        connection.0.send(ClientMessage::HoldingUse(holding_use.0));
    }
    // Once it's joined, changes the client made go to the server.
    if let (Some(known), Some((hotbar, active))) = (&joined.hand, hand)
        && (&known.0, &known.1) != (hotbar, active)
    {
        let (previous, selected) = known;
        let slots = std::array::from_fn(|i| hotbar.edit_from(previous, i));
        let selection = (selected != active).then_some(*active);
        joined.hand = Some((hotbar.clone(), *active));
        joined.changes += 1;
        connection.0.send(ClientMessage::Hand {
            slots,
            active: selection,
            change: joined.changes,
        });
    }
}

/// Sends the [`ToServer`] messages features wrote this frame.
fn send_messages(
    mut connection: Option<ResMut<ServerConnection>>,
    mut messages: MessageReader<ToServer>,
) {
    let Some(connection) = &mut connection else {
        messages.clear();
        return;
    };
    for ToServer(message) in messages.read() {
        connection.0.send(message.clone());
    }
}

#[cfg(test)]
mod tests {
    use bevy::math::DVec3;
    use defaria_core::{
        content::{ItemState, fixture},
        inventory::{Inventory, ItemStack},
        light::ChunkLight,
        net::{ServerLink, link},
        player::{Look, local_player},
        use_action::Use,
        world::WorldPlugin,
    };

    use super::*;

    /// A client with a local player, connected to a server this test plays.
    fn client() -> (App, ServerLink) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .add_plugins((WorldPlugin, ClientNetPlugin));
        let (client, server) = link();
        app.insert_resource(ServerConnection(client));
        app.world_mut()
            .spawn(local_player(DVec3::new(0.5, 0.0, 0.5), Look::default()));
        app.update();
        (app, server)
    }

    fn chunk(coord: IVec3) -> ServerMessage {
        ServerMessage::Chunk {
            coord: ChunkCoord(coord),
            chunk: Chunk::default(),
            light: ChunkLight::default(),
            under_the_land: false,
        }
    }

    fn awaiting(app: &App, coord: IVec3) -> Option<bool> {
        let entity = app.world().resource::<ChunkMap>().get(ChunkCoord(coord))?;
        Some(app.world().get::<AwaitingNeighbours>(entity).is_some())
    }

    /// Chunks the server sends are spawned, and wait to be drawn until all
    /// 26 around them have come; one that goes is despawned, and the
    /// chunks around it wait again.
    #[test]
    fn chunks_arrive_and_go() {
        let (mut app, mut server) = client();
        server.send(chunk(IVec3::ZERO));
        app.update();
        assert_eq!(awaiting(&app, IVec3::ZERO), Some(true));
        for neighbour in ChunkCoord(IVec3::ZERO).neighbours() {
            server.send(chunk(neighbour.0));
        }
        app.update();
        assert_eq!(awaiting(&app, IVec3::ZERO), Some(false));
        assert_eq!(awaiting(&app, IVec3::X), Some(true));

        server.send(ServerMessage::Unload(ChunkCoord(IVec3::X)));
        app.update();
        assert_eq!(awaiting(&app, IVec3::X), None);
        assert_eq!(awaiting(&app, IVec3::ZERO), Some(true));
        assert_eq!(app.world().resource::<StreamingStatus>().loaded_chunks, 26);
    }

    /// An unanswered placement and the chunk at the same coordinates on
    /// the next planet. All the unloads and that chunk arrive together,
    /// ahead of the planet's name on the other stream.
    #[test]
    fn a_predicted_block_stays_on_its_planet() {
        use crate::edit_prediction::{EditPredictionPlugin, PredictedEdits};
        use defaria_core::{
            block_edit::Hit,
            content::{BlockState, block},
        };

        let (mut app, mut server) = client();
        app.add_plugins(EditPredictionPlugin);
        let coord = IVec3::ZERO;
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, fixture().default_item("fixture:stone"));
        server.send(state(hotbar, 0, 0, GameMode::Creative));
        server.send(ServerMessage::ChunksOf { visit: 0 });
        let mut home = chunk(coord);
        if let ServerMessage::Chunk { chunk, .. } = &mut home {
            chunk.set(3, 0, 0, block("stone"));
        }
        server.send(home);
        let player = defaria_core::player::tests::local(&mut app);
        app.world_mut()
            .entity_mut(player)
            .insert(UseAction(Some(Use {
                eyes: Transform::from_xyz(0.5, 1.5, 0.5).into(),
                target: Some(Hit {
                    block: IVec3::new(3, 0, 0),
                    normal: IVec3::Y,
                    shape_box: 0,
                    at: Vec3::new(0.5, 1.0, 0.5),
                }),
                sneak: false,
                on_item: false,
            })));
        app.update();
        let placed = |app: &App| {
            let entity = app
                .world()
                .resource::<ChunkMap>()
                .get(ChunkCoord(coord))
                .unwrap();
            app.world().get::<Chunk>(entity).unwrap().get(3, 1, 0)
        };
        assert_eq!(placed(&app), block("stone"));
        assert_eq!(app.world().resource::<PredictedEdits>().pending(), 1);
        server.send(ServerMessage::Unload(ChunkCoord(coord)));
        server.send(ServerMessage::ChunksOf { visit: 1 });
        server.send(chunk(coord));
        app.update();
        assert_eq!(placed(&app), BlockState::AIR);
        assert_eq!(app.world().resource::<PredictedEdits>().pending(), 0);
    }

    /// Chunks the server says are under the land are marked so, as they
    /// come or later.
    #[test]
    fn chunks_under_the_land_are_marked() {
        let (mut app, mut server) = client();
        let under = |app: &App, coord: IVec3| {
            let entity = app.world().resource::<ChunkMap>().get(ChunkCoord(coord));
            app.world().get::<UnderTheLand>(entity.unwrap()).is_some()
        };
        server.send(ServerMessage::Chunk {
            coord: ChunkCoord(IVec3::NEG_Y),
            chunk: Chunk::default(),
            light: ChunkLight::default(),
            under_the_land: true,
        });
        server.send(chunk(IVec3::ZERO));
        app.update();
        assert!(under(&app, IVec3::NEG_Y));
        assert!(!under(&app, IVec3::ZERO));
        server.send(ServerMessage::UnderTheLand(ChunkCoord(IVec3::ZERO)));
        // Not loaded: nothing to mark.
        server.send(ServerMessage::UnderTheLand(ChunkCoord(IVec3::X)));
        app.update();
        assert!(under(&app, IVec3::ZERO));
    }

    fn state(hotbar: Hotbar, active: usize, hand: u32, game_mode: GameMode) -> ServerMessage {
        let mut inventory = Inventory::new();
        let stone = fixture().default_item("fixture:stone").unwrap();
        inventory.add(fixture(), ItemStack::new(stone, 3));
        ServerMessage::PlayerState(PlayerState {
            inventory,
            hotbar,
            active: ActiveSlot(active),
            hand,
            game_mode,
            worn: default(),
        })
    }

    fn local<T: Component + Clone>(app: &mut App) -> T {
        app.world_mut()
            .query_filtered::<&T, With<LocalPlayer>>()
            .single(app.world())
            .unwrap()
            .clone()
    }

    /// The player's state goes on the local player. A hotbar and slot from
    /// before the client's own newest change leave that be; any other is
    /// taken, even if it's what the server last sent (it switched back
    /// from what the client picked), and isn't sent back.
    #[test]
    fn the_players_state_is_applied() {
        let (mut app, mut server) = client();
        let item = |id: &str| -> Option<ItemState> { fixture().default_item(id) };
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, item("fixture:stone"));
        server.send(state(hotbar.clone(), 0, 0, GameMode::Survival));
        app.update();
        let stone = item("fixture:stone").unwrap();
        assert_eq!(local::<Inventory>(&mut app).count(stone), 3);
        assert_eq!(local::<GameMode>(&mut app), GameMode::Survival);
        assert_eq!(local::<ActiveSlot>(&mut app), ActiveSlot(0));

        // The client picks slot 3; the server's next states haven't seen
        // it, the first arriving before it's even sent.
        let pick = |app: &mut App, slot| {
            app.world_mut()
                .query_filtered::<&mut ActiveSlot, With<LocalPlayer>>()
                .single_mut(app.world_mut())
                .unwrap()
                .0 = slot;
        };
        pick(&mut app, 3);
        for _ in 0..2 {
            server.send(state(hotbar.clone(), 0, 0, GameMode::Creative));
            app.update();
            assert_eq!(local::<ActiveSlot>(&mut app), ActiveSlot(3));
        }
        assert_eq!(local::<GameMode>(&mut app), GameMode::Creative);
        let hands = |server: &mut ServerLink| -> Vec<_> {
            (server.receive().into_iter())
                .filter_map(|message| match message {
                    ClientMessage::Hand {
                        slots,
                        active,
                        change,
                    } => Some((slots, active, change)),
                    _ => None,
                })
                .collect()
        };
        let pick_three = |change| (default(), Some(ActiveSlot(3)), change);
        assert_eq!(hands(&mut server), [pick_three(1)]);

        // The server moves it: that's the slot now, and the client doesn't
        // send it back as its own. Again after each pick of another.
        for change in 1..=2 {
            hotbar.assign(change as usize, item("fixture:lamp"));
            server.send(state(hotbar.clone(), 5, change, GameMode::Creative));
            app.update();
            assert_eq!(local::<ActiveSlot>(&mut app), ActiveSlot(5));
            assert_eq!(local::<Hotbar>(&mut app), hotbar);
            app.update();
            assert_eq!(hands(&mut server), []);
            pick(&mut app, 3);
            app.update();
            assert_eq!(hands(&mut server), [pick_three(change + 1)]);
        }
    }

    /// The client is settled only once the server says it's settled
    /// around the chunk the player's eyes are in: not around where the
    /// server last had the player (before a teleport reached it), nor
    /// before it has said so at all.
    #[test]
    fn settled_only_around_the_player() {
        let (mut app, mut server) = client();
        let settled = |app: &App| app.world().resource::<StreamingStatus>().settled;
        assert!(!settled(&app));
        server.send(ServerMessage::Settled(Some(IVec3::new(5, 0, 0))));
        app.update();
        assert!(!settled(&app), "settled around somewhere else");
        // Feet at y 0, so the eyes are in chunk 0.
        server.send(ServerMessage::Settled(Some(IVec3::ZERO)));
        app.update();
        assert!(settled(&app));
        server.send(ServerMessage::Settled(None));
        app.update();
        assert!(!settled(&app));
        server.send(ServerMessage::Settled(Some(IVec3::ZERO)));
        server.send(ServerMessage::ChunksOf { visit: 1 });
        app.update();
        assert!(!settled(&app), "same chunk on the next planet");
        server.send(ServerMessage::Settled(Some(IVec3::ZERO)));
        app.update();
        assert!(!settled(&app), "still waiting for the planet");
        server.send(ServerMessage::Planet {
            id: "fixture:masses".into(),
            visit: 1,
        });
        app.update();
        assert!(settled(&app));
        // Both streams agree, but this visit hasn't settled yet.
        server.send(ServerMessage::Planet {
            id: "fixture:home".into(),
            visit: 2,
        });
        server.send(ServerMessage::ChunksOf { visit: 2 });
        app.update();
        assert!(!settled(&app));
    }

    /// What the server sends while the client is still at the menu (it
    /// has just joined, and plays from the next frame) waits for the
    /// world: the player's state isn't lost for want of a player.
    #[test]
    fn what_comes_at_the_menu_waits_for_the_world() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_resource(fixture().clone())
            .add_plugins((WorldPlugin, ClientNetPlugin))
            .insert_state(GameState::Menu);
        let (client, mut server) = link();
        app.insert_resource(ServerConnection(client));
        app.update();
        server.send(state(Hotbar::default(), 2, 0, GameMode::Survival));
        app.update();
        app.world_mut()
            .resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
        app.world_mut()
            .spawn(local_player(DVec3::new(0.5, 0.0, 0.5), Look::default()));
        // Playing from this frame's state transition, after `PreUpdate`;
        // the state is taken the next.
        app.update();
        app.update();
        assert_eq!(local::<GameMode>(&mut app), GameMode::Survival);
        assert_eq!(local::<ActiveSlot>(&mut app), ActiveSlot(2));
    }

    /// What the server sent that nothing read before play stopped is
    /// dropped: playing again at once (a mods reload), the next world's
    /// readers don't get the last world's messages.
    #[test]
    fn unread_messages_go_with_the_world() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .insert_resource(fixture().clone())
            .add_plugins((WorldPlugin, ClientNetPlugin))
            .insert_state(GameState::Playing);
        app.update();
        let mut reader = app.world().resource::<Messages<FromServer>>().get_cursor();
        app.world_mut()
            .write_message(FromServer(ServerMessage::CloseScreen));
        app.world_mut()
            .resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
        app.update();
        let messages = app.world().resource::<Messages<FromServer>>();
        assert_eq!(reader.read(messages).count(), 0);
    }

    /// A server that goes takes the client back to the menu.
    #[test]
    fn the_menu_when_the_server_goes() {
        let (mut app, server) = client();
        app.add_plugins(bevy::state::app::StatesPlugin)
            .init_state::<GameState>();
        app.update();
        drop(server);
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<GameState>>().get(),
            GameState::Menu
        );
    }

    /// A use goes to the server, and is claimed on the client so no step
    /// there acts on it; holding the break button is sent as it changes.
    #[test]
    fn uses_and_mining_are_sent() {
        let (mut app, mut server) = client();
        server.receive();
        let using = Use {
            eyes: Transform::default().into(),
            target: None,
            sneak: true,
            on_item: false,
        };
        let player = app
            .world_mut()
            .query_filtered::<Entity, With<LocalPlayer>>()
            .single(app.world())
            .unwrap();
        app.world_mut()
            .entity_mut(player)
            .insert(UseAction(Some(using)));
        app.world_mut().get_mut::<Mining>(player).unwrap().holding = true;
        app.update();
        let sent = server.receive();
        assert!(sent.contains(&ClientMessage::Use {
            using,
            tick: 0,
            edit: None
        }));
        assert!(sent.contains(&ClientMessage::Mining(true)));
        assert_eq!(
            app.world().get::<UseAction>(player).unwrap().pending(),
            None
        );
        app.update();
        let again = server.receive();
        assert!(!again.iter().any(|m| matches!(m, ClientMessage::Mining(_))));
    }
}
