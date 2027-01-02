//! A server's side of its connections (see `net`): each client is a
//! player entity with a [`Connection`]. What a client sends becomes that
//! player's pose and intents, which gameplay acts on as for any player;
//! the server sends each client the chunks in its player's range and how
//! they change, the player's own state, and the screen of the machine it
//! uses (a ship's is `ship`'s).
//!
//! The server owns everything: the client's chunks are copies, and the
//! client only asks (to use, to break, to move items). Even its player's
//! movement: the client predicts it, and the server steps it from the
//! client's inputs ([`movement`]).

pub mod cables;
pub mod line_view;
pub mod looked_at;
pub(crate) mod movement;
mod orders;
pub(crate) mod replication;
pub(crate) mod sides;

pub use movement::PlayerInputs;

use bevy::{platform::collections::HashSet, prelude::*};

use crate::{
    block_entity::BlockEntities,
    mining::SwitchTools,
    ship::OpenShip,
    stats::Dead,
    streaming::{ChunkLoader, ChunkUnloaded, Chunks, loader_chunk},
    tool_heat::ToolHeated,
};
use defaria_core::{
    content::{Content, Machine},
    effect::{BlockEffect, ParticlesAt, SoundAt},
    game_mode::GameMode,
    hotbar::{ActiveSlot, HOTBAR_SLOTS, Hotbar, SlotEdit},
    identity::PlayerId,
    inventory::{Inventory, transfer::transfer},
    light::ChunkLight,
    machine::{
        Burning, EnergyBuffer, MachineActive, MachineStatus, Orders, Slots, Tanks,
        exchange::{all_out_of_machine, can_put, into_machine_from, out_of_machine},
        has_screen,
    },
    mining::{HitBlocked, Mining},
    net::{Bind, ClientMessage, MachineContents, PlayerState, ServerLink, ServerMessage, Transfer},
    physics::Body,
    player::{Eyes, Look, MovedByInputs, player},
    recipe::RecipeProgress,
    replication::{Kind, Replicated},
    streaming::{Reach, StreamingSettings, StreamingStatus},
    use_action::{HoldingUse, Use, UseAction, UseStep},
    world::{Chunk, ChunkCoord, ChunkMap, DamageChanged, FlowRedraws, Voxels},
    worn::Worn,
};

pub struct ServerNetPlugin;

impl Plugin for ServerNetPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<PlayerId>()
            .add_message::<BlockEffect>()
            .add_message::<HitBlocked>()
            .add_message::<ToolHeated>()
            .add_message::<ParticlesAt>()
            .add_message::<SoundAt>()
            .init_resource::<Incoming>()
            .init_resource::<PauseWithPlayers>()
            .init_resource::<PausedElsewhere>()
            .add_systems(
                PreUpdate,
                (
                    accept,
                    receive,
                    (
                        // A new game mode takes effect before the inputs
                        // after it are stepped, as the client predicts.
                        (
                            movement::take_inputs,
                            apply_intents,
                            defaria_core::game_mode::ground_in_survival,
                            movement::move_by_inputs,
                        )
                            .chain(),
                        apply_transfers.after(apply_intents),
                        note_pauses,
                        take_uses.after(movement::move_by_inputs),
                    ),
                    (sides::apply, orders::apply),
                    close_screens,
                    pause_with_players,
                )
                    .chain()
                    .in_set(ReceiveSystems),
            )
            .add_systems(Update, open_machine_screens.in_set(UseStep::Screen))
            .add_systems(
                Last,
                (
                    send_chunks,
                    send_damage,
                    answer_edits,
                    movement::send_moves,
                    send_player_state,
                    send_look,
                    replication::light_the_hands,
                    replication::send_entities,
                    send_machine_contents,
                    sides::send,
                    send_status,
                    (send_blocked_hits, send_tool_heat).chain(),
                    send_block_effects,
                    send_sounds,
                    send_particles,
                )
                    .chain()
                    .in_set(SendSystems),
            );
    }
}

/// Where what clients sent is applied, in `PreUpdate`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReceiveSystems;

/// Where clients are sent what happened, in `Last`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SendSystems;

/// Whether the game pauses while every player is paused: a server in the
/// game's own process, for single player, does; a dedicated one doesn't.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct PauseWithPlayers(pub bool);

/// Whether the players on the world's other planets (`defaria::planets`)
/// are all paused, and there are some: a server with no players of its
/// own pauses with them, if it pauses with its players.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct PausedElsewhere(pub bool);

/// New connections, which join as players on the next frame.
#[derive(Resource, Default)]
pub struct Incoming(pub Vec<Joining>);

/// A player joining: who they are, from their connection (their key's
/// hash over the network, the install's own in single player; never what
/// a client says), what they're called, and the link to their client.
pub struct Joining {
    pub id: PlayerId,
    /// Only shown.
    pub name: String,
    pub link: ServerLink,
    /// Whether it's the integrated server's own client, in the same
    /// process, whose inputs arrive within a frame of being made: they're
    /// stepped as they arrive, not held (see `movement`).
    pub in_process: bool,
}

/// What a client was last told is loaded around it: the fields of
/// [`ServerMessage::Loaded`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct LoadedWord {
    around: IVec3,
    complete: crate::streaming::Complete,
    surface: i32,
    far: bool,
}

/// A player's connection to its client, and what the client has been sent.
#[derive(Component)]
pub struct Connection {
    link: ServerLink,
    /// What arrived this frame, oldest first.
    inbox: Vec<ClientMessage>,
    /// The chunks the client has.
    sent: HashSet<IVec3>,
    /// The player's state as last sent.
    state: Option<PlayerState>,
    /// The last of the client's changes to its hotbar and slot taken
    /// ([`PlayerState::hand`]).
    pub(crate) hand: u32,
    /// How many planets the client has been on before this one
    /// ([`ServerMessage::Planet`]).
    pub(crate) visit: u32,
    /// The player's gravestones as last sent ([`ServerMessage::Graves`]).
    pub(crate) graves: Option<Vec<IVec3>>,
    /// The player's been told that the world can't be saved, and not yet
    /// that it can again (`warnings`).
    pub(crate) told_unsaved: bool,
    /// The machine whose screen the client has open, and what it was last
    /// sent of it.
    machine: Option<(IVec3, MachineContents)>,
    pub(crate) sides: Option<sides::OpenSides>,
    /// The ship whose screen the client has open (see `ship`).
    pub(crate) ship: Option<OpenShip>,
    /// When a ship may next be looked at for the client, in the server's
    /// seconds: kept as screens close and open, or a client that did so
    /// every frame would have one looked at every frame.
    pub(crate) ship_due: f64,
    /// Limit how often a pilot can ask to load a new landing site.
    pub(crate) launch_due: f64,
    /// What the client was last told of whether everything around it is
    /// loaded (see [`ServerMessage::Settled`]).
    settled: Option<Option<IVec3>>,
    /// What the client was last told of how far out it has everything
    /// (see [`ServerMessage::Loaded`]), and whether that may have changed
    /// since: chunks were sent or dropped, or the player moved.
    loaded: Option<LoadedWord>,
    /// Chunks sent before where the land around them was known: whether
    /// they're under it is still to say (see
    /// [`ServerMessage::UnderTheLand`]).
    land_unknown: HashSet<IVec3>,
    loaded_stale: bool,
    /// The chunk the player's range was last worked out around.
    center: Option<IVec3>,
    /// Its loader's reach when last planned.
    reach: Option<Reach>,
    /// Chunks in range held back while the network is behind with the
    /// client's chunks (its link's `Backlog`), nearest first.
    waiting: Vec<IVec3>,
    /// Whether the player is paused.
    paused: bool,
    /// The uses the client sent that haven't been acted on yet, oldest
    /// first: their use, the input they came after, their edit, and how
    /// long they've waited.
    uses: std::collections::VecDeque<(Use, u32, Option<u32>, f32)>,
    /// The edits the client predicted with uses acted on this frame, to
    /// answer.
    edits: Vec<u32>,
}

impl Connection {
    pub fn new(link: ServerLink) -> Self {
        Self {
            link,
            inbox: Vec::new(),
            sent: HashSet::new(),
            state: None,
            hand: 0,
            visit: 0,
            graves: None,
            told_unsaved: false,
            machine: None,
            sides: None,
            ship: None,
            ship_due: 0.0,
            launch_due: 0.0,
            settled: None,
            loaded: None,
            land_unknown: HashSet::new(),
            loaded_stale: true,
            center: None,
            reach: None,
            waiting: Vec::new(),
            paused: false,
            uses: default(),
            edits: Vec::new(),
        }
    }

    /// Sends the client a message.
    pub fn send(&mut self, message: ServerMessage) {
        self.link.send(message);
    }

    /// Stops sending the machine whose screen was open: another screen
    /// opens in its place.
    pub(crate) fn close_machine(&mut self) {
        self.machine = None;
        self.sides = None;
    }

    /// Closes whichever screen the client has open, if any, as its player
    /// leaves for another planet.
    pub(crate) fn close_screen(&mut self) {
        if self.machine.take().is_some()
            || self.ship.take().is_some()
            || self.sides.take().is_some()
        {
            self.send(ServerMessage::CloseScreen);
        }
    }

    /// What the client sent this frame, oldest first.
    pub fn inbox(&self) -> &[ClientMessage] {
        &self.inbox
    }

    /// Puts what the client sent this frame, for tests of what acts on it
    /// without the rest of the server.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_inbox(&mut self, inbox: Vec<ClientMessage>) {
        self.inbox = inbox;
    }

    /// The chunks the client has.
    pub fn sent(&self) -> impl Iterator<Item = IVec3> + '_ {
        self.sent.iter().copied()
    }

    /// The link to the client, the connection done with (the player going
    /// to another planet's server, `planet`).
    pub fn into_link(self) -> ServerLink {
        self.link
    }

    /// Whether the player is paused.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// How many chunks the client has.
    pub fn chunks_sent(&self) -> usize {
        self.sent.len()
    }

    /// How many chunks in range are held back while the network is behind.
    pub fn held_back(&self) -> usize {
        self.waiting.len()
    }

    /// How many more bytes may go to the client now (see `Backlog::room`):
    /// unlimited with no budget.
    pub fn room(&self) -> usize {
        self.link.backlog().room()
    }
}

/// Each new connection joins as a player where new players start, moved
/// by its client's inputs. (Where they left off, if they've played here
/// before, is `inventory::player`'s, as they're added.) A player who's
/// already playing, joining again (from a game that stopped without
/// saying so, or a second copy), takes over: the old connection goes,
/// saving them first. Of several connections with one id at once, the
/// last takes over; the others are closed.
pub(crate) fn accept(
    mut commands: Commands,
    mut incoming: ResMut<Incoming>,
    playing: Query<(Entity, &PlayerId), With<Connection>>,
    start: Option<Res<crate::spawn::Start>>,
) {
    let start = start.as_deref().copied().unwrap_or_default();
    let mut joining: Vec<Joining> = Vec::new();
    for join in incoming.0.drain(..) {
        if let Some(earlier) = joining.iter().position(|j| j.id == join.id) {
            // Dropping its link closes it.
            let earlier = joining.remove(earlier);
            info!(
                "{} ({}) joined twice at once; the earlier connection goes",
                earlier.name, earlier.id
            );
        }
        joining.push(join);
    }
    for Joining {
        id,
        name,
        link,
        in_process,
    } in joining
    {
        for (entity, _) in playing.iter().filter(|(_, playing)| **playing == id) {
            info!("{name} ({id}) joined again; the old connection goes");
            commands.entity(entity).despawn();
        }
        info!("{name} ({id}) joined");
        let crate::spawn::Start { feet, look } = start;
        commands.spawn((
            Name::new(name),
            id,
            player(feet, look),
            MovedByInputs,
            PlayerInputs::new(in_process),
            Replicated(Kind::Player),
            replication::Interest::default(),
            Connection::new(link),
        ));
    }
}

/// Takes what each client sent; a client that's gone leaves.
pub(crate) fn receive(
    mut commands: Commands,
    mut connections: Query<(Entity, &mut Connection, Option<&Name>)>,
) {
    for (entity, mut connection, name) in &mut connections {
        let messages = connection.link.receive();
        if connection.link.is_closed() {
            info!("{} left", name.map_or("a player", Name::as_str));
            commands.entity(entity).despawn();
            continue;
        }
        connection.inbox = messages;
    }
}

/// What the player means to do: holding the break button, its hotbar and
/// the slot in hand, the game mode. (Its uses are [`take_uses`]'.)
fn apply_intents(
    mut players: Query<(
        &mut Connection,
        Option<&mut Mining>,
        Option<&mut SwitchTools>,
        Option<&mut HoldingUse>,
        Option<&mut ActiveSlot>,
        Option<&mut GameMode>,
    )>,
) {
    for (mut connection, mut mining, mut switches, mut holding_use, mut active, mut mode) in
        &mut players
    {
        let mut hand = connection.hand;
        for message in &connection.inbox {
            match message {
                ClientMessage::Mining(holding) => {
                    if let Some(mining) = &mut mining
                        && mining.holding != *holding
                    {
                        mining.hold(*holding);
                    }
                }
                ClientMessage::HoldingUse(holding) => {
                    if let Some(holding_use) = &mut holding_use {
                        holding_use.set_if_neq(HoldingUse(*holding));
                    }
                }
                ClientMessage::SwitchTools(on) => {
                    if let Some(switches) = &mut switches {
                        switches.set_if_neq(SwitchTools(*on));
                    }
                }
                ClientMessage::Hand {
                    active: slot,
                    change,
                    ..
                } => {
                    if let (Some(active), Some(slot)) = (&mut active, slot) {
                        active.set_if_neq(*slot);
                    }
                    hand = *change;
                }
                ClientMessage::ToggleGameMode => {
                    if let Some(mode) = &mut mode {
                        **mode = match **mode {
                            GameMode::Creative => GameMode::Survival,
                            GameMode::Survival => GameMode::Creative,
                        };
                        info!("game mode: {:?}", **mode);
                    }
                }
                _ => {}
            }
        }
        if connection.hand != hand {
            connection.hand = hand;
        }
    }
}

/// Moves items as the player asks from a screen: to and from the creative
/// catalog, and between it and the machine whose screen it has open.
fn apply_transfers(
    content: Res<Content>,
    index: Res<BlockEntities>,
    voxels: Voxels,
    mut players: Query<(&Connection, &mut Inventory, Option<&GameMode>, &mut Hotbar)>,
    mut machines: Query<&mut Slots>,
    orders: Query<&Orders>,
) {
    for (connection, mut inventory, mode, mut hotbar) in &mut players {
        for message in &connection.inbox {
            // A withdrawal can bind a shortcut. Apply edits in inbox order
            // so a later edit still wins if both arrive on the same frame.
            if let ClientMessage::Hand { slots, .. } = message {
                let mut edited = hotbar.edited(slots);
                // A slot is what the copy it names is, whatever they say.
                edited.follow(&inventory);
                hotbar.set_if_neq(edited);
            }
            let ClientMessage::Transfer(transfer_message) = message else {
                continue;
            };
            match transfer_message {
                Transfer::Catalog {
                    kind,
                    count,
                    to_player,
                } => {
                    // Only creative has a catalog.
                    if mode.is_some_and(|mode| !mode.is_creative()) {
                        continue;
                    }
                    if *to_player {
                        transfer(&content, None, Some(&mut inventory), kind, *count);
                    } else {
                        transfer(&content, Some(&mut inventory), None, kind, *count);
                    }
                }
                Transfer::IntoMachine { kind, count, first } => {
                    let Some((pos, _)) = connection.machine else {
                        continue;
                    };
                    let machine = voxels.get(pos).and_then(|state| content.machine(state));
                    let slots = index.get(pos).and_then(|e| machines.get_mut(e).ok());
                    if let (Some(machine), Some(mut slots)) = (machine, slots) {
                        into_machine_from(
                            &content,
                            &mut inventory,
                            &mut slots,
                            machine,
                            index.get(pos).and_then(|e| orders.get(e).ok()),
                            kind,
                            *count,
                            *first,
                        );
                    }
                }
                Transfer::AllOutOfMachine { group } => {
                    let machine = connection.machine.as_ref().map(|(pos, _)| *pos);
                    let entity = machine.and_then(|pos| index.get(pos));
                    if let Some(mut slots) = entity.and_then(|e| machines.get_mut(e).ok()) {
                        all_out_of_machine(&content, &mut inventory, &mut slots, *group);
                    }
                }
                Transfer::WithinMachine {
                    group,
                    index: slot,
                    stack,
                    ..
                }
                | Transfer::OutOfMachine {
                    group,
                    index: slot,
                    stack,
                    ..
                } => {
                    let bind = match transfer_message {
                        Transfer::OutOfMachine { bind, .. } => *bind,
                        _ => None,
                    };
                    let Some((pos, _)) = connection.machine else {
                        continue;
                    };
                    let Some(mut slots) = index.get(pos).and_then(|e| machines.get_mut(e).ok())
                    else {
                        continue;
                    };
                    // Another player or a tube can replace the stack while
                    // a drag or its message is in flight.
                    let Some(Some(there)) = slots.0.get(*group).and_then(|g| g.slots.get(*slot))
                    else {
                        continue;
                    };
                    if there.data.copy != stack.data.copy
                        || !(there.looks_like(stack)
                            || (voxels
                                .get(pos)
                                .and_then(|state| content.machine(state)?.charges)
                                == Some(*group)
                                && defaria_core::portable::charged_since(&content, there, stack)))
                        || bind.is_some_and(|bind| bind.slot >= hotbar.0.len())
                    {
                        continue;
                    }
                    if let Transfer::WithinMachine { pos: seen, to, .. } = transfer_message {
                        if *seen == pos
                            && let Some(machine) =
                                voxels.get(pos).and_then(|state| content.machine(state))
                            && can_put(machine, *to)
                        {
                            slots.move_between(
                                &content,
                                Some(machine),
                                index.get(pos).and_then(|e| orders.get(e).ok()),
                                *group,
                                *slot,
                                *to,
                                stack.count,
                            );
                        }
                        continue;
                    }
                    // Bind against the actual contents, including charge gained during the drag.
                    let taken = bind.map(|_| there.clone());
                    let moved = out_of_machine(
                        &content,
                        &mut inventory,
                        &mut slots,
                        *group,
                        *slot,
                        stack.count,
                    );
                    if moved > 0
                        && let (Some(Bind { slot, saw }), Some(taken)) = (bind, taken)
                    {
                        // One that's an entry of its own is the last there.
                        let copy = (inventory.entries().last())
                            .filter(|last| last.looks_like(&taken))
                            .and_then(|last| last.data.copy);
                        let mut slots = [None; HOTBAR_SLOTS];
                        slots[slot] = Some(SlotEdit {
                            saw,
                            item: Some(stack.item),
                            copy,
                        });
                        let edited = hotbar.edited(&slots);
                        hotbar.set_if_neq(edited);
                    }
                }
            }
        }
    }
}

/// The longest a use waits for the input it came after, should that
/// never come, before it's acted on anyway.
const MAX_USE_WAIT: f32 = 2.0;

/// Queues the uses each client sent, and acts on the oldest once the
/// player has been stepped through the input it came after: one a frame,
/// as `use_action` takes them, each where the client made it.
fn take_uses(
    time: Res<Time>,
    mut players: Query<(&mut Connection, &mut UseAction, Option<&PlayerInputs>)>,
) {
    for (mut connection, mut action, inputs) in &mut players {
        let connection = &mut *connection;
        for message in &connection.inbox {
            if let ClientMessage::Use { using, tick, edit } = message {
                connection.uses.push_back((*using, *tick, *edit, 0.0));
            }
        }
        for (.., waited) in &mut connection.uses {
            *waited += time.delta_secs();
        }
        let applied = inputs.map_or(u32::MAX, PlayerInputs::applied);
        let ready = connection
            .uses
            .front()
            .is_some_and(|(_, tick, _, waited)| *tick <= applied || *waited > MAX_USE_WAIT);
        if !ready {
            continue;
        }
        let (using, _, edit, _) = connection.uses.pop_front().unwrap();
        *action = UseAction(Some(using));
        connection.edits.extend(edit);
    }
}

/// Answers the edits whose uses were acted on this frame, after the chunks
/// they changed were sent.
fn answer_edits(mut connections: Query<&mut Connection>) {
    for mut connection in &mut connections {
        if let Some(last) = connection.edits.drain(..).max() {
            connection.send(ServerMessage::EditDone(last));
        }
    }
}

/// Notes which players paused or stopped.
fn note_pauses(mut connections: Query<&mut Connection>) {
    for mut connection in &mut connections {
        let paused = connection
            .inbox
            .iter()
            .rev()
            .find_map(|message| match message {
                ClientMessage::Paused(paused) => Some(*paused),
                _ => None,
            });
        if let Some(paused) = paused {
            connection.paused = paused;
        }
    }
}

/// While every player is paused (and the server pauses with its players),
/// the game is: time stands still, so nothing moves or grows.
fn pause_with_players(
    pause: Res<PauseWithPlayers>,
    elsewhere: Res<PausedElsewhere>,
    connections: Query<&Connection>,
    mut time: ResMut<Time<Virtual>>,
) {
    let paused = pause.0
        && match connections.is_empty() {
            true => elsewhere.0,
            false => connections.iter().all(|c| c.paused),
        };
    if paused != time.is_paused() {
        if paused {
            time.pause();
        } else {
            time.unpause();
        }
    }
}

/// A client that closed its machine's (or ship's) screen isn't sent it any
/// more (unless it's since opened another, or the same one again).
fn close_screens(mut connections: Query<&mut Connection>) {
    for mut connection in &mut connections {
        let closed: Vec<IVec3> = (connection.inbox.iter())
            .filter_map(|message| match message {
                ClientMessage::CloseScreen(pos) => Some(*pos),
                _ => None,
            })
            .collect();
        if connection
            .machine
            .as_ref()
            .is_some_and(|(open, _)| closed.contains(open))
        {
            connection.machine = None;
        }
        if connection
            .sides
            .as_ref()
            .is_some_and(|open| closed.contains(&open.pos))
        {
            connection.sides = None;
        }
        if (connection.ship.as_ref()).is_some_and(|open| closed.contains(&open.pos)) {
            connection.ship = None;
        }
    }
}

/// Using a machine that has a screen (not sneaking) opens it on the
/// player's client, which is then sent what the machine holds.
fn open_machine_screens(
    content: Res<Content>,
    voxels: Voxels,
    index: Res<BlockEntities>,
    mut players: Query<(&mut UseAction, &mut Connection)>,
) {
    for (mut action, mut connection) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        if using.sneak {
            continue;
        }
        let Some(hit) = using.target else {
            continue;
        };
        let Some(state) = voxels.get(hit.block) else {
            continue;
        };
        if !content.machine(state).is_some_and(has_screen) || index.get(hit.block).is_none() {
            continue;
        }
        // Used: nothing is placed against it.
        action.claim();
        // Already open (a second click on its way before the first
        // opened it): nothing more to do.
        if connection
            .machine
            .as_ref()
            .is_some_and(|(open, _)| *open == hit.block)
        {
            continue;
        }
        connection.ship = None;
        connection.sides = None;
        connection.machine = Some((hit.block, MachineContents::default()));
        connection.send(ServerMessage::OpenScreen {
            side: None,
            pos: hit.block,
            state,
        });
    }
}

/// Sends each client the loaded chunks in its player's range it doesn't
/// have, those it has that changed (their blocks or fluid visibly, or
/// their light), and which ones it should drop. Only what changed is
/// looked at: chunks that loaded, unloaded or changed this frame, and the
/// whole range only when the player crosses into another chunk.
///
/// While the network is behind with a client's chunks (its link's
/// `Backlog` has no room: over a slow connection), new chunks are held
/// back, nearest first, and go once it catches up, so a slow client still
/// gets its world, just slower. Changes to chunks it has always go.
fn send_chunks(
    settings: Res<StreamingSettings>,
    redraws: Option<Res<FlowRedraws>>,
    streamed: Res<crate::streaming::Chunks>,
    map: Res<ChunkMap>,
    chunks: Query<(&Chunk, &ChunkLight)>,
    changed: Query<
        (&ChunkCoord, Ref<Chunk>, Ref<ChunkLight>),
        Or<(Changed<Chunk>, Changed<ChunkLight>)>,
    >,
    added: Query<&ChunkCoord, Added<Chunk>>,
    mut unloaded: MessageReader<ChunkUnloaded>,
    loaders: Query<(&GlobalTransform, &ChildOf, &ChunkLoader)>,
    mut connections: Query<&mut Connection>,
) {
    let unloaded: Vec<IVec3> = unloaded.read().map(|unloaded| unloaded.0.0).collect();
    let added: Vec<IVec3> = added.iter().map(|coord| coord.0).collect();
    let margin = settings.unload_margin;
    for (transform, parent, loader) in &loaders {
        let Ok(mut connection) = connections.get_mut(parent.parent()) else {
            continue;
        };
        let connection = &mut *connection;
        let center = loader_chunk(transform, loader);
        let reach = loader.reach_with(&settings);
        // Start this visit before even the first loading report. The
        // chunks themselves may have to wait for the network.
        if connection.center.is_none() {
            let visit = connection.visit;
            connection.send(ServerMessage::ChunksOf { visit });
        }
        // Moved, or the view distance changed: the whole range
        // is worked out again.
        let moved = connection.center != Some(center) || connection.reach != Some(reach);
        connection.center = Some(center);
        connection.reach = Some(reach);
        let send = |connection: &mut Connection, message| connection.link.send(message);
        // Gone, or (once it's moved) out of range past the margin: dropped.
        let mut dropped: Vec<IVec3> = unloaded
            .iter()
            .copied()
            .filter(|coord| connection.sent.contains(coord))
            .collect();
        if moved {
            dropped.extend(
                connection
                    .sent
                    .iter()
                    .copied()
                    .filter(|&coord| !streamed.player_reaches(reach, center, coord, margin)),
            );
        }
        connection.loaded_stale |= moved || streamed.banded();
        for coord in dropped {
            connection.loaded_stale = true;
            connection.land_unknown.remove(&coord);
            if connection.sent.remove(&coord) {
                send(connection, ServerMessage::Unload(ChunkCoord(coord)));
            }
        }
        // New in range: the whole range when it's moved, else what was
        // held back and what loaded.
        let mut fresh = HashSet::new();
        // What the link has room for: each chunk sent counts at once.
        let backlog = connection.link.backlog().clone();
        let mut candidates: Vec<IVec3> = if moved {
            connection.waiting.clear();
            streamed.player_window(reach, center)
        } else {
            std::mem::take(&mut connection.waiting)
        };
        // Where the land is came in: its chunks loaded already (for
        // another loader) are this player's now too.
        if !moved && streamed.banded() {
            candidates.extend(streamed.player_window(reach, center));
        }
        candidates.extend(
            added
                .iter()
                .copied()
                .filter(|&coord| !moved && streamed.player_reaches(reach, center, coord, 0)),
        );
        // Held back, the nearest go first.
        if backlog.room() != usize::MAX && moved {
            // The surface can be millions of blocks below the player.
            candidates.sort_by_key(|&coord| (coord - center).as_i64vec3().length_squared());
        }
        // Each once: what's held back and the windows can overlap.
        let mut seen = HashSet::new();
        candidates.retain(|&coord| seen.insert(coord));
        let mut candidates = candidates.into_iter();
        while let Some(coord) = candidates.next() {
            if connection.sent.contains(&coord) {
                continue;
            }
            if backlog.room() == 0 {
                // Behind: the rest it doesn't have wait (any gone by then
                // are skipped).
                connection.waiting.push(coord);
                let sent = &connection.sent;
                (connection.waiting).extend(candidates.filter(|coord| !sent.contains(coord)));
                break;
            }
            let Some((chunk, light)) = map
                .get(ChunkCoord(coord))
                .and_then(|entity| chunks.get(entity).ok())
            else {
                continue;
            };
            connection.sent.insert(coord);
            connection.loaded_stale = true;
            fresh.insert(coord);
            let under_the_land = streamed.under_the_land(coord);
            if under_the_land.is_none() {
                connection.land_unknown.insert(coord);
            }
            send(
                connection,
                ServerMessage::Chunk {
                    coord: ChunkCoord(coord),
                    chunk: chunk.for_client(),
                    light: light.clone(),
                    under_the_land: under_the_land == Some(true),
                },
            );
        }
        // Where the land is came in: chunks sent before it did may be
        // under it.
        if streamed.banded() {
            for (coord, under) in streamed.land_changes(&connection.sent) {
                if !fresh.contains(&coord) {
                    send(
                        connection,
                        ServerMessage::UnderTheLand(ChunkCoord(coord), under),
                    );
                }
            }
            let mut under = Vec::new();
            connection
                .land_unknown
                .retain(|&coord| match streamed.under_the_land(coord) {
                    None => true,
                    Some(true) => {
                        under.push(coord);
                        false
                    }
                    Some(false) => false,
                });
            for coord in under {
                send(
                    connection,
                    ServerMessage::UnderTheLand(ChunkCoord(coord), true),
                );
            }
        }
        // Changed since they were sent.
        for (coord, chunk, light) in &changed {
            if !connection.sent.contains(&coord.0) || fresh.contains(&coord.0) {
                continue;
            }
            // A relit border must reach both sides together. The light
            // already triggers a remesh, so include any pending change
            // to occlusion or a filter step within a drawn height.
            if chunk.is_changed()
                || redraws
                    .as_ref()
                    .is_some_and(|r| r.with_light.contains(coord))
            {
                send(
                    connection,
                    ServerMessage::ChunkChanged {
                        coord: *coord,
                        chunk: chunk.for_client(),
                        light: light.is_changed().then(|| (*light).clone()),
                    },
                );
            } else {
                send(
                    connection,
                    ServerMessage::LightChanged {
                        coord: *coord,
                        light: (*light).clone(),
                    },
                );
            }
        }
    }
}

/// Tells each client with the chunk of a block that's more or less
/// damaged how much it is now. (Damage that goes with its block goes with
/// the chunk, above.)
fn send_damage(
    mut changes: MessageReader<DamageChanged>,
    // (`Voxels` would conflict with the reader: it writes them.)
    map: Res<ChunkMap>,
    chunks: Query<&Chunk>,
    mut connections: Query<&mut Connection>,
) {
    let changed: HashSet<IVec3> = changes.read().map(|change| change.pos).collect();
    for pos in changed {
        let (coord, local) = ChunkCoord::split(pos);
        // As it is now: it may have broken since.
        let Some(chunk) = map.get(coord).and_then(|chunk| chunks.get(chunk).ok()) else {
            continue;
        };
        let damage = chunk.damage_at(local);
        for mut connection in &mut connections {
            if connection.sent.contains(&coord.0) {
                connection.send(ServerMessage::Damage { pos, damage });
            }
        }
    }
}

/// Sends each client its player's state when it changes, or to say it has
/// taken the client's change.
fn send_player_state(
    mut players: Query<(
        &mut Connection,
        Ref<Inventory>,
        Ref<Worn>,
        Ref<Hotbar>,
        Ref<ActiveSlot>,
        Ref<GameMode>,
    )>,
) {
    for (mut connection, inventory, worn, hotbar, active, game_mode) in &mut players {
        let changed = inventory.is_changed()
            || worn.is_changed()
            || hotbar.is_changed()
            || active.is_changed()
            || game_mode.is_changed();
        let answered =
            (connection.state.as_ref()).is_some_and(|state| state.hand == connection.hand);
        if !changed && answered {
            continue;
        }
        let state = PlayerState {
            inventory: (*inventory).clone(),
            worn: (*worn).clone(),
            hotbar: (*hotbar).clone(),
            active: *active,
            hand: connection.hand,
            game_mode: *game_mode,
        };
        if !(connection.state.as_ref()).is_some_and(|sent| sent.identical(&state)) {
            connection.state = Some(state.clone());
            connection.send(ServerMessage::PlayerState(state));
        }
    }
}

/// The server turned this player this way (where they looked when they
/// were saved): their client is told, since a client keeps its player's
/// look. (Not the player's [`Look`] as it is when it's sent: inputs the
/// client sent before it knew may have turned it back already.)
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct TurnClient(pub Look);

fn send_look(mut commands: Commands, mut players: Query<(Entity, &mut Connection, &TurnClient)>) {
    for (entity, mut connection, turn) in &mut players {
        connection.send(ServerMessage::Look(turn.0));
        commands.entity(entity).remove::<TurnClient>();
    }
}

/// How much further than they can reach a player may be from the block
/// whose screen they have open, in blocks: they may have jumped to open it,
/// or be carried a little by water.
const LEEWAY: f64 = 2.0;

/// Whether a player with their eyes here may go on using the screen of the
/// block at `pos`.
fn in_reach(content: &Content, eyes: bevy::math::DVec3, pos: IVec3) -> bool {
    let min = pos.as_dvec3();
    let apart = eyes.distance(eyes.clamp(min, min + bevy::math::DVec3::ONE));
    apart <= f64::from(content.player_rules().reach) + LEEWAY
}

/// Sends a client with a machine's screen open what the machine holds
/// when it changes, and closes the screen when the machine goes or the
/// player dies or is taken out of its reach: what they ask of it then is
/// refused.
fn send_machine_contents(
    content: Res<Content>,
    voxels: Voxels,
    index: Res<BlockEntities>,
    parts: Query<(
        Option<&Slots>,
        Option<&Tanks>,
        Option<&EnergyBuffer>,
        Option<&RecipeProgress>,
        Option<&MachineActive>,
        Option<&Burning>,
        Option<&MachineStatus>,
        Option<&Orders>,
    )>,
    mut connections: Query<(&mut Connection, Option<Eyes>, Has<Dead>)>,
) {
    for (mut connection, eyes, dead) in &mut connections {
        let Some((pos, last)) = connection.machine.clone() else {
            continue;
        };
        let near = eyes.is_none_or(|eyes| in_reach(&content, eyes.transform().translation, pos));
        let machine = !dead
            && near
            && voxels
                .get(pos)
                .is_some_and(|state| content.machine(state).is_some());
        let parts = index.get(pos).and_then(|entity| parts.get(entity).ok());
        let (true, Some((slots, tanks, energy, progress, active, burning, status, orders))) =
            (machine, parts)
        else {
            connection.machine = None;
            connection.send(ServerMessage::CloseScreen);
            continue;
        };
        let contents = MachineContents {
            slots: slots.cloned(),
            tanks: tanks.cloned(),
            energy: energy.cloned(),
            progress: progress.cloned(),
            active: active.copied(),
            burning: burning.cloned(),
            status: status.cloned(),
            orders: orders.cloned(),
        };
        if !contents.identical(&last) {
            connection.machine = Some((pos, contents.clone()));
            connection.send(ServerMessage::MachineContents(contents));
        }
    }
}

/// Tells each player whose hit did nothing why.
fn send_blocked_hits(mut hits: MessageReader<HitBlocked>, mut connections: Query<&mut Connection>) {
    for &HitBlocked {
        player,
        pos,
        state,
        why,
    } in hits.read()
    {
        if let Ok(mut connection) = connections.get_mut(player) {
            connection.send(ServerMessage::HitBlocked { pos, state, why });
        }
    }
}

/// Tells each player how hot the tool they worked with is.
fn send_tool_heat(mut heated: MessageReader<ToolHeated>, mut connections: Query<&mut Connection>) {
    for heated in heated.read() {
        if let Ok(mut connection) = connections.get_mut(heated.player) {
            connection.send(ServerMessage::ToolHeat(heated.heat));
        }
    }
}

/// Shows each client the blocks broken and placed in the chunks it has
/// (see `defaria_core::effect`), after the chunks they changed.
fn send_block_effects(
    mut effects: MessageReader<BlockEffect>,
    mut connections: Query<&mut Connection>,
) {
    for effect in effects.read() {
        let chunk = ChunkCoord::split(effect.pos).0.0;
        for mut connection in &mut connections {
            if connection.sent.contains(&chunk) {
                connection.send(ServerMessage::BlockEffect(*effect));
            }
        }
    }
}

/// The most particle effects a client is sent a frame, and the most
/// sounds: a lava flow meeting the sea reacts in many places at once, and
/// many scripted blocks may act on one tick.
const SHOWN_PER_FRAME: usize = 16;

/// Lets each client hear the sounds in the chunks it has (see
/// `defaria_core::effect`), as [`send_nearest`] picks them.
fn send_sounds(
    mut sounds: MessageReader<SoundAt>,
    connections: Query<(&mut Connection, Option<&Body>)>,
) {
    let sounds = sounds.read().map(|sound| (sound.at, sound.sound, *sound));
    send_nearest(sounds, connections, ServerMessage::Sound);
}

/// Shows each client the particle effects in the chunks it has, as
/// [`send_nearest`] picks them.
fn send_particles(
    mut effects: MessageReader<ParticlesAt>,
    connections: Query<(&mut Connection, Option<&Body>)>,
) {
    let effects = (effects.read()).map(|effect| (effect.at, effect.effect, *effect));
    send_nearest(effects, connections, ServerMessage::Particles);
}

/// Sends each client a frame's things seen or heard, each given with where
/// it is and which of its kind it is: those in the chunks it has, one of
/// a kind per voxel, and at most [`SHOWN_PER_FRAME`], the nearest its
/// player first (so its tool breaking comes before what's farther off).
fn send_nearest<T: Copy>(
    things: impl Iterator<Item = (bevy::math::DVec3, u32, T)>,
    mut connections: Query<(&mut Connection, Option<&Body>)>,
    message: impl Fn(T) -> ServerMessage,
) {
    let mut seen = HashSet::new();
    let things: Vec<(bevy::math::DVec3, T)> = things
        .filter(|&(at, kind, _)| seen.insert((at.floor().as_ivec3(), kind)))
        .map(|(at, _, thing)| (at, thing))
        .collect();
    if things.is_empty() {
        return;
    }
    for (mut connection, body) in &mut connections {
        let chunk = |at: bevy::math::DVec3| ChunkCoord::split(at.floor().as_ivec3()).0.0;
        let mut shown: Vec<&(bevy::math::DVec3, T)> = (things.iter())
            .filter(|(at, _)| connection.sent.contains(&chunk(*at)))
            .collect();
        if let Some(body) = body {
            let distance = |at: bevy::math::DVec3| at.distance_squared(body.position);
            shown.sort_by(|(a, _), (b, _)| distance(*a).total_cmp(&distance(*b)));
        }
        for &&(_, thing) in shown.iter().take(SHOWN_PER_FRAME) {
            connection.send(message(thing));
        }
    }
}

/// Tells each client whether everything around its player is loaded,
/// and around which chunk, when that changes. Whatever's loaded in its
/// range has been sent by now (see [`send_chunks`]), unless some is held
/// back while the network is behind: then it isn't settled. Nor is it
/// until streaming has planned around where the player is now: on the
/// frame a player joins or moves to another chunk, the status is still
/// the one worked out before.
pub(crate) fn send_status(
    settings: Res<StreamingSettings>,
    status: Res<StreamingStatus>,
    chunks: Res<Chunks>,
    light: Option<Res<crate::light::LightQueue>>,
    mut connections: Query<(&mut Connection, Option<&crate::far::FarLand>)>,
) {
    for (mut connection, far) in &mut connections {
        let previous = connection.loaded;
        // Distant land all sent around where the player is now, not
        // where it was: the frame it jumps, that's still to be planned.
        let far_done = connection
            .center
            .is_some_and(|center| far.is_none_or(|far| far.done_around(center.xz())));
        if let Some(center) = connection.center
            && (connection.loaded_stale
                || settings.is_changed()
                || connection
                    .loaded
                    .is_none_or(|loaded| loaded.far != far_done))
        {
            connection.loaded_stale = false;
            let sent = &connection.sent;
            let reach = connection.reach.unwrap_or_else(|| settings.reach());
            let complete = chunks.player_complete(reach, center, |c| sent.contains(&c));
            let loaded = LoadedWord {
                around: center,
                complete,
                surface: settings.surface,
                far: far_done,
            };
            // Said again when the distances are set, though they come to
            // the same (there and back between two frames here): the client
            // trusts nothing it heard before it changed them.
            if connection.loaded != Some(loaded) || settings.is_changed() {
                connection.loaded = Some(loaded);
                connection.send(ServerMessage::Loaded {
                    around: center,
                    radius: complete.radius,
                    surface: settings.surface,
                    far: far_done,
                });
            }
        }
        // Held back: chunks, or distant land still to go.
        // (The same word on the distant land as `Loaded` gives, so the
        // client is never settled before the fog can open out to it.)
        let held_back = !connection.waiting.is_empty() || !far_done;
        // Another player can keep the planet busy indefinitely. In
        // that case use this client's own complete window. Wait a frame
        // after the last chunks arrived for light to cross their borders.
        let locally_settled = |center| {
            let (Some(loaded), Some(reach)) = (connection.loaded, connection.reach) else {
                return false;
            };
            loaded.around == center
                && previous == Some(loaded)
                && loaded.complete.full
                && chunks.plans_elsewhere(center)
                && light.as_ref().is_none_or(|queue| {
                    !queue
                        .chunks()
                        .any(|c| chunks.player_reaches(reach, center, c, 0))
                })
        };
        let around = connection.center.filter(|&center| {
            !held_back && chunks.plans_around(center) && (status.settled || locally_settled(center))
        });
        if connection.settled != Some(around) {
            connection.settled = Some(around);
            connection.send(ServerMessage::Settled(around));
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::{ecs::system::RunSystemOnce, math::DVec3};

    use super::*;

    /// Particle effects and sounds go to the clients that have their
    /// chunk, once per voxel and kind, and at most [`SHOWN_PER_FRAME`] of
    /// each, the nearest first.
    #[test]
    fn particles_and_sounds_go_nearest_first_up_to_the_limit() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<ParticlesAt>()
            .add_message::<SoundAt>()
            .add_systems(Update, (send_particles, send_sounds));
        let (mut client, server) = link();
        let mut connection = Connection::new(server);
        connection.sent.extend((0..4).map(|x| IVec3::new(x, 0, 0)));
        let body = Body::new(bevy::math::DVec3::ZERO, bevy::math::DVec3::ONE, 0.0);
        app.world_mut().spawn((connection, body));
        // Every other voxel, far to near (many to a chunk), a repeat, one
        // in a chunk it doesn't have, and the nearest voxel's of another
        // kind.
        let voxels = (0..25).rev().map(|i| (i * 2, 0));
        for (x, kind) in voxels.chain([(6, 0), (-1, 0), (0, 1)]) {
            let at = bevy::math::DVec3::new(x as f64 + 0.5, 0.5, 0.5);
            app.world_mut()
                .write_message(ParticlesAt { at, effect: kind });
            app.world_mut().write_message(SoundAt { at, sound: kind });
        }
        app.update();
        let (mut particles, mut sounds) = (Vec::new(), Vec::new());
        for message in client.receive() {
            match message {
                ServerMessage::Particles(ParticlesAt { at, effect }) => {
                    particles.push((at.x as i32, effect));
                }
                ServerMessage::Sound(SoundAt { at, sound }) => sounds.push((at.x as i32, sound)),
                _ => {}
            }
        }
        let nearest: Vec<(i32, u32)> = [(0, 0), (0, 1)]
            .into_iter()
            .chain((1..SHOWN_PER_FRAME as i32 - 1).map(|i| (i * 2, 0)))
            .collect();
        assert_eq!((&particles, &sounds), (&nearest, &nearest));
    }

    /// A block effect goes to the clients that have its chunk, and only
    /// them.
    #[test]
    fn block_effects_go_to_clients_with_the_chunk() {
        use defaria_core::effect::{BlockEffect, BlockEffectKind};
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<BlockEffect>()
            .add_systems(Update, send_block_effects);
        let mut clients = Vec::new();
        for has in [true, false] {
            let (client, server) = link();
            let mut connection = Connection::new(server);
            if has {
                connection.sent.insert(IVec3::new(0, 1, -1));
            }
            app.world_mut().spawn(connection);
            clients.push(client);
        }
        let effect = BlockEffect {
            pos: IVec3::new(3, 20, -5),
            state: defaria_core::content::BlockState::AIR,
            kind: BlockEffectKind::Placed,
        };
        app.world_mut().write_message(effect);
        app.update();
        let got = |client: &mut defaria_core::net::ClientLink| {
            client
                .receive()
                .into_iter()
                .filter(|message| matches!(message, ServerMessage::BlockEffect(_)))
                .count()
        };
        assert_eq!(got(&mut clients[0]), 1);
        assert_eq!(got(&mut clients[1]), 0);
    }

    /// Only the player whose hit did nothing is told why.
    #[test]
    fn a_blocked_hit_is_told_to_its_player() {
        use defaria_core::mining::Blocked;
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_message::<HitBlocked>()
            .add_systems(Update, send_blocked_hits);
        let mut join = || {
            let (client, server) = link();
            let player = app.world_mut().spawn(Connection::new(server)).id();
            (player, client)
        };
        let ((player, mut hitter), (_, mut other)) = (join(), join());
        let (pos, state) = (IVec3::new(3, 20, -5), block("stone"));
        app.world_mut().write_message(HitBlocked {
            player,
            pos,
            state,
            why: Blocked::Level,
        });
        app.update();
        let told = ServerMessage::HitBlocked {
            pos,
            state,
            why: Blocked::Level,
        };
        assert_eq!(hitter.receive(), [told]);
        assert_eq!(other.receive(), []);
    }
    use crate::{
        block_entity::BlockEntityPlugin, game_mode::GameModePlugin, inventory::InventoryPlugin,
        mining::MiningPlugin, testing::world_app,
    };
    use defaria_core::player::START_POSITION;
    use defaria_core::{
        content::{block, fixture},
        hotbar::HotbarPlugin,
        inventory::ItemStack,
        net::{ClientLink, Input, link},
        physics::Body,
        player::{Controls, EYE_HEIGHT, Motion, Player},
        testing::KIT_COUNT as STARTING_COUNT,
        use_action::UseActionPlugin,
    };

    /// A server with a client joined, and everything it was sent until it
    /// was told it's settled.
    fn server() -> (App, ClientLink, Vec<ServerMessage>) {
        let mut app = world_app(fixture().clone())
            .plugins((
                ServerNetPlugin,
                BlockEntityPlugin,
                InventoryPlugin,
                HotbarPlugin,
                GameModePlugin,
                MiningPlugin,
                UseActionPlugin,
            ))
            .build();
        let (mut client, server) = link();
        app.world_mut().resource_mut::<Incoming>().0.push(Joining {
            id: PlayerId([1; 32]),
            name: "Tester".into(),
            link: server,
            in_process: false,
        });
        let sent = until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::Settled(Some(_)))
        });
        (app, client, sent)
    }

    #[test]
    fn another_loader_exploring_doesnt_hold_up_an_arrival() {
        let (mut app, mut client, _) = server();
        let player = the_player(&mut app);
        let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
        let center = connection.center.unwrap();
        // Ask again for the loading report while a distant player keeps
        // opening up new terrain. The first player's view is complete.
        connection.settled = None;
        let other = app.world_mut().spawn(ChunkLoader::default()).id();
        for step in 1..=5 {
            app.world_mut()
                .get_mut::<Transform>(other)
                .unwrap()
                .translation = Vec3::X * (step * 1000) as f32;
            app.update();
            client.receive();
        }
        assert!(!app.world().resource::<StreamingStatus>().settled);
        assert_eq!(
            app.world().get::<Connection>(player).unwrap().settled,
            Some(Some(center))
        );
    }

    /// Given its distances again, a server says what's loaded though it's
    /// as it was: a client that changed them there and back between two of
    /// its frames trusts nothing it heard before.
    #[test]
    fn whats_loaded_is_said_again_when_the_distances_are_set() {
        let (mut app, mut client, _) = server();
        let mut said = |app: &mut App| -> Vec<ServerMessage> {
            app.update();
            (client.receive().into_iter())
                .filter(|message| matches!(message, ServerMessage::Loaded { .. }))
                .collect()
        };
        // Whatever was still on its way.
        for _ in 0..5 {
            said(&mut app);
        }
        assert_eq!(said(&mut app), []);
        let surface = app.world().resource::<StreamingSettings>().surface;
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .set_changed();
        let again = said(&mut app);
        assert!(
            matches!(again[..], [ServerMessage::Loaded { surface: said, .. }] if said == surface),
            "{again:?}"
        );
        assert_eq!(said(&mut app), []);
    }

    /// Chunks loaded already for another loader (a patch's) that are in
    /// the land a player loads are sent to its client, though where the
    /// land is was only known after it came: every chunk of the player's
    /// window that's loaded has been sent once it's settled.
    #[test]
    fn land_loaded_already_is_sent_when_its_band_comes() {
        use crate::streaming::{ChunkLoader, Chunks};
        use defaria_core::streaming::{Reach, StreamingSettings};
        let settings = StreamingSettings {
            radius: 1,
            above: 1,
            below: 1,
            surface: 4,
            ..default()
        };
        let center = ChunkCoord::split(START_POSITION.floor().as_ivec3()).0.0;
        let mut app = world_app(fixture().clone())
            .plugins((
                ServerNetPlugin,
                BlockEntityPlugin,
                InventoryPlugin,
                HotbarPlugin,
                GameModePlugin,
                MiningPlugin,
                UseActionPlugin,
            ))
            .resource(settings.clone())
            .build();
        // A patch beside where the player starts, over the land below.
        for y in -4..=0 {
            let at = ((center + IVec3::new(3, y * 2, 0)) * 16 + 8).as_vec3();
            app.world_mut().spawn((
                ChunkLoader::patch(Reach::round(1)),
                Transform::from_translation(at),
                GlobalTransform::from_translation(at),
            ));
        }
        crate::testing::settle(&mut app);
        let (mut client, server) = link();
        app.world_mut().resource_mut::<Incoming>().0.push(Joining {
            id: PlayerId([1; 32]),
            name: "Tester".into(),
            link: server,
            in_process: false,
        });
        let sent = until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::Settled(Some(_)))
        });
        let sent: HashSet<IVec3> = (sent.iter())
            .filter_map(|message| match message {
                ServerMessage::Chunk { coord, .. } => Some(coord.0),
                _ => None,
            })
            .collect();
        let map = app.world().resource::<ChunkMap>();
        let window = (app.world().resource::<Chunks>()).player_window(settings.reach(), center);
        let missing: Vec<IVec3> = (window.into_iter())
            .filter(|&c| map.get(ChunkCoord(c)).is_some() && !sent.contains(&c))
            .collect();
        assert!(missing.is_empty(), "never sent: {missing:?}");

        // A budgeted connection sorts the surface and the player's box
        // together, even when they're more than 46340 chunks apart.
        client.backlog().set_budget(1000);
        let player = the_player(&mut app);
        let mut body = app.world_mut().get_mut::<Body>(player).unwrap();
        body.position.y = 1_000_000.0;
        app.update();
        app.update();
        assert_eq!(
            app.world()
                .get::<Connection>(player)
                .unwrap()
                .center
                .unwrap()
                .y,
            62500
        );
    }

    /// A joining player's client is told which chunks are under the land:
    /// on the chunk, or once the land around it is known if it came first
    /// (the box loads before the land's bands do). Once it's settled, the
    /// chunks told so are exactly those under the land.
    #[test]
    fn clients_are_told_which_chunks_are_under_the_land() {
        use crate::streaming::Chunks;
        use defaria_core::streaming::StreamingSettings;
        let settings = StreamingSettings {
            radius: 2,
            above: 1,
            below: 4,
            surface: 4,
            ..default()
        };
        let mut app = world_app(fixture().clone())
            .plugins((
                ServerNetPlugin,
                BlockEntityPlugin,
                InventoryPlugin,
                HotbarPlugin,
                GameModePlugin,
                MiningPlugin,
                UseActionPlugin,
            ))
            .resource(settings)
            .build();
        let (mut client, server) = link();
        app.world_mut().resource_mut::<Incoming>().0.push(Joining {
            id: PlayerId([1; 32]),
            name: "Tester".into(),
            link: server,
            in_process: false,
        });
        let sent = until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::Settled(Some(_)))
        });
        let mut chunks = HashSet::new();
        let mut told = HashSet::new();
        let mut later = 0;
        for message in &sent {
            match message {
                ServerMessage::Chunk {
                    coord,
                    under_the_land,
                    ..
                } => {
                    chunks.insert(coord.0);
                    if *under_the_land {
                        told.insert(coord.0);
                    }
                }
                ServerMessage::UnderTheLand(coord, true) => {
                    assert!(chunks.contains(&coord.0), "told before it came: {coord:?}");
                    told.insert(coord.0);
                    later += 1;
                }
                _ => {}
            }
        }
        let streamed = app.world().resource::<Chunks>();
        let under: HashSet<IVec3> = (chunks.iter().copied())
            .filter(|&coord| streamed.under_the_land(coord) == Some(true))
            .collect();
        assert!(!under.is_empty(), "the box reaches under the land");
        assert!(later > 0, "some came before the land around them was known");
        assert_eq!(told, under);
    }

    /// Increasing the view distance in place sends the ring
    /// it takes in, though those chunks were loaded already for another
    /// loader; narrowing drops them from the client again.
    #[test]
    fn a_box_widening_in_place_sends_its_ring() {
        use crate::streaming::ChunkLoader;
        use defaria_core::streaming::{Reach, StreamingSettings};
        let settings = StreamingSettings {
            radius: 1,
            above: 1,
            below: 1,
            surface: 0,
            ..default()
        };
        // Past the narrow box and the margin chunks stay loaded in.
        assert!(1 + settings.unload_margin < 4);
        let center = ChunkCoord::split(START_POSITION.floor().as_ivec3()).0.0;
        let ring = center + IVec3::new(4, 0, 0);
        let mut app = world_app(fixture().clone())
            .plugins((
                ServerNetPlugin,
                BlockEntityPlugin,
                InventoryPlugin,
                HotbarPlugin,
                GameModePlugin,
                MiningPlugin,
                UseActionPlugin,
            ))
            .resource(settings)
            .build();
        // Another loader keeps the ring loaded all along.
        let at = (ring * 16 + 8).as_vec3();
        app.world_mut().spawn((
            ChunkLoader::patch(Reach::round(0)),
            Transform::from_translation(at),
            GlobalTransform::from_translation(at),
        ));
        crate::testing::settle(&mut app);
        let (mut client, server) = link();
        app.world_mut().resource_mut::<Incoming>().0.push(Joining {
            id: PlayerId([1; 32]),
            name: "Tester".into(),
            link: server,
            in_process: false,
        });
        let sent = until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::Settled(Some(_)))
        });
        let ring_sent = |message: &ServerMessage| matches!(message, ServerMessage::Chunk { coord, .. } if coord.0 == ring);
        assert!(!sent.iter().any(ring_sent), "out of the narrow box");
        app.world_mut().resource_mut::<StreamingSettings>().radius = 4;
        until(&mut app, &mut client, ring_sent);
        app.world_mut().resource_mut::<StreamingSettings>().radius = 1;
        until(
            &mut app,
            &mut client,
            |message| matches!(message, ServerMessage::Unload(coord) if coord.0 == ring),
        );
    }

    /// Updates the app until the client is sent a message `done` says is
    /// the one, and returns everything sent up to it.
    fn until(
        app: &mut App,
        client: &mut ClientLink,
        done: impl Fn(&ServerMessage) -> bool,
    ) -> Vec<ServerMessage> {
        let mut sent = Vec::new();
        for _ in 0..3000 {
            app.update();
            crate::streaming::finish_loads(app.world_mut());
            for message in client.receive() {
                let last = done(&message);
                sent.push(message);
                if last {
                    return sent;
                }
            }
        }
        panic!("never sent; sent {} messages", sent.len());
    }

    fn the_player(app: &mut App) -> Entity {
        app.world_mut()
            .query_filtered::<Entity, With<Connection>>()
            .single(app.world())
            .unwrap()
    }

    /// The chunks among `messages`.
    fn chunks_in(messages: &[ServerMessage]) -> Vec<IVec3> {
        (messages.iter())
            .filter_map(|message| match message {
                ServerMessage::Chunk { coord, .. } => Some(coord.0),
                _ => None,
            })
            .collect()
    }

    /// While the network is behind with a client's chunks, new ones are
    /// held back, and it isn't told it's settled; with room for a chunk at
    /// a time, one goes each frame; once it catches up, the rest go, the
    /// same chunks as with no budget, and then it's settled.
    #[test]
    fn chunks_wait_while_the_network_is_behind() {
        let (_, _, unlimited) = server();
        let mut expected = chunks_in(&unlimited);
        expected.sort_by_key(|c| (c.x, c.y, c.z));

        let mut app = world_app(fixture().clone())
            .plugins((
                ServerNetPlugin,
                BlockEntityPlugin,
                InventoryPlugin,
                HotbarPlugin,
                GameModePlugin,
                MiningPlugin,
                UseActionPlugin,
            ))
            .build();
        let (mut client, server) = link();
        // A budget of a byte, all of it taken: no room.
        client.backlog().set_budget(1);
        client.backlog().carried(0, 1);
        app.world_mut().resource_mut::<Incoming>().0.push(Joining {
            id: PlayerId([1; 32]),
            name: "Tester".into(),
            link: server,
            in_process: false,
        });
        let mut sent = Vec::new();
        for _ in 0..30 {
            app.update();
            crate::streaming::finish_loads(app.world_mut());
            sent.extend(client.receive());
        }
        assert!(chunks_in(&sent).is_empty(), "sent chunks while behind");
        // Even when the chunks wait, the fog can already hear how much
        // is loaded. It must know which visit that report belongs to.
        let mut bulk = sent.iter().filter(|message| message.bulk());
        assert!(matches!(
            bulk.next(),
            Some(ServerMessage::ChunksOf { visit: 0 })
        ));
        assert!(bulk.any(|message| matches!(message, ServerMessage::Loaded { .. })));
        // The rest goes meanwhile.
        assert!((sent.iter()).any(|message| matches!(message, ServerMessage::PlayerState(_))));
        assert!(!(sent.iter()).any(|message| matches!(message, ServerMessage::Settled(Some(_)))));

        // Room for one: one a frame.
        client.backlog().written(1);
        for _ in 0..5 {
            app.update();
            let now = client.receive();
            assert_eq!(chunks_in(&now).len(), 1);
            assert!(
                !(now.iter()).any(|message| matches!(message, ServerMessage::Settled(Some(_))))
            );
            sent.extend(now);
        }

        // Caught up: the rest.
        client.backlog().set_budget(0);
        sent.extend(until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::Settled(Some(_)))
        }));
        let mut got = chunks_in(&sent);
        got.sort_by_key(|c| (c.x, c.y, c.z));
        assert_eq!(got, expected);
    }

    /// A client that joins is a player, and is sent every chunk in its
    /// range (each once), what it carries, and then that it's settled.
    #[test]
    fn a_client_joins_and_is_sent_its_range() {
        let (mut app, _client, sent) = server();
        let player = the_player(&mut app);
        let center = ChunkCoord::split((START_POSITION).floor().as_ivec3()).0.0;
        let settings = app.world().resource::<StreamingSettings>().clone();
        let mut chunks = HashSet::new();
        for message in &sent {
            if let ServerMessage::Chunk { coord, .. } = message {
                assert!(chunks.insert(coord.0), "{coord:?} sent twice");
            }
        }
        let streamed = app.world().resource::<crate::streaming::Chunks>();
        let window: HashSet<IVec3> = (streamed.player_window(settings.reach(), center))
            .into_iter()
            .collect();
        assert_eq!(chunks, window);
        let state = sent.iter().find_map(|message| match message {
            ServerMessage::PlayerState(state) => Some(state),
            _ => None,
        });
        let state = state.expect("its state was sent");
        let stone = fixture().default_item("fixture:stone").unwrap();
        assert_eq!(state.inventory.count(stone), STARTING_COUNT);
        // New players start in survival.
        assert_eq!(state.game_mode, GameMode::Survival);
        assert!(app.world().get::<Player>(player).is_some());
    }

    /// A player who joins while already playing (their game stopped
    /// without saying so, or it's a second copy) takes over: one player,
    /// on the new connection, and the old one's closed.
    #[test]
    fn a_player_joining_again_takes_over() {
        let (mut app, mut first, _) = server();
        let (mut second, link) = link();
        app.world_mut().resource_mut::<Incoming>().0.push(Joining {
            id: PlayerId([1; 32]),
            name: "Tester".into(),
            link,
            in_process: false,
        });
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<&Connection>().iter(world).count(), 1);
        first.receive();
        assert!(first.is_closed());
        second.receive();
        assert!(!second.is_closed());
    }

    /// Two connections with one id at once: one player, on the later one.
    #[test]
    fn two_joining_at_once_as_one_player_are_one() {
        let (mut app, _client, _) = server();
        let id = PlayerId([2; 32]);
        let (mut earlier, first) = link();
        let (mut later, second) = link();
        for link in [first, second] {
            app.world_mut().resource_mut::<Incoming>().0.push(Joining {
                id,
                name: "Twice".into(),
                link,
                in_process: false,
            });
        }
        app.update();
        let world = app.world_mut();
        let ids: Vec<PlayerId> = world
            .query_filtered::<&PlayerId, With<Connection>>()
            .iter(world)
            .copied()
            .collect();
        assert_eq!(ids.iter().filter(|playing| **playing == id).count(), 1);
        earlier.receive();
        assert!(earlier.is_closed());
        later.receive();
        assert!(!later.is_closed());
    }

    /// An input of a step `tick`, holding `controls`, putting the player
    /// at `teleport` first if given.
    fn input(tick: u32, controls: Controls, teleport: Option<Motion>) -> Input {
        Input {
            tick,
            controls,
            look: Look::default(),
            teleport,
        }
    }

    /// A player put somewhere by its client (a scenario's `camera`) is put
    /// there on the server too, and the chunks around its new place are
    /// sent and those left behind dropped.
    #[test]
    fn a_teleport_moves_the_player_and_its_range() {
        let (mut app, mut client, _) = server();
        let player = the_player(&mut app);
        // Waiting to be put on the ground: put elsewhere, it stays there.
        app.world_mut()
            .entity_mut(player)
            .insert(crate::spawn::PlaceOnGround);
        let feet = DVec3::new(4064.5, 56.0 - EYE_HEIGHT, 92.5);
        let motion = Motion {
            feet,
            velocity: DVec3::ZERO,
            on_ground: false,
            flying: true,
            lift_airborne: false,
            lift_credit: 0,
            jump_held: false,
            buffered_jump: 0,
            lift_available: None,
            noclip: false,
            sneaking: false,
            sprinting: false,
            swimming: false,
            eye_height: EYE_HEIGHT,
        };
        client.send(ClientMessage::Inputs {
            inputs: vec![input(1, Controls::default(), Some(motion))],
            made_after: 0,
        });
        let far = ChunkCoord::split(IVec3::new(4064, 56, 92)).0;
        // Settled around where it went, not where it was.
        let sent = until(&mut app, &mut client, |message| {
            *message == ServerMessage::Settled(Some(far.0))
        });
        assert_eq!(app.world().get::<Body>(player).unwrap().position, feet);
        assert!(
            (app.world())
                .get::<crate::spawn::PlaceOnGround>(player)
                .is_none()
        );
        for message in &sent {
            if let ServerMessage::Settled(Some(around)) = message {
                assert_eq!(*around, far.0, "settled around where it was");
            }
        }
        assert!(sent.iter().any(|message| matches!(
            message,
            ServerMessage::Moved { tick: 1, motion } if motion.feet == feet
        )));
        assert!(
            sent.iter().any(
                |message| matches!(message, ServerMessage::Chunk { coord, .. } if *coord == far)
            )
        );
        let home = ChunkCoord::split(START_POSITION.floor().as_ivec3()).0;
        assert!(sent.contains(&ServerMessage::Unload(home)));
    }

    /// A player who moves while the network is behind holds back only the
    /// chunks new to its range, never those it has, and gets them once
    /// there's room.
    #[test]
    fn moving_while_behind_holds_back_only_new_chunks() {
        let (mut app, mut client, _) = server();
        client.backlog().set_budget(1);
        client.backlog().carried(0, 1);
        let feet = DVec3::new(64.5 + 16.0, 56.0 - EYE_HEIGHT, 92.5);
        let motion = Motion {
            feet,
            velocity: DVec3::ZERO,
            on_ground: false,
            flying: true,
            lift_airborne: false,
            lift_credit: 0,
            jump_held: false,
            buffered_jump: 0,
            lift_available: None,
            noclip: false,
            sneaking: false,
            sprinting: false,
            swimming: false,
            eye_height: EYE_HEIGHT,
        };
        client.send(ClientMessage::Inputs {
            inputs: vec![input(1, Controls::default(), Some(motion))],
            made_after: 0,
        });
        let mut sent = Vec::new();
        for _ in 0..30 {
            app.update();
            crate::streaming::finish_loads(app.world_mut());
            sent.extend(client.receive());
        }
        assert!(chunks_in(&sent).is_empty());
        let connection = app
            .world_mut()
            .query::<&Connection>()
            .single(app.world())
            .unwrap();
        assert!(connection.held_back() > 0);
        assert!(
            (connection.waiting.iter()).all(|coord| !connection.sent.contains(coord)),
            "held back chunks it has"
        );

        client.backlog().set_budget(0);
        until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::Settled(Some(_)))
        });
    }

    /// A teleport out of the world, or to no place at all, is ignored:
    /// the player stays where it was, and streaming and terrain
    /// generation never see the place.
    #[test]
    fn a_teleport_out_of_the_world_is_ignored() {
        let (mut app, mut client, _) = server();
        let player = the_player(&mut app);
        let before = app.world().get::<Body>(player).unwrap().position;
        let away = |feet| Motion {
            feet,
            velocity: DVec3::ZERO,
            on_ground: false,
            flying: true,
            lift_airborne: false,
            lift_credit: 0,
            jump_held: false,
            buffered_jump: 0,
            lift_available: None,
            noclip: false,
            sneaking: false,
            sprinting: false,
            swimming: false,
            eye_height: EYE_HEIGHT,
        };
        let inputs = [
            DVec3::splat(1e30),
            DVec3::new(f64::NAN, 0.0, 0.0),
            DVec3::new(0.0, 0.0, defaria_core::player::WORLD_LIMIT + 1.0),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, feet)| input(i as u32 + 1, Controls::default(), Some(away(feet))))
        .collect();
        client.send(ClientMessage::Inputs {
            inputs,
            made_after: 0,
        });
        for _ in 0..30 {
            app.update();
            crate::streaming::finish_loads(app.world_mut());
        }
        let after = app.world().get::<Body>(player).unwrap().position;
        assert!(after.is_finite() && after.distance(before) < 1.0, "{after}");
    }

    /// Each input is a step of the player, applied once however often it's
    /// sent, and the client is told the last applied and where it left the
    /// player.
    #[test]
    fn inputs_step_the_player_once_each() {
        let (mut app, mut client, _) = server();
        let player = the_player(&mut app);
        // A step a frame, as the client makes them.
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            defaria_core::physics::STEP,
        ));
        app.update();
        let start = app.world().get::<Body>(player).unwrap().position;
        let forward = Controls {
            forward: 1.0,
            ..default()
        };
        let mut moves = Vec::new();
        for tick in 1..=10 {
            // Every input not yet confirmed, as clients send them.
            let unconfirmed = (tick.max(3) - 2..=tick)
                .map(|tick| input(tick, forward, None))
                .collect();
            client.send(ClientMessage::Inputs {
                inputs: unconfirmed,
                made_after: tick - 1,
            });
            app.update();
            moves.extend(
                client
                    .receive()
                    .into_iter()
                    .filter_map(|message| match message {
                        ServerMessage::Moved { tick, motion } => Some((tick, motion)),
                        _ => None,
                    }),
            );
        }
        assert_eq!(moves.last().unwrap().0, 10);
        let applied = app.world().get::<PlayerInputs>(player).unwrap().applied();
        assert_eq!(applied, 10);
        let body = app.world().get::<Body>(player).unwrap();
        assert_ne!(body.position, start);
        assert_eq!(moves.last().unwrap().1.feet, body.position);
    }

    /// A client can't step its player faster than time passes: a flood of
    /// inputs is taken a frame's worth (and a burst) at a time.
    #[test]
    fn inputs_are_held_to_the_time_passing() {
        let (mut app, mut client, _) = server();
        let player = the_player(&mut app);
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            defaria_core::physics::STEP,
        ));
        app.update();
        let flood = (1..=600)
            .map(|tick| input(tick, Controls::default(), None))
            .collect();
        client.send(ClientMessage::Inputs {
            inputs: flood,
            made_after: 0,
        });
        app.update();
        let applied = app.world().get::<PlayerInputs>(player).unwrap().applied();
        assert!((1..=21).contains(&applied), "{applied} steps at once");
        for _ in 0..10 {
            app.update();
        }
        let later = app.world().get::<PlayerInputs>(player).unwrap().applied();
        // A step a frame, a frame a step.
        assert!((applied + 9..=applied + 11).contains(&later), "{later}");
    }

    /// An edit to a chunk the client has sends the chunk again.
    #[test]
    fn edits_in_range_are_sent() {
        let (mut app, mut client, _) = server();
        let pos = START_POSITION.floor().as_ivec3();
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                voxels.set(pos, block("stone"));
            })
            .unwrap();
        // (The chunks next to it are sent again too, as they're redrawn.)
        let (expected, local) = ChunkCoord::split(pos);
        let sent = until(
            &mut app,
            &mut client,
            |message| matches!(message, ServerMessage::ChunkChanged { coord, .. } if *coord == expected),
        );
        let Some(ServerMessage::ChunkChanged { chunk, .. }) = sent.last() else {
            unreachable!();
        };
        assert_eq!(chunk.at(local), block("stone"));
    }

    #[test]
    fn a_filter_change_reaches_clients_at_the_same_drawn_height() {
        use defaria_core::world::VoxelFluid;
        let (mut app, mut client, _) = server();
        app.init_resource::<FlowRedraws>();
        let pos = START_POSITION.floor().as_ivec3() + IVec3::Y;
        let (here, local) = ChunkCoord::split(pos);
        let water = |amount| VoxelFluid::of(block("water"), amount);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.set_fluid(pos, water(249)));
            })
            .unwrap();
        app.update();
        client.receive();
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                assert!(voxels.flow_fluid(pos, water(250)));
            })
            .unwrap();
        // No flow budget has been granted yet. A relight is already
        // due, so its message must include the new filter.
        let entity = app.world().resource::<ChunkMap>().get(here).unwrap();
        app.world_mut()
            .get_mut::<ChunkLight>(entity)
            .unwrap()
            .set_changed();
        app.update();
        assert!(app.world().resource::<FlowRedraws>().chunks.contains(&here));
        assert!(client.receive().iter().any(|message| matches!(message,
            ServerMessage::ChunkChanged { coord, chunk, light: Some(_) } if *coord == here && chunk.fluid_at(local) == water(250)
        )));
    }

    /// A relit border is sampled on both sides. While one chunk waits
    /// for flow, the wall next door still needs that light this frame.
    #[test]
    fn a_pending_flow_redraw_does_not_delay_border_light() {
        use defaria_core::world::VoxelFluid;

        let (mut app, mut client, _) = server();
        app.init_resource::<FlowRedraws>();
        let (wall_chunk, _) = ChunkCoord::split(START_POSITION.floor().as_ivec3());
        let wall = wall_chunk.origin() + IVec3::new(0, 11, 8);
        let (next, face) = ChunkCoord::split(wall - IVec3::X);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                voxels.set(wall, block("stone"));
            })
            .unwrap();
        app.update();
        client.receive();

        // Only the lamp's chunk is edited. Water in the next chunk
        // shouldn't require resending its geometry with the light.
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                voxels.flow_fluid(wall - IVec3::X * 8, Some(VoxelFluid::full(block("water"))));
                voxels.set(wall + IVec3::new(2, 2, 0), block("red_lamp"));
            })
            .unwrap();
        app.update();
        assert!(app.world().resource::<FlowRedraws>().chunks.contains(&next));
        let sent = client.receive();
        assert!(sent.iter().any(|message| matches!(message,
            ServerMessage::ChunkChanged { coord, light: Some(_), .. } if *coord == wall_chunk
        )));
        assert!(sent.iter().any(|message| matches!(message,
            ServerMessage::LightChanged { coord, light } if *coord == next && light.at(face).block()[0] > 0
        )));
    }

    /// A block's damage reaches the clients that have its chunk without
    /// the chunk being sent again; breaking it sends the chunk.
    #[test]
    fn damage_in_range_is_sent() {
        let (mut app, mut client, _) = server();
        let pos = START_POSITION.floor().as_ivec3();
        let edit = |app: &mut App, state: Option<defaria_core::content::BlockState>, damage| {
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    if let Some(state) = state {
                        voxels.set(pos, state);
                    }
                    voxels.set_damage(pos, damage);
                })
                .unwrap();
        };
        let changed =
            |message: &ServerMessage| matches!(message, ServerMessage::ChunkChanged { .. });
        edit(&mut app, Some(block("stone")), [0; 2]);
        until(&mut app, &mut client, changed);
        for _ in 0..20 {
            app.update();
        }
        client.receive();
        edit(&mut app, None, [500, 0]);
        let sent = until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::Damage { .. })
        });
        assert!(
            matches!(sent.last(), Some(ServerMessage::Damage { pos: at, damage }) if *at == pos && damage.map(|part| part.share) == [500, 0])
        );
        assert!(!sent.iter().any(changed), "only the damage");
        // A hit that only puts its mending off is sent as well.
        let first = match sent.last() {
            Some(ServerMessage::Damage { damage, .. }) => damage[0],
            _ => unreachable!(),
        };
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.hit(pos, 0, 500, 5.0))
            .unwrap();
        until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::Damage { damage: [part, _], .. }
                if part.share == 500 && part.mends_from > first.mends_from)
        });
    }

    /// Uses that arrive together are acted on one a frame, each once the
    /// player has been stepped through the input it came after, and only
    /// then is its edit answered.
    #[test]
    fn uses_wait_their_turn_and_their_input() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_systems(Update, take_uses);
        let (_client, server) = link();
        let using = |sneak| Use {
            eyes: Transform::default().into(),
            target: None,
            sneak,
            on_item: false,
        };
        let mut connection = Connection::new(server);
        connection.inbox = vec![
            ClientMessage::Use {
                using: using(false),
                tick: 0,
                edit: Some(1),
            },
            ClientMessage::Use {
                using: using(true),
                tick: 5,
                edit: Some(2),
            },
        ];
        let player = app
            .world_mut()
            .spawn((connection, UseAction::default(), PlayerInputs::default()))
            .id();
        let frame = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let action = world.get_mut::<UseAction>(player).unwrap().0.take();
            let mut connection = world.get_mut::<Connection>(player).unwrap();
            connection.inbox.clear();
            let edits = std::mem::take(&mut connection.edits);
            (action.map(|using| using.sneak), edits)
        };
        assert_eq!(frame(&mut app), (Some(false), vec![1]));
        // The second came after input 5, which hasn't been stepped.
        assert_eq!(frame(&mut app), (None, vec![]));
        app.world_mut()
            .get_mut::<PlayerInputs>(player)
            .unwrap()
            .set_applied(5);
        assert_eq!(frame(&mut app), (Some(true), vec![2]));
    }

    /// A slot is what the copy it names is, not what the client says it is,
    /// so nothing's placed that isn't carried.
    #[test]
    fn a_slot_naming_a_copy_is_what_the_copy_is() {
        let (mut app, mut client, _) = server();
        let player = the_player(&mut app);
        let pickaxe = fixture().default_item("fixture:pickaxe").unwrap();
        let glass = fixture().default_item("fixture:glass").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(fixture(), ItemStack::one(pickaxe));
        let copy = inventory.entries()[0].data.copy;
        assert!(copy.is_some());
        app.world_mut().entity_mut(player).insert((
            inventory,
            Hotbar::default(),
            GameMode::Survival,
        ));
        let mut slots = [None; HOTBAR_SLOTS];
        slots[2] = Some(SlotEdit {
            saw: None,
            item: Some(glass),
            copy,
        });
        client.send(ClientMessage::Hand {
            slots,
            active: Some(ActiveSlot(2)),
            change: 1,
        });
        app.update();
        let hotbar = app.world().get::<Hotbar>(player).unwrap();
        assert_eq!((hotbar.0[2], hotbar.copy(2)), (Some(pickaxe), copy));
    }

    /// Asking to switch the game mode switches it, and the client is sent
    /// its new state.
    #[test]
    fn the_game_mode_switches_when_asked() {
        let (mut app, mut client, _) = server();
        client.send(ClientMessage::ToggleGameMode);
        let sent = until(&mut app, &mut client, |message| {
            matches!(message, ServerMessage::PlayerState(_))
        });
        let Some(ServerMessage::PlayerState(state)) = sent.last() else {
            unreachable!();
        };
        // From survival, where new players start.
        assert_eq!(state.game_mode, GameMode::Creative);
    }

    /// A client that goes leaves: its player is gone.
    #[test]
    fn a_client_that_goes_leaves() {
        let (mut app, client, _) = server();
        drop(client);
        app.update();
        app.update();
        let mut players = app.world_mut().query::<&Player>();
        assert_eq!(players.iter(app.world()).count(), 0);
    }

    /// A server that pauses with its players stops time while every player
    /// is paused, and starts it again when one isn't; one that doesn't
    /// (a dedicated server) never stops.
    #[test]
    fn the_game_pauses_while_every_player_is() {
        let (mut app, mut client, _) = server();
        app.insert_resource(PauseWithPlayers(true));
        client.send(ClientMessage::Paused(true));
        app.update();
        assert!(app.world().resource::<Time<Virtual>>().is_paused());
        client.send(ClientMessage::Paused(false));
        app.update();
        assert!(!app.world().resource::<Time<Virtual>>().is_paused());

        app.insert_resource(PauseWithPlayers(false));
        client.send(ClientMessage::Paused(true));
        app.update();
        assert!(!app.world().resource::<Time<Virtual>>().is_paused());
    }
}
