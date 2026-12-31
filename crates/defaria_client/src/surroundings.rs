//! What's around the local player, for what plays by a `when` (a
//! planet's `music` and `ambience`): [`AroundPlayer`] reads it all into a
//! [`Surroundings`].

use bevy::{ecs::system::SystemParam, prelude::*};

use crate::{sky::SkyClock, weather::Clouds};
use defaria_core::{
    content::{Planet, hazard::Surroundings},
    fluid::FluidView,
    light::{ChunkLight, sky_light},
    player::LocalPlayer,
};

/// The world around the local player.
#[derive(SystemParam)]
pub struct AroundPlayer<'w, 's> {
    origin: crate::origin::Origin<'w>,
    fluids: FluidView<'w, 's>,
    lights: Query<'w, 's, &'static ChunkLight>,
    clock: Res<'w, SkyClock>,
    clouds: Option<Res<'w, Clouds>>,
    players: Query<'w, 's, &'static Transform, With<LocalPlayer>>,
}

impl AroundPlayer<'_, '_> {
    /// The sky light at `pos`, if its chunk is loaded and lit.
    pub fn sky_light(&self, pos: IVec3) -> Option<u8> {
        sky_light(&self.fluids.map, &self.lights, pos)
    }

    pub fn under_roof(&self, eyes: IVec3) -> bool {
        let reader = self.fluids.reader();
        defaria_core::weather::under_roof(reader.content, eyes, |at| reader.chunks.get(at))
    }

    /// What's around the player, on `planet`, with their eyes at `eyes`;
    /// `None` while there's no local player.
    pub fn read(
        &self,
        eyes: impl Into<bevy::math::DVec3>,
        planet: &Planet,
    ) -> Option<Surroundings> {
        let eyes = eyes.into();
        Some(Surroundings {
            feet: self.origin.world(self.players.single().ok()?.translation).y,
            sky_light: self.sky_light(eyes.floor().as_ivec3()),
            time: self.clock.time_of_day(&planet.sky),
            // As the server says it, not as it's eased in, so a `when`
            // holds here as a hazard's does there, and a narrow range
            // isn't swept through as the clouds come over.
            rain: self.clouds.as_ref().map_or(0.0, |clouds| clouds.heard),
            submerged: self.fluids.fluid_at(eyes).is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use defaria_core::{
        content::{Content, block, fixture},
        light::{Light, SKY},
        testing::{chunk_app, insert_chunk},
        world::Chunk,
    };

    /// In a chunk with water up to y 4, under the sky at noon, as the
    /// server last said it rains: eyes in the water or above it, and
    /// nowhere loaded.
    #[test]
    fn it_reads_the_world_around_the_player() {
        let mut app = chunk_app(fixture().clone(), Duration::ZERO);
        let noon = fixture().planet().unwrap().sky.next(0, 0.5);
        app.insert_resource(SkyClock {
            ticks: noon as f64,
            heard: Some(noon),
        });
        let mut light = Light::default();
        light.set(SKY, 12);
        let mut chunk = Chunk::default();
        for y in 0..4 {
            chunk.fill_fluid_at(IVec3::new(8, y, 8), block("water"));
        }
        insert_chunk(&mut app, IVec3::ZERO, (chunk, ChunkLight::uniform(light)));
        let read = |app: &mut App, eyes: Vec3| {
            app.world_mut()
                .run_system_once(move |around: AroundPlayer, content: Res<Content>| {
                    around.read(eyes, content.planet().unwrap())
                })
                .unwrap()
        };
        let under = Vec3::new(8.5, 2.5, 8.5);
        assert_eq!(read(&mut app, under), None, "no player");

        app.world_mut()
            .spawn((LocalPlayer, Transform::from_xyz(8.5, 1.0, 8.5)));
        let there = read(&mut app, under).unwrap();
        assert_eq!((there.feet, there.sky_light), (1.0, Some(12)));
        assert!((there.time - 0.5).abs() < 1e-3, "{}", there.time);
        assert_eq!((there.rain, there.submerged), (0.0, true));

        // Easing in, the clouds aren't there yet, but it's raining.
        app.insert_resource(Clouds {
            heard: 0.75,
            rain: 0.1,
            told: true,
            ..default()
        });
        let above = read(&mut app, Vec3::new(8.5, 6.5, 8.5)).unwrap();
        assert_eq!((above.rain, above.submerged), (0.75, false));
        let away = read(&mut app, Vec3::splat(1000.0)).unwrap();
        assert_eq!((away.sky_light, away.submerged), (None, false));
    }
}
