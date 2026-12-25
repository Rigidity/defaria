//! What players are told, in the chat, is wrong with how the world was
//! read: the parts of it that can't be ([`Trouble`]), and what
//! [`Warnings::tell`] has for one player as they join. Those playing hear of
//! parts as they're found, several at once in one line, and whoever joins
//! later hears of them all. And that it can't be written ([`SaveFailure`]),
//! once, until it can again.

use bevy::{platform::collections::HashMap, prelude::*};
use defaria_core::{
    identity::PlayerId,
    net::ServerMessage,
    save::{SaveFailure, WorldFiles},
};

use crate::{
    chat::{notice, refusal},
    save::{Outcome, Trouble},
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

/// How long after a part that can't be read is found those playing are
/// told, in seconds, so the others found with it go in the same line.
const GATHER_SECONDS: f32 = 2.0;

/// What's wrong with how the world was read, and who's yet to be told.
#[derive(Resource, Debug, Default)]
pub struct Warnings {
    /// What each player is told once they're here.
    waiting: HashMap<PlayerId, Vec<String>>,
    troubles: Vec<Trouble>,
    /// How many of `troubles` those playing have been told of.
    told: usize,
    /// Seconds until they're told of the rest.
    gathering: f32,
    /// What the last save of another of the world's planets couldn't write,
    /// which `defaria::planets` puts here: there may be nobody there to hear.
    pub elsewhere: Option<SaveFailure>,
    /// Players have been told the world can't be saved, and not yet that it
    /// can again.
    unsaved: bool,
}

impl Warnings {
    /// Notes the parts `found` this frame, `delta` seconds after the
    /// last, but for those known already (a region is read again after a
    /// while). Whether it's time those playing are told of the new ones.
    fn gather(&mut self, found: Vec<Trouble>, delta: f32) -> bool {
        let gathering = self.told < self.troubles.len();
        for trouble in found {
            if !self.troubles.contains(&trouble) {
                self.troubles.push(trouble);
            }
        }
        if self.told == self.troubles.len() {
            return false;
        }
        if !gathering {
            self.gathering = GATHER_SECONDS;
            return false;
        }
        self.gathering -= delta;
        self.gathering <= 0.0
    }

    /// What those playing are told of the last save, if it went otherwise
    /// than the one before: `failure` is what it couldn't write.
    fn save_changed(&mut self, failure: Option<&SaveFailure>) -> Option<ServerMessage> {
        if self.unsaved == failure.is_some() {
            return None;
        }
        self.unsaved = failure.is_some();
        Some(match failure {
            Some(failure) => cant_save(failure),
            None => notice("The world is saved again."),
        })
    }

    /// Has player `id`, who's joining, told `text` once they're here.
    pub fn tell(&mut self, id: PlayerId, text: String) {
        self.waiting.entry(id).or_default().push(text);
    }
}

fn send_warnings(
    time: Res<Time>,
    source: Option<Res<WorldSource>>,
    files: Option<Res<WorldFiles>>,
    mut warnings: ResMut<Warnings>,
    mut players: Query<(&PlayerId, &mut Connection)>,
) {
    let store = source.as_ref().map(|source| &source.store);
    let found = store.map_or_else(Vec::new, |store| store.take_troubles());
    let warnings = warnings.bypass_change_detection();
    let failure = (store.and_then(|store| store.failure()))
        .or_else(|| files?.failure())
        .or_else(|| warnings.elsewhere.clone());
    let due = warnings.gather(found, time.delta_secs());
    let save_changed = warnings.save_changed(failure.as_ref());
    for (id, mut connection) in &mut players {
        let of_saves = match &failure {
            Some(failure) if connection.is_added() => Some(cant_save(failure)),
            _ if connection.is_added() => None,
            _ => save_changed.clone(),
        };
        if let Some(line) = of_saves {
            connection.send(line);
        }
        let troubles = if connection.is_added() {
            for text in warnings.waiting.remove(id).unwrap_or_default() {
                connection.send(refusal(text));
            }
            // Any not due yet they hear of with everyone.
            let told = if due {
                warnings.troubles.len()
            } else {
                warnings.told
            };
            &warnings.troubles[..told]
        } else if due {
            &warnings.troubles[warnings.told..]
        } else {
            continue;
        };
        for text in trouble_lines(troubles) {
            connection.send(refusal(text));
        }
    }
    if due {
        warnings.told = warnings.troubles.len();
    }
}

/// What players are told when a save couldn't write `failure`.
fn cant_save(failure: &SaveFailure) -> ServerMessage {
    refusal(format!(
        "This world can't be saved ({failure}). It's tried again with every autosave; what \
         changes until then is lost if the game closes."
    ))
}

/// What players are told of `troubles`: a line for each kind of outcome.
fn trouble_lines(troubles: &[Trouble]) -> Vec<String> {
    // The first file of each outcome, and how many more there are.
    let mut outcomes: Vec<(&Trouble, usize)> = Vec::new();
    for trouble in troubles {
        match (outcomes.iter_mut()).find(|(first, _)| first.outcome == trouble.outcome) {
            Some((_, more)) => *more += 1,
            None => outcomes.push((trouble, 0)),
        }
    }
    let line = |(Trouble { file, outcome }, more): (&Trouble, usize)| {
        let more = match more {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        let means = match outcome {
            Outcome::LeftAlone => {
                "What can't be looks new, and nothing you change there is saved, so the file \
                 stays as it is."
            }
            Outcome::RegionStartsOver => {
                "It starts over as new; the damaged file is kept beside it, named .broken."
            }
            Outcome::ChunkStartsOver => {
                "It starts over as new; a copy of what was there is kept in the world's folder."
            }
        };
        format!("Part of this world can't be read ({file}{more}). {means}")
    };
    outcomes.into_iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use defaria_core::net::{ClientLink, link};

    use super::*;
    use Outcome::{ChunkStartsOver, LeftAlone, RegionStartsOver};

    fn trouble(file: &str, outcome: Outcome) -> Trouble {
        Trouble {
            file: file.into(),
            outcome,
        }
    }

    /// Regions found close together are told of together, once each.
    #[test]
    fn regions_are_gathered_before_they_are_told() {
        let mut warnings = Warnings::default();
        assert!(!warnings.gather(vec![], 1.0));
        assert!(!warnings.gather(vec![trouble("a", LeftAlone)], 1.0));
        assert!(!warnings.gather(vec![trouble("b", LeftAlone)], 1.0));
        assert!(warnings.gather(vec![], 1.0), "two seconds after the first");
        assert_eq!(warnings.troubles.len(), 2);
        warnings.told = 2;
        // Read again: nothing new.
        assert!(!warnings.gather(vec![trouble("a", LeftAlone)], 5.0));
        assert!(!warnings.gather(vec![], 5.0));
        // Another, later, waits as the first did.
        assert!(!warnings.gather(vec![trouble("c", RegionStartsOver)], 5.0));
        assert!(!warnings.gather(vec![], 1.0));
        assert!(warnings.gather(vec![], 1.0));
        assert_eq!(
            warnings.troubles[warnings.told..],
            [trouble("c", RegionStartsOver)]
        );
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
            .troubles
            .push(trouble("a", LeftAlone));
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
        warnings.troubles.push(trouble("b", LeftAlone));
        warnings.gathering = GATHER_SECONDS;
        let mut last = join(&mut app);
        app.update();
        assert_eq!((told(&mut early), told(&mut last)), (0, 1), "a, not b");
        for _ in 0..11 {
            app.update();
        }
        assert_eq!((told(&mut early), told(&mut last)), (1, 1));
    }

    /// Players are told once that the world can't be saved, and once that it
    /// can again; those who join meanwhile are told as they do.
    #[test]
    fn players_are_told_when_the_world_cant_be_saved() {
        let folder = defaria_core::testing::temp_folder("warn-unsaved");
        let blocked = folder.join("a.tmp");
        std::fs::create_dir(&blocked).unwrap();
        let files = WorldFiles::at_once();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Warnings>()
            .insert_resource(files.clone())
            .add_systems(Last, send_warnings);
        let join = |app: &mut App, id: u8| {
            let (client, server) = link();
            app.world_mut()
                .spawn((PlayerId([id; 32]), Connection::new(server)));
            client
        };
        let told = |client: &mut ClientLink| -> Vec<String> {
            let messages = client.receive().into_iter();
            messages
                .filter_map(|message| match message {
                    ServerMessage::Chat(line) => Some(line.text),
                    _ => None,
                })
                .collect()
        };
        let save = |app: &mut App| {
            files.put(folder.join("a"), "a".into());
            app.update();
        };
        let mut early = join(&mut app, 1);
        app.update();
        assert!(told(&mut early).is_empty());
        save(&mut app);
        let lines = told(&mut early);
        assert!(
            lines.len() == 1 && lines[0].contains("can't be saved (a: "),
            "{lines:?}"
        );
        let mut late = join(&mut app, 2);
        save(&mut app);
        assert!(told(&mut early).is_empty(), "not again");
        assert_eq!(told(&mut late), lines);
        std::fs::remove_dir(&blocked).unwrap();
        save(&mut app);
        for client in [&mut early, &mut late] {
            assert_eq!(told(client), ["The world is saved again."]);
        }
    }

    #[test]
    fn regions_are_told_in_a_line_for_what_becomes_of_them() {
        assert!(trouble_lines(&[]).is_empty());
        let lines = trouble_lines(&[
            trouble("a", LeftAlone),
            trouble("b", RegionStartsOver),
            trouble("c", LeftAlone),
            trouble("d", LeftAlone),
            trouble("e", ChunkStartsOver),
        ]);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("(a and 2 more)") && lines[0].contains("nothing you change"));
        assert!(lines[1].contains("(b)") && lines[1].contains(".broken"));
        assert!(lines[2].contains("(e)") && lines[2].contains("a copy of what was there"));
    }
}
