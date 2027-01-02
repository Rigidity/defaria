//! Something the player carries, on the inventory screen's page: what it's
//! like, and for a tool its parts, each with what else they carry that fits
//! there. Clicking one shows, in the same numbers, what the tool would be
//! like with it (`Page::preview`); only **Fit it** changes the tool.
//!
//! For a part picked by itself it's the other way round: the tools it could
//! go on, and what could be put together with it. What's offered is worked
//! out by the server's own rules (`tool_parts`).

use bevy::utils::default;

use super::{
    attributes::{Numbers, attributes, beside_worn, changes, compare, numbers},
    carried::{PickedItem, amount_text, full_name, picked_stack},
    list::{ListEntry, entry_slot},
    page::view::{Act, Foot, OWN, PageView, Section, SlotView},
    tool_parts::{self, Offer, PartsView},
    trash::also_inside,
    worn::wearing,
};
use crate::ui::ItemSlot;
use defaria_core::{
    content::{Content, ItemState},
    durability,
    inventory::{Inventory, ItemStack},
    tool_heat::ToolHeats,
    tool_parts::{PartsChange, change as changed_parts, part_on},
    worn::{Worn, slot_for},
};

/// The page of the picked item, with the change to its parts in `preview`,
/// or none once they have none left.
pub fn carried_page(
    content: &Content,
    inventory: &Inventory,
    worn: Option<&Worn>,
    heats: Option<&ToolHeats>,
    picked: &PickedItem,
    preview: &mut Option<PartsChange>,
) -> Option<PageView> {
    let stack = picked_stack(picked, inventory)?;
    let parts = PartsView::of(content, inventory, heats, stack);
    let offers = |change: &PartsChange| {
        (parts.iter())
            .filter(|view| !view.hot)
            .flat_map(|view| &view.sections)
            .flat_map(|section| &section.offers)
            .any(|offer| offer.change.as_ref() == Some(change))
    };
    // What isn't offered any more isn't looked at either.
    if preview.as_ref().is_some_and(|change| !offers(change)) {
        *preview = None;
    }
    let shown =
        (preview.as_ref()).and_then(|change| Some((change, changed(content, inventory, change)?)));
    let about = (shown.as_ref()).map_or(stack.item, |&(_, (after, _))| after);
    let mut foot = Foot::Carried {
        wear: worn.and_then(|worn| wearing(content, inventory, worn, stack)),
        stack: stack.clone(),
        apart: None,
        says: None,
    };
    let mut sections = Vec::new();
    if let Some(view) = parts {
        let now = !view.hot;
        sections = (view.sections.into_iter())
            .map(|section| part_section(content, section, preview, now))
            .collect();
        if let Foot::Carried { apart, says, .. } = &mut foot {
            *apart = view.apart.map(Act::Change);
            *says = view.says;
        }
    }
    if let Some((change, _)) = &shown {
        let (label, says) = match change {
            PartsChange::Swap { tool, part, .. } => {
                let off = (inventory.copy(*tool)).and_then(|tool| part_on(content, tool, *part));
                let off = off.map(|off| full_name(content, &off));
                let says = off.map(|off| format!("The {off} on it goes to your pack."));
                ("Fit it", says.unwrap_or_default())
            }
            PartsChange::Assemble { .. } => ("Put together", String::new()),
            PartsChange::TakeApart { .. } => ("Take apart", String::new()),
        };
        foot = Foot::Fit {
            label: label.to_owned(),
            act: Act::Change((*change).clone()),
            says,
        };
    }
    let numbers = match shown {
        Some((_, (_, numbers))) => Some(numbers),
        None => own_numbers(content, inventory, worn, stack),
    };
    // Of several tools a loose part could go on, which it's compared on.
    if let Some(beside) = numbers.as_ref().and_then(|numbers| numbers.beside) {
        for section in sections.iter_mut().filter(|all| all.slots.len() > 1) {
            let on = |slot: &&mut SlotView| matches!(&slot.act, Some(Act::Preview(PartsChange::Swap { tool, .. })) if *tool == beside);
            if let Some(slot) = section.slots.iter_mut().find(on) {
                slot.says = "compared below".to_owned();
            }
        }
    }
    Some(PageView {
        slot: entry_slot(content, OWN, stack),
        entry: Some(ListEntry {
            source: OWN,
            stack: stack.clone(),
        }),
        name: full_name(content, stack),
        line: match durability::is_broken(content, stack) {
            true => format!("broken, {}", amount_text(content, stack)),
            false => amount_text(content, stack),
        },
        about: content.item_about(about),
        numbers,
        inside: also_inside(content, stack),
        sections,
        foot,
        ..default()
    })
}

/// A part of a tool, or something to do with a loose part: what's there and
/// what could be, with the name of the one that's picked.
fn part_section(
    content: &Content,
    section: tool_parts::Section,
    preview: &Option<PartsChange>,
    now: bool,
) -> Section {
    let picked = |offer: &&Offer| now && offer.change.is_some() && offer.change == *preview;
    let looked_at = section.offers.iter().find(picked);
    let named = looked_at.or(section.has.as_ref());
    let mut slots: Vec<SlotView> = (section.has.iter())
        .map(|has| SlotView {
            slot: ItemSlot {
                selected: looked_at.is_none(),
                explained: true,
                ..entry_slot(content, OWN, &has.stack)
            },
            // Back to how it is.
            act: looked_at
                .and_then(|offer| offer.change.clone())
                .map(Act::Preview),
            says: match section.offers.is_empty() {
                true => format!("on it now, {}", section.none),
                false => "on it now".to_owned(),
            },
        })
        .collect();
    slots.extend(section.offers.iter().map(|offer| SlotView {
        slot: ItemSlot {
            selected: picked(&offer),
            faded: !now,
            // Once it's picked its name's over it, and what it changes is
            // under it, which a tooltip would cover.
            explained: true,
            note: (!picked(&offer)).then(|| {
                let lines = [&offer.name, &offer.note].into_iter().chain(&offer.changes);
                let said: Vec<&str> = (lines.map(String::as_str))
                    .filter(|line| !line.is_empty())
                    .collect();
                said.join("\n")
            }),
            ..entry_slot(content, OWN, &offer.stack)
        },
        act: (offer.change.clone().filter(|_| now)).map(Act::Preview),
        says: String::new(),
    }));
    let nothing = slots.is_empty();
    Section {
        title: section.title,
        says: match named {
            Some(offer) if offer.note.is_empty() => offer.name.clone(),
            Some(offer) => format!("{}, {}", offer.name, offer.note),
            None if nothing => section.none,
            None => section.note,
        },
        slots,
        rows: Vec::new(),
    }
}

/// What a tool is like, by itself, a part beside the one on a tool, and what
/// would take the place of something that's worn beside that.
fn own_numbers(
    content: &Content,
    inventory: &Inventory,
    worn: Option<&Worn>,
    stack: &ItemStack,
) -> Option<Numbers> {
    let on = worn.and_then(|worn| worn.0.get(slot_for(content, worn, stack.item)?));
    if let Some(on) = on {
        return Some(beside_worn(content, stack, on));
    }
    if content.part_of(stack.item).next().is_some() {
        return numbers(content, inventory, stack);
    }
    numbers(content, &Inventory::new(), stack)
}

/// What the tool that `change` is made to would be after it, and what that's
/// like, beside what it's like now.
fn changed(
    content: &Content,
    inventory: &Inventory,
    change: &PartsChange,
) -> Option<(ItemState, Numbers)> {
    let after = changed_parts(content, inventory, None, change).ok()?;
    let name = |stack: &ItemStack| content.item_name(stack.item).unwrap_or_default().to_owned();
    match change {
        PartsChange::Swap { tool, with, .. } => {
            let (before, after) = (inventory.copy(*tool)?, after.copy(*tool)?);
            let numbers = Numbers {
                title: format!("{} with the {}", name(before), name(with)),
                rows: changes(&attributes(content, before), attributes(content, after)),
                beside: None,
            };
            Some((after.item, numbers))
        }
        PartsChange::Assemble { item, parts } => {
            let items: Vec<_> = parts.iter().map(|part| part.item).collect();
            let made = after.latest(content.assembled(*item, &items)?)?;
            let numbers = Numbers {
                title: name(made),
                rows: compare(&[], attributes(content, made)),
                beside: None,
            };
            Some((made.item, numbers))
        }
        PartsChange::TakeApart { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{content::fixture, testing::test_content};

    /// What's said of a tool with a part that's looked at is of it with that
    /// part, not as it is.
    #[test]
    fn whats_said_is_of_the_tool_with_the_part() {
        let content = test_content(&[
            (
                "items/blade.json5",
                r##"{ name: "{metal} Blade", properties: { metal: { materials: "#metal", default: "fixture:iron" } },
                     texture: { texture: "fixture:ingot", materials: { metal: "{metal}" } },
                     hardness: 1, weight: 1, category: "fixture:materials" }"##,
            ),
            (
                "items/knife.json5",
                r##"{ name: "Knife", description: "Cuts. {blade.description}",
                     properties: { blade: { materials: "#metal", default: "fixture:copper" } },
                     texture: { texture: "fixture:ingot", materials: { metal: "{blade}" } },
                     unique: true, hardness: 1, category: "fixture:tools",
                     parts: { blade: { item: "blade" } } }"##,
            ),
        ]);
        let knife = content.default_item("test:knife").unwrap();
        let blade = content.default_item("test:blade").unwrap();
        let mut inventory = Inventory::new();
        for item in [knife, blade] {
            inventory.add(&content, ItemStack::one(item));
        }
        let picked = PickedItem(Some(inventory.entries()[0].clone()));
        let page = |preview: &mut Option<PartsChange>| {
            carried_page(&content, &inventory, None, None, &picked, preview).unwrap()
        };
        let now = page(&mut None);
        assert!(!now.about.unwrap().contains("Durable"));
        let spare = now.sections[0]
            .slots
            .iter()
            .find_map(|slot| match &slot.act {
                Some(Act::Preview(change)) => Some(change.clone()),
                _ => None,
            });
        let with = page(&mut Some(spare.expect("the iron blade fits")));
        assert!(with.about.unwrap().contains("Durable"));
    }

    /// Beside the tools a loose part could go on, it's said that another is
    /// too hot to change.
    #[test]
    fn a_hot_tool_is_missed_beside_the_others() {
        let content = fixture();
        let state = |id: &str, values: &[(&str, &str)]| {
            ItemStack::one(content.item(id).unwrap().state(values).unwrap())
        };
        let saw = |body| state("fixture:chainsaw", &[("body", body)]);
        let (hot, cold) = (saw("fixture:iron"), saw("fixture:copper"));
        let chain = state("fixture:saw_chain", &[("metal", "fixture:copper")]);
        let mut heats = ToolHeats::default();
        heats.add(content, hot.item, 0.5);
        let mut inventory = Inventory::new();
        for stack in [hot, cold, chain] {
            inventory.add(content, stack);
        }
        let picked = PickedItem(Some(inventory.entries()[2].clone()));
        let page =
            carried_page(content, &inventory, None, Some(&heats), &picked, &mut None).unwrap();
        let onto = &page.sections[0];
        assert_eq!(onto.slots.len(), 1);
        assert!(onto.says.ends_with("is too hot: let it cool."), "{onto:?}");
    }

    /// The line under its name says when a tool is broken.
    #[test]
    fn a_broken_tool_says_so() {
        let content = fixture();
        let mut saw = ItemStack::one(content.default_item("fixture:chainsaw").unwrap());
        for (wear, broken) in [(0, false), (u32::MAX, true)] {
            saw.data.wear = wear;
            let mut inventory = Inventory::new();
            inventory.add(content, saw.clone());
            let picked = PickedItem(Some(inventory.entries()[0].clone()));
            let page = carried_page(content, &inventory, None, None, &picked, &mut None);
            let line = page.unwrap().line;
            assert_eq!(line.starts_with("broken, "), broken, "{line}");
        }
    }

    /// Of several tools a loose part could go on, it's compared on the best,
    /// the less worn of two just alike, which is marked.
    #[test]
    fn a_part_is_compared_on_the_best_tool() {
        let content = fixture();
        let state = |id: &str, values: &[(&str, &str)]| {
            ItemStack::one(content.item(id).unwrap().state(values).unwrap())
        };
        let saw = [("chain", "fixture:copper"), ("body", "fixture:iron")];
        let new = state("fixture:chainsaw", &saw);
        let mut worn = new.clone();
        worn.data.wear = 50 * durability::WEAR_PER_USE;
        let chain = state("fixture:saw_chain", &[("metal", "fixture:iron")]);
        for (saws, best) in [([&new, &worn], 0), ([&worn, &new], 1)] {
            let mut inventory = Inventory::new();
            for stack in saws.into_iter().chain([&chain]) {
                inventory.add(content, stack.clone());
            }
            let of = |stack: &ItemStack| {
                (inventory.entries().iter()).find(|other| other.item == stack.item)
            };
            let picked = PickedItem(of(&chain).cloned());
            let page = carried_page(content, &inventory, None, None, &picked, &mut None).unwrap();
            let best = (inventory.entries().iter())
                .find(|stack| stack.item == new.item && stack.data.wear == saws[best].data.wear);
            let best = best.unwrap().data.copy;
            assert_eq!(page.numbers.unwrap().beside, best);
            let marked: Vec<bool> = (page.sections[0].slots.iter())
                .map(|slot| {
                    let is = matches!(&slot.act, Some(Act::Preview(PartsChange::Swap { tool, .. })) if Some(*tool) == best);
                    assert_eq!(slot.says == "compared below", is);
                    is
                })
                .collect();
            assert_eq!(marked.iter().filter(|marked| **marked).count(), 1);
            assert_eq!(marked.len(), 2);
        }
    }
}
