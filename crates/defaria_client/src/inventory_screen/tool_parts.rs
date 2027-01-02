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
    tool_parts::{self, PartsChange, Refused, part_on},
};

/// The most ways of putting something together that are listed.
const MOST_WAYS: usize = 32;

/// What there is to do with the parts of an item.
#[derive(Debug, Clone, PartialEq)]
pub struct PartsView {
    /// Nothing can be done until it has cooled.
    pub hot: bool,
    /// Why not all of it can be done, if so.
    pub says: Option<String>,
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
    /// What's said beside them while none is looked at.
    pub note: String,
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
        let refused = can.as_ref().and_then(|can| can.as_ref().err());
        Some(Self {
            hot: refused == Some(&Refused::Hot),
            says: refused.and_then(|refused| match refused {
                Refused::Hot => Some("Too hot to change: let it cool.".to_owned()),
                Refused::HasData => Some("Taken apart, it would lose what it keeps.".to_owned()),
                Refused::Gone | Refused::DoesntFit | Refused::Same => None,
            }),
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
        let mut offers = Vec::new();
        let mut why_not = Vec::new();
        for with in inventory.entries() {
            match swap(content, inventory, tool, index, with, with) {
                Ok(offer) => offers.push(offer),
                Err(refused) => why_not.push(refused),
            }
        }
        sections.push(Section {
            has: Some(Offer {
                name: name(content, &now),
                note: condition(content, &now),
                changes: Vec::new(),
                stack: now,
                change: None,
            }),
            offers,
            none: if why_not.contains(&Refused::HasData) {
                "another would lose what it keeps".to_owned()
            } else if why_not.contains(&Refused::Same) {
                "the others you have are the same".to_owned()
            } else {
                "no other that fits".to_owned()
            },
            title: content.part_name(tool.item, index).unwrap_or_default(),
            note: String::new(),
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
/// the two, or why it can't be. How hot the tool is
/// is said once, for all of them.
fn swap(
    content: &Content,
    inventory: &Inventory,
    tool: &ItemStack,
    index: usize,
    with: &ItemStack,
    shows: &ItemStack,
) -> Result<Offer, Refused> {
    let copy = tool.data.copy.ok_or(Refused::Gone)?;
    // Asked first, as most of what's carried doesn't.
    (content.with_part(tool.item, index, with.item)).ok_or(Refused::DoesntFit)?;
    let change = PartsChange::Swap {
        tool: copy,
        part: index,
        with: ItemStack {
            count: 1,
            ..with.clone()
        },
    };
    let after = tool_parts::change(content, inventory, None, &change)?;
    let after = after.copy(copy).ok_or(Refused::Gone)?;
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
    Ok(Offer {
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
    let mut loses = false;
    let mut too_hot = None;
    for tool in inventory.entries() {
        // One too hot to change isn't there to be offered.
        let hot = heats.is_some_and(|heats| !heats.of(tool.item).is_cold());
        for index in 0..content.parts(tool.item).len() {
            match swap(content, inventory, tool, index, part, tool) {
                Ok(_) if hot => too_hot = content.item_name(tool.item),
                offer => {
                    loses |= matches!(offer, Err(Refused::HasData));
                    onto.extend(offer);
                }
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
    let too_hot = too_hot.map(|tool| format!("Your {tool} is too hot: let it cool."));
    vec![
        Section {
            title: "Fit it to".to_owned(),
            has: None,
            offers: onto,
            note: too_hot.clone().unwrap_or_default(),
            none: match too_hot {
                Some(too_hot) => too_hot,
                None if loses => "It would lose what it keeps.".to_owned(),
                None => "You carry no tool it would change.".to_owned(),
            },
        },
        Section {
            title: "Put together".to_owned(),
            has: None,
            offers: together,
            none: "You carry no other parts that go with it.".to_owned(),
            note: String::new(),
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

#[cfg(test)]
mod tests;
