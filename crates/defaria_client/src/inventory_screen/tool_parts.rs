//! What there is to do with the parts of something carried: each part a
//! tool has, and every other one the player carries that fits in its place,
//! or for a loose part, the tools it could go on and what could be put
//! together with it. `carrying` shows it on the inventory screen's page.
//!
//! It's worked out with the same rules the server goes by
//! (`defaria_core::tool_parts`), so nothing's offered that it would refuse.

use super::attributes::{attributes, changes};
use defaria_core::{
    content::{Content, ItemState},
    durability,
    inventory::{Inventory, ItemStack},
    tool_heat::ToolHeats,
    tool_parts::{self, PartsChange, Refused},
};

/// The most ways of putting something together that are listed.
const MOST_WAYS: usize = 32;

/// What there is to do with the parts of an item.
#[derive(Debug, Clone, PartialEq)]
pub struct PartsView {
    /// Why nothing can be done now, if so.
    pub not_now: Option<String>,
    pub sections: Vec<Section>,
    /// For a tool: what takes it apart, if it can be.
    pub apart: Option<PartsChange>,
}

/// One part of a tool, or something to do with a loose part.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: String,
    /// The part the tool has now.
    pub has: Option<Offer>,
    pub offers: Vec<Offer>,
    /// What's said without any.
    pub none: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    /// What's shown for it: the part, the tool it goes on, or what's put
    /// together of it.
    pub stack: ItemStack,
    pub name: String,
    /// How it is, or what of the tool with it isn't told by numbers.
    pub note: String,
    /// What it would change of the tool, a line for each number.
    pub changes: Vec<String>,
    /// `None` for what's there already.
    pub change: Option<PartsChange>,
}

impl PartsView {
    /// What there is to do with `picked`, which is among what's carried.
    pub fn of(
        content: &Content,
        inventory: &Inventory,
        heats: Option<&ToolHeats>,
        picked: &ItemStack,
    ) -> Option<Self> {
        let sections = if content.parts(picked.item).is_empty() {
            loose(content, inventory, heats, picked)
        } else {
            fitted(content, inventory, picked)
        };
        if sections.is_empty() {
            return None;
        }
        let apart = (picked.data.copy)
            .filter(|_| !content.parts(picked.item).is_empty())
            .map(|tool| PartsChange::TakeApart { tool });
        let can = (apart.as_ref())
            .map(|apart| tool_parts::change(content, inventory, heats, apart).map(|_| ()));
        Some(Self {
            not_now: match can {
                Some(Err(Refused::Hot)) => Some("Too hot to change: let it cool.".to_owned()),
                _ => None,
            },
            sections,
            apart: apart.filter(|_| matches!(can, Some(Ok(())))),
        })
    }
}

/// Each part of `tool`, with what's carried that fits in its place.
fn fitted(content: &Content, inventory: &Inventory, tool: &ItemStack) -> Vec<Section> {
    let mut sections = Vec::new();
    for index in 0..content.parts(tool.item).len() {
        let Some(now) = part_on(content, tool, index) else {
            continue;
        };
        let offers: Vec<Offer> = (inventory.entries().iter())
            .filter_map(|with| swap(content, inventory, tool, index, with, with))
            .collect();
        // What there is to offer leaves out what would change nothing.
        let fits = |with: &ItemStack| content.with_part(tool.item, index, with.item).is_some();
        let same = offers.is_empty() && inventory.entries().iter().any(fits);
        sections.push(Section {
            has: Some(Offer {
                name: name(content, &now),
                note: condition(content, &now),
                changes: Vec::new(),
                stack: now,
                change: None,
            }),
            offers,
            none: match same {
                true => "the others you have are the same".to_owned(),
                false => "no other that fits".to_owned(),
            },
            title: content.part_name(tool.item, index).unwrap_or_default(),
        });
    }
    // What wears first: it's what's changed most.
    let wearing = content.wearing_part(tool.item).unwrap_or(0);
    if wearing < sections.len() {
        sections[..=wearing].rotate_right(1);
    }
    sections
}

/// `with` in place of part `index` of `tool`, as a choice that `shows` one of
/// the two, unless it doesn't fit or changes nothing. How hot the tool is
/// is said once, for all of them.
fn swap(
    content: &Content,
    inventory: &Inventory,
    tool: &ItemStack,
    index: usize,
    with: &ItemStack,
    shows: &ItemStack,
) -> Option<Offer> {
    let copy = tool.data.copy?;
    // Asked first, as most of what's carried doesn't.
    content.with_part(tool.item, index, with.item)?;
    let change = PartsChange::Swap {
        tool: copy,
        part: index,
        with: ItemStack {
            count: 1,
            ..with.clone()
        },
    };
    let after = tool_parts::change(content, inventory, None, &change).ok()?;
    let after = after.copy(copy)?;
    // Of the tool, `broken` would seem to be how it is now.
    let still = (shows.item == tool.item)
        .then(|| broken_until(content, after))
        .flatten();
    // Broken by it, it does nothing, however fast it would be.
    let broken = || {
        let breaks = !durability::is_broken(content, tool);
        (breaks && durability::is_broken(content, after)).then(|| "broken".to_owned())
    };
    let mut note = still.or_else(broken).unwrap_or_default();
    let mut changes = Vec::new();
    if note.is_empty() {
        changes = difference(content, tool, after);
        if changes.is_empty() {
            note = "works the same".to_owned();
        }
    }
    Some(Offer {
        stack: shows.clone(),
        name: name(content, shows),
        note,
        changes,
        change: Some(change),
    })
}

/// The tools `part` could go on, and what it could be put together into
/// with the other parts carried.
fn loose(
    content: &Content,
    inventory: &Inventory,
    heats: Option<&ToolHeats>,
    part: &ItemStack,
) -> Vec<Section> {
    let mut onto = Vec::new();
    for tool in inventory.entries() {
        // One too hot to change isn't there to be offered.
        let hot = heats.is_some_and(|heats| !heats.of(tool.item).is_cold());
        for index in 0..content.parts(tool.item).len() {
            if !hot {
                onto.extend(swap(content, inventory, tool, index, part, tool));
            }
        }
    }
    let mut together = Vec::new();
    if content.part_of(part.item).next().is_none() {
        return Vec::new();
    }
    for (kind, place) in content.part_of(part.item) {
        // Every way to fill the other places from what's carried.
        let mut ways: Vec<Vec<ItemStack>> = vec![Vec::new()];
        for (index, of) in content.parts(kind).iter().enumerate() {
            let fits: Vec<&ItemStack> = if index == place {
                vec![part]
            } else {
                (inventory.entries().iter())
                    .filter(|stack| {
                        content
                            .item_state(stack.item)
                            .is_some_and(|s| s.item == of.item)
                    })
                    .collect()
            };
            ways = (ways.iter())
                .flat_map(|way| {
                    fits.iter().map(|&stack| {
                        let one = ItemStack {
                            count: 1,
                            ..stack.clone()
                        };
                        way.iter().cloned().chain([one]).collect()
                    })
                })
                .take(MOST_WAYS)
                .collect();
        }
        for parts in ways {
            let items: Vec<ItemState> = parts.iter().map(|part| part.item).collect();
            let others = (parts.iter().enumerate())
                .filter(|&(index, _)| index != place)
                .map(|(_, part)| name(content, part))
                .collect::<Vec<_>>();
            let change = PartsChange::Assemble { item: kind, parts };
            let Some(tool) = content.assembled(kind, &items) else {
                continue;
            };
            if let Ok(after) = tool_parts::change(content, inventory, None, &change) {
                // Two alike differ by how worn they'd be.
                let made = after.latest(tool);
                let worn = made.map_or_else(String::new, |made| {
                    broken_until(content, made).unwrap_or_else(|| condition(content, made))
                });
                let mut note = format!("with {}", others.join(" and "));
                if !worn.is_empty() {
                    note = format!("{note}, {worn}");
                }
                together.push(Offer {
                    stack: made.cloned().unwrap_or_else(|| ItemStack::one(tool)),
                    name: content.item_name(tool).unwrap_or_default().to_owned(),
                    note,
                    changes: Vec::new(),
                    change: Some(change),
                });
            }
        }
    }
    vec![
        Section {
            title: "Fit it to".to_owned(),
            has: None,
            offers: onto,
            none: "You carry no tool it would change.".to_owned(),
        },
        Section {
            title: "Put together".to_owned(),
            has: None,
            offers: together,
            none: "You carry no other parts that go with it.".to_owned(),
        },
    ]
}

fn name(content: &Content, stack: &ItemStack) -> String {
    content.item_full_name(stack.item).unwrap_or_default()
}

/// How worn `part` is, if it wears.
fn condition(content: &Content, part: &ItemStack) -> String {
    if let Some(cell) = defaria_core::portable::Cell::read(content, part) {
        return crate::ui::slot::cell_description(cell);
    }
    durability::durability(content, part).map_or_else(String::new, |durability| {
        if durability.is_broken() {
            "broken".to_owned()
        } else {
            let (left, most) = durability.uses();
            format!("{left} of {most} uses left")
        }
    })
}

/// That `tool`, which isn't made yet, would be broken, if it would.
fn broken_until(content: &Content, tool: &ItemStack) -> Option<String> {
    durability::durability(content, tool).filter(|worn| worn.is_broken())?;
    let part = content.part_name(tool.item, content.wearing_part(tool.item)?)?;
    let part = part.to_lowercase();
    Some(format!("would be broken until its {part} is mended"))
}

/// Each number of a tool's that differs in `after`, the tool with another
/// part, from what it was `before`.
fn difference(content: &Content, before: &ItemStack, after: &ItemStack) -> Vec<String> {
    (changes(&attributes(content, before), attributes(content, after)).iter())
        .filter_map(|row| {
            let was = row.was.as_ref()?;
            Some(format!("{}: {was} to {}", row.now.name, row.now.text))
        })
        .collect()
}

/// The part `tool` has where one of `part`'s kind goes, as worn as it is.
pub fn fitted_like(content: &Content, tool: &ItemStack, part: ItemState) -> Option<ItemStack> {
    let kind = content.item_state(part)?.item;
    let parts = content.parts(tool.item);
    let index = parts.iter().position(|place| place.item == kind)?;
    part_on(content, tool, index)
}

/// Part `index` of `tool`, as worn as it is.
pub fn part_on(content: &Content, tool: &ItemStack, index: usize) -> Option<ItemStack> {
    let mut part = ItemStack::one(content.part(tool.item, index)?);
    if content.parts(tool.item)[index].wears {
        part.data.table = tool.data.table.clone();
        part.data.wear = tool.data.wear;
    }
    Some(part)
}

#[cfg(test)]
mod tests;
