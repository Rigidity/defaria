//! What a player has found of the clues (`content::Clue`, from `clues/`
//! in a mod): [`ClueLog`], on the player. The server adds to it as
//! clues are found (`defaria_server::clue`), sends it to the player's
//! client, whose journal shows it, and saves it with the player.
//!
//! Clues are kept by id, not index, so a log outlives the content
//! changing under it: a clue no mod defines any more is kept, unseen.

use std::collections::BTreeSet;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// The clues a player has found, by id.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Component)]
#[serde(transparent)]
pub struct ClueLog(pub BTreeSet<String>);

impl ClueLog {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether clue `id` is found.
    pub fn knows(&self, id: &str) -> bool {
        self.0.contains(id)
    }

    /// Finds clue `id`: whether it's new.
    pub fn find(&mut self, id: &str) -> bool {
        !self.knows(id) && self.0.insert(id.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clue_is_found_once() {
        let mut log = ClueLog::default();
        assert!(log.is_empty());
        assert!(log.find("fixture:plaque"));
        assert!(!log.find("fixture:plaque"));
        assert!(log.knows("fixture:plaque"));
        assert!(!log.knows("fixture:fragment"));
    }

    /// Saved as a plain list of ids.
    #[test]
    fn it_saves_as_a_list() {
        let mut log = ClueLog::default();
        log.find("fixture:plaque");
        let text = serde_json::to_string(&log).unwrap();
        assert_eq!(text, r#"["fixture:plaque"]"#);
        assert_eq!(serde_json::from_str::<ClueLog>(&text).unwrap(), log);
    }
}
