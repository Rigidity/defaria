//! What a player has done of the quests (`content::Quest`, from
//! `quests/` in a mod): [`QuestLog`], on the player. The server moves it
//! on as goals are met, finishes quests and gives their rewards
//! (`defaria_server::quest`), and saves it with the player.
//!
//! A quest is open once every quest it follows is done, and only an open
//! quest's goals count: making, placing, mining and going somewhere
//! before it opens does nothing for it, though what's carried and the
//! clues found by then count as it does. A goal once met stays met, even
//! a `have` goal whose items are put down again; a quest is done once
//! every goal of it is met.
//!
//! Quests are kept by id, not index, so a log outlives the content
//! changing under it: a quest no mod defines any more is kept, unseen.

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::content::{Content, Quest};

/// What a player has done of the quests.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Component)]
#[serde(deny_unknown_fields)]
pub struct QuestLog {
    /// The quests done, by id.
    #[serde(default)]
    pub done: BTreeSet<String>,
    /// How far each open quest's goals are, by quest id: a count per
    /// goal, in the quest's order. A quest not here has none of its goals
    /// started; a count missing is 0.
    #[serde(default)]
    pub progress: BTreeMap<String, Vec<u32>>,
}

impl QuestLog {
    pub fn is_empty(&self) -> bool {
        self.done.is_empty() && self.progress.is_empty()
    }

    pub fn is_done(&self, quest: &Quest) -> bool {
        self.done.contains(&quest.id)
    }

    /// Whether `quest` is open: not done, and every quest it follows is.
    pub fn is_open(&self, content: &Content, quest: &Quest) -> bool {
        !self.is_done(quest)
            && (quest.after.iter()).all(|&after| self.done.contains(&content.quests[after].id))
    }

    /// The open quests, as indices into [`Content::quests`], in order.
    pub fn open<'a>(&'a self, content: &'a Content) -> impl Iterator<Item = usize> + 'a {
        (0..content.quests.len()).filter(|&i| self.is_open(content, &content.quests[i]))
    }

    /// How far goal `goal` of `quest` is, from 0 to its count: all of
    /// it once the quest is done.
    pub fn progress(&self, quest: &Quest, goal: usize) -> u32 {
        let Some(count) = quest.goals.get(goal).map(|goal| goal.count) else {
            return 0;
        };
        if self.is_done(quest) {
            return count;
        }
        (self.progress.get(&quest.id))
            .and_then(|counts| counts.get(goal))
            .map_or(0, |&n| n.min(count))
    }

    /// Whether goal `goal` of `quest` is met.
    pub fn is_met(&self, quest: &Quest, goal: usize) -> bool {
        quest
            .goals
            .get(goal)
            .is_some_and(|g| self.progress(quest, goal) >= g.count)
    }

    /// Sets goal `goal` of `quest` to `count` (at most its own), unless
    /// it's met already, which it stays. Returns whether it changed. The
    /// quest must be open.
    pub fn set(&mut self, quest: &Quest, goal: usize, count: u32) -> bool {
        let Some(most) = quest.goals.get(goal).map(|goal| goal.count) else {
            return false;
        };
        if self.is_met(quest, goal) {
            return false;
        }
        let count = count.min(most);
        let counts = self.progress.entry(quest.id.clone()).or_default();
        if counts.len() <= goal {
            counts.resize(quest.goals.len(), 0);
        }
        if counts[goal] == count {
            return false;
        }
        counts[goal] = count;
        true
    }

    /// Adds `count` to goal `goal` of `quest`. Returns whether it changed.
    /// The quest must be open.
    pub fn add(&mut self, quest: &Quest, goal: usize, count: u32) -> bool {
        let now = self.progress(quest, goal);
        self.set(quest, goal, now.saturating_add(count))
    }

    /// Whether every goal of `quest` is met.
    pub fn all_met(&self, quest: &Quest) -> bool {
        (0..quest.goals.len()).all(|goal| self.is_met(quest, goal))
    }

    /// Marks done every open quest whose goals are all met, and returns
    /// them, as indices into [`Content::quests`], in order.
    pub fn finish(&mut self, content: &Content) -> Vec<usize> {
        let finished: Vec<usize> = (self.open(content))
            .filter(|&i| self.all_met(&content.quests[i]))
            .collect();
        for &i in &finished {
            let id = &content.quests[i].id;
            self.progress.remove(id);
            self.done.insert(id.clone());
        }
        finished
    }
}

#[cfg(test)]
mod tests;
