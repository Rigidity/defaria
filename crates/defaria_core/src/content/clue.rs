//! Clues as content: `clues/<name>.json5` (see "Clues" in
//! `docs/modding.md`). What a player has found of them is
//! `crate::clue::ClueLog`; the server finds them for players
//! (`defaria_server::clue`).

use bevy::platform::collections::HashMap;

use super::{
    Content,
    matcher::{block_states, item_states},
    qualify,
    schema::ClueDef,
};

/// A clue, baked.
#[derive(Debug, Clone, PartialEq)]
pub struct Clue {
    /// `<mod>:<name>`: what players' journals and scripts know it by.
    pub id: String,
    pub title: String,
    pub text: String,
    /// The place or thread it's listed under in the journal.
    pub thread: String,
    /// The clues it names in `connects`, as indices into
    /// [`Content::clues`]. The journal shows links both ways
    /// ([`Content::clue_links`]).
    pub connects: Vec<usize>,
}

/// A clue's own parts baked, and the ids it connects to, which need every
/// clue baked first.
struct Baked {
    clue: Clue,
    connects: Vec<String>,
    read: Vec<super::BlockState>,
    analyse: Vec<super::ItemState>,
}

/// Bakes every clue, `defs` being each file's id, its mod's namespace,
/// its file (for errors) and what it says, in load order. Those that fail
/// are reported through `report` and left out, as are those that connect
/// to one that isn't there.
pub fn bake_clues<'a>(
    defs: impl IntoIterator<Item = (&'a str, &'a str, &'a str, &'a ClueDef)>,
    content: &mut Content,
    report: &mut impl FnMut(&str, Result<(), String>),
) {
    let mut baked: Vec<(&str, Baked)> = Vec::new();
    for (id, namespace, file, def) in defs {
        match bake_clue(id, namespace, def, content) {
            Ok(clue) => baked.push((file, clue)),
            Err(error) => report(file, Err(error)),
        }
    }
    // Leave out those that connect to one that isn't there, until none
    // do.
    loop {
        let missing = baked.iter().enumerate().find_map(|(i, (_, b))| {
            (b.connects.iter())
                .find(|other| !baked.iter().any(|(_, o)| &o.clue.id == *other))
                .map(|other| (i, other.clone()))
        });
        let Some((i, other)) = missing else { break };
        let (file, _) = baked.remove(i);
        report(file, Err(format!("`connects`: no clue `{other}`")));
    }
    let index: HashMap<String, usize> = (baked.iter().enumerate())
        .map(|(i, (_, b))| (b.clue.id.clone(), i))
        .collect();
    for (_, b) in baked {
        let Baked {
            mut clue,
            connects,
            read,
            analyse,
        } = b;
        clue.connects = connects.iter().map(|id| index[id]).collect();
        let i = content.clues.len();
        for state in read {
            content.clues_read.entry(state).or_default().push(i);
        }
        for state in analyse {
            content.clues_analysed.entry(state).or_default().push(i);
        }
        content.add_clue(clue);
    }
}

fn bake_clue(id: &str, namespace: &str, def: &ClueDef, content: &Content) -> Result<Baked, String> {
    if def.title.trim().is_empty() {
        return Err("`title` is empty".into());
    }
    let mut connects = Vec::with_capacity(def.connects.len());
    for reference in &def.connects {
        let other =
            qualify(reference, namespace).map_err(|error| format!("`connects`: {error}"))?;
        if other == id {
            return Err("`connects` names the clue itself".into());
        }
        if !connects.contains(&other) {
            connects.push(other);
        }
    }
    let read = match &def.read {
        Some(matcher) => {
            block_states(matcher, namespace, content).map_err(|error| format!("`read`: {error}"))?
        }
        None => Vec::new(),
    };
    for &state in &read {
        if content.state(state).machine.is_some() || content.block_of(state).grave {
            let name = &content.state(state).name;
            return Err(format!(
                "`read`: {name} has a screen of its own, so using it can't read it"
            ));
        }
    }
    let analyse = match &def.analyse {
        Some(matcher) => item_states(matcher, namespace, content)
            .map_err(|error| format!("`analyse`: {error}"))?,
        None => Vec::new(),
    };
    for &state in &analyse {
        let Some(info) = content.item_state(state) else {
            continue;
        };
        let item = content.item_of(state).expect("a state is of an item");
        let other = [
            (info.block.is_some(), "places a block"),
            (item.food.is_some(), "is food"),
            (item.script.is_some(), "has a script"),
            (item.action.is_some(), "has an action"),
        ]
        .into_iter()
        .find(|(does, _)| *does);
        if let Some((_, does)) = other {
            return Err(format!(
                "`analyse`: {} is analysed when used, but it also {does}",
                info.name
            ));
        }
    }
    let thread = match &def.thread {
        Some(thread) => thread.clone(),
        None => (content.mods.iter())
            .find(|info| info.id == namespace)
            .map_or_else(|| namespace.to_string(), |info| info.name.clone()),
    };
    Ok(Baked {
        clue: Clue {
            id: id.into(),
            title: def.title.clone(),
            text: def.text.clone(),
            thread,
            connects: Vec::new(),
        },
        connects,
        read,
        analyse,
    })
}

impl Content {
    /// The clues clue `i` is linked with, either way round (it names
    /// them in `connects`, or they name it), as indices into
    /// [`Content::clues`], in load order.
    pub fn clue_links(&self, i: usize) -> Vec<usize> {
        let mut links: Vec<usize> = (self.clues.iter().enumerate())
            .filter(|&(j, other)| j != i && (other.connects.contains(&i)))
            .map(|(j, _)| j)
            .chain(
                self.clues
                    .get(i)
                    .into_iter()
                    .flat_map(|c| c.connects.clone()),
            )
            .collect();
        links.sort_unstable();
        links.dedup();
        links
    }
}

#[cfg(test)]
mod tests;
