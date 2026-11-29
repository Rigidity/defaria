//! The sky: the colour of the planet the world is on (`sky` in a mod's
//! `planets/`), as the clear colour, which the fog fades into too
//! (`fog`). Set again whenever the content changes, as joining a server
//! with other mods does.

use bevy::prelude::*;

use defaria_core::content::Content;

pub struct SkyPlugin;

impl Plugin for SkyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ClearColor>().add_systems(
            PreUpdate,
            set_sky_color.run_if(resource_exists_and_changed::<Content>),
        );
    }
}

/// The planet's sky colour, if the content has a planet; with none, the
/// sky is left as it was.
fn set_sky_color(content: Res<Content>, mut sky: ResMut<ClearColor>) {
    if let Some(planet) = content.planet()
        && sky.0 != planet.sky
    {
        sky.0 = planet.sky;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    /// The sky is the planet's, and follows the content when it's
    /// replaced.
    #[test]
    fn the_sky_is_the_planets_colour() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .add_plugins(SkyPlugin);
        app.update();
        let planet = fixture().planet().unwrap();
        assert_eq!(app.world().resource::<ClearColor>().0, planet.sky);
        assert_eq!(planet.sky, Srgba::hex("#87bff2").unwrap().into());

        let mut other = fixture().clone();
        let red = Color::srgb(1.0, 0.0, 0.0);
        other.planets.last_mut().unwrap().sky = red;
        app.insert_resource(other);
        app.update();
        assert_eq!(app.world().resource::<ClearColor>().0, red);
    }
}
