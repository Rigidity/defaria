//! Between planet updates no machine can run, player can move or chunk
//! unload between the final check and the cut. In flight there's no ECS
//! simulation of the ship: its blocks, parts and passengers are save data.
use std::{collections::BTreeMap, path::Path};

use super::{Ships, Site, Voxels};
use crate::{
    block_entity::{BlockEntities, BlockEntityParts, SavedParts, spawn_block_entity},
    fluid_network::{
        FluidNet, PipeFluid,
        pipes::{Reclaim, is_fluid_conduit},
    },
    inventory::player::{KeepSavedPlayer, LeftPlayer, LeftPlayers, PlayersWaiting, Saved},
    network::{NetworkId, NetworkMap, Networks, spans::SpanEdits, transit},
    planet::{Arrival, Arrivals, depart},
    respawn_point::CheckAir,
    save::{
        chunk::StateNames,
        player::{PlayerFile, SavedLook},
    },
    script::schedule::{ScheduleQueue, Scheduled, ScheduledTicks},
    server::{Connection, Incoming, Joining, PlayerInputs},
    spawn::PlaceOnGround,
    stats::Dead,
    streaming::{BeforeChunkSave, ChunksSaving, SaveNow, SaveOnExit},
};
use bevy::{ecs::system::RunSystemOnce, math::DVec3, platform::collections::HashSet, prelude::*};
use defaria_core::{
    block_entity::{BlockEntityData, BlockEntityPart, SavedPart, Value},
    content::{Around, BlockBox, BlockState, Content, Space},
    day::WorldTime,
    identity::PlayerId,
    machine::{EnergyBuffer, Tanks},
    net::{ClientMessage, ServerMessage},
    physics::{Aabb, Shapes, WorldShapes, collides},
    player::{Look, SIZE},
    save::{WorldFiles, WorldFolder},
    ship::{find, trips},
    world::{ChunkCoord, ChunkMap, VoxelBlock},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct Request {
    pub pilot: Entity,
    pub control: IVec3,
    pub to: String,
    pub aim: IVec3,
}

#[derive(Resource, Default)]
pub struct Requests(pub Vec<Request>);

fn requests(
    mut requests: ResMut<Requests>,
    time: Res<Time>,
    mut players: Query<(Entity, &mut Connection)>,
) {
    for (pilot, mut connection) in &mut players {
        let now = time.elapsed_secs_f64();
        if connection.ship.is_none() || now < connection.launch_due {
            continue;
        }
        for message in connection.inbox() {
            if let ClientMessage::Launch { control, to, aim } = message {
                requests.0.push(Request {
                    pilot,
                    control: *control,
                    to: to.clone(),
                    aim: *aim,
                });
                connection.launch_due = now + super::EVERY;
                break;
            }
        }
    }
}

/// Freshly checked, still on the pad. Never kept across an update.
pub struct Ready {
    pub site: Site,
    origin: IVec3,
    blocks: Vec<IVec3>,
    aboard: Vec<(Entity, DVec3)>,
    fuel: u64,
    fuels: Vec<String>,
    seconds: f32,
}

pub fn check(world: &mut World, request: &Request) -> Result<Ready, &'static str> {
    let ready = world
        .run_system_once_with(
            |In(request): In<Request>,
             ships: Ships,
             content: Res<Content>,
             players: Query<
                (&Connection, &PlayerInputs, Saved, &Look),
                // A player still waiting for a spawn has no saved position
                // or view to carry to the other planet.
                (
                    Without<Dead>,
                    Without<KeepSavedPlayer>,
                    Without<PlaceOnGround>,
                    Without<CheckAir>,
                ),
            >| {
                let Request {
                    pilot,
                    control,
                    to,
                    aim,
                } = request;
                let boarding = |entity| {
                    let (connection, _, _, look) = players.get(entity).ok()?;
                    // The flight log must be readable even if we save in transit.
                    SavedLook::from(*look).look()?;
                    Some(connection)
                };
                let connection = boarding(pilot).ok_or("Pilot unavailable")?;
                let (_, body, ..) = ships.players.get(pilot).map_err(|_| "Pilot unavailable")?;
                let panel = Aabb::new(control.as_dvec3(), control.as_dvec3() + 1.);
                if connection
                    .ship
                    .as_ref()
                    .is_none_or(|open| open.pos != control)
                    || body.aabb().distance(&panel) > content.player_rules().reach as f64
                    || !ships
                        .voxels
                        .get(control)
                        .is_some_and(|s| content.is_launch_control(s))
                {
                    return Err("Stay by the launch controller with its screen open");
                }
                if !Space::valid_aim(aim) {
                    return Err("Landing coordinates outside the world");
                }
                let layout = find(&content, control, |pos| ships.voxels.get(pos));
                if layout.cabin.iter().any(|&p| ships.voxels.kept(p).is_some()) {
                    return Err("Part of the cabin needs a missing mod");
                }
                let (report, pilot_feet) = ships.weigh(&content, &layout, pilot);
                let pilot_feet = pilot_feet.ok_or(if layout.cabin.is_empty() {
                    "Ship not ready"
                } else {
                    "Leave two clear blocks to stand in inside the cabin"
                })?;
                let stats = report
                    .stats
                    .filter(|_| report.problems.is_empty())
                    .ok_or("Ship not ready")?;
                let trip = trips(&content, &stats)
                    .into_iter()
                    .find(|t| t.to.id == to && t.short.is_none())
                    .ok_or("The ship can't reach that planet")?;
                let space = trip.to.space.unwrap();
                let (site, origin) = Site::new(aim, space.radius, &layout.blocks);
                // Keep the cabin's occupants at their feet. Board the pilot
                // from the controls into a free standing place, nearest the seat.
                let mut aboard = Vec::new();
                for (entity, body, ..) in &ships.players {
                    let feet = (body.position + DVec3::Y * 0.01).floor().as_ivec3();
                    if entity == pilot || !layout.cabin.contains(&feet) {
                        continue;
                    }
                    boarding(entity).ok_or("A passenger isn't ready")?;
                    aboard.push((entity, body.position - origin.as_dvec3()));
                }
                aboard.push((pilot, pilot_feet - origin.as_dvec3()));
                let fuel = defaria_core::ship::fuel_litres(trip.fuel);
                Ok(Ready {
                    site,
                    origin,
                    blocks: layout.blocks,
                    aboard,
                    fuel,
                    fuels: report.fuels,
                    seconds: space.flight_seconds,
                })
            },
            request.clone(),
        )
        .unwrap()?;
    // Arrival puts even a swimming or flying passenger upright. Check
    // that size now, including the parts of shaped blocks.
    world
        .run_system_once_with(
            |In(ready): In<Ready>, shapes: WorldShapes| {
                for (_, feet) in &ready.aboard {
                    let body = Aabb::standing(ready.origin.as_dvec3() + *feet, SIZE);
                    if collides(body, &shapes) {
                        return Err("Every passenger needs room to stand");
                    }
                }
                Ok(ready)
            },
            ready,
        )
        .unwrap()
}

/// The ship as saved. Block states, items and fluids by name, never
/// indices into this run's mod load.
#[derive(Serialize, Deserialize)]
struct Block {
    offset: IVec3,
    states: Vec<String>,
    damage: [u16; 2],
    parts: BTreeMap<String, SavedPart>,
    scheduled: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct Passenger {
    id: PlayerId,
    feet: DVec3,
    file: PlayerFile,
    #[serde(skip)]
    client: Option<Client>,
}

impl Passenger {
    fn keeps_inventory(&self, content: &Content) -> bool {
        use crate::inventory::player;
        let (inventory, hotbar, active) = player::load(&self.file, content);
        player::save(&inventory, &hotbar, active, self.file.game_mode, content).inventory
            == self.file.inventory
            && player::keeps_worn(&self.file, content)
    }
}

struct Client {
    paused: bool,
    joining: Joining,
    arrival: Arrival,
    unload: Vec<ChunkCoord>,
}

#[derive(Serialize, Deserialize)]
pub struct Flight {
    from: String,
    pub site: Site,
    pub to: String,
    pub remaining: f32,
    blocks: Vec<Block>,
    items: Vec<Value>,
    /// The cables between its poles, by their ends' offsets.
    #[serde(default)]
    cables: Vec<[IVec3; 2]>,
    passengers: Vec<Passenger>,
    #[serde(skip)]
    pub loaders: Vec<Entity>,
    #[serde(skip)]
    waiting: bool,
}

fn part<P: BlockEntityPart>(parts: &mut BTreeMap<String, SavedPart>, p: &P, content: &Content) {
    parts.insert(
        P::KEY.into(),
        SavedPart {
            version: P::VERSION,
            value: p.save(content),
        },
    );
}

/// Burn the same fraction of each fuel, so the average fuel weight used
/// by the return estimate still holds. Round the running total to litres
/// so even many nearly empty tanks pay exactly the quoted price.
fn fuel_share(amount: u64, total: u128, price: u64, remainder: &mut u128) -> u64 {
    if total == 0 {
        return 0;
    }
    let due = u128::from(amount) * u128::from(price) + *remainder;
    *remainder = due % total;
    (due / total) as u64
}

#[test]
fn mixed_fuels_pay_the_quoted_total_in_proportion() {
    let mut remainder = 5500 / 2;
    let [water, lava] = [3000, 2500].map(|amount| fuel_share(amount, 5500, 3000, &mut remainder));
    assert_eq!([water, lava], [1636, 1364]);
    let mut remainder = 7 / 2;
    assert_eq!(
        (0..7)
            .map(|_| fuel_share(1, 7, 3, &mut remainder))
            .sum::<u64>(),
        3
    );
}

/// Prepare the entire payload before changing anything. In particular
/// burn from copies of the tanks, once, and take each pipe pool once.
pub fn launch(world: &mut World, request: &Request, ready: Ready) -> Result<Flight, &'static str> {
    let Ready {
        site,
        origin,
        blocks,
        aboard,
        mut fuel,
        fuels,
        seconds,
    } = ready;
    // A read-only source would keep its original copy on disk.
    let store = &world.resource::<crate::streaming::WorldSource>().store;
    let entities = world.resource::<BlockEntities>();
    let registry = world.resource::<BlockEntityParts>();
    let content = world.resource::<Content>();
    let mut snapshots = bevy::platform::collections::HashMap::new();
    let mut seen = HashSet::new();
    for &pos in &blocks {
        let region = super::landing::region_at(pos);
        if seen.insert(region) && store.read_only(region) {
            return Err("The launch site can't be saved");
        }
        if let Some(id) = entities.get(pos) {
            let entity = world.get_entity(id).map_err(|_| "A machine isn't ready")?;
            // Machine saves are signed. Keep both the payload and the
            // proportional debit within their exact integer ranges.
            if entity
                .get::<Tanks>()
                .is_some_and(|tanks| tanks.0.iter().any(|tank| tank.amount > i64::MAX as u64))
                || entity
                    .get::<EnergyBuffer>()
                    .is_some_and(|buffer| buffer.stored > i64::MAX as u64)
            {
                return Err("A machine holds more than can be saved");
            }
            snapshots.insert(id, registry.snapshot(entity, content));
        }
    }
    let feet: Vec<_> = aboard.iter().map(|(_, feet)| *feet).collect();
    let (blocks, items, cables) = world
        .run_system_once(
            move |mut commands: Commands,
                  content: Res<Content>,
                  mut voxels: Voxels,
                  entities: Res<BlockEntities>,
                  registry: Res<BlockEntityParts>,
                  held: Query<&Tanks, With<SavedParts>>,
                  networks: Res<Networks>,
                  strung: Res<SpanEdits>,
                  mut pools: ResMut<NetworkMap<FluidNet>>,
                  pending: Res<Reclaim>,
                  carried: Query<(Entity, &transit::Carried)>,
                  map: Res<ChunkMap>,
                  mut ticks: Query<&mut ScheduledTicks>,
                  time: Res<WorldTime>| {
                let names = StateNames::new(&content);
                let aboard: HashSet<_> = blocks.iter().copied().collect();
                let mut pipes = HashSet::<NetworkId>::new();
                let total: u128 = blocks
                    .iter()
                    .filter_map(|&pos| held.get(entities.get(pos)?).ok())
                    .flat_map(|tanks| &tanks.0)
                    .filter(|tank| tank.fluid.as_ref().is_some_and(|id| fuels.contains(id)))
                    .map(|tank| u128::from(tank.amount))
                    .sum();
                let price = fuel;
                if u128::from(price) > total {
                    return Err("Not enough fuel");
                }
                let mut remainder = total / 2;
                let mut payload = Vec::with_capacity(blocks.len());
                for &pos in &blocks {
                    let state = voxels.get(pos).ok_or("Part of the ship unloaded")?;
                    if let Some(side) = content.support_side(state)
                        && !aboard.contains(&(pos + side.normal()))
                    {
                        return Err("Support every block from the ship itself, not the launch pad");
                    }
                    if voxels.kept(pos).is_some() {
                        return Err("Part of the ship needs a missing mod");
                    }
                    let states = voxels
                        .block(pos)
                        .unwrap()
                        .parts()
                        .iter()
                        .map(|&s| names.name(s).to_owned())
                        .collect();
                    let mut parts = BTreeMap::new();
                    if let Some(entity) = entities.get(pos) {
                        parts = snapshots.remove(&entity).ok_or("A machine isn't ready")?.0;
                        if let Ok(mut tanks) = held.get(entity).cloned() {
                            for tank in &mut tanks.0 {
                                if tank.fluid.as_ref().is_some_and(|id| fuels.contains(id)) {
                                    let share =
                                        fuel_share(tank.amount, total, price, &mut remainder);
                                    fuel -= tank.drain(share);
                                }
                            }
                            part(&mut parts, &tanks, &content);
                        }
                        if is_fluid_conduit(&content, state) {
                            if pending.0.contains(&entity) {
                                return Err("Wait for the pipes to fill");
                            }
                            let id = networks.at(pos).ok_or("Wait for the pipes to connect")?;
                            let fluid = if pipes.insert(id) {
                                if !networks.get(id).unwrap().conduits().is_subset(&aboard) {
                                    return Err("Disconnect the ship's pipes");
                                }
                                pools.get(id).cloned().unwrap_or_default().held
                            } else {
                                Vec::new()
                            };
                            // A whole pool can exceed one saved pipe even
                            // when each pipe's usual share would fit.
                            if fluid.iter().any(|held| held.amount > i64::MAX as u64) {
                                return Err("The pipes hold more than can be saved");
                            }
                            // A loaded pipe's saved copy is stale. Restore the
                            // pool through the normal pipe reclaim path.
                            part(&mut parts, &PipeFluid(fluid), &content);
                        }
                    } else if content.block_of(state).has_block_entity() {
                        return Err("Wait for the machines to load");
                    }
                    let (coord, local) = ChunkCoord::split(pos);
                    let scheduled = map
                        .get(coord)
                        .and_then(|e| ticks.get(e).ok())
                        .and_then(|t| t.get(local))
                        .filter(|tick| tick.block == content.state(state).block)
                        .map(|tick| tick.due.saturating_sub(time.ticks));
                    payload.push(Block {
                        offset: pos - origin,
                        states,
                        damage: voxels.damage(pos),
                        parts,
                        scheduled,
                    });
                }
                if fuel > 0 {
                    return Err("Not enough fuel");
                }
                // Those to poles that stay behind come down with the ship's.
                let cables: Vec<[IVec3; 2]> = (blocks.iter())
                    .flat_map(|&pos| {
                        let ends = strung.cables_at(&networks, pos).into_iter();
                        ends.map(move |end| [pos, end])
                    })
                    .filter(|[a, b]| a.to_array() < b.to_array() && aboard.contains(b))
                    .map(|ends| ends.map(|end| end - origin))
                    .collect();
                let mut items = Vec::new();
                let mut carried_entities = Vec::new();
                for (entity, item) in &carried {
                    if !aboard.contains(&item.tube) {
                        continue;
                    }
                    let mut item = item.clone();
                    item.tube -= origin;
                    item.behind -= origin;
                    if let Some(to) = &mut item.to {
                        to.machine -= origin
                    }
                    items.push(
                        transit::save(&content, &item).ok_or("Can't pack an item in a tube")?,
                    );
                    carried_entities.push(entity);
                }
                // A stale item in a former tube, for example, would fail
                // at touchdown. Check it while everything is still here.
                Flight::unpack(
                    &payload,
                    &items,
                    site.size,
                    &content,
                    &registry,
                    &names,
                    feet.iter().copied(),
                )
                .ok_or("Check the machines and items in tubes")?;
                // Commit. Nothing below can refuse the launch.
                for id in pipes {
                    *pools.get_mut(id) = FluidNet::default()
                }
                for entity in carried_entities {
                    commands.entity(entity).despawn();
                }
                for &pos in &blocks {
                    if let Some(entity) = entities.get(pos) {
                        commands.entity(entity).despawn();
                    }
                    let (coord, local) = ChunkCoord::split(pos);
                    if let Some(chunk) = map.get(coord)
                        && let Ok(mut ticks) = ticks.get_mut(chunk)
                    {
                        ticks.drop_at(local)
                    }
                    voxels.relocate(pos, BlockState::AIR.into());
                }
                Ok((payload, items, cables))
            },
        )
        .unwrap()?;

    let from = world.resource::<Content>().planet().unwrap().id.clone();
    crate::script::main::ship(world, false, &request.to, origin + blocks[0].offset);
    let mut passengers = Vec::new();
    for (entity, feet) in aboard {
        let mut unload = Vec::new();
        let mut departure = depart(world, entity, request.to.clone(), Some(&mut unload))
            .expect("checked while boarding");
        departure.joining.link.send(ServerMessage::LiftOff {
            control: Some(request.control),
            to: request.to.clone(),
            seconds,
            visit: departure.arrival.visit,
        });
        // Don't keep mining or using something on another planet.
        let arrival = Arrival {
            mining: default(),
            holding_use: default(),
            eating: None,
            ..departure.arrival
        };
        passengers.push(Passenger {
            id: departure.joining.id,
            feet,
            file: departure.player.file,
            client: Some(Client {
                paused: false,
                joining: departure.joining,
                arrival,
                unload,
            }),
        });
    }
    Ok(Flight {
        from,
        site,
        to: request.to.clone(),
        remaining: seconds,
        blocks,
        items,
        cables,
        passengers,
        loaders: vec![],
        waiting: false,
    })
}

/// Check saved passengers using the models that will actually be
/// placed. A mod can change a collision shape but keep its state name.
struct Hull<'a> {
    content: &'a Content,
    states: bevy::platform::collections::HashMap<IVec3, BlockState>,
    size: IVec3,
}

impl Shapes for Hull<'_> {
    fn shape(&self, pos: IVec3) -> Option<std::borrow::Cow<'_, [BlockBox]>> {
        if pos.min_element() < 0 || pos.cmpge(self.size).any() {
            return None;
        }
        let state = |at| self.states.get(&at).copied().unwrap_or(BlockState::AIR);
        let around = Around::read(|side| state(pos + side.normal()));
        Some(self.content.collision(state(pos), &around))
    }
}

impl Flight {
    /// As on a planet, an empty ship has no vote on pausing.
    pub fn paused(&self) -> Option<bool> {
        self.passengers
            .iter()
            .filter_map(|p| p.client.as_ref().map(|c| c.paused))
            .reduce(|a, b| a && b)
    }

    /// Discard input while detached. Nothing buffered on the way can
    /// operate the ship's machines or move a passenger before touchdown.
    pub fn receive(&mut self) -> Option<IVec3> {
        let mut next = None;

        for p in &mut self.passengers {
            if let Some(client) = &mut p.client {
                let link = &mut client.joining.link;
                for message in link.receive() {
                    match message {
                        ClientMessage::LandNear(aim)
                            if self.waiting && Space::valid_aim(aim) && next.is_none() =>
                        {
                            next = Some(aim)
                        }
                        ClientMessage::Paused(on) => client.paused = on,
                        ClientMessage::DistantLand(levels) => client.arrival.far_levels = levels,
                        ClientMessage::SwitchTools(on) => client.arrival.switch_tools.0 = on,
                        ClientMessage::Hand { change, .. } => client.arrival.hand = change,
                        _ => {}
                    }
                }
                if link.is_closed() {
                    p.client = None
                }
            }
        }
        next
    }

    /// The site changed while we were in flight. Everyone aboard may
    /// ask for another point, on this planet only. Keep checking while
    /// they decide, at most once a second.
    pub fn hold(&mut self, world: &World) {
        self.remaining = 1.;
        if self.waiting {
            return;
        }
        self.waiting = true;
        let suggested = world
            .resource::<Content>()
            .planet()
            .unwrap()
            .space
            .map_or(self.site.aim, |space| space.landing);
        for p in &mut self.passengers {
            if let Some(client) = &mut p.client {
                client.joining.link.send(ServerMessage::LandingBlocked {
                    visit: client.arrival.visit,
                    aim: self.site.aim,
                    suggested,
                });
            }
        }
    }

    pub fn retarget(&mut self, world: &mut World, aim: IVec3) {
        if aim != self.site.aim {
            for entity in self.loaders.drain(..) {
                world.despawn(entity);
            }
            self.site.aim = aim;
            self.waiting = false;
        }
    }

    fn unpack(
        payload: &[Block],
        cargo: &[Value],
        size: IVec3,
        content: &Content,
        registry: &BlockEntityParts,
        names: &StateNames,
        feet: impl Iterator<Item = DVec3>,
    ) -> Option<(Vec<VoxelBlock>, Vec<transit::Carried>)> {
        let mut blocks = Vec::new();
        let mut states = bevy::platform::collections::HashMap::new();
        for block in payload {
            let state = |name: &String| {
                let s = names.state(name);
                (!s.is_air()
                    && names.name(s) == name
                    && !content.state(s).is_fluid()
                    && !content.is_combined(s))
                .then_some(s)
            };
            blocks.push(match &block.states[..] {
                [one] => {
                    let state = state(one)?;
                    if !block.parts.is_empty()
                        && (!content.block_of(state).has_block_entity()
                            || (block.parts.contains_key(PipeFluid::KEY)
                                && !is_fluid_conduit(content, state))
                            || !registry.restores(&block.parts, state, content))
                    {
                        return None;
                    }
                    states.insert(block.offset, state);
                    VoxelBlock::One(state)
                }
                [low, high] if block.parts.is_empty() => {
                    let halves = [state(low)?, state(high)?];
                    states.insert(block.offset, content.combined_state(halves)?);
                    VoxelBlock::Halves(halves)
                }
                _ => return None,
            });
        }
        // A changed mod can keep a state name but change what holds
        // it up. The support solver will see every block on touchdown.
        for (&pos, &state) in &states {
            if let Some(side) = content.support_side(state)
                && !content.supports(state, *states.get(&(pos + side.normal()))?)
            {
                return None;
            }
        }
        let mut items = Vec::new();
        for value in cargo {
            let mut item = transit::load(content, value)?;
            let conduit = content.conduit(*states.get(&item.tube)?)?;
            // Check the stack independently of routing and animation.
            let original = value.as_table()?;
            let saved = transit::save(content, &item)?;
            let restored = saved.as_table()?;
            if ["item", "data", "fluid", "amount", "wear", "packed"]
                .iter()
                .any(|&k| original.get(k) != restored.get(k))
                || content.networks[conduit.network].solver != defaria_core::content::Solver::Item
                || (item.tube.as_i64vec3() - item.behind.as_i64vec3())
                    .abs()
                    .element_sum()
                    != 1
            {
                return None;
            }
            // A route may already have gone stale. The solver finds
            // a new destination rather than restoring an outside port.
            if item
                .to
                .is_some_and(|to| to.machine.min_element() < 0 || to.machine.cmpge(size).any())
            {
                item.to = None;
            }
            items.push(item);
        }
        let hull = Hull {
            content,
            states,
            size,
        };
        for position in feet {
            if collides(Aabb::standing(position, SIZE), &hull) {
                return None;
            }
        }
        Some((blocks, items))
    }

    /// The caller just checked the entire destination and holds it
    /// exclusively. Install the parts before the next simulation tick.
    pub fn land(mut self, world: &mut World, at: IVec3) -> Vec<PlayerId> {
        let (blocks, items) = Self::unpack(
            &self.blocks,
            &self.items,
            self.site.size,
            world.resource::<Content>(),
            world.resource::<BlockEntityParts>(),
            &StateNames::new(world.resource::<Content>()),
            self.passengers.iter().map(|p| p.feet),
        )
        .expect("validated flight");
        crate::script::main::ship(world, true, &self.from, at + self.blocks[0].offset);
        world
            .run_system_once_with(
                move |In((payload, blocks, items)): In<(
                    Vec<Block>,
                    Vec<VoxelBlock>,
                    Vec<transit::Carried>,
                )>,
                      mut commands: Commands,
                      content: Res<Content>,
                      mut voxels: Voxels,
                      parts: Res<BlockEntityParts>,
                      map: Res<ChunkMap>,
                      time: Res<WorldTime>,
                      mut queue: ResMut<ScheduleQueue>,
                      mut ticks: Query<&mut ScheduledTicks>| {
                    for (saved, block) in payload.into_iter().zip(blocks) {
                        let pos = at + saved.offset;
                        let (coord, local) = ChunkCoord::split(pos);
                        let chunk = map.get(coord).unwrap();
                        assert!(voxels.relocate(pos, block));
                        voxels.set_damage(pos, saved.damage);
                        let state = voxels.get(pos).unwrap();
                        let def = content.block_of(state);
                        if def.has_block_entity() {
                            let data = BlockEntityData {
                                kind: def.id.clone(),
                                parts: saved.parts,
                            };
                            spawn_block_entity(
                                &mut commands,
                                &parts,
                                &content,
                                chunk,
                                pos,
                                state,
                                Some(&data),
                            );
                        }
                        if let Some(left) = saved.scheduled
                            && let Ok(mut ticks) = ticks.get_mut(chunk)
                        {
                            ticks.put(
                                &mut queue,
                                pos,
                                local,
                                Scheduled {
                                    due: time.ticks.saturating_add(left),
                                    block: content.state(state).block,
                                },
                            );
                        }
                    }
                    for mut item in items {
                        item.tube += at;
                        item.behind += at;
                        if let Some(to) = &mut item.to {
                            to.machine += at
                        }
                        transit::spawn_carried(&mut commands, item);
                    }
                },
                (self.blocks, blocks, items),
            )
            .unwrap();
        let mut strung = world.resource_mut::<SpanEdits>();
        for [a, b] in self.cables {
            strung.string(at + a, at + b);
        }
        let mut ids = Vec::new();
        for mut p in self.passengers.drain(..) {
            ids.push(p.id);
            let position = p
                .file
                .position
                .as_mut()
                .expect("checked at boarding or load");
            position.feet = (p.feet + at.as_dvec3()).to_array();
            position.flying = false;
            world.resource_scope(|world, mut waiting: Mut<PlayersWaiting>| {
                waiting.save(
                    world.resource::<WorldFiles>(),
                    world.get_resource::<WorldFolder>(),
                    p.id,
                    &p.file,
                );
            });
            world.resource_mut::<LeftPlayers>().0.insert(
                p.id,
                LeftPlayer {
                    file: p.file,
                    keep_saved: false,
                },
            );
            if let Some(mut client) = p.client {
                for chunk in client.unload {
                    client.joining.link.send(ServerMessage::Unload(chunk));
                }
                world
                    .resource_mut::<Arrivals>()
                    .0
                    .insert(p.id, client.arrival);
                world.resource_mut::<Incoming>().0.push(client.joining);
            }
        }
        world.resource_mut::<SaveNow>().ask(SaveNow::WithAnother);
        ids
    }
}

/// One log for the whole world, on its first app. Other planets never
/// open or write a second copy.
#[derive(Resource, Serialize, Deserialize)]
pub struct Flights {
    format: u32,
    pub ships: Vec<Flight>,
    #[serde(skip)]
    dirty: bool,
}

const FILE: &str = "flights.json5";
impl Flights {
    pub fn open(
        folder: Option<&Path>,
        content: &Content,
        registry: &BlockEntityParts,
    ) -> Result<Self, String> {
        let empty = Self {
            format: 1,
            ships: vec![],
            dirty: false,
        };
        let Some(folder) = folder else {
            return Ok(empty);
        };
        let text = match std::fs::read_to_string(folder.join(FILE)) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty),
            Err(e) => return Err(format!("Can't read {FILE}: {e}")),
        };
        let log: Self = json5::from_str(&text).map_err(|e| format!("Can't read {FILE}: {e}"))?;
        if log.format != 1 {
            return Err(format!("Unknown {FILE} format"));
        }
        if log.ships.is_empty() {
            return Ok(log);
        }
        let names = StateNames::new(content);
        let mut ids = HashSet::new();
        let mut destinations = HashSet::new();
        for ship in &log.ships {
            if destinations.insert(ship.to.clone()) {
                defaria_core::save::check_world(folder, content, None, Some(&ship.to))?;
            }
            let site = &ship.site;
            let mut offsets = HashSet::new();
            if !Space::valid_aim(site.aim)
                || !(1..=24).contains(&site.radius)
                || !(0.0..=60.0).contains(&ship.remaining)
                || site.size.min_element() < 1
                || site.size.max_element() > 32
                || ship.blocks.is_empty()
                || ship.blocks.iter().any(|b| {
                    b.offset.min_element() < 0
                        || b.offset.cmpge(site.size).any()
                        || !offsets.insert(b.offset)
                })
                || Site::new(
                    site.aim,
                    site.radius,
                    &ship.blocks.iter().map(|b| b.offset).collect::<Vec<_>>(),
                ) != (site.clone(), IVec3::ZERO)
                || (ship.cables.iter())
                    .any(|[a, b]| a == b || !offsets.contains(a) || !offsets.contains(b))
                || ship.passengers.is_empty()
                || ship.passengers.iter().any(|p| {
                    !ids.insert(p.id)
                        || !p.feet.is_finite()
                        || p.feet.min_element() < 0.
                        || p.feet.cmpge(site.size.as_dvec3()).any()
                        || p.file.planet.as_deref() != Some(ship.to.as_str())
                        || p.file.position.is_none_or(|pos| pos.look.look().is_none())
                        || p.file.format != crate::save::player::PLAYER_FORMAT
                        || !p.keeps_inventory(content)
                })
                || Flight::unpack(
                    &ship.blocks,
                    &ship.items,
                    site.size,
                    content,
                    registry,
                    &names,
                    ship.passengers.iter().map(|p| p.feet),
                )
                .is_none()
            {
                return Err(format!(
                    "Can't restore a ship in {FILE}. Check the world's mods."
                ));
            }
        }
        Ok(log)
    }

    pub fn changed(&mut self) {
        self.dirty = true;
    }

    /// A returning passenger waits on the ship, with a new connection's
    /// first visit. The old connection's terrain isn't theirs to unload.
    pub fn rejoin(&mut self, mut joining: Joining) -> Option<Joining> {
        for ship in &mut self.ships {
            if let Some(p) = ship.passengers.iter_mut().find(|p| p.id == joining.id) {
                joining.link.send(ServerMessage::LiftOff {
                    control: None,
                    to: ship.to.clone(),
                    seconds: ship.remaining,
                    visit: 0,
                });
                p.client = Some(Client {
                    paused: false,
                    joining,
                    arrival: default(),
                    unload: vec![],
                });
                ship.waiting = false;
                return None;
            }
        }
        Some(joining)
    }
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<Requests>()
        .add_systems(Last, requests)
        .add_systems(
            Update,
            save.in_set(BeforeChunkSave)
                .run_if(resource_exists::<Flights>),
        )
        .add_systems(SaveOnExit, save.in_set(BeforeChunkSave));
}

fn save(
    log: Option<ResMut<Flights>>,
    folder: Option<Res<WorldFolder>>,
    saving: Res<ChunksSaving>,
    files: Res<WorldFiles>,
) {
    let (Some(mut log), Some(folder)) = (log, folder) else {
        return;
    };
    if saving.loaded && (log.dirty || !log.ships.is_empty()) {
        files.put_json5(folder.0.join(FILE), "ships in flight", &*log);
        log.dirty = false;
    }
}
