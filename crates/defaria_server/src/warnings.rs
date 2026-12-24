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
    if !found.is_empty() && warnings.told == warnings.regions.len() {
        warnings.gathering = GATHER_SECONDS;
    }
    warnings.regions.extend(found);
    let untold = &warnings.regions[warnings.told..];
    let due = !untold.is_empty() && warnings.gathering <= 0.0;
    warnings.gathering -= time.delta_secs();
    for (id, mut connection) in &mut players {
        let regions = if connection.is_added() {
            for text in warnings.waiting.remove(id).unwrap_or_default() {
                connection.send(refusal(text));
            }
            // The rest they hear of with everyone.
            &warnings.regions[..warnings.told]
        } else if due {
            untold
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
    use super::*;

    #[test]
    fn regions_are_told_in_a_line_for_what_becomes_of_them() {
        let trouble = |file: &str, kept| RegionTrouble {
            file: file.into(),
            kept,
        };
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
