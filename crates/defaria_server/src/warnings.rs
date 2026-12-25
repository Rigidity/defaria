//! What players are told, in the chat, is wrong with how the world was
//! read: the parts of it whose region files can't be
//! ([`RegionTrouble`]), and what [`Warnings::tell`] has for one player as
//! they join. Those playing hear of regions as they're found, several at
//! once in one line, and whoever joins later hears of them all.

use bevy::{platform::collections::HashMap, prelude::*};
use defaria_core::identity::PlayerId;

use crate::{
    chat::refusal,
    save::RegionTrouble,
    server::{Connection, SendSystems},
    streaming::WorldSource,
};

pub struct WarningsPlugin;

impl Plugin for WarningsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Warnings>()
            .add_systems(Last, send_warnings.in_set(SendSystems));
    }
}

/// How long after a region that can't be read is found those playing are
/// told, in seconds, so the others found with it go in the same line.
const GATHER_SECONDS: f32 = 2.0;

/// What's wrong with how the world was read, and who's yet to be told.
#[derive(Resource, Debug, Default)]
pub struct Warnings {
    /// What each player is told once they're here.
    waiting: HashMap<PlayerId, Vec<String>>,
    regions: Vec<RegionTrouble>,
    /// How many of `regions` those playing have been told of.
    told: usize,
    /// Seconds until they're told of the rest.
    gathering: f32,
}

impl Warnings {
    /// Notes the regions `found` this frame, `delta` seconds after the
    /// last, but for those known already (a region is read again after a
    /// while). Whether it's time those playing are told of the new ones.
    fn gather(&mut self, found: Vec<RegionTrouble>, delta: f32) -> bool {
        let gathering = self.told < self.regions.len();
        for region in found {
            if !self.regions.contains(&region) {
                self.regions.push(region);
            }
        }
        if self.told == self.regions.len() {
            return false;
        }
        if !gathering {
            self.gathering = GATHER_SECONDS;
            return false;
        }
        self.gathering -= delta;
        self.gathering <= 0.0
    }

    /// Has player `id`, who's joining, told `text` once they're here.
    pub fn tell(&mut self, id: PlayerId, text: String) {
        self.waiting.entry(id).or_default().push(text);
    }
}

fn send_warnings(
    time: Res<Time>,
    source: Option<Res<WorldSource>>,
    mut warnings: ResMut<Warnings>,
    mut players: Query<(&PlayerId, &mut Connection)>,
) {
    let found = source.map_or_else(Vec::new, |source| source.store.take_troubles());
    let warnings = warnings.bypass_change_detection();
    let due = warnings.gather(found, time.delta_secs());
    for (id, mut connection) in &mut players {
        let regions = if connection.is_added() {
            for text in warnings.waiting.remove(id).unwrap_or_default() {
                connection.send(refusal(text));
            }
            // Any not due yet they hear of with everyone.
            let told = if due {
                warnings.regions.len()
            } else {
                warnings.told
            };
            &warnings.regions[..told]
        } else if due {
            &warnings.regions[warnings.told..]
        } else {
            continue;
        };
        for text in region_warnings(regions) {
            connection.send(refusal(text));
        }
    }
    if due {
        warnings.told = warnings.regions.len();
    }
}

/// What players are told of `regions`: a line for those kept as they are,
/// and one for those starting over.
fn region_warnings(regions: &[RegionTrouble]) -> Vec<String> {
    let line = |kept: bool, means: &str| {
        let mut files = regions
            .iter()
            .filter(|region| region.kept == kept)
            .map(|region| region.file.as_str());
        let first = files.next()?;
        let more = match files.count() {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        Some(format!(
            "Part of this world can't be read ({first}{more}). {means}"
        ))
    };
    [
        line(
            true,
            "What can't be looks new, and nothing you change there is saved, so the file stays as \
             it is.",
        ),
        line(
            false,
            "It starts over as new; the damaged file is kept beside it, named .broken.",
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use defaria_core::net::{ClientLink, ServerMessage, link};

    use super::*;

    fn trouble(file: &str, kept: bool) -> RegionTrouble {
        RegionTrouble {
            file: file.into(),
            kept,
        }
    }

    /// Regions found close together are told of together, once each.
    #[test]
    fn regions_are_gathered_before_they_are_told() {
        let mut warnings = Warnings::default();
        assert!(!warnings.gather(vec![], 1.0));
        assert!(!warnings.gather(vec![trouble("a", true)], 1.0));
        assert!(!warnings.gather(vec![trouble("b", true)], 1.0));
        assert!(warnings.gather(vec![], 1.0), "two seconds after the first");
        assert_eq!(warnings.regions.len(), 2);
        warnings.told = 2;
        // Read again: nothing new.
        assert!(!warnings.gather(vec![trouble("a", true)], 5.0));
        assert!(!warnings.gather(vec![], 5.0));
        // Another, later, waits as the first did.
        assert!(!warnings.gather(vec![trouble("c", false)], 5.0));
        assert!(!warnings.gather(vec![], 1.0));
        assert!(warnings.gather(vec![], 1.0));
        assert_eq!(warnings.regions[warnings.told..], [trouble("c", false)]);
    }

    /// Those playing are told when a region is due; one who joins after is
    /// told at once, and one who joined before it's due with the others.
    #[test]
    fn players_who_join_later_are_told_of_regions_too() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                200,
            )))
            .init_resource::<Warnings>()
            .add_systems(Last, send_warnings);
        let mut joined = 0;
        let mut join = |app: &mut App| {
            joined += 1;
            let (client, server) = link();
            app.world_mut()
                .spawn((PlayerId([joined; 32]), Connection::new(server)));
            client
        };
        let told = |client: &mut ClientLink| {
            let messages = client.receive().into_iter();
            messages
                .filter(|message| matches!(message, ServerMessage::Chat(_)))
                .count()
        };
        let mut early = join(&mut app);
        app.update();
        app.world_mut()
            .resource_mut::<Warnings>()
            .regions
            .push(trouble("a", true));
        let mut meanwhile = join(&mut app);
        app.update();
        assert_eq!((told(&mut early), told(&mut meanwhile)), (1, 1));
        let mut late = join(&mut app);
        app.world_mut()
            .resource_mut::<Warnings>()
            .tell(PlayerId([3; 32]), "where you are".into());
        app.update();
        assert_eq!(told(&mut late), 2, "the region and what's theirs");
        app.update();
        let clients = [&mut early, &mut meanwhile, &mut late];
        assert_eq!(clients.map(told), [0, 0, 0]);

        // One who joins while another is gathered hears of it when it's
        // due, with the rest.
        let mut warnings = app.world_mut().resource_mut::<Warnings>();
        warnings.regions.push(trouble("b", true));
        warnings.gathering = GATHER_SECONDS;
        let mut last = join(&mut app);
        app.update();
        assert_eq!((told(&mut early), told(&mut last)), (0, 1), "a, not b");
        for _ in 0..11 {
            app.update();
        }
        assert_eq!((told(&mut early), told(&mut last)), (1, 1));
    }

    #[test]
    fn regions_are_told_in_a_line_for_what_becomes_of_them() {
        assert!(region_warnings(&[]).is_empty());
        let lines = region_warnings(&[
            trouble("a", true),
            trouble("b", false),
            trouble("c", true),
            trouble("d", true),
        ]);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("(a and 2 more)") && lines[0].contains("nothing you change"));
        assert!(lines[1].contains("(b)") && lines[1].contains(".broken"));
    }
}
