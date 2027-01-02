//! The messages between a server and its clients, and the links that carry
//! them. See "Multiplayer: a server app and client apps" in
//! `docs/decisions.md`.
//!
//! A server app owns the world: it generates, loads, simulates and saves
//! it, and decides everything. A client app draws what it's sent and sends
//! what its player does: what it pressed and where it looked each physics
//! step ([`ClientMessage::Inputs`]), and its intents (a use, holding the
//! break button, the hotbar). Single player runs both, in one process,
//! over a [`Link`] in memory; `quic` carries them over the network.
//!
//! Each message is reliable (it arrives, in order with the others of its
//! kind) or not ([`ClientMessage::reliable`]): what's sent again and again,
//! where only the newest matters, may be lost.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
    mpsc::{Receiver, Sender, TryRecvError, channel},
};

use bevy::prelude::*;

use crate::{
    block_entity::Value,
    cables::Cable,
    chat::{ChatLine, CommandReply},
    content::{BlockState, ItemState},
    crafting::CraftView,
    game_mode::GameMode,
    hotbar::{ActiveSlot, HOTBAR_SLOTS, Hotbar, SlotEdit},
    inventory::{Inventory, ItemStack},
    light::ChunkLight,
    line_view::LineView,
    looked_at::LookedAt,
    machine::{Burning, EnergyBuffer, MachineActive, MachineStatus, Orders, Slots, Tanks},
    player::{Controls, Look, Motion},
    recipe::RecipeProgress,
    replication::{EntityPose, Kind, Pose},
    stats::Stats,
    use_action::Use,
    world::{Chunk, ChunkCoord},
    worn::Worn,
};

/// What a client sends its server.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ClientMessage {
    /// The player's inputs for the physics steps the server hasn't said
    /// it's applied yet, oldest first. Each is sent until the server says
    /// it's applied it ([`ServerMessage::Moved`]), so losing some of these
    /// loses nothing. `made_after` is the newest input the client sent
    /// before: those after it were made in the frame it sent these, and
    /// came out together because of its frame, not the network.
    Inputs { inputs: Vec<Input>, made_after: u32 },
    /// The player used something (right click), as `use_action` acts on,
    /// after its input `tick` (the server waits until it's stepped the
    /// player that far, so it acts on the use where the client did).
    /// `edit` numbers the block the client placed at once, predicting the
    /// server would ([`ServerMessage::EditDone`] answers it).
    Use {
        using: Use,
        tick: u32,
        edit: Option<u32>,
    },
    /// Whether the player holds the break button ([`Mining::holding`]).
    Mining(bool),
    /// Whether the player holds the use button
    /// ([`HoldingUse`](crate::use_action::HoldingUse)).
    HoldingUse(bool),
    /// Whether mining switches the player to a tool that works (their
    /// `switch_tools` setting): as it joins, and when it changes.
    SwitchTools(crate::settings::ToolSwitch),
    /// The player's `change`th edit, counted from 1, which
    /// [`PlayerState::hand`] answers. Sending only what changed preserves
    /// pickups and tool switches the client hasn't heard about yet.
    Hand {
        /// `None` leaves the slot alone.
        slots: [Option<SlotEdit>; HOTBAR_SLOTS],
        active: Option<ActiveSlot>,
        change: u32,
    },
    /// Switch between creative and survival.
    ToggleGameMode,
    /// Move items between the player and the creative catalog, or between
    /// the player and the machine whose screen is open.
    Transfer(Transfer),
    /// The player closed the screen it had open, of the machine or launch
    /// pad's controls at this voxel.
    CloseScreen(IVec3),
    /// Edit one face of the open wrench panel, or reset all its faces.
    SetSide {
        pos: IVec3,
        change: Option<crate::machine::sides::Side>,
    },
    /// Tell the machine at this voxel, whose screen is open, what to do
    /// with items.
    Order {
        pos: IVec3,
        order: crate::machine::Order,
    },
    /// Launch from the controller the player has open. Everything aboard and
    /// the cost are decided on the server.
    Launch {
        control: IVec3,
        to: String,
        aim: IVec3,
    },
    /// If the landing area filled up in flight, try another point on the same planet.
    LandNear(IVec3),
    /// The player paused (its pause menu is open), or stopped.
    Paused(bool),
    /// How many levels of distant land (`far`) the player wants drawn: 0
    /// for none. The server answers with [`ServerMessage::FarLevels`].
    DistantLand(u8),
    /// A mod's client script sent its server's scripts a message
    /// (`net.send`, see `script::channel`).
    Script(ScriptMessage),
    /// The player said this to everyone (see `chat`).
    Chat(String),
    /// The player ran a server command: the line, without its `/` (see
    /// `defaria_server::command`), and an id the client picks. The server
    /// answers each with a [`ServerMessage::CommandReply`] of that id.
    Command { id: u32, line: String },
    /// Make a hand recipe (`crafting`) up to `count` times, by its id,
    /// making its missing ingredients first: as many as the player's items
    /// allow. None of `keep` is used, in the recipe or what's made first
    /// (at most [`crafting::MAX_KEEP`](crate::crafting::MAX_KEEP) kinds).
    Craft {
        recipe: String,
        count: u32,
        keep: Vec<crate::content::ItemState>,
    },
    /// Cancel the job of the player's crafting queue numbered `job`
    /// ([`CraftView::id`]): its last recipe asked for, or with `all`
    /// every one; what they took is given back.
    CancelCraft { job: u32, all: bool },
    /// The player, dead, asks to play again, where players respawn
    /// ([`ServerMessage::Died`]).
    Respawn,
    /// Throw this many of this kind of item out in front of the player,
    /// from its inventory (in creative, from nowhere if it has none), as a
    /// dropped item (see `dropped_item`).
    Drop(ItemStack),
    /// Destroy this many of exactly this kind of item from the player's
    /// inventory, for good, as they confirmed when they had `of` of them:
    /// with fewer now, none (see `inventory::trash` on the server).
    Trash { stack: ItemStack, of: u32 },
    /// Change the parts of a tool the player carries (see `tool_parts`).
    ChangeParts(crate::tool_parts::PartsChange),
    /// Put on something the player carries, or take something off (see
    /// `worn`).
    Wear(crate::worn::WearChange),
}

impl ClientMessage {
    /// Whether it must arrive: all but [`ClientMessage::Inputs`], which are
    /// sent again until they're applied.
    pub fn reliable(&self) -> bool {
        !matches!(self, ClientMessage::Inputs { .. })
    }
}

/// A player's input for one physics step: what it pressed and which way it
/// looked, numbered from 1 in the order they're stepped.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Input {
    pub tick: u32,
    pub controls: Controls,
    pub look: Look,
    /// Where the player was put before this step, if it was (a scenario's
    /// `camera`): the server puts it there too.
    pub teleport: Option<Motion>,
}

/// A move of items the player asks for, from a screen.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Transfer {
    /// Up to `count` of `kind` from the creative catalog to the player
    /// (`to_player`) or back.
    Catalog {
        kind: ItemStack,
        count: u32,
        to_player: bool,
    },
    /// Up to `count` of `kind` from the player into the open machine, into
    /// slot group `first` first if one's chosen
    /// (`machine::exchange::into_machine_from`).
    IntoMachine {
        kind: ItemStack,
        count: u32,
        first: Option<usize>,
    },
    /// Drag within the open machine, only to the specified group.
    WithinMachine {
        pos: IVec3,
        group: usize,
        index: usize,
        stack: ItemStack,
        to: usize,
    },
    /// Take up to `stack.count` if the slot still holds that kind.
    /// Bind the shortcut only if something reached the pack.
    OutOfMachine {
        group: usize,
        index: usize,
        stack: ItemStack,
        bind: Option<Bind>,
    },
    /// Everything in slot group `group`, as much of it as the player can
    /// carry.
    AllOutOfMachine { group: usize },
}

/// The hotbar slot what's taken out of a machine goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bind {
    pub slot: usize,
    /// What the client showed there ([`SlotEdit::saw`]).
    pub saw: Option<ItemState>,
}

/// Current biome on the local player. The id identifies the actual file
/// selected by this world's generator, independently of discovery history.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[reflect(Component)]
pub struct Region {
    pub planet: String,
    pub id: String,
    pub name: String,
}

/// What a server sends a client.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ServerMessage {
    /// A chunk in the client's range, whole: its blocks, fluid and light.
    Chunk {
        coord: ChunkCoord,
        chunk: Chunk,
        light: ChunkLight,
        /// Below the visible surface band, including cave layers.
        under_the_land: bool,
    },
    /// A chunk's blocks or fluid changed visibly. Any change to its
    /// light travels in the same message so it reaches the same frame.
    ChunkChanged {
        coord: ChunkCoord,
        chunk: Chunk,
        light: Option<ChunkLight>,
    },
    /// Only the chunk's light changed.
    LightChanged {
        coord: ChunkCoord,
        light: ChunkLight,
    },
    /// Updated when the land becomes known or an edit moves its surface.
    UnderTheLand(ChunkCoord, bool),
    /// A chunk left the client's range.
    Unload(ChunkCoord),
    /// A column of tiles of distant land in the client's range (see
    /// `far`): each tile's cells, each a block's state (and the sea's
    /// fluid) at its level of detail, and what's beside it.
    FarColumn(Vec<crate::far::TileCells>),
    /// A tile of distant land left the client's range.
    FarDrop(crate::far::Tile),
    /// How many levels of distant land the server sends the client: what
    /// it asked for ([`ClientMessage::DistantLand`]), at most what the
    /// server allows. At 0 the client drops every tile it has.
    FarLevels(u8),
    /// The client's player, as the server keeps it: what it carries, its
    /// hotbar and game mode.
    PlayerState(PlayerState),
    /// Look this way: where the player looked when they were saved, as
    /// they join. (Otherwise the client keeps its player's look.)
    Look(crate::player::Look),
    /// The block at `pos` is damaged as much as this, having been hit (see
    /// `mining`), and nothing else about its chunk changed. The client
    /// works out for itself how it mends from then on (see `mending`).
    Damage {
        pos: IVec3,
        damage: [crate::mending::PartDamage; 2],
    },
    /// The player's hit on `state`, at `pos`, did nothing, and why (see
    /// `mining`).
    HitBlocked {
        pos: IVec3,
        state: BlockState,
        why: crate::mining::Blocked,
    },
    /// One of the player's tools is as hot as this now, having worked (see
    /// `tool_heat`).
    ToolHeat(crate::tool_heat::ToolHeat),
    /// Something happened to a block in the client's range, to be shown
    /// (see `effect`).
    BlockEffect(crate::effect::BlockEffect),
    /// A mod's particle effect shows in the client's range (see
    /// `effect`).
    Particles(crate::effect::ParticlesAt),
    /// A sound heard in the client's range (see `effect`).
    Sound(crate::effect::SoundAt),
    /// Whether everything in the client's range is loaded and sent: the
    /// chunk (its player's eyes') the range was around, or `None` while
    /// it's still loading. The client is settled only once that's where
    /// its player is, so a server that hasn't yet heard where the player
    /// went (a teleport, or a player that has just joined) can't settle it
    /// early.
    Settled(Option<IVec3>),
    /// How far out around the chunk `around` (its player's eyes') the
    /// client has the terrain and cylinder interior, in chunks sideways.
    /// The top and bottom neighbour layers count toward `Settled` only.
    /// `far` says whether distant land is all sent.
    /// `surface` is how far out the server was loading the land then
    /// (`StreamingSettings::surface`), which tells a word said before the
    /// player changed that from one said since. Sent as any of it changes,
    /// and whenever the server's given another distance, after the chunks;
    /// the fog follows it.
    Loaded {
        around: IVec3,
        radius: f32,
        surface: i32,
        far: bool,
    },
    /// The server has acted on the use that carried this edit and the
    /// ones before it, and the chunks it changed were sent before this:
    /// the client's world is the server's there now. Sent with the chunks,
    /// so it comes after them.
    EditDone(u32),
    /// Where the server has the client's player after the last of its
    /// inputs it's applied (tick 0 for none yet): what the client predicted
    /// from it is checked against this. Not reliable: it's sent again as
    /// the player moves.
    Moved { tick: u32, motion: Motion },
    /// Open the screen of the machine or launch pad's controls at this
    /// voxel, in this state.
    /// With a side, open the wrench panel highlighting the face clicked.
    OpenScreen {
        pos: IVec3,
        state: BlockState,
        side: Option<crate::content::Direction>,
    },
    /// The open wrench panel's settings, initially and whenever they change.
    Sides {
        state: BlockState,
        settings: crate::machine::sides::Sides,
    },
    /// What the machine whose screen is open holds, when it changes.
    MachineContents(MachineContents),
    /// What the ship on the pad whose screen is open adds up to, when it
    /// changes (see `ship`).
    Ship(crate::ship::ShipReport),
    /// Hold the last view of the launch site until the next planet arrives.
    LiftOff {
        control: Option<IVec3>,
        to: String,
        seconds: f32,
        visit: u32,
    },
    /// The destination no longer has room for this passenger's ship.
    LandingBlocked {
        visit: u32,
        aim: IVec3,
        suggested: IVec3,
    },
    /// The machine's or ship's screen closed (what it's of went).
    CloseScreen,
    /// What the server knows of the block the player looks at, when it
    /// changes: `None` once that's nothing.
    LookedAt(Option<LookedAt>),
    /// The lines on what the player looks at while they hold what works on
    /// them (`line_view`), when it changes: `None` once there are none.
    LineView(Option<LineView>),
    /// Every cable with an end in a chunk the client has, when that
    /// changes, and the pole the player has picked with a wrench, to string
    /// one from.
    Cables {
        cables: Vec<Cable>,
        picked: Option<IVec3>,
    },
    /// A replicated entity (`replication`) came into the client's range:
    /// which (its id, for as long as it's in range), what kind, and where.
    Spawn { id: u64, kind: Kind, pose: Pose },
    /// A replicated entity left the client's range, or went.
    Despawn(u64),
    /// The light a replicated entity's hand gives off
    /// ([`HandLight`](crate::replication::HandLight)): sent after its
    /// [`ServerMessage::Spawn`] if it has any, and when it changes.
    HandLight {
        id: u64,
        light: crate::replication::HandLight,
    },
    /// Where the replicated entities in the client's range were at `time`
    /// (seconds of the server's clock), on the planet of `visit` (see
    /// [`ServerMessage::Planet`]). Not reliable: another follows soon, and
    /// one may come after the player has gone to another planet, whose
    /// clock is its own.
    Snapshot {
        visit: u32,
        time: f64,
        entities: Vec<EntityPose>,
    },
    /// A mod's server script sent this client's scripts a message
    /// (`net.send` or `net.broadcast`, see `script::channel`).
    Script(ScriptMessage),
    /// The network is dropping the client, and why (it fell too far
    /// behind): the last thing on its control stream before the
    /// connection closes, so the reason arrives even if the close is
    /// lost. `quic`'s own: the client's network end takes it, and the game
    /// never sees it.
    Dropped(String),
    /// A line of chat for the player: what someone said, or a notice.
    Chat(ChatLine),
    /// What a command the client sent answered (one each, by its id).
    CommandReply(CommandReply),
    /// The world's time ([`WorldTime`](crate::day::WorldTime)'s ticks):
    /// sent as the client joins, every second after, and at once when a
    /// command sets it. The client counts on from it in between.
    Time(u64),
    /// The world's planet, by id: sent as the client joins, which plays
    /// with that planet's sky, player's rules, kit and cracks
    /// (`Content::set_planet`), and as the player arrives on another.
    /// `visit` counts the planets the connection has been on, from 0, to
    /// tell this one's snapshots from the last one's.
    Planet { id: String, visit: u32 },
    /// Starts the chunks and loading reports of this visit, even if the
    /// first chunks have to wait. `Planet` comes on another stream over
    /// the network, so it can arrive before or after them.
    ChunksOf { visit: u32 },
    /// How hard it's raining (`weather::Weather::rain`, 0 for not at
    /// all): sent after `Planet` on each visit and whenever it changes.
    Weather(crate::weather::Weather),
    /// The player's crafting queue, first job first, when it changes
    /// (every network tick, while it's making something).
    Crafting(Vec<CraftView>),
    /// The player's stats (`stats`): as it joins, and when they change.
    Stats(Stats),
    /// Current coordinate label. An arrival may follow once the player settles.
    Biome(Option<Region>),
    /// One private title, combining simultaneous discoveries.
    Arrival { title: String, first: bool },
    /// The player's quests (`quest`): as it joins, and when they change.
    Quests(crate::quest::QuestLog),
    /// The clues the player has found (`clue`): as it joins, and when
    /// they change.
    Clues(crate::clue::ClueLog),
    /// Where the player's gravestones are on the planet (`grave`): as they
    /// come to it, and when one's made or gone.
    Graves(Vec<IVec3>),
    /// The player read a block that holds clue `id` (found just now or
    /// before): the client opens the journal at it.
    ReadClue(String),
    /// Something at the top of the player's screen, as a quest done is told:
    /// what happened, and to what. A script's (`player:notify`), or what
    /// came of putting something on. With `replaces`, it takes the place of
    /// one with the same heading.
    Notice {
        heading: String,
        title: String,
        replaces: bool,
    },
    /// The ids of the recipes the player knows (`recipe_knowledge`): as
    /// it joins, and when they change.
    KnownRecipes(Vec<String>),
    /// The player died, and how: the client shows it, and asks to
    /// [`ClientMessage::Respawn`]. Sent again as a dead player joins.
    Died(String),
}

impl ServerMessage {
    /// Whether it must arrive: all but [`ServerMessage::Moved`], which is
    /// sent again as things move, snapshots, and effects, which are only
    /// for show.
    pub fn reliable(&self) -> bool {
        !matches!(
            self,
            ServerMessage::Moved { .. }
                | ServerMessage::Snapshot { .. }
                | ServerMessage::BlockEffect(_)
                | ServerMessage::Particles(_)
                | ServerMessage::Sound(_)
        )
    }

    /// Whether it's one of the world's: chunks, their changes and drops,
    /// whether the client's settled, and its edits done (after the chunks
    /// they changed). Over the network these go on a stream of their own,
    /// and count towards the link's [`Backlog`].
    pub fn bulk(&self) -> bool {
        matches!(
            self,
            ServerMessage::ChunksOf { .. }
                | ServerMessage::Chunk { .. }
                | ServerMessage::ChunkChanged { .. }
                | ServerMessage::LightChanged { .. }
                | ServerMessage::Damage { .. }
                | ServerMessage::UnderTheLand(..)
                | ServerMessage::Unload(_)
                | ServerMessage::Settled(_)
                | ServerMessage::Loaded { .. }
                | ServerMessage::EditDone(_)
        )
    }
}

/// What a message counts towards its link's [`Backlog`]: about how many
/// bytes it takes to send, at most, for the world's messages
/// ([`ServerMessage::bulk`]), and nothing for the rest.
pub trait Weigh {
    fn weight(&self) -> usize;
}

impl Weigh for ServerMessage {
    fn weight(&self) -> usize {
        // What the voxels hold, before they're deflated: postcard writes
        // each state in no more bytes than it's kept in.
        const OVERHEAD: usize = 64;
        match self {
            ServerMessage::Chunk { chunk, light, .. } => {
                OVERHEAD
                    + chunk.voxels().heap_bytes()
                    + chunk.fluid_layer().heap_bytes()
                    + light.levels().heap_bytes()
            }
            ServerMessage::ChunkChanged { chunk, light, .. } => {
                OVERHEAD
                    + chunk.voxels().heap_bytes()
                    + chunk.fluid_layer().heap_bytes()
                    + light
                        .as_ref()
                        .map_or(0, |light| light.levels().heap_bytes())
            }
            ServerMessage::LightChanged { light, .. } => OVERHEAD + light.levels().heap_bytes(),
            message if message.bulk() => 16,
            _ => 0,
        }
    }
}

impl Weigh for ClientMessage {
    fn weight(&self) -> usize {
        0
    }
}

/// The parts of a player the server owns and its client shows.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlayerState {
    pub inventory: Inventory,
    pub worn: Worn,
    pub hotbar: Hotbar,
    pub active: ActiveSlot,
    /// The last of the client's own changes to those
    /// ([`ClientMessage::Hand`]) the server had taken. The client leaves
    /// alone a state from before its newest one, which would undo it; any
    /// other is what it has now.
    pub hand: u32,
    pub game_mode: GameMode,
}

impl PlayerState {
    /// Whether `other` would show and do the same: equal, and with the
    /// same copies of unique items.
    pub fn identical(&self, other: &PlayerState) -> bool {
        self == other
            && self.inventory.identical(&other.inventory)
            && self.worn.identical(&other.worn)
    }
}

/// What a machine holds, for its screen: each part it has.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct MachineContents {
    pub slots: Option<Slots>,
    pub tanks: Option<Tanks>,
    pub energy: Option<EnergyBuffer>,
    pub progress: Option<RecipeProgress>,
    pub active: Option<MachineActive>,
    pub burning: Option<Burning>,
    pub status: Option<MachineStatus>,
    pub orders: Option<Orders>,
}

impl MachineContents {
    /// A screen must also know when an equal item replaces a numbered copy.
    pub fn identical(&self, other: &Self) -> bool {
        self == other && self.copies().eq(other.copies())
    }

    fn copies(&self) -> impl Iterator<Item = Option<u64>> {
        self.slots
            .iter()
            .flat_map(|slots| &slots.0)
            .flat_map(|group| group.slots.iter().flatten())
            .map(|stack| stack.data.copy)
    }
}

/// A message from a mod's scripts on one side to the same mod's on the
/// other: on a `channel` the mod names, a plain value or none. See
/// `script::channel` for its limits.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScriptMessage {
    pub mod_id: String,
    pub channel: String,
    #[serde(with = "flat")]
    pub value: Option<Value>,
}

/// A plain value as a flat list of tokens, for [`ScriptMessage`]: decoding
/// a nested form would recurse as deep as the bytes say, so a client could
/// overflow the server's stack; this one is read back no deeper than
/// [`MAX_DEPTH`].
mod flat {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    use crate::block_entity::{MAX_DEPTH, Value};

    #[derive(Serialize, Deserialize)]
    enum Token {
        Bool(bool),
        Int(i64),
        Float(f64),
        Text(String),
        /// A list of this many values, which follow.
        List(u32),
        /// A table of this many entries, which follow: each a `Text` key,
        /// then its value.
        Table(u32),
    }

    fn flatten(value: &Value, out: &mut Vec<Token>) {
        match value {
            Value::Bool(b) => out.push(Token::Bool(*b)),
            Value::Int(n) => out.push(Token::Int(*n)),
            Value::Float(n) => out.push(Token::Float(*n)),
            Value::Text(text) => out.push(Token::Text(text.clone())),
            Value::List(items) => {
                out.push(Token::List(items.len() as u32));
                for item in items {
                    flatten(item, out);
                }
            }
            Value::Table(entries) => {
                out.push(Token::Table(entries.len() as u32));
                for (key, value) in entries {
                    out.push(Token::Text(key.clone()));
                    flatten(value, out);
                }
            }
        }
    }

    fn build(tokens: &mut std::vec::IntoIter<Token>, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err(format!("a value nests deeper than {MAX_DEPTH} tables"));
        }
        Ok(match tokens.next().ok_or("a value ends early")? {
            Token::Bool(b) => Value::Bool(b),
            Token::Int(n) => Value::Int(n),
            Token::Float(n) => Value::Float(n),
            Token::Text(text) => Value::Text(text),
            Token::List(len) => {
                // No more items than there are tokens left.
                let len = (len as usize).min(tokens.len());
                let mut items = Vec::with_capacity(len);
                for _ in 0..len {
                    items.push(build(tokens, depth + 1)?);
                }
                Value::List(items)
            }
            Token::Table(len) => {
                let mut entries = BTreeMap::new();
                for _ in 0..len {
                    let Some(Token::Text(key)) = tokens.next() else {
                        return Err("a table's key isn't text".into());
                    };
                    entries.insert(key, build(tokens, depth + 1)?);
                }
                Value::Table(entries)
            }
        })
    }

    pub fn serialize<S: Serializer>(
        value: &Option<Value>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let tokens = value.as_ref().map(|value| {
            let mut tokens = Vec::new();
            flatten(value, &mut tokens);
            tokens
        });
        tokens.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Value>, D::Error> {
        let Some(tokens) = Option::<Vec<Token>>::deserialize(deserializer)? else {
            return Ok(None);
        };
        let mut tokens = tokens.into_iter();
        let value = build(&mut tokens, 0).map_err(D::Error::custom)?;
        if tokens.len() > 0 {
            return Err(D::Error::custom("a value has more after it"));
        }
        Ok(Some(value))
    }
}

/// A table of plain values ([`ItemData`]'s), sent as [`flat`]'s tokens:
/// the network's codec can't read `Value`'s own form.
///
/// [`ItemData`]: crate::inventory::model::ItemData
pub(crate) mod flat_table {
    use std::collections::BTreeMap;

    use serde::{Deserializer, Serializer, de::Error};

    use crate::block_entity::Value;

    pub fn serialize<S: Serializer>(
        table: &Option<BTreeMap<String, Value>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        super::flat::serialize(&table.clone().map(Value::Table), serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<BTreeMap<String, Value>>, D::Error> {
        match super::flat::deserialize(deserializer)? {
            None => Ok(None),
            Some(Value::Table(table)) => Ok(Some(table)),
            Some(_) => Err(D::Error::custom("an item's data is a table")),
        }
    }
}

/// A message as bytes, for the network.
pub fn encode<T: serde::Serialize>(message: &T) -> Vec<u8> {
    postcard::to_allocvec(message).expect("messages always encode")
}

/// A message from its bytes, if they're one.
pub fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    postcard::from_bytes(bytes).map_err(|error| error.to_string())
}

/// One end of a connection: messages of `Out` go one way, `In` the other.
pub struct Link<Out, In> {
    send: Sender<Out>,
    // Behind a lock only so a link can be a component or resource, which
    // must be shareable between threads; one system at a time uses it.
    receive: Mutex<Receiver<In>>,
    closed: bool,
    backlog: Arc<Backlog>,
}

/// How far behind the network is with a link's world messages
/// ([`ServerMessage::bulk`]): about how many bytes of them wait to be
/// written to the client, and how many may wait before the server holds
/// back new chunks. Shared by both ends of a link. A message counts from
/// the moment the game sends it ([`Link::send`] adds its [`Weigh::weight`]
/// as pending), so nothing the game sent is missed while it waits in the
/// link; the network moves it from pending to queued (its real bytes) as
/// it takes it ([`Backlog::carried`]), and takes those off once they're
/// written ([`Backlog::written`]). A link in memory has no budget, so it's
/// never behind: its other end's [`Link::receive`] takes the weight off.
#[derive(Debug, Default)]
pub struct Backlog {
    /// Sent by the game, not yet taken by the network: their weights.
    pending: AtomicUsize,
    /// Taken by the network, not yet written: their bytes.
    queued: AtomicUsize,
    /// 0 for none.
    budget: AtomicUsize,
}

impl Backlog {
    /// Holds back new chunks once `bytes` of them are waiting.
    pub fn set_budget(&self, bytes: usize) {
        self.budget.store(bytes, Ordering::Relaxed);
    }

    /// A message of `weight` the network took, now `bytes` waiting for its
    /// writer. (Counted as queued before it stops being pending, so it's
    /// never counted nowhere.)
    pub fn carried(&self, weight: usize, bytes: usize) {
        self.queued.fetch_add(bytes, Ordering::SeqCst);
        self.taken(weight);
    }

    /// `bytes` that were waiting are written.
    pub fn written(&self, bytes: usize) {
        let _ = (self.queued).try_update(Ordering::SeqCst, Ordering::SeqCst, |queued| {
            Some(queued.saturating_sub(bytes))
        });
    }

    fn taken(&self, weight: usize) {
        if weight > 0 {
            let _ = (self.pending).try_update(Ordering::SeqCst, Ordering::SeqCst, |pending| {
                Some(pending.saturating_sub(weight))
            });
        }
    }

    /// How many bytes the network has taken and not yet written.
    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::SeqCst)
    }

    /// About how many bytes wait now, sent by the game or taken by the
    /// network.
    pub fn waiting(&self) -> usize {
        self.pending.load(Ordering::SeqCst) + self.queued.load(Ordering::SeqCst)
    }

    /// How many more bytes of new chunks may be sent now: unlimited with
    /// no budget.
    pub fn room(&self) -> usize {
        match self.budget.load(Ordering::Relaxed) {
            0 => usize::MAX,
            budget => budget.saturating_sub(self.waiting()),
        }
    }
}

/// The client's end of a link.
pub type ClientLink = Link<ClientMessage, ServerMessage>;
/// The server's end of a link.
pub type ServerLink = Link<ServerMessage, ClientMessage>;

/// A connection in memory, for a server in the same process: its client
/// end and its server end.
pub fn link() -> (ClientLink, ServerLink) {
    let (to_server, from_client) = channel();
    let (to_client, from_server) = channel();
    let backlog = Arc::new(Backlog::default());
    (
        Link {
            send: to_server,
            receive: Mutex::new(from_server),
            closed: false,
            backlog: backlog.clone(),
        },
        Link {
            send: to_client,
            receive: Mutex::new(from_client),
            closed: false,
            backlog,
        },
    )
}

impl<Out: Weigh, In: Weigh> Link<Out, In> {
    /// Sends a message, if the other end is still there.
    pub fn send(&mut self, message: Out) {
        let weight = message.weight();
        if weight > 0 {
            self.backlog.pending.fetch_add(weight, Ordering::SeqCst);
        }
        if self.send.send(message).is_err() {
            self.backlog.taken(weight);
            self.closed = true;
        }
    }

    /// The messages that have arrived, oldest first, no longer counted in
    /// the backlog.
    pub fn receive(&mut self) -> Vec<In> {
        let messages = self.receive_counted();
        self.backlog.taken(messages.iter().map(Weigh::weight).sum());
        messages
    }

    /// The messages that have arrived, oldest first, still counted in the
    /// backlog as pending: for the network's end, which says when each is
    /// [`Backlog::carried`].
    pub fn receive_counted(&mut self) -> Vec<In> {
        let mut messages = Vec::new();
        let receive = self.receive.get_mut().unwrap_or_else(|e| e.into_inner());
        loop {
            match receive.try_recv() {
                Ok(message) => messages.push(message),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.closed = true;
                    break;
                }
            }
        }
        messages
    }
}

impl<Out, In> Link<Out, In> {
    /// Whether the other end has gone.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// How far behind the network is with this link's world messages.
    pub fn backlog(&self) -> &Arc<Backlog> {
        &self.backlog
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looked_at::{
        Doing, FluidLine, FluidState, ItemLine, ItemLineState, MachineDoing, MachinePower,
        PowerLine, Supply,
    };
    use crate::worn::WearChange;

    #[test]
    fn a_link_carries_messages_both_ways_in_order() {
        let (mut client, mut server) = link();
        client.send(ClientMessage::Mining(true));
        client.send(ClientMessage::ToggleGameMode);
        assert_eq!(
            server.receive(),
            vec![ClientMessage::Mining(true), ClientMessage::ToggleGameMode]
        );
        assert!(server.receive().is_empty());
        server.send(ServerMessage::Settled(Some(IVec3::ONE)));
        assert_eq!(
            client.receive(),
            vec![ServerMessage::Settled(Some(IVec3::ONE))]
        );
    }

    #[test]
    fn a_link_knows_when_its_other_end_goes() {
        let (mut client, server) = link();
        drop(server);
        assert!(client.receive().is_empty());
        assert!(client.is_closed());
        client.send(ClientMessage::CloseScreen(IVec3::ZERO));
        assert!(client.is_closed());
    }

    /// A link in memory is never behind; one with a budget has room for
    /// what's left of it, shared by both ends.
    #[test]
    fn a_backlog_has_room_for_what_its_budget_leaves() {
        let (mut client, mut server) = link();
        assert_eq!(server.backlog().room(), usize::MAX);
        client.backlog().set_budget(100);
        client.backlog().carried(0, 30);
        assert_eq!(server.backlog().room(), 70);
        client.backlog().carried(0, 120);
        assert_eq!(server.backlog().room(), 0);
        client.backlog().written(150);
        assert_eq!(server.backlog().room(), 100);

        // World messages count from when they're sent, until they're
        // received (in memory), or carried and written (the network).
        let chunk = ServerMessage::Chunk {
            coord: ChunkCoord(IVec3::ZERO),
            chunk: Chunk::default(),
            light: ChunkLight::default(),
            under_the_land: false,
        };
        let weight = chunk.weight();
        assert!(weight > 0);
        assert_eq!(ServerMessage::CloseScreen.weight(), 0);
        server.send(chunk.clone());
        server.send(ServerMessage::CloseScreen);
        assert_eq!(server.backlog().waiting(), weight);
        assert_eq!(client.receive().len(), 2);
        assert_eq!(server.backlog().waiting(), 0);
        server.send(chunk);
        assert_eq!(client.receive_counted().len(), 1);
        assert_eq!(server.backlog().waiting(), weight);
        client.backlog().carried(weight, 10);
        assert_eq!(server.backlog().waiting(), 10);
        client.backlog().written(10);
        assert_eq!(server.backlog().waiting(), 0);
    }

    /// A message between scripts with every kind of plain value in it.
    fn script_message() -> ScriptMessage {
        use std::collections::BTreeMap;
        let mut table = BTreeMap::new();
        table.insert("n".into(), Value::Int(-3));
        table.insert("x".into(), Value::Float(0.25));
        table.insert(
            "list".into(),
            Value::List(vec![Value::Bool(true), Value::Text("two".into())]),
        );
        table.insert("empty".into(), Value::Table(BTreeMap::new()));
        ScriptMessage {
            mod_id: "test".into(),
            channel: "ping".into(),
            value: Some(Value::Table(table)),
        }
    }

    /// A value nested deeper than a script could make is refused, rather
    /// than read as deep as the bytes say.
    #[test]
    fn a_message_nested_too_deep_is_refused() {
        let mut value = Value::Int(1);
        for _ in 0..crate::block_entity::MAX_DEPTH {
            value = Value::List(vec![value]);
        }
        let message = |value| ScriptMessage {
            mod_id: "test".into(),
            channel: "c".into(),
            value: Some(value),
        };
        let fits = encode(&message(value.clone()));
        assert!(decode::<ScriptMessage>(&fits).is_ok());
        let deep = encode(&message(Value::List(vec![value])));
        assert!(decode::<ScriptMessage>(&deep).is_err());
    }

    /// Every kind of message comes back from its bytes as it went, and a
    /// chunk of one block (most chunks: air or rock) is a few bytes.
    #[test]
    fn messages_round_trip_through_bytes() {
        use crate::{
            content::{Direction, PortRole, block, fixture},
            inventory::ItemStack,
            machine::sides::{Side, Sides},
            tool_parts::PartsChange,
            world::{Chunk, ChunkCoord},
        };
        let mut chunk = Chunk::default();
        chunk.set(1, 2, 3, block("stone"));
        // Someone who comes later sees it damaged.
        chunk.set_damage_at(
            IVec3::new(1, 2, 3),
            [321, 0].map(crate::mending::PartDamage::lasting),
        );
        chunk.set_fluid_at(
            IVec3::new(4, 4, 4),
            crate::world::VoxelFluid::of(block("water"), 500),
            crate::content::FULL_FLUID,
        );
        let stone = fixture().default_item("fixture:stone").unwrap();
        let mut part = ItemStack::one(stone);
        (part.data.wear, part.data.copy) = (40, Some(9));
        let motion = Motion {
            feet: bevy::math::DVec3::new(1.5, -2.0, 1e6),
            velocity: bevy::math::DVec3::new(0.0, -3.0, 0.25),
            on_ground: false,
            flying: true,
            lift_airborne: false,
            lift_credit: 0,
            jump_held: false,
            buffered_jump: 0,
            lift_available: None,
            noclip: false,
            sneaking: false,
            sprinting: true,
            swimming: false,
            eye_height: 1.5,
        };
        let pose = Pose {
            feet: motion.feet,
            look: Look {
                yaw: 1.0,
                pitch: -0.5,
            },
            crouched: true,
            swimming: true,
        };
        let mut inventory = Inventory::new();
        inventory.add(fixture(), ItemStack::new(stone, 12));
        let change = Side {
            kind: fixture().network("fixture:item").unwrap(),
            face: Direction::East,
            source: Some((Direction::Up, PortRole::Input)),
        };
        let mut settings = Sides::default();
        assert!(settings.set(fixture().machine(block("crate")).unwrap(), change));
        let server = [
            ServerMessage::Chunk {
                coord: ChunkCoord(IVec3::new(-3, 2, 7)),
                chunk: chunk.clone(),
                light: ChunkLight::default(),
                under_the_land: true,
            },
            ServerMessage::ChunkChanged {
                coord: ChunkCoord(IVec3::ZERO),
                chunk,
                light: Some(ChunkLight::default()),
            },
            ServerMessage::Unload(ChunkCoord(IVec3::ONE)),
            ServerMessage::PlayerState(PlayerState {
                inventory,
                worn: Worn([("back".to_owned(), ItemStack::new(stone, 1))].into()),
                hotbar: Hotbar::default(),
                active: ActiveSlot(4),
                hand: 3,
                game_mode: GameMode::Survival,
            }),
            ServerMessage::Damage {
                pos: IVec3::new(1, 2, 3),
                damage: [30_000, 0].map(crate::mending::PartDamage::lasting),
            },
            ServerMessage::HitBlocked {
                pos: IVec3::new(1, 2, 3),
                state: block("stone"),
                why: crate::mining::Blocked::Level,
            },
            ServerMessage::ToolHeat(crate::tool_heat::ToolHeat {
                item: crate::content::ItemState(3),
                heat: 0.5,
                venting: 0.0,
                working: 0.1,
            }),
            ServerMessage::Settled(Some(IVec3::new(1, -2, 3))),
            ServerMessage::OpenScreen {
                side: None,
                pos: IVec3::new(9, 8, 7),
                state: block("stone"),
            },
            ServerMessage::OpenScreen {
                side: Some(Direction::East),
                pos: IVec3::Y,
                state: block("crate"),
            },
            ServerMessage::Sides {
                state: block("crate"),
                settings,
            },
            ServerMessage::MachineContents(MachineContents::default()),
            ServerMessage::LandingBlocked {
                visit: 9,
                aim: IVec3::Y,
                suggested: IVec3::X,
            },
            ServerMessage::LiftOff {
                control: Some(IVec3::Y),
                to: "example:port".into(),
                seconds: 4.,
                visit: 9,
            },
            ServerMessage::Ship(crate::ship::ShipReport {
                problems: vec![
                    crate::ship::Problem::ManySeats(2),
                    crate::ship::Problem::TooHeavy(33.5),
                    crate::ship::Problem::LifeSupport {
                        travellers: 2,
                        room: 1,
                    },
                ],
                stats: Some(crate::ship::ShipStats {
                    blocks: 50,
                    hull: 71.0,
                    ..default()
                }),
                fuels: vec!["fixture:water".into()],
            }),
            ServerMessage::CloseScreen,
            ServerMessage::LookedAt(None),
            ServerMessage::LookedAt(Some(LookedAt {
                pos: IVec3::new(9, 8, 7),
                doing: Doing::Machine(Box::new(MachineDoing {
                    items: vec![(crate::content::ItemState(3), 64)],
                    more_kinds: 2,
                    power: Some(MachinePower {
                        got: 330,
                        needed: 1000,
                        supply: Supply::Short,
                        ..default()
                    }),
                    ..default()
                })),
            })),
            ServerMessage::LookedAt(Some(LookedAt {
                pos: IVec3::new(9, 8, 7),
                doing: Doing::Wire(PowerLine {
                    limit: 680,
                    weakest: Some((IVec3::new(3, 8, 7), block("stone"))),
                    ..default()
                }),
            })),
            ServerMessage::LookedAt(Some(LookedAt {
                pos: IVec3::new(9, 8, 7),
                doing: Doing::Pipe(FluidLine {
                    state: FluidState::TooHot("fixture:lava".into()),
                    limit: 1000,
                    ..default()
                }),
            })),
            ServerMessage::LookedAt(Some(LookedAt {
                pos: IVec3::new(9, 8, 7),
                doing: Doing::Tube(ItemLine {
                    state: ItemLineState::Stuck(crate::content::ItemState(3), IVec3::new(3, 8, 7)),
                    limit: 2.5,
                    ..default()
                }),
            })),
            ServerMessage::Moved { tick: 7, motion },
            ServerMessage::Spawn {
                id: 42,
                kind: Kind::Player,
                pose,
            },
            ServerMessage::Snapshot {
                visit: 2,
                time: 12.5,
                entities: vec![EntityPose { id: 42, pose }],
            },
            ServerMessage::Despawn(42),
            ServerMessage::HandLight {
                id: 42,
                light: crate::replication::HandLight::Single([14, 12, 8]),
            },
            ServerMessage::Script(script_message()),
            ServerMessage::Dropped("why".into()),
            ServerMessage::Chat(crate::chat::ChatLine {
                kind: crate::chat::ChatKind::Said,
                from: Some("Ada".into()),
                text: "hello".into(),
            }),
            ServerMessage::CommandReply(CommandReply {
                id: 7,
                ok: true,
                text: "filled 8 voxels".into(),
                filled: Some(crate::chat::Filled {
                    voxels: 8,
                    nanos: 1200,
                    unsupported: 2,
                }),
            }),
            ServerMessage::Time(86_400),
            ServerMessage::Planet {
                id: "fixture:home".into(),
                visit: 2,
            },
            ServerMessage::ChunksOf { visit: 2 },
            ServerMessage::Stats(crate::stats::Stats::new(crate::content::fixture())),
            ServerMessage::Died("Ada hit the ground too hard".into()),
            ServerMessage::Quests(crate::quest::QuestLog {
                done: ["fixture:waystone".to_string()].into(),
                progress: [("fixture:gather".to_string(), vec![1, 3])].into(),
            }),
            ServerMessage::Graves(vec![IVec3::new(-3, 70, 12), IVec3::ZERO]),
            ServerMessage::Clues(crate::clue::ClueLog(["fixture:plaque".to_string()].into())),
            ServerMessage::ReadClue("fixture:plaque".into()),
            ServerMessage::LineView(Some(crate::line_view::LineView {
                lines: vec![crate::line_view::Line {
                    network: 1,
                    runs: vec![crate::line_view::LineRun {
                        path: vec![IVec3::ZERO, IVec3::new(5, 0, 0)],
                        way: -1,
                    }],
                    moving: true,
                    trouble: vec![IVec3::X],
                }],
                ports: vec![crate::line_view::LinePort {
                    pos: IVec3::NEG_X,
                    face: Direction::East,
                    network: 1,
                    role: PortRole::Output,
                    joined: true,
                }],
            })),
            ServerMessage::Cables {
                cables: vec![crate::cables::Cable {
                    ends: [IVec3::ZERO, IVec3::new(0, 3, 12)].map(|pos| (pos, block("power_pole"))),
                }],
                picked: Some(IVec3::ZERO),
            },
            ServerMessage::Notice {
                replaces: false,
                heading: "Signal found".into(),
                title: "Relay Nine".into(),
            },
        ];
        for message in server {
            // Chat, command replies and the time must arrive (a time
            // arriving out of order would turn the sky back), and go with
            // the control messages, not behind the chunks.
            if matches!(
                message,
                ServerMessage::Chat(_) | ServerMessage::CommandReply(_) | ServerMessage::Time(_)
            ) {
                assert!(message.reliable() && !message.bulk(), "{message:?}");
            }
            let back: ServerMessage = decode(&encode(&message)).unwrap();
            assert_eq!(back, message);
        }
        let client = [
            ClientMessage::Inputs {
                inputs: vec![Input {
                    tick: 3,
                    controls: Controls {
                        forward: 1.0,
                        jump: true,
                        ..Default::default()
                    },
                    look: pose.look,
                    teleport: Some(motion),
                }],
                made_after: 2,
            },
            ClientMessage::Mining(true),
            ClientMessage::HoldingUse(true),
            ClientMessage::ToggleGameMode,
            ClientMessage::Respawn,
            ClientMessage::Trash {
                stack: ItemStack::new(stone, 3),
                of: 5,
            },
            ClientMessage::Paused(true),
            ClientMessage::DistantLand(3),
            ClientMessage::SwitchTools(crate::settings::ToolSwitch::Never),
            ClientMessage::Hand {
                slots: std::array::from_fn(|i| match i {
                    0 => Some(SlotEdit {
                        saw: None,
                        item: Some(stone),
                        copy: Some(3),
                    }),
                    1 => Some(SlotEdit {
                        saw: Some(stone),
                        item: None,
                        copy: None,
                    }),
                    _ => None,
                }),
                active: Some(ActiveSlot(2)),
                change: 7,
            },
            ClientMessage::Script(ScriptMessage {
                value: None,
                ..script_message()
            }),
            ClientMessage::SetSide {
                pos: IVec3::Y,
                change: Some(change),
            },
            ClientMessage::LandNear(IVec3::NEG_Y),
            ClientMessage::Launch {
                control: IVec3::Y,
                to: "example:port".into(),
                aim: IVec3::new(-100, 5, 21),
            },
            ClientMessage::CloseScreen(IVec3::new(1, -2, 3)),
            ClientMessage::Chat("hello there".into()),
            ClientMessage::Command {
                id: 7,
                line: "fill 1 2 3 4 5 6 stone".into(),
            },
            ClientMessage::Transfer(Transfer::OutOfMachine {
                group: 1,
                index: 2,
                stack: ItemStack {
                    data: crate::inventory::model::ItemData::holding("fixture:water", 500),
                    ..ItemStack::new(stone, 3)
                },
                bind: Some(Bind {
                    slot: 4,
                    saw: Some(stone),
                }),
            }),
            ClientMessage::Transfer(Transfer::AllOutOfMachine { group: 1 }),
            ClientMessage::Transfer(Transfer::Catalog {
                kind: ItemStack::new(stone, 1),
                count: 10,
                to_player: true,
            }),
            ClientMessage::ChangeParts(PartsChange::Swap {
                tool: 5,
                part: 1,
                with: part.clone(),
            }),
            ClientMessage::ChangeParts(PartsChange::TakeApart { tool: 5 }),
            ClientMessage::Order {
                pos: IVec3::new(1, -2, 3),
                order: crate::machine::Order::Only {
                    group: 1,
                    kinds_in_it: true,
                },
            },
            ClientMessage::Craft {
                recipe: "fixture:planks".into(),
                count: 3,
                keep: vec![stone],
            },
            ClientMessage::ChangeParts(PartsChange::Assemble {
                item: stone,
                parts: vec![part.clone(); 2],
            }),
            ClientMessage::Wear(WearChange::PutOn {
                stack: part.clone(),
                slot: Some("back".into()),
            }),
            ClientMessage::Wear(WearChange::TakeOff {
                bind: Some(Bind { slot: 3, saw: None }),
                slot: "back".into(),
            }),
        ];
        for message in client {
            let back: ClientMessage = decode(&encode(&message)).unwrap();
            assert_eq!(back, message);
            // Which copy it is counts too, which `==` leaves out.
            if let ClientMessage::ChangeParts(PartsChange::Swap { with: back, .. }) = back {
                assert_eq!(back.data.copy, part.data.copy);
            }
        }
        let air = ServerMessage::Chunk {
            coord: ChunkCoord(IVec3::ZERO),
            chunk: Chunk::default(),
            light: ChunkLight::default(),
            under_the_land: false,
        };
        assert!(encode(&air).len() < 32, "{} bytes", encode(&air).len());
        assert!(decode::<ServerMessage>(&[255, 255, 255]).is_err());
    }
}
