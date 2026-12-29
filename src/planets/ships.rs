//! Coordinate launch across the two apps. The source remains playable
//! while destination chunks load. Only after a second, current inspection
//! do we detach anybody or spend fuel.
use super::*;
use defaria_server::ship::{
    Site,
    flight::{self, Flights, Request},
};

pub(super) struct Checking {
    from: String,
    request: Request,
    site: Site,
    loaders: Vec<Entity>,
}

fn refuse(world: &mut World, pilot: Entity, reason: &str) {
    if let Some(mut connection) = world.get_mut::<Connection>(pilot) {
        connection.send(refusal(format!(
            "{}{reason}",
            defaria_core::ship::LAUNCH_REFUSAL
        )));
    }
}

impl Planets {
    pub(super) fn ships(&mut self, seconds: f32) {
        let idle = self.checking.is_empty()
            && self
                .first()
                .world()
                .get_resource::<Flights>()
                .is_none_or(|log| log.ships.is_empty())
            && self.planets.iter().all(|planet| {
                planet
                    .app
                    .world()
                    .get_resource::<flight::Requests>()
                    .is_none_or(|requests| requests.0.is_empty())
            });
        if idle {
            return;
        }
        let Some(mut log) = self.first_mut().world_mut().remove_resource::<Flights>() else {
            return;
        };
        let mut moving = Vec::new();
        for mut ship in std::mem::take(&mut log.ships) {
            let aim = ship.receive();
            if self
                .first()
                .world()
                .resource::<defaria_server::server::PauseWithPlayers>()
                .0
                && ship.paused() == Some(true)
            {
                moving.push(ship);
                continue;
            }
            ship.remaining = (ship.remaining - seconds).max(0.);
            let Ok(index) = self.planet(&ship.to) else {
                moving.push(ship);
                continue;
            };
            let world = self.planets[index].app.world_mut();
            if let Some(aim) = aim {
                ship.retarget(world, aim)
            }
            if ship.loaders.is_empty() {
                ship.loaders = ship.site.load(world)
            }
            if ship.remaining > 0. || !ship.site.loaded(world) {
                moving.push(ship);
                continue;
            }
            // A player may have built here since launch. Never clear
            // their work. Hold the ship intact and try again later.
            let Some(at) = ship.site.find(world) else {
                ship.hold(world);
                moving.push(ship);
                continue;
            };
            for loader in ship.loaders.drain(..) {
                world.despawn(loader);
            }
            let to = ship.to.clone();
            for id in ship.land(world, at) {
                self.on.insert(id, to.clone());
            }
            log.changed();
            self.planets[0].save_with_another();
        }
        log.ships = moving;

        for check in std::mem::take(&mut self.checking) {
            let Some(dest) = self.index(Some(&check.request.to)) else {
                continue;
            };
            let world = self.planets[dest].app.world_mut();
            if !check.site.loaded(world) {
                self.checking.push(check);
                continue;
            }
            let free = check.site.find(world).is_some();
            for loader in check.loaders {
                world.despawn(loader);
            }
            let Some(from) = self.index(Some(&check.from)) else {
                continue;
            };
            let world = self.planets[from].app.world_mut();
            let pilot = check.request.pilot;
            if !free {
                refuse(world, pilot, "No safe landing nearby. Try another location");
                continue;
            }
            let launched = flight::check(world, &check.request).and_then(|ready| {
                if ready.site != check.site {
                    return Err("The ship changed. Try again");
                }
                flight::launch(world, &check.request, ready)
            });
            match launched {
                Err(reason) => refuse(world, pilot, reason),
                Ok(mut ship) => {
                    ship.loaders = ship.site.load(self.planets[dest].app.world_mut());
                    log.ships.push(ship);
                    log.changed();
                    self.planets[from].save_with_another();
                    self.planets[0].save_with_another();
                }
            }
        }
        for from in 0..self.planets.len() {
            let Some(mut requests) = self.planets[from]
                .app
                .world_mut()
                .get_resource_mut::<flight::Requests>()
            else {
                continue;
            };
            let requests = std::mem::take(&mut requests.0);
            let id = self.planets[from].id.clone();
            for request in requests {
                let pilot = request.pilot;
                if self
                    .checking
                    .iter()
                    .any(|c| c.from == id && c.request.pilot == pilot)
                {
                    continue;
                }
                let world = self.planets[from].app.world_mut();
                let ready = match flight::check(world, &request) {
                    Ok(ready) => ready,
                    Err(reason) => {
                        refuse(world, pilot, reason);
                        continue;
                    }
                };
                match self.planet(&request.to) {
                    Err(reason) => {
                        let reason = self.for_players(&reason);
                        refuse(self.planets[from].app.world_mut(), pilot, &reason);
                    }
                    Ok(index) => {
                        let loaders = ready.site.load(self.planets[index].app.world_mut());
                        self.checking.push(Checking {
                            from: id.clone(),
                            request,
                            site: ready.site,
                            loaders,
                        });
                    }
                }
            }
        }
        self.first_mut().world_mut().insert_resource(log);
    }
}
