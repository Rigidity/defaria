//! Sample the world's actual generated column. Coordinates follow immediately,
//! but a title waits for a settled crossing and only goes to that connection.
use crate::{
    server::Connection, spawn::PlaceOnGround, stats::Dead, streaming::WorldSource,
    worldgen::TerrainSettings,
};
use bevy::prelude::*;
use defaria_core::{content::Content, net::ServerMessage, physics::Body};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub struct LocationPlugin;
impl Plugin for LocationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Last, locate.after(crate::server::SendSystems));
    }
}

#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(Crossing)]
pub struct Visits {
    planets: BTreeSet<String>,
    regions: BTreeSet<(String, String)>,
    last_planet: Option<String>,
}

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
struct Crossing {
    sample: Option<(IVec2, Option<u8>)>,
    settled: Option<Option<u8>>,
    elapsed: f32,
    cooldown: f32,
    respawning: bool,
}

impl Crossing {
    // A stationary player just across the line can still discover the place,
    // but the two-block border band needs a longer stay.
    fn ready(&mut self, region: Option<u8>, inside: bool, dt: f32) -> bool {
        self.cooldown = (self.cooldown - dt).max(0.);
        if self.settled == Some(region) {
            self.elapsed = 0.;
            return false;
        }
        self.elapsed += dt;
        let dwell = if inside || self.settled.is_none() {
            1.5
        } else {
            6.
        };
        if self.elapsed < dwell || self.cooldown > 0. {
            return false;
        }
        self.settled = Some(region);
        self.elapsed = 0.;
        true
    }
}

fn locate(
    time: Res<Time>,
    content: Res<Content>,
    source: Option<Res<WorldSource>>,
    settings: Res<TerrainSettings>,
    mut players: Query<(
        &Body,
        &mut Connection,
        &mut Visits,
        &mut Crossing,
        Has<Dead>,
        Has<PlaceOnGround>,
    )>,
) {
    let Some(planet) = content.planet() else {
        return;
    };
    let Some(terrain) = source.as_ref().and_then(|s| s.terrain.as_ref()) else {
        return;
    };
    let biomes = planet.biomes_for(settings.generator);
    for (body, mut connection, mut visits, mut crossing, dead, placing) in &mut players {
        if dead {
            *crossing = Crossing {
                respawning: true,
                ..default()
            };
            continue;
        }
        if placing {
            continue;
        }
        let at = body.position.xz().floor().as_ivec2();
        let old = crossing.sample;
        let region = match old {
            Some((column, id)) if at == column => id,
            _ => biomes.map(|_| terrain.region(at)),
        };
        let biome = region.and_then(|i| biomes?.list.get(i as usize));
        if old.map(|(_, id)| id) != Some(region) {
            crossing.elapsed = 0.;
            connection.send(ServerMessage::Biome(biome.map(|b| {
                defaria_core::net::Region {
                    planet: planet.id.clone(),
                    id: b.id.clone(),
                    name: b.name.clone(),
                }
            })));
        }
        crossing.sample = Some((at, region));
        let initial = crossing.settled.is_none();
        let inside = initial
            || crossing.settled == Some(region)
            || region.is_none_or(|id| {
                [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y]
                    .iter()
                    .all(|d| terrain.region(at + *d * 2) == id)
            });
        if !crossing.ready(region, inside, time.delta_secs()) {
            continue;
        }
        let entering = visits.last_planet.as_ref() != Some(&planet.id);
        let first_planet = visits.planets.insert(planet.id.clone());
        visits.last_planet = Some(planet.id.clone());
        let first_region = biome.is_some_and(|b| {
            visits
                .regions
                .insert((planet.id.clone(), b.discovery_id.clone()))
        });
        let first = first_planet || first_region;
        if initial && !first && (crossing.respawning || !entering) {
            continue;
        }
        let title = match biome {
            Some(b) if entering => format!("{} · {}", planet.name, b.name),
            Some(b) => b.name.clone(),
            None => planet.name.clone(),
        };
        connection.send(ServerMessage::Arrival { title, first });
        crossing.cooldown = 12.;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crossings_need_dwell_distance_and_cooldown() {
        let mut c = Crossing::default();
        assert!(!c.ready(Some(0), true, 1.));
        assert!(c.ready(Some(0), true, 0.5));
        c.cooldown = 12.;
        assert!(!c.ready(Some(1), true, 3.));
        assert!(!c.ready(Some(0), true, 9.));
        for _ in 0..20 {
            assert!(!c.ready(Some(1), false, 4.));
            assert!(!c.ready(Some(0), false, 0.1));
        }
        assert!(c.ready(Some(1), false, 6.));
        assert!(!c.ready(Some(1), true, 50.));
    }

    #[test]
    fn each_connection_discovers_for_itself() {
        use bevy::{math::DVec3, time::TimeUpdateStrategy};
        use defaria_core::{content::fixture, net::link};
        let mut app = crate::testing::world_app(fixture().clone())
            .resource(defaria_core::save::NewWorldPlanet("fixture:varied".into()))
            .plugins(LocationPlugin)
            .resource(TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(100),
            ))
            .build();
        let mut clients = [false, true].map(|known| {
            let (client, server) = link();
            let mut visits = Visits::default();
            if known {
                let id = "fixture:varied".to_string();
                visits.last_planet = Some(id.clone());
                visits.planets.insert(id.clone());
                for b in &app
                    .world()
                    .resource::<Content>()
                    .planet()
                    .unwrap()
                    .biomes
                    .as_ref()
                    .unwrap()
                    .list
                {
                    visits.regions.insert((id.clone(), b.discovery_id.clone()));
                }
            }
            app.world_mut().spawn((
                Body::new(DVec3::ZERO, DVec3::ONE, 0.),
                Connection::new(server),
                visits,
            ));
            client
        });
        for _ in 0..20 {
            app.update();
        }
        for (index, client) in clients.iter_mut().enumerate() {
            let messages = client.receive();
            let content = app.world().resource::<Content>();
            let planet = content.planet().unwrap();
            let terrain = app
                .world()
                .resource::<WorldSource>()
                .terrain
                .as_ref()
                .unwrap();
            let generator = app.world().resource::<TerrainSettings>().generator;
            let biome =
                &planet.biomes_for(generator).unwrap().list[terrain.region(IVec2::ZERO) as usize];
            assert!(
                messages
                    .iter()
                    .any(|m| matches!(m, ServerMessage::Biome(Some(r)) if r.planet==planet.id && r.id==biome.id && r.name==biome.name))
            );
            assert_eq!(
                messages
                    .iter()
                    .filter(|m| matches!(m, ServerMessage::Arrival { first: true, .. }))
                    .count(),
                1 - index
            );
        }
    }
}
