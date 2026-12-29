//! A world of several planets, on the server's side. Each planet a world
//! plays is a server app of its own (`defaria::planets` runs them, one
//! for each planet with players or chunk loaders on it): its own chunks,
//! saves, light, fluids, networks and weather, with the world's time and
//! players' files shared.
//!
//! A player moves to another planet by leaving this one's app
//! ([`Departures`], which the `planet` command asks for, and
//! `defaria::planets` acts on once the other planet is open: one that
//! can't be opened leaves the player where they are). [`send_off`] saves
//! them, as being on the new planet with no position there (so they
//! arrive where new players do), tells their client to drop what it has
//! of this planet (its chunks, the entities it sees and the distant land,
//! each on the stream it came by, so nothing of this planet arrives
//! after), and returns their connection, for the new planet's app, with
//! what the client asked of this one that it won't ask again
//! ([`Arrival`]).

use bevy::{platform::collections::HashMap, prelude::*};

use crate::{
    far::FarLand,
    food::Eating,
    inventory::player::{KeepSavedPlayer, LeftPlayer, PlayersWaiting, Saved, saved_player},
    mining::SwitchTools,
    server::{Connection, Joining, ReceiveSystems, movement::PlayerInputs, replication::Interest},
    streaming::SaveNow,
};
use defaria_core::{
    content::Content,
    identity::PlayerId,
    mining::Mining,
    net::ServerMessage,
    save::{WorldFiles, WorldFolder},
    tool_heat::ToolHeats,
    use_action::HoldingUse,
    world::ChunkCoord,
};

pub struct PlanetPlugin;

impl Plugin for PlanetPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Departures>()
            .init_resource::<WorldFiles>()
            .init_resource::<Arrivals>()
            // Before what their clients sent on the way is taken, which is
            // newer.
            .add_systems(
                PreUpdate,
                arrive
                    .in_set(ReceiveSystems)
                    .after(crate::server::accept)
                    .before(crate::server::receive),
            );
    }
}

/// Players to send to another planet at the end of the frame: each by
/// entity, and the planet, by id. `defaria::planets` takes them, opens
/// the planet and has [`send_off`] send them.
#[derive(Resource, Debug, Default)]
pub struct Departures(pub Vec<(Entity, String)>);

/// A player gone to another planet: their connection, what was saved of
/// them, the planet and what their client asked here.
pub struct Departure {
    pub joining: Joining,
    pub player: LeftPlayer,
    pub to: String,
    pub arrival: Arrival,
}

/// What a client asked one planet's server that it won't ask the next:
/// the levels of distant land it wants, whether mining switches its tools,
/// which of its changes to its hotbar were taken, and the buttons it
/// holds, with what the player was eating. And how hot the player's tools
/// are, which it goes on counting, whether they've been told that the
/// world can't be saved (`warnings`), and which of its visits to a planet
/// this is ([`ServerMessage::Planet`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arrival {
    pub far_levels: u8,
    pub switch_tools: SwitchTools,
    pub hand: u32,
    pub heats: ToolHeats,
    pub mining: Mining,
    pub holding_use: HoldingUse,
    pub eating: Option<Eating>,
    pub visit: u32,
    pub told_unsaved: bool,
}

/// The players arriving from another planet, by id, with what their
/// clients asked there: put there with their [`Joining`].
#[derive(Resource, Debug, Default)]
pub struct Arrivals(pub HashMap<PlayerId, Arrival>);

/// The planets a player may be sent to: those of the loaded mods, but
/// the one this server plays. Checks `to` is one, and returns the error
/// to answer if not.
pub fn check_destination(content: &Content, to: &str) -> Result<(), String> {
    if !content.planets.iter().any(|planet| planet.id == to) {
        return Err(format!("there's no planet `{to}`; `planet` lists them"));
    }
    if content.planet().is_some_and(|planet| planet.id == to) {
        return Err(format!("already on {to}"));
    }
    Ok(())
}

/// What `planet` says: the planet this is, and the world's others.
pub fn report(content: &Content) -> String {
    let here = content.planet().map(|planet| planet.id.as_str());
    let others: Vec<&str> = (content.planets.iter())
        .map(|planet| planet.id.as_str())
        .filter(|id| Some(*id) != here)
        .collect();
    let here = here.unwrap_or("no planet");
    match others.is_empty() {
        true => format!("on {here}; the world has no other planets"),
        false => format!(
            "on {here}; the world's other planets: {}",
            others.join(", ")
        ),
    }
}

/// Takes what arriving players' clients asked of the planet they came
/// from.
fn arrive(
    mut arrivals: ResMut<Arrivals>,
    mut players: Query<
        (Entity, &PlayerId, &mut Connection, Option<&mut FarLand>),
        Added<Connection>,
    >,
    mut commands: Commands,
) {
    if arrivals.0.is_empty() {
        return;
    }
    for (entity, id, mut connection, far) in &mut players {
        let Some(arrival) = arrivals.0.remove(id) else {
            continue;
        };
        connection.hand = arrival.hand;
        connection.visit = arrival.visit;
        connection.told_unsaved = arrival.told_unsaved;
        commands.entity(entity).insert((
            arrival.switch_tools,
            arrival.heats,
            arrival.mining,
            arrival.holding_use,
        ));
        if let Some(eating) = arrival.eating {
            commands.entity(entity).insert(eating);
        }
        match far {
            Some(mut far) => *far = FarLand::asking(arrival.far_levels),
            None => {
                commands
                    .entity(entity)
                    .insert(FarLand::asking(arrival.far_levels));
            }
        }
    }
}

/// Sends the player `entity` on to planet `to`: saved, their client told
/// to drop this planet, and their connection returned. None if they've
/// gone. Run between frames, after everything else of the last was sent,
/// so it's the last the client hears of this planet.
pub fn send_off(world: &mut World, entity: Entity, to: String) -> Option<Departure> {
    depart(world, entity, to, None)
}

/// On a ship the passenger keeps the last view of the launch site
/// through lift-off. Unload it just before the new visit starts.
pub(crate) fn depart(
    world: &mut World,
    entity: Entity,
    to: String,
    mut later: Option<&mut Vec<ChunkCoord>>,
) -> Option<Departure> {
    let mut saved = world.query::<Saved>();
    let player = saved.get(world, entity).ok()?;
    let id = *player.0;
    let name = player
        .1
        .map(|name| name.as_str().to_owned())
        .unwrap_or_default();
    let mut file = saved_player(player, world.resource::<Content>());
    // On the new planet, where they arrive as new players do.
    for stat in &world.resource::<Content>().stats {
        if stat.reset_on_travel {
            file.stats.remove(&stat.id);
        }
    }
    file.planet = Some(to.clone());
    if later.is_none() {
        file.position = None;
    }
    let mut entity = world.entity_mut(entity);
    let in_process = entity.get::<PlayerInputs>()?.in_process();
    let connection = entity.get::<Connection>()?;
    let arrival = Arrival {
        far_levels: entity.get::<FarLand>().map_or(0, FarLand::asked),
        switch_tools: entity.get().copied().unwrap_or_default(),
        hand: connection.hand,
        heats: entity.get().cloned().unwrap_or_default(),
        mining: entity.get().copied().unwrap_or_default(),
        holding_use: entity.get().copied().unwrap_or_default(),
        eating: entity.get().copied(),
        visit: connection.visit.wrapping_add(1),
        told_unsaved: connection.told_unsaved,
    };
    // What the client has of this planet goes: the chunks on the world's
    // stream, the rest on the other, each after what came before it.
    let known: Vec<u64> = entity
        .get::<Interest>()
        .map(|interest| interest.known().collect())
        .unwrap_or_default();
    let tiles: Vec<_> = entity
        .get::<FarLand>()
        .map(|far| far.tiles().collect())
        .unwrap_or_default();
    let mut connection = entity.take::<Connection>()?;
    connection.close_screen();
    let chunks: Vec<IVec3> = connection.sent().collect();
    for coord in chunks {
        if let Some(later) = &mut later {
            later.push(ChunkCoord(coord));
        } else {
            connection.send(ServerMessage::Unload(ChunkCoord(coord)));
        }
    }
    for id in known {
        connection.send(ServerMessage::Despawn(id));
    }
    for tile in tiles {
        connection.send(ServerMessage::FarDrop(tile));
    }
    // Saved here as being there, with the chunks here; not again as they go,
    // when this planet forgets them (`save_leaving_player`). Never over a
    // file that couldn't be read.
    let keep_saved = entity.contains::<KeepSavedPlayer>();
    entity.insert(KeepSavedPlayer);
    entity.despawn();
    // A ship keeps the entire player file in the world's flight log
    // until landing, including if they disconnect.
    if !keep_saved && later.is_none() {
        world.resource_scope(|world, mut waiting: Mut<PlayersWaiting>| {
            let files = world.resource::<WorldFiles>();
            waiting.save(files, world.get_resource::<WorldFolder>(), id, &file);
        });
    }
    world.resource_mut::<SaveNow>().ask(SaveNow::Soon);
    info!("{name} ({id}) went to {to}");
    Some(Departure {
        joining: Joining {
            id,
            name,
            link: connection.into_link(),
            in_process,
        },
        player: LeftPlayer { file, keep_saved },
        to,
        arrival,
    })
}
