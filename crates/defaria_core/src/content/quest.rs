//! Quests as content: `quests/<name>.json5` (see "Quests" in
//! `docs/modding.md`). What a player has done of them is
//! `crate::quest::QuestLog`; the server moves it on
//! (`defaria_server::quest`).

use bevy::{math::DVec3, platform::collections::HashMap};

use super::{
    BlockState, Content, ItemState,
    kit::item_entry,
    matcher::{block_states, item_states},
    qualify,
    schema::{GoalDef, QuestDef, ReachDef},
};

/// A quest, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Quest {
    /// `<mod>:<name>`: what players' quest logs and scripts know it by.
    pub id: String,
    pub title: String,
    pub text: String,
    /// The quest line it's listed under.
    pub line: String,
    /// The quests it follows, as indices into [`Content::quests`]: it
    /// opens once they're all done.
    pub after: Vec<usize>,
    /// What finishes it: every one done, in any order.
    pub goals: Vec<Goal>,
    /// What it gives when it's done.
    pub rewards: Vec<(ItemState, u32)>,
}

/// One thing a quest asks for, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Goal {
    pub kind: GoalKind,
    /// How many: 1 for `reach` and `clue`.
    pub count: u32,
    /// What it says on the quest screen.
    pub text: String,
}

/// What a goal asks for, with the states its matcher matches, sorted.
#[derive(Debug, Clone, PartialEq)]
pub enum GoalKind {
    /// Carry this many at once.
    Have {
        states: Vec<ItemState>,
        same_item: bool,
    },
    /// Make this many by hand.
    Make(Vec<ItemState>),
    /// Place this many.
    Place(Vec<BlockState>),
    /// Mine this many.
    Mine(Vec<BlockState>),
    Reach(Reach),
    /// Find this clue, by its id.
    Clue(String),
    /// Moved on by a script, by this name.
    Script(String),
}

/// Where a `reach` goal asks the player to go: every part given holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach {
    /// A point, and how near it.
    pub near: Option<(DVec3, f64)>,
    pub below: Option<f64>,
    pub above: Option<f64>,
}

impl Reach {
    /// Whether feet at `feet` are there.
    pub fn contains(&self, feet: DVec3) -> bool {
        self.near
            .is_none_or(|(point, within)| feet.distance_squared(point) <= within * within)
            && self.below.is_none_or(|below| feet.y < below)
            && self.above.is_none_or(|above| feet.y > above)
    }
}

impl Goal {
    /// Whether it counts items as they're carried or made, the states of
    /// those it counts.
    pub fn items(&self) -> Option<&[ItemState]> {
        match &self.kind {
            GoalKind::Have { states, .. } | GoalKind::Make(states) => Some(states),
            _ => None,
        }
    }
}

/// A quest's own parts baked: all but what it follows, which needs every
/// quest baked first.
struct Baked {
    quest: Quest,
    after: Vec<String>,
}

/// Bakes every quest, `defs` being each file's id, its mod's namespace,
/// its file (for errors) and what it says, in load order. Those that fail
/// are reported through `report` and left out, as are the quests that
/// follow them.
pub fn bake_quests<'a>(
    defs: impl IntoIterator<Item = (&'a str, &'a str, &'a str, &'a QuestDef)>,
    content: &mut Content,
    report: &mut impl FnMut(&str, Result<(), String>),
) {
    let mut baked: Vec<(&str, Baked)> = Vec::new();
    for (id, namespace, file, def) in defs {
        match bake_quest(id, namespace, def, content) {
            Ok(quest) => baked.push((file, quest)),
            Err(error) => report(file, Err(error)),
        }
    }
    // Leave out those that follow one that isn't there, until none do.
    loop {
        let ids: HashMap<String, usize> = (baked.iter().enumerate())
            .map(|(i, (_, b))| (b.quest.id.clone(), i))
            .collect();
        let missing = baked.iter().enumerate().find_map(|(i, (_, b))| {
            (b.after.iter())
                .find(|after| !ids.contains_key(after.as_str()))
                .map(|after| (i, after.clone()))
        });
        let Some((i, after)) = missing else { break };
        let (file, _) = baked.remove(i);
        report(file, Err(format!("`after`: no quest `{after}`")));
    }
    // Those in a circle (or after one) would never open: leave them out
    // too. Kahn's sort: whatever's left can't be put in order.
    let ids: HashMap<String, usize> = (baked.iter().enumerate())
        .map(|(i, (_, b))| (b.quest.id.clone(), i))
        .collect();
    let mut waiting: Vec<usize> = baked.iter().map(|(_, b)| b.after.len()).collect();
    let mut ready: Vec<usize> = (0..baked.len()).filter(|&i| waiting[i] == 0).collect();
    let mut opens = vec![false; baked.len()];
    while let Some(i) = ready.pop() {
        opens[i] = true;
        for (j, (_, b)) in baked.iter().enumerate() {
            let times = b.after.iter().filter(|a| ids[a.as_str()] == i).count();
            if times > 0 {
                waiting[j] -= times;
                if waiting[j] == 0 {
                    ready.push(j);
                }
            }
        }
    }
    let mut kept = Vec::new();
    for (i, (file, b)) in baked.into_iter().enumerate() {
        if opens[i] {
            kept.push(b);
        } else {
            report(
                file,
                Err("`after` goes round in a circle, so it would never open".into()),
            );
        }
    }
    let index: HashMap<String, usize> = (kept.iter().enumerate())
        .map(|(i, b)| (b.quest.id.clone(), i))
        .collect();
    for Baked { mut quest, after } in kept {
        quest.after = after.iter().map(|id| index[id]).collect();
        content.add_quest(quest);
    }
}

fn bake_quest(
    id: &str,
    namespace: &str,
    def: &QuestDef,
    content: &Content,
) -> Result<Baked, String> {
    if def.goals.is_empty() {
        return Err("`goals` is empty: a quest needs at least one".into());
    }
    let mut goals = Vec::with_capacity(def.goals.len());
    for (i, goal) in def.goals.iter().enumerate() {
        let goal = bake_goal(goal, namespace, content)
            .map_err(|error| format!("`goals` {}: {error}", i + 1))?;
        if let GoalKind::Script(name) = &goal.kind
            && goals
                .iter()
                .any(|other: &Goal| other.kind == GoalKind::Script(name.clone()))
        {
            return Err(format!(
                "`goals` {}: there's already a script goal `{name}`",
                i + 1
            ));
        }
        goals.push(goal);
    }
    let rewards = (def.rewards.iter().enumerate())
        .map(|(i, entry)| {
            item_entry(entry, namespace, content)
                .map_err(|error| format!("`rewards` {}: {error}", i + 1))
        })
        .collect::<Result<_, String>>()?;
    let mut after = Vec::with_capacity(def.after.len());
    for reference in &def.after {
        let other = qualify(reference, namespace).map_err(|error| format!("`after`: {error}"))?;
        if other == id {
            return Err("`after` names the quest itself, so it would never open".into());
        }
        if !after.contains(&other) {
            after.push(other);
        }
    }
    let line = match &def.line {
        Some(line) => line.clone(),
        None => (content.mods.iter())
            .find(|info| info.id == namespace)
            .map_or_else(|| namespace.to_string(), |info| info.name.clone()),
    };
    Ok(Baked {
        quest: Quest {
            id: id.into(),
            title: def.title.clone(),
            text: def.text.clone(),
            line,
            after: Vec::new(),
            goals,
            rewards,
        },
        after,
    })
}

fn bake_goal(def: &GoalDef, namespace: &str, content: &Content) -> Result<Goal, String> {
    let given = [
        def.have.is_some(),
        def.make.is_some(),
        def.place.is_some(),
        def.mine.is_some(),
        def.reach.is_some(),
        def.clue.is_some(),
        def.script.is_some(),
    ];
    if given.iter().filter(|&&given| given).count() != 1 {
        return Err(
            "give exactly one of `have`, `make`, `place`, `mine`, `reach`, `clue` and `script`"
                .into(),
        );
    }
    if def.same_item && def.have.is_none() {
        return Err("`same_item` requires a `have` goal".into());
    }
    if def.count == 0 {
        return Err("a `count` of 0".into());
    }
    let items = |matcher| {
        item_states(matcher, namespace, content).map_err(|error| format!("the matcher: {error}"))
    };
    let blocks = |matcher| {
        block_states(matcher, namespace, content).map_err(|error| format!("the matcher: {error}"))
    };
    let (kind, verb, names) = if let Some(matcher) = &def.have {
        let states = items(matcher)?;
        let names = item_names(&states, content);
        (
            GoalKind::Have {
                states,
                same_item: def.same_item,
            },
            "Have",
            names,
        )
    } else if let Some(matcher) = &def.make {
        let states = items(matcher)?;
        let names = item_names(&states, content);
        (GoalKind::Make(states), "Make", names)
    } else if let Some(matcher) = &def.place {
        let states = blocks(matcher)?;
        let names = block_names(&states, content);
        (GoalKind::Place(states), "Place", names)
    } else if let Some(matcher) = &def.mine {
        let states = blocks(matcher)?;
        let names = block_names(&states, content);
        (GoalKind::Mine(states), "Mine", names)
    } else if let Some(clue) = &def.clue {
        let id = qualify(clue, namespace).map_err(|error| format!("`clue`: {error}"))?;
        let clue = (content.clue(&id)).ok_or_else(|| format!("`clue`: no clue `{id}`"))?;
        (GoalKind::Clue(id), "Find", vec![clue.title.as_str()])
    } else if let Some(reach) = &def.reach {
        (GoalKind::Reach(bake_reach(reach)?), "", Vec::new())
    } else {
        let name = def.script.clone().expect("one was given");
        if name.trim().is_empty() {
            return Err("a script goal's name is empty".into());
        }
        (GoalKind::Script(name), "", Vec::new())
    };
    if matches!(kind, GoalKind::Reach(_) | GoalKind::Clue(_)) && def.count != 1 {
        return Err("`count` is only for `have`, `make`, `place`, `mine` and `script`".into());
    }
    let text = match &def.text {
        Some(text) => text.clone(),
        None => match &kind {
            GoalKind::Reach(reach) => reach_text(reach),
            GoalKind::Script(_) => return Err("a script goal needs a `text`".into()),
            _ => {
                let mut names = names;
                names.dedup();
                let [name] = names.as_slice() else {
                    return Err(
                        "its matcher matches things of more than one name, so it needs a `text`"
                            .into(),
                    );
                };
                // How many goes beside it, with how far it is.
                format!("{verb} {name}")
            }
        },
    };
    Ok(Goal {
        kind,
        count: def.count,
        text,
    })
}

/// The names of item states, in order.
fn item_names<'a>(states: &[ItemState], content: &'a Content) -> Vec<&'a str> {
    (states.iter())
        .filter_map(|&state| content.item_state(state))
        .map(|info| info.name.as_str())
        .collect()
}

/// The names of block states, in order.
fn block_names<'a>(states: &[BlockState], content: &'a Content) -> Vec<&'a str> {
    (states.iter())
        .filter_map(|state| content.states.get(state.0 as usize))
        .map(|state| state.name.as_str())
        .collect()
}

/// How near a `reach` goal's `near` the player must be, unless it says.
const DEFAULT_WITHIN: f64 = 4.0;

fn bake_reach(def: &ReachDef) -> Result<Reach, String> {
    if def.near.is_none() && def.below.is_none() && def.above.is_none() {
        return Err("`reach` needs `near`, `below` or `above`".into());
    }
    let finite = |value: f64, name: &str| {
        if value.is_finite() {
            Ok(value)
        } else {
            Err(format!("`reach.{name}` must be a number, not {value}"))
        }
    };
    let near = match def.near {
        Some(point) => {
            for value in point {
                finite(value, "near")?;
            }
            let within = def.within.unwrap_or(DEFAULT_WITHIN);
            if !(within.is_finite() && within > 0.0) {
                return Err(format!("`reach.within` must be more than 0, not {within}"));
            }
            Some((DVec3::from_array(point), within))
        }
        None if def.within.is_some() => {
            return Err("`reach.within` goes with `near`".into());
        }
        None => None,
    };
    Ok(Reach {
        near,
        below: def.below.map(|v| finite(v, "below")).transpose()?,
        above: def.above.map(|v| finite(v, "above")).transpose()?,
    })
}

/// A `reach` goal's text, when it gives none.
fn reach_text(reach: &Reach) -> String {
    let mut parts = Vec::new();
    if let Some((point, _)) = reach.near {
        parts.push(format!("Go to {} {} {}", point.x, point.y, point.z));
    }
    if let Some(below) = reach.below {
        parts.push(format!("below height {below}"));
    }
    if let Some(above) = reach.above {
        parts.push(format!("above height {above}"));
    }
    let text = parts.join(", ");
    if reach.near.is_some() {
        text
    } else {
        format!("Go {text}")
    }
}

#[cfg(test)]
mod tests;
