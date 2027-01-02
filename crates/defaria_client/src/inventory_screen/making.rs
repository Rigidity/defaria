//! Something to make, on the inventory screen's page: how it comes out, not
//! which recipe makes it. Whatever ways the player knows to make just this,
//! they're used together, so six chunks are made of whichever ores they
//! carry ([`plan_outcome`]), and the page says what that uses, down to the
//! last one, and everything it gives ([`Ledger`]).
//!
//! The player still decides what goes in: clicking an ingredient it would
//! use leaves that alone ([`MakeChoice::keep`]), and the rest is worked out
//! again without it. Of several ways there's enough for, they pick which goes
//! first.
//!
//! While there's nothing to make it of, the page says what's missing for one
//! way, each a click from its own page, with buttons for the others. Ways are named by what sets them apart
//! ([`way_names`]).

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::*;

use super::{
    attributes::numbers,
    crafting::{UNIQUE_BATCH, hand_ways, repair_text, seconds, unique_output},
    outcome::{Batch, Have, Ledger},
    page::view::{
        Act, ByKind, Choice, ChoiceRow, Foot, Kept, PageView, Row, Section, Tone, Variant,
        choice_rows, has_line,
    },
};
use crate::ui::{ItemSlot, format::format_range};
use defaria_core::{
    content::{Content, ItemState, Recipe, RecipeInput, Repair},
    crafting::{self, CraftView, Craftable, MAX_JOBS, MAX_REQUEST, craftable_items, input_name},
    durability,
    inventory::{Inventory, ItemStack},
    net::ClientMessage,
    portable::Cell,
    recipe_knowledge::Known,
};

/// The state and way last picked for each item in this world, by the recipe.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct RecipePicks(ByKind<String>);

impl RecipePicks {
    pub fn pick(&mut self, content: &Content, id: &str) {
        if let Some(item) = content
            .recipe(id)
            .and_then(Recipe::makes)
            .and_then(|state| content.item_of(state))
        {
            self.0.insert(item.first_state, id.to_owned());
        }
    }

    pub(super) fn for_item(&self, first_state: u32) -> Option<&str> {
        self.0.get(&first_state).map(String::as_str)
    }
}

/// The copy the page last showed a repair of while it was worn, by its
/// number (`ItemData::copy`), and the repair's id. Once it's mended they
/// still show it, rather than another the repair covers that never was worn.
#[derive(Debug, Clone, Default, PartialEq)]
struct LastWorn(Option<(String, u64)>);

impl LastWorn {
    /// What to show `recipe` as: what it makes, or what it mends or, with
    /// nothing worn left, last did, while the player has it.
    fn shown(
        &mut self,
        content: &Content,
        inventory: &Inventory,
        recipe: &Recipe,
    ) -> Option<ItemState> {
        if let Some(worn) = crafting::most_worn(content, inventory, recipe) {
            self.0 = worn.data.copy.map(|copy| (recipe.id.clone(), copy));
            return Some(worn.item);
        }
        let last = self.0.as_ref().filter(|(id, _)| *id == recipe.id);
        last.and_then(|&(_, copy)| Some(inventory.copy(copy)?.item))
            // (Its head may have been changed since.)
            .filter(|item| (recipe.repair.iter()).any(|repair| repair.items.contains(item)))
            .or_else(|| crafting::shown_item(content, inventory, recipe))
    }
}

/// How many to make and what of, on the page that's open.
#[derive(Debug, Clone, PartialEq)]
pub struct MakeChoice {
    /// How many are wanted: as many as there can be are made if that's fewer,
    /// which may be only for as long as something's kept.
    pub amount: u32,
    /// What's carried that isn't to be used.
    pub keep: Kept,
    last_worn: LastWorn,
}

impl Default for MakeChoice {
    fn default() -> Self {
        Self {
            amount: 1,
            keep: Kept::new(),
            last_worn: LastWorn::default(),
        }
    }
}

/// What the player has that may go into something, without what's to be kept.
fn usable(inventory: &Inventory, keep: &Kept) -> Have {
    let mut have = craftable_items(inventory);
    have.retain(|item, _| !keep.contains(item));
    have
}

/// Up to `crafts` of just what `recipe` makes, by it and then by every other
/// way the player knows, those that need nothing made first before the rest.
/// A repair is done at most once for each worn thing it mends.
pub fn plan_outcome<'a>(
    content: &'a Content,
    inventory: &Inventory,
    recipe: &'a Recipe,
    known: Known,
    keep: &Kept,
    crafts: u32,
) -> Batch<'a> {
    let have = usable(inventory, keep);
    let repairs = crafting::repairs_left(content, inventory, recipe);
    let mut ways = hand_ways(content, recipe, known);
    if ways.len() > 1 {
        ways.sort_by_cached_key(|way| {
            let ready = crafting::craftable_known(content, &have, way, known) == Craftable::Now;
            (way.id != recipe.id, !ready)
        });
    }
    Batch::plan(
        content,
        &have,
        &ways,
        known,
        crafts.min(MAX_REQUEST).min(repairs),
    )
}

/// What asks the server for `batch`, a request for each way it's made by.
pub fn requests(batch: &Batch, keep: &Kept) -> Vec<ClientMessage> {
    (batch.parts.iter())
        .map(|(recipe, plan)| ClientMessage::Craft {
            recipe: recipe.id.clone(),
            count: plan.units,
            keep: keep.iter().copied().collect(),
        })
        .collect()
}

/// The states of the item `picked` makes that the player knows how to, each
/// by the recipe that gets there, which for the one it's on is `picked`.
fn variants(content: &Content, have: &Have, picked: &Recipe, known: Known) -> Vec<ChoiceRow> {
    let Some(state) = picked.makes() else {
        return Vec::new();
    };
    let Some(current) = content.item_state(state) else {
        return Vec::new();
    };
    if content.items[current.item].state_count == 1 {
        return Vec::new();
    }
    let variants: Vec<Variant> = (content.hand_recipes())
        .filter(|recipe| known.allows(&recipe.id))
        .filter_map(|recipe| {
            let makes = recipe.makes()?;
            let info = content.item_state(makes)?;
            if info.item != current.item || (makes == state && recipe.id != picked.id) {
                return None;
            }
            // Any way will do for the one that's picked.
            let able = |way: &Recipe| {
                crafting::craftable_known(content, have, way, known) != Craftable::No
            };
            Some(Variant {
                act: Act::Recipe(recipe.id.clone()),
                item: makes,
                values: &info.values,
                able: able(recipe)
                    || (makes == state
                        && hand_ways(content, picked, known)
                            .iter()
                            .any(|way| able(way))),
            })
        })
        .collect();
    choice_rows(content, state, &variants)
}

/// The page of what recipe `id` makes, or none if it isn't known any more,
/// with what's on `queue` already. Without `about`, for a tab of recipes,
/// it's only what it's of.
pub fn making_page(
    content: &Content,
    inventory: &Inventory,
    known: Known,
    id: &str,
    choice: &mut MakeChoice,
    queue: &[CraftView],
    about: bool,
) -> Option<PageView> {
    let recipe = content.recipe(id).filter(|_| known.allows(id))?;
    // What's queued already mends first, and this what's left then.
    let after = repaired(content, inventory, recipe, queue);
    let inventory = after.as_ref().unwrap_or(inventory);
    let item = choice.last_worn.shown(content, inventory, recipe)?;
    let worn = crafting::most_worn(content, inventory, recipe);
    let head = PageView {
        slot: ItemSlot {
            durability: worn.and_then(|stack| durability::durability(content, stack)),
            ..ItemSlot::item(item)
        },
        name: content.item_full_name(item).unwrap_or_default(),
        line: has_line(inventory, item, content.item_state(item)?.weight),
        ..default()
    };
    if !about {
        return Some(head);
    }
    let keep = &choice.keep;
    let all = plan_outcome(content, inventory, recipe, known, keep, MAX_REQUEST);
    let most = all.crafts();
    let amount = choice.amount.clamp(1, most.max(1));
    let batch = all.first(amount);
    let have = usable(inventory, keep);
    // Of one, if there isn't enough for any.
    let ledger = match batch.parts.is_empty() {
        true => Ledger::once(recipe),
        false => Ledger::of(content, &batch),
    };
    let uses = uses(content, inventory, recipe, known, keep, &ledger, most > 0);
    // What's kept is all that's in the way.
    let only_kept = most == 0
        && !keep.is_empty()
        && plan_outcome(content, inventory, recipe, known, &default(), 1).crafts() > 0;

    let repair = recipe.repair.as_ref();
    let mut gives = gives(content, item, &ledger);
    if let Some(repair) = repair {
        let mended = mended(content, inventory, recipe, amount);
        if mended.is_empty() {
            gives.push(Row {
                icon: Some(item),
                name: repair_text(content, Some(item), repair.share),
                ..default()
            });
        }
        gives.extend(mended);
    }
    let worn = crafting::repairs_left(content, inventory, recipe);
    // What's kept is there, so that isn't missing.
    let missing = missing(content, &craftable_items(inventory), recipe, known);
    let mut choices = variants(content, &have, recipe, known);
    choices.extend(other_ways(content, &have, recipe, known, &batch));
    let all_at_once = match unique_output(content, recipe) {
        true => most.min(UNIQUE_BATCH),
        false => most,
    };
    let fits = batch.parts.len() <= MAX_JOBS.saturating_sub(queue.len());
    Some(PageView {
        about: content.item_about(item),
        choices,
        numbers: (repair.is_none())
            .then(|| numbers(content, inventory, &ItemStack::one(item)))
            .flatten(),
        sections: [("Uses", uses), ("Gives", gives)]
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(title, rows)| Section {
                title: title.to_owned(),
                rows,
                ..default()
            })
            .collect(),
        foot: Foot::Make {
            label: match repair {
                Some(_) if amount > 1 => format!("Repair {amount}"),
                Some(_) => "Repair".to_owned(),
                None => format!("Make {}", made(&ledger, item)),
            },
            amount,
            most,
            all: all_at_once,
            make: (most > 0 && fits).then(|| Act::Make(requests(&batch, keep))),
            says: match most {
                0 if worn == 0 => "Nothing left to mend.".to_owned(),
                0 if only_kept && repair.is_some() => "Nothing else to mend it with.".to_owned(),
                0 if only_kept => "Nothing else to make it of.".to_owned(),
                0 => missing.map_or_else(
                    || "You can't make it yet.".to_owned(),
                    |missing| format!("{missing}."),
                ),
                _ if !fits => "The queue is full.".to_owned(),
                _ if repair.is_some() && worn > 1 => {
                    format!(
                        "Takes {}. Mends the most worn first.",
                        seconds(ledger.ticks)
                    )
                }
                _ if repair.is_some() => format!("Takes {}.", seconds(ledger.ticks)),
                _ => {
                    let all = how_many(content, recipe, &all, item);
                    let heavy = match too_heavy(content, inventory, &ledger) {
                        true => " Too much to carry.",
                        false => "",
                    };
                    format!("Takes {}. Enough for {all}.{heavy}", seconds(ledger.ticks))
                }
            },
        },
        beside: true,
        made_first: (ledger.on_the_way.iter())
            .map(|&(item, made)| format!("{made} {}", named(content, item).name))
            .collect(),
        ..head
    })
}

/// Whether the queue would wait for room before all of it is made, by the
/// server's own rule: with what it's made of used up, and the most that could
/// come of it.
fn too_heavy(content: &Content, inventory: &Inventory, ledger: &Ledger) -> bool {
    let weight = |item: ItemState, count: u32| {
        content.item_state(item).map_or(0.0, |info| info.weight) * count as f32
    };
    let takes: f32 = ledger.takes.iter().map(|&(item, n)| weight(item, n)).sum();
    let gives: f32 = (ledger.gives.iter())
        .map(|&(item, _, most)| weight(item, most))
        .sum();
    let mut after = inventory.clone();
    // As much more room as what's used up leaves.
    after.max_weight = after.max_weight.map(|most| most + takes);
    after.weight_to_free(content, gives).is_some()
}

/// What making it uses up, and what it leaves alone as it's in `keep`, or what
/// it needs if there isn't `enough`.
fn uses(
    content: &Content,
    inventory: &Inventory,
    recipe: &Recipe,
    known: Known,
    keep: &BTreeSet<ItemState>,
    ledger: &Ledger,
    enough: bool,
) -> Vec<Row> {
    let full = craftable_items(inventory);
    let count = |item: ItemState| full.get(&item).copied().unwrap_or(0);
    let keeping = |item: ItemState| Row {
        icon: Some(item),
        note: format!("keeping {}", count(item)),
        tone: Tone::Dim,
        act: Some(Act::Keep(item)),
        tooltip: Some("Click to use these after all.".into()),
        ..named(content, item)
    };

    let mut uses = Vec::new();
    // What's kept that it could take: of another variant, it may not.
    let mut kept = Vec::new();
    if !keep.is_empty() {
        let takes = ingredients(content, &hand_ways(content, recipe, known), known);
        let there = |item: &ItemState| takes.contains(item) && count(*item) > 0;
        kept.extend(keep.iter().copied().filter(there));
    }
    if enough {
        for &(item, taken) in &ledger.takes {
            uses.push(Row {
                icon: Some(item),
                count: Some(taken.to_string()),
                note: format!("have {}", count(item)),
                tone: Tone::Dim,
                act: Some(Act::Keep(item)),
                tooltip: Some("Click to keep these, and use others if there are any.".into()),
                ..named(content, item)
            });
        }
        for &item in &ledger.keeps {
            uses.push(Row {
                icon: Some(item),
                note: "not used up".into(),
                tone: Tone::Dim,
                ..named(content, item)
            });
        }
    } else {
        for needed in needs_by_hand(content, &usable(inventory, keep), recipe, known) {
            // There is some, but it's to be kept: once is enough to say so.
            let held_back = (kept.iter())
                .position(|item| !needed.enough() && needed.items.contains(item))
                .map(|at| kept.remove(at));
            uses.push(match held_back {
                Some(item) => Row {
                    count: Some(needed.count.to_string()),
                    name: needed.name.clone(),
                    tone: Tone::Bad,
                    ..keeping(item)
                },
                None => {
                    // Some of it may be there all the same, and seen.
                    let unfit = (inventory.entries().iter())
                        .find(|stack| needed.items.contains(&stack.item))
                        .filter(|_| needed.held == 0 && !needed.made_first);
                    let note = match unfit.map(|stack| stack.data.wear > 0) {
                        Some(true) => "only worn, not used".to_owned(),
                        Some(false) => "only filled, not used".to_owned(),
                        None => needed.note(),
                    };
                    Row {
                        icon: needed.icon,
                        count: Some(needed.count.to_string()),
                        name: needed.name.clone(),
                        note,
                        tone: needed.tone(),
                        act: needed.icon.map(Act::See),
                        tooltip: Some("Click for its page.".into()),
                        ..default()
                    }
                }
            });
        }
    }
    // First, where they're seen however many there are, to be used after all.
    let kept = kept.into_iter().map(|item| Row {
        dim: true,
        ..keeping(item)
    });
    kept.chain(uses).collect()
}

/// Everything that may go into something, and into what goes into it, by the
/// recipes the player knows.
fn ingredients(content: &Content, ways: &[&Recipe], known: Known) -> BTreeSet<ItemState> {
    let mut makes: BTreeMap<ItemState, Vec<&Recipe>> = BTreeMap::new();
    for recipe in content.hand_recipes().filter(|r| known.allows(&r.id)) {
        for output in recipe.item_outputs() {
            makes.entry(output.item).or_default().push(recipe);
        }
    }
    let mut all = BTreeSet::new();
    let mut next = ways.to_vec();
    while let Some(recipe) = next.pop() {
        for input in &recipe.inputs {
            let RecipeInput::Item { items, .. } = input else {
                continue;
            };
            for &item in items {
                if all.insert(item) {
                    next.extend(makes.get(&item).into_iter().flatten());
                }
            }
        }
    }
    all
}

/// What the repairs in `queue` mend, and how many times each does.
pub fn queued_repairs(queue: &[CraftView]) -> impl Iterator<Item = (ItemState, u32)> {
    (queue.iter().filter(|job| job.repair)).map(|job| (job.item, job.count))
}

/// `inventory` once the `queue` has mended what `repair` is for, if it will.
fn repaired(
    content: &Content,
    inventory: &Inventory,
    repair: &Recipe,
    queue: &[CraftView],
) -> Option<Inventory> {
    let mends = repair.repair.as_ref()?;
    let times = (queued_repairs(queue))
        .filter(|(item, _)| mends.items.contains(item))
        .fold(0, |times: u32, (_, count)| times.saturating_add(count));
    // No player has more worn than this, and each may mend next to nothing.
    let times = times.min(MAX_REQUEST);
    (times > 0).then(|| after_repairs(content, inventory, mends, times))
}

/// `inventory` once `mends` is done `times` times, by the server's own rule,
/// or as often as there's anything left to mend.
fn after_repairs(
    content: &Content,
    inventory: &Inventory,
    mends: &Repair,
    times: u32,
) -> Inventory {
    let mut after = inventory.clone();
    for _ in 0..times {
        if durability::repair(content, &mut after, &mends.items, mends.share).is_none() {
            break;
        }
    }
    after
}

/// What `times` of a repair mend, and how far, as the server does it.
fn mended(content: &Content, inventory: &Inventory, repair: &Recipe, times: u32) -> Vec<Row> {
    let Some(mends) = &repair.repair else {
        return Vec::new();
    };
    let after = after_repairs(content, inventory, mends, times);
    (inventory.entries().iter())
        .filter_map(|before| {
            let after = after.copy(before.data.copy?)?;
            if after.data.wear == before.data.wear {
                return None;
            }
            let (was, is) = (
                durability::durability(content, before)?,
                durability::durability(content, after)?,
            );
            let note = match Cell::read(content, before) {
                Some(_) => {
                    let percent = |share: f32| share * 100.0;
                    let (was, is) = (percent(was.fraction()), percent(is.fraction()));
                    format!("{was:.1}% to {is:.1}% health")
                }
                None => {
                    let ((was, _), (is, most)) = (was.uses(), is.uses());
                    format!("{was} to {is} of {most} uses left")
                }
            };
            Some(Row {
                icon: Some(before.item),
                note,
                tone: Tone::Good,
                ..named(content, before.item)
            })
        })
        .collect()
}

/// How many `item`s come of `batch`, the most that can be made at once.
pub fn how_many(content: &Content, recipe: &Recipe, batch: &Batch, item: ItemState) -> String {
    let more = if batch.crafts() >= MAX_REQUEST {
        "+"
    } else {
        ""
    };
    let made = match recipe.repair {
        Some(_) => batch.crafts().to_string(),
        None => made(&Ledger::of(content, batch), item),
    };
    format!("{made}{more}")
}

/// How many `item`s come of it.
fn made(ledger: &Ledger, item: ItemState) -> String {
    let given = ledger.gives.iter().find(|&&(given, ..)| given == item);
    let (least, most) = given.map_or((1, 1), |&(_, least, most)| (least, most));
    format_range(least, most)
}

/// Everything that comes of making it, what was asked for first.
fn gives(content: &Content, item: ItemState, ledger: &Ledger) -> Vec<Row> {
    let mut gives = ledger.gives.clone();
    gives.sort_by_key(|&(given, ..)| given != item);
    (gives.into_iter())
        .map(|(given, least, most)| Row {
            icon: Some(given),
            count: Some(format_range(least, most)),
            ..named(content, given)
        })
        .collect()
}

fn named(content: &Content, item: ItemState) -> Row {
    Row {
        name: content.item_full_name(item).unwrap_or_default(),
        ..default()
    }
}

/// The known ways to make just what `recipe` does, if there are several: of
/// those there's enough for, which to use up first, or if there are none, all
/// of them, to see what each takes.
fn other_ways(
    content: &Content,
    have: &Have,
    recipe: &Recipe,
    known: Known,
    batch: &Batch,
) -> Option<ChoiceRow> {
    let mut ways = hand_ways(content, recipe, known);
    if ways.len() < 2 {
        return None;
    }
    let able: Vec<&str> = (ways.iter())
        .filter(|way| crafting::craftable_known(content, have, way, known) != Craftable::No)
        .map(|way| way.id.as_str())
        .collect();
    if !able.is_empty() {
        ways.retain(|way| able.contains(&way.id.as_str()));
    }
    // With nothing for the one that's picked, another goes first.
    let first = batch.parts.first().map_or(recipe, |(way, _)| way);
    let choices: Vec<Choice> = (ways.iter().zip(way_names(content, &ways)))
        .map(|(way, name)| Choice {
            act: Act::Recipe(way.id.clone()),
            name,
            icon: None,
            selected: way.id == first.id,
            able: !able.is_empty(),
        })
        .collect();
    (choices.len() > 1).then(|| ChoiceRow {
        label: if able.is_empty() {
            "Made from"
        } else {
            "Use first"
        }
        .to_owned(),
        choices,
    })
}

/// One kind of thing a recipe takes, and how the player stands for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needed<'a> {
    /// Each item that would do.
    pub items: &'a [ItemState],
    /// What it's shown as: the item they have most of, or the first that
    /// would do.
    pub icon: Option<ItemState>,
    pub name: String,
    pub count: u32,
    pub held: u32,
    /// Needed, but not used up.
    pub keep: bool,
    /// Whether what's short could be made of the rest they carry.
    pub made_first: bool,
}

impl Needed<'_> {
    pub fn enough(&self) -> bool {
        self.held >= self.count
    }

    /// How they stand for it, in words.
    pub fn note(&self) -> String {
        let note = if self.enough() {
            format!("have {}", self.held)
        } else if self.made_first && self.held == 0 {
            "made first".to_owned()
        } else if self.made_first {
            format!("have {}, rest made first", self.held)
        } else if self.held == 0 {
            "none".to_owned()
        } else {
            format!("only {}", self.held)
        };
        if self.keep {
            format!("{note}, not used up")
        } else {
            note
        }
    }

    /// What that's to the player.
    fn tone(&self) -> Tone {
        if self.enough() {
            Tone::Good
        } else if self.made_first {
            Tone::Partly
        } else {
            Tone::Bad
        }
    }
}

/// What `recipe` takes, for a player with `have`. Inputs that take the same
/// (a drill's bit and body of one metal) are one, or each would seem to be
/// there.
pub fn needs<'a>(content: &Content, have: &Have, recipe: &'a Recipe) -> Vec<Needed<'a>> {
    let mut inputs: Vec<(&RecipeInput, u32)> = Vec::new();
    for input in &recipe.inputs {
        let RecipeInput::Item { items, count, keep } = input else {
            continue;
        };
        let same = inputs.iter_mut().find(|(other, _)| {
            matches!(other, RecipeInput::Item { items: i, keep: k, .. } if i == items && k == keep)
        });
        match same {
            Some((_, total)) => *total += count,
            None => inputs.push((input, *count)),
        }
    }
    let mut needs = Vec::new();
    for (input, count) in inputs {
        let RecipeInput::Item { items, keep, .. } = input else {
            continue;
        };
        let held = crafting::held(have, input);
        let of = |item: &ItemState| have.get(item).copied().unwrap_or(0);
        // The first of those they have most of.
        let icon = items.iter().rev().max_by_key(|item| of(item)).copied();
        needs.push(Needed {
            items,
            icon,
            name: input_name(content, items),
            count,
            held,
            keep: *keep,
            made_first: false,
        });
    }
    needs
}

/// What the player has to find before they can use hand recipe `recipe`, if
/// there's anything.
pub fn missing(content: &Content, have: &Have, recipe: &Recipe, known: Known) -> Option<String> {
    let missing: Vec<String> = needs_by_hand(content, have, recipe, known)
        .iter()
        .filter(|needed| !needed.enough() && !needed.made_first)
        .map(|needed| format!("{} {}", needed.count - needed.held, needed.name))
        .collect();
    (!missing.is_empty()).then(|| format!("Missing {}", missing.join(", ")))
}

/// [`needs`] of a hand recipe there isn't enough for, those marked that the
/// player could make of the rest: what's left is what they have to find.
pub fn needs_by_hand<'a>(
    content: &Content,
    have: &Have,
    recipe: &'a Recipe,
    known: Known,
) -> Vec<Needed<'a>> {
    let mut needs = needs(content, have, recipe);
    let take = |left: &mut Have, item: ItemState, count: u32| {
        if let Some(there) = left.get_mut(&item) {
            *there = there.saturating_sub(count);
        }
        left.retain(|_, count| *count > 0);
    };
    // What's there is for this, before anything's made of it.
    let mut left = have.clone();
    for needed in &needs {
        let mut count = needed.count;
        for &item in needed.items {
            let taken = left.get(&item).copied().unwrap_or(0).min(count);
            take(&mut left, item, taken);
            count -= taken;
        }
    }
    for needed in needs.iter_mut().filter(|needed| !needed.enough()) {
        let short = needed.count - needed.held;
        for way in content.hand_recipes() {
            let gives = way.item_outputs().next();
            let each = gives.filter(|output| needed.items.contains(&output.item));
            let each = each.map_or(0, |output| output.min);
            if each == 0 || way.id == recipe.id || !known.allows(&way.id) {
                continue;
            }
            let plan = crafting::plan_known(content, &left, way, short.div_ceil(each), known);
            if plan.units * each >= short {
                for (item, count) in plan.taken() {
                    take(&mut left, item, count);
                }
                needed.made_first = true;
                break;
            }
        }
    }
    // It can't be made, so something is missing, whatever this says.
    if needs
        .iter()
        .all(|needed| needed.enough() || needed.made_first)
    {
        for needed in &mut needs {
            needed.made_first = false;
        }
    }
    needs
}

/// What each of several recipes for the same item is called: something
/// only it takes, or else all it takes that they don't all; then, if that
/// doesn't tell it from the others, how many it gives, or its number.
pub fn way_names(content: &Content, ways: &[&Recipe]) -> Vec<String> {
    let taken: Vec<Vec<&Vec<ItemState>>> = (ways.iter())
        .map(|way| {
            (way.inputs.iter())
                .filter_map(|input| match input {
                    RecipeInput::Item { items, .. } => Some(items),
                    RecipeInput::Fluid { .. } | RecipeInput::Energy(_) => None,
                })
                .collect()
        })
        .collect();
    let takers = |items: &Vec<ItemState>| taken.iter().filter(|way| way.contains(&items)).count();
    let by_what_it_takes: Vec<String> = (taken.iter())
        .map(|way| {
            let own = way.iter().find(|items| takers(items) == 1);
            let own = own.map(|items| input_name(content, items));
            own.unwrap_or_else(|| {
                let some = way.iter().filter(|items| takers(items) < ways.len());
                let names: Vec<String> = some.map(|items| input_name(content, items)).collect();
                names.join(" and ")
            })
        })
        .collect();
    let given = |way: &Recipe| way.item_outputs().next().map(|output| output.max);
    (ways.iter().zip(&by_what_it_takes).enumerate())
        .map(|(n, (way, name))| {
            if !name.is_empty()
                && by_what_it_takes
                    .iter()
                    .filter(|other| *other == name)
                    .count()
                    == 1
            {
                return name.clone();
            }
            let alike = ways.iter().filter(|other| given(other) == given(way));
            match given(way) {
                Some(count) if alike.count() == 1 => format!("{count} at once"),
                _ => format!("Way {}", n + 1),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    /// Three ways that share what they take in pairs are still told apart.
    #[test]
    fn three_ways_have_three_names() {
        let recipe = |a: &str, b: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:{a}" }}, {{ item: "fixture:{b}" }}],
                      outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
            )
        };
        let (a, b, c) = (
            recipe("glass", "stone"),
            recipe("glass", "lamp"),
            recipe("stone", "lamp"),
        );
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &a),
            ("recipes/b.json5", &b),
            ("recipes/c.json5", &c),
        ]);
        let ways = ["test:a", "test:b", "test:c"].map(|id| content.recipe(id).unwrap());
        let names = way_names(&content, &ways);
        assert_eq!(
            names,
            [
                "Glass and Stone or similar",
                "Glass and Lamp",
                "Stone or similar and Lamp"
            ]
        );
    }

    /// Ways that take the same are told apart by how many they give, or
    /// numbered.
    #[test]
    fn ways_that_take_the_same_are_still_told_apart() {
        let content = fixture();
        let recipe = |id| content.recipe(id).unwrap();
        let saw = recipe("fixture:planks[wood=fixture:oak]");
        let split = recipe("fixture:split_planks[wood=fixture:oak]");
        assert_eq!(
            way_names(content, &[saw, split]),
            ["4 at once", "6 at once"]
        );
        assert_eq!(way_names(content, &[saw, saw]), ["Way 1", "Way 2"]);
    }

    /// Two inputs of the same thing are one, so that having enough for
    /// either but not both doesn't look like enough.
    #[test]
    fn a_recipe_adds_up_what_it_takes_twice() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/twice.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:stone", count: 3 }, { item: "fixture:stone", count: 5 }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let mut inventory = Inventory::new();
        let stone = content.default_item("fixture:stone").unwrap();
        inventory.add(&content, ItemStack::new(stone, 6));
        let have = craftable_items(&inventory);
        let needs = needs(&content, &have, content.recipe("test:twice").unwrap());
        assert_eq!(needs.len(), 1);
        assert_eq!((needs[0].count, needs[0].held), (8, 6));
        assert_eq!(needs[0].icon, Some(stone));
        assert!(!needs[0].enough());
    }

    /// What a recipe needs but doesn't use up says so.
    #[test]
    fn a_recipe_says_what_it_keeps() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/carve.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:knife", keep: true }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let carve = content.recipe("test:carve").unwrap();
        let needs = needs(&content, &Default::default(), carve);
        assert_eq!(needs[0].note(), "none, not used up");
    }

    const PICKAXE: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]";

    fn carrying(logs: u32, stone: u32) -> Inventory {
        let content = fixture();
        let log = content.item("fixture:log").unwrap();
        let log = log.state(&[("wood", "fixture:oak")]).unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(log, logs));
        let item = content.default_item("fixture:stone").unwrap();
        inventory.add(content, ItemStack::new(item, stone));
        inventory
    }

    /// The page of recipe `id`, as `choice` has it.
    fn page(
        content: &Content,
        inventory: &Inventory,
        known: Known,
        id: &str,
        choice: &mut MakeChoice,
    ) -> PageView {
        making_page(content, inventory, known, id, choice, &[], true).unwrap()
    }

    fn asks(recipe: &str, count: u32, keep: &[ItemState]) -> ClientMessage {
        ClientMessage::Craft {
            recipe: recipe.to_owned(),
            count,
            keep: keep.to_vec(),
        }
    }

    /// What a page's section says, a line each: how many, of what, and how
    /// the player stands for it.
    fn lines(view: &PageView, title: &str) -> Vec<String> {
        let section = view.sections.iter().find(|section| section.title == title);
        (section.into_iter().flat_map(|section| &section.rows))
            .map(|row| {
                let count = row.count.clone().unwrap_or_default();
                format!("{count} {}, {}", row.name, row.note)
            })
            .collect()
    }

    /// It says what's used up, what's made on the way and everything that
    /// comes of it, and while there isn't enough, what's missing.
    #[test]
    fn it_says_what_goes_in_and_what_comes_out() {
        let content = fixture();
        let mut choice = MakeChoice::default();
        let of = |inventory: &Inventory, choice: &mut MakeChoice| {
            page(content, inventory, Known::All, PICKAXE, choice)
        };
        let view = of(&carrying(3, 7), &mut choice);
        assert_eq!(
            lines(&view, "Uses"),
            ["1 Oak Log, have 3", "3 Stone, have 7",]
        );
        assert_eq!(view.made_first, ["4 Oak Planks", "4 Oak Stick"]);
        let gives = lines(&view, "Gives");
        assert_eq!(gives[0], "1 Stone Pickaxe (Handle: Oak), ");
        // A log makes more sticks than it takes.
        assert!(
            gives[1..].iter().any(|line| line.contains("Oak Stick")),
            "{gives:?}"
        );
        let Foot::Make {
            label, most, make, ..
        } = &view.foot
        else {
            panic!("{view:#?}");
        };
        assert_eq!((label.as_str(), *most), ("Make 1", 2));
        assert_eq!(*make, Some(Act::Make(vec![asks(PICKAXE, 1, &[])])));

        let view = of(&carrying(0, 1), &mut choice);
        assert_eq!(
            lines(&view, "Uses"),
            ["3 Stone, only 1", "2 Oak Stick, none"]
        );
        let Foot::Make {
            most, make, says, ..
        } = &view.foot
        else {
            panic!("{view:#?}");
        };
        assert_eq!((*most, make), (0, &None));
        assert_eq!(says, "Missing 2 Stone, 2 Oak Stick.");
    }

    /// Everything that makes the same thing is used for it, the picked way
    /// first; what the player keeps isn't, though it's still listed; and how
    /// many is of the thing, however many each way gives.
    #[test]
    fn a_result_is_made_by_every_way_there_is() {
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:{takes}" }}],
                      outputs: [{{ item: "fixture:bucket", count: 2 }}], time: 1 }}"#
            )
        };
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &recipe("glass")),
            ("recipes/b.json5", &recipe("lamp")),
        ]);
        let item = |id| content.default_item(id).unwrap();
        let (glass, lamp) = (item("fixture:glass"), item("fixture:lamp"));
        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(glass, 2));
        inventory.add(&content, ItemStack::new(lamp, 3));
        let mut choice = MakeChoice::default();
        let first = page(&content, &inventory, Known::All, "test:b", &mut choice);
        assert_eq!(lines(&first, "Uses"), ["1 Lamp, have 3"]);
        choice.amount = u32::MAX;
        let view = page(&content, &inventory, Known::All, "test:b", &mut choice);
        let mut uses = lines(&view, "Uses");
        uses.sort();
        assert_eq!(uses, ["2 Glass, have 2", "3 Lamp, have 3"]);
        let asked = |view: &PageView| match &view.foot {
            Foot::Make {
                label,
                make: Some(Act::Make(requests)),
                ..
            } => (label.clone(), requests.clone()),
            foot => panic!("{foot:?}"),
        };
        let all = vec![asks("test:b", 3, &[]), asks("test:a", 2, &[])];
        assert_eq!(asked(&view), ("Make 10".to_owned(), all));
        assert_eq!(choice.amount, u32::MAX, "as many, should there be more");

        choice.keep.insert(lamp);
        let view = page(&content, &inventory, Known::All, "test:b", &mut choice);
        assert_eq!(
            lines(&view, "Uses"),
            [" Lamp, keeping 3", "2 Glass, have 2"]
        );
        let one = vec![asks("test:a", 2, &[lamp])];
        assert_eq!(asked(&view), ("Make 4".to_owned(), one));
        // A way the player doesn't know isn't one.
        let one = ["test:b".to_owned()].into();
        let view = page(
            &content,
            &inventory,
            Known::Only(&one),
            "test:b",
            &mut choice,
        );
        let Foot::Make { make, says, .. } = &view.foot else {
            panic!("{view:#?}");
        };
        assert_eq!(*make, None);
        assert_eq!(says, "Nothing else to make it of.");
        // Without enough of it either way, that's not what's in the way.
        let few = (content.recipe("fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]"))
            .expect("a recipe of two things");
        let stone = item("fixture:stone");
        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(stone, 9));
        choice.keep = [stone].into();
        let view = page(&content, &inventory, Known::All, &few.id, &mut choice);
        let Foot::Make { says, .. } = &view.foot else {
            panic!("{view:#?}");
        };
        assert_eq!(says, "Missing 2 Oak Stick.");
    }

    /// What's made is said to be too heavy only if it is once what it's made of
    /// is used up, and only to someone with a limit; but to someone over it
    /// already, whatever it weighs, as nothing more is handed to them.
    #[test]
    fn more_than_can_be_carried_is_said() {
        let content = fixture();
        let oak = [("wood", "fixture:oak")];
        let log = content.item("fixture:log").unwrap().state(&oak).unwrap();
        let id = "fixture:planks[wood=fixture:oak]";
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(log, 9));
        let full = inventory.weight(content);
        let mut says = |limit, amount| {
            inventory.max_weight = limit;
            let mut choice = MakeChoice {
                amount,
                ..default()
            };
            let view = page(content, &inventory, Known::All, id, &mut choice);
            let Foot::Make { says, .. } = view.foot else {
                panic!("{:?}", view.foot);
            };
            says.ends_with("Too much to carry.")
        };
        let recipe = content.recipe(id).unwrap();
        let weight = |item| content.item_state(item).unwrap().weight;
        let planks = recipe.item_outputs().next().unwrap();
        let more = planks.sure() as f32 * weight(planks.item) - weight(log);
        assert!(more > 0.0, "planks weigh more than their log");
        assert!(!says(None, u32::MAX));
        assert!(!says(Some(full + more), 1));
        assert!(says(Some(full + more), 2));

        // Of a range, there has to be room for the most.
        let content = defaria_core::testing::test_content(&[
            (
                "recipes/split.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:glass" }],
                 outputs: [{ item: "fixture:glass", count: [0, 3] }], time: 1 }"#,
            ),
            (
                "recipes/lighter.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:glass", count: 2 }],
                 outputs: [{ item: "fixture:lamp" }], time: 1 }"#,
            ),
        ]);
        let glass = content.default_item("fixture:glass").unwrap();
        let weight = |id| {
            content
                .item_state(content.default_item(id).unwrap())
                .unwrap()
                .weight
        };
        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(glass, 4));
        let each = weight("fixture:glass");
        assert!(weight("fixture:lamp") <= 2.0 * each);
        let mut says = |id, limit| {
            inventory.max_weight = Some(limit);
            let view = page(&content, &inventory, Known::All, id, &mut default());
            let Foot::Make { says, .. } = view.foot else {
                panic!("{:?}", view.foot);
            };
            says.ends_with("Too much to carry.")
        };
        assert!(!says("test:split", 6.0 * each));
        assert!(says("test:split", 5.0 * each));
        // It weighs less than what it's made of.
        assert!(!says("test:lighter", 4.0 * each));
        assert!(says("test:lighter", each));
    }

    /// What varies is offered by the names a mod gives it, in just the
    /// combinations there are.
    #[test]
    fn sparse_mod_choices_use_known_combinations_and_property_labels() {
        let recipe = |properties: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:glass" }}],
                      outputs: [{{ item: "part", properties: {{ {properties} }} }}], time: 1 }}"#
            )
        };
        let content = defaria_core::testing::test_content(&[
            (
                "items/part.json5",
                r#"{ name: "Part", texture: "fixture:machine_side",
                     properties: { cut: { name: "Profile", values: ["flat", "round", "square"] },
                                   size: ["small", "large"], finish: ["matte", "gloss"] } }"#,
            ),
            ("recipes/a.json5", &recipe("")),
            ("recipes/b.json5", &recipe(r#"cut: "round", size: "large""#)),
            ("recipes/c.json5", &recipe(r#"cut: "square""#)),
            (
                "recipes/d.json5",
                &recipe(r#"finish: "gloss", size: "large""#),
            ),
        ]);
        let of = |known: Known| {
            let recipe = content.recipe("test:a").unwrap();
            variants(&content, &default(), recipe, known)
        };
        let ids = ["test:a".to_owned(), "test:b".to_owned()].into();
        let rows = of(Known::Only(&ids));
        let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Profile", "Size"],
            "without the finish, which is always the same"
        );
        for row in &rows {
            assert_eq!(row.choices.len(), 2, "unknown combinations are left out");
            assert!(row.choices[0].selected && !row.choices[1].able);
            let both = Act::Recipe("test:b".to_owned());
            assert_eq!(row.choices[1].act, both, "both values change together");
        }
        // Two ways to get a large part, each changing two properties: the
        // first property keeps its value.
        let rows = of(Known::All);
        let size = rows.iter().find(|row| row.label == "Size").unwrap();
        assert_eq!(size.choices[1].act, Act::Recipe("test:d".to_owned()));
    }

    #[test]
    fn choosing_one_material_keeps_the_other_and_fades_what_is_missing() {
        let content = fixture();
        let have = craftable_items(&carrying(3, 7));
        let rows = variants(content, &have, content.recipe(PICKAXE).unwrap(), Known::All);
        assert_eq!(rows.len(), 2);
        for row in &rows {
            assert!(
                row.choices
                    .iter()
                    .any(|choice| choice.selected && choice.able)
            );
        }
        let granite = (rows.iter().flat_map(|row| &row.choices))
            .find(|choice| choice.name == "Granite")
            .unwrap();
        assert!(!granite.able);
        let id = "fixture:rock_pickaxe[rock=fixture:granite,wood=fixture:oak]";
        assert_eq!(granite.act, Act::Recipe(id.to_owned()));
        assert_eq!(granite.icon, content.recipe(id).unwrap().makes());
    }

    /// Once the last worn thing a repair mends is whole, it says so of that
    /// one, not of another it covers that never was worn, though it's the
    /// first they carry. Without it, it's one they do carry.
    #[test]
    fn a_repair_done_says_theres_nothing_left() {
        let content = fixture();
        let pickaxe = content.item("fixture:pickaxe").unwrap();
        let of = |wood, wear| {
            let state = [("head", "fixture:stone"), ("handle", wood)];
            let mut stack = ItemStack::one(pickaxe.state(&state).unwrap());
            stack.data.wear = wear;
            stack
        };
        let (oak, birch) = (of("fixture:oak", 0), of("fixture:birch", 9));
        let mut inventory = Inventory::new();
        inventory.add(content, oak.clone());
        inventory.add(content, birch.clone());
        let copy = inventory.entries()[1].data.copy.unwrap();
        let id = "fixture:repair_pickaxe[rock=fixture:stone]";
        let mut choice = MakeChoice::default();
        let mut says = |inventory: &Inventory| {
            let view = page(content, inventory, Known::All, id, &mut choice);
            let Foot::Make { label, says, .. } = view.foot else {
                panic!("{:?}", view.foot);
            };
            assert_eq!(label, "Repair");
            (view.slot.item.unwrap(), says)
        };
        let done = "Nothing left to mend.".to_owned();
        assert_eq!(
            says(&inventory),
            (birch.item, "Missing 1 Stone.".to_owned())
        );
        inventory.copy_mut(copy).unwrap().data.wear = 0;
        let first = crafting::shown_item(content, &inventory, content.recipe(id).unwrap());
        assert_eq!(first, Some(oak.item));
        assert_eq!(says(&inventory), (birch.item, done.clone()));
        assert!(inventory.remove_copy(copy));
        assert_eq!(says(&inventory), (oak.item, done));
    }

    /// Of the other ways, those with everything there go before one that needs
    /// something made first.
    #[test]
    fn ways_that_are_ready_go_first() {
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "{takes}", when: {{}} }}],
                      outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
            )
            .replace(", when: {}", "")
        };
        let stick = r#"{ tags: "hand", inputs: [{ item: "fixture:stick", when: { wood: "fixture:oak" } }],
                         outputs: [{ item: "fixture:bucket" }], time: 1 }"#;
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &recipe("fixture:bluebell")),
            ("recipes/b.json5", stick),
            ("recipes/c.json5", &recipe("fixture:lamp")),
        ]);
        let item = |id| content.default_item(id).unwrap();
        let planks = content.item("fixture:planks").unwrap();
        let planks = planks.state(&[("wood", "fixture:oak")]).unwrap();
        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(planks, 2));
        inventory.add(&content, ItemStack::new(item("fixture:lamp"), 1));
        let picked = content.recipe("test:a").unwrap();
        let keep = Kept::new();
        let batch = plan_outcome(&content, &inventory, picked, Known::All, &keep, 9);
        let by: Vec<&str> = (batch.parts.iter())
            .map(|(way, _)| way.id.as_str())
            .collect();
        assert_eq!(by, ["test:c", "test:b"]);
        // So that's what it says goes first, and not what was picked.
        let view = page(
            &content,
            &inventory,
            Known::All,
            "test:a",
            &mut MakeChoice::default(),
        );
        let first = (view.choices.iter().find(|row| row.label == "Use first")).unwrap();
        let said: Vec<_> = (first.choices.iter())
            .map(|choice| (&choice.act, choice.selected))
            .collect();
        let act = |id: &str| Act::Recipe(id.to_owned());
        assert_eq!(said, [(&act("test:b"), false), (&act("test:c"), true)]);
    }

    /// What's short is only what the player has to find: not what could be
    /// made of the rest, as long as there's enough for all of it.
    #[test]
    fn whats_missing_is_what_cant_be_made() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/thing.json5",
            r#"{ tags: "hand", inputs: [
                     { item: "fixture:stick", when: { wood: "fixture:oak" }, count: 8 },
                     { item: "fixture:lamp", count: 2 }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let of = |logs, planks: u32| {
            let wood = |id: &str| {
                let item = content.item(id).unwrap();
                item.state(&[("wood", "fixture:oak")]).unwrap()
            };
            let have = Have::from([
                (wood("fixture:log"), logs),
                (wood("fixture:planks"), planks),
            ]);
            let recipe = content.recipe("test:thing").unwrap();
            let needs = needs_by_hand(&content, &have, recipe, Known::All);
            needs.iter().map(Needed::note).collect::<Vec<_>>()
        };
        assert_eq!(of(1, 0), ["made first", "none"]);
        assert_eq!(of(0, 4), ["made first", "none"]);
        assert_eq!(of(0, 3), ["none", "none"], "only half of them");
    }

    /// With only what's kept to make it of, that's one line, which has it
    /// used again. What another variant was to be kept out of isn't listed.
    #[test]
    fn whats_kept_is_listed_where_it_would_be_used() {
        let content = fixture();
        let stone = content.default_item("fixture:stone").unwrap();
        let granite = "fixture:rock_pickaxe[rock=fixture:granite,wood=fixture:oak]";
        let mut choice = MakeChoice::default();
        choice.keep.insert(stone);
        let inventory = carrying(3, 7);
        let view = page(content, &inventory, Known::All, PICKAXE, &mut choice);
        let uses = lines(&view, "Uses");
        assert_eq!(uses, ["3 Stone, keeping 7", "2 Oak Stick, made first"]);
        assert_eq!(view.sections[0].rows[0].act, Some(Act::Keep(stone)));
        let view = page(content, &inventory, Known::All, granite, &mut choice);
        let uses = lines(&view, "Uses");
        assert!(
            !uses.iter().any(|line| line.contains("keeping")),
            "{uses:?}"
        );
        // Anything else that's missing leads to its own page.
        let seen = view.sections[0].rows[0].act.clone();
        assert!(matches!(seen, Some(Act::See(_))), "{seen:?}");
    }

    /// A repair says how far it mends each thing, for as many as are asked
    /// for, which may all go on the same one.
    #[test]
    fn a_repair_says_how_far_it_mends() {
        let content = fixture();
        let pickaxe = content.item("fixture:pickaxe").unwrap();
        let most = |item| durability::most(content, item).unwrap();
        let of = |wood, share: f32| {
            let state = [("head", "fixture:stone"), ("handle", wood)];
            let mut stack = ItemStack::one(pickaxe.state(&state).unwrap());
            stack.data.wear = (most(stack.item) as f32 * share) as u32;
            stack
        };
        let mut inventory = carrying(0, 20);
        inventory.add(content, of("fixture:oak", 1.0));
        inventory.add(content, of("fixture:birch", 0.1));
        let id = "fixture:repair_pickaxe[rock=fixture:stone]";
        let mut choice = MakeChoice::default();
        let uses = most(of("fixture:oak", 0.0).item) / durability::WEAR_PER_USE;
        let view = page(content, &inventory, Known::All, id, &mut choice);
        let once = format!(
            " Stone Pickaxe (Handle: Oak), 0 to {} of {uses} uses left",
            uses / 2
        );
        assert_eq!(lines(&view, "Gives"), [once.as_str()]);
        let foot = |view: PageView| {
            let Foot::Make { label, says, .. } = view.foot else {
                panic!("it's mended here");
            };
            (label, says)
        };
        // Which goes first matters only when there are two to mend.
        let first = "Mends the most worn first.";
        let (label, says) = foot(view);
        assert_eq!(label, "Repair");
        assert!(says.ends_with(first), "{says}");
        let mut one = carrying(0, 20);
        one.add(content, of("fixture:oak", 1.0));
        let (_, says) = foot(page(content, &one, Known::All, id, &mut choice));
        assert!(
            says.starts_with("Takes ") && !says.contains(first),
            "{says}"
        );
        // With the stone kept there's nothing to mend it with.
        let mut kept = MakeChoice::default();
        (kept.keep).insert(content.default_item("fixture:stone").unwrap());
        let (_, says) = foot(page(content, &inventory, Known::All, id, &mut kept));
        assert_eq!(says, "Nothing else to mend it with.");

        choice.amount = 2;
        let view = page(content, &inventory, Known::All, id, &mut choice);
        let twice = format!(" Stone Pickaxe (Handle: Oak), 0 to {uses} of {uses} uses left");
        assert_eq!(lines(&view, "Gives"), [twice]);
        assert_eq!(foot(view).0, "Repair 2");

        // One that's queued is counted in, and with enough there's no more to.
        let queued = |count| CraftView {
            id: 1,
            item: of("fixture:oak", 0.0).item,
            count,
            max_count: count,
            making: of("fixture:oak", 0.0).item,
            ticks: 0,
            total: 20,
            ticks_left: 20,
            weight_to_free: None,
            repair: true,
        };
        let mut queue_of = |queue: &[CraftView]| {
            choice.amount = 1;
            making_page(
                content,
                &inventory,
                Known::All,
                id,
                &mut choice,
                queue,
                true,
            )
            .unwrap()
        };
        // One of something this doesn't mend isn't.
        let other = content.default_item("fixture:saw_chain").unwrap();
        let other = CraftView {
            item: other,
            making: other,
            ..queued(1)
        };
        assert_eq!(lines(&queue_of(&[other]), "Gives"), [once]);
        let mut after = |count| queue_of(&[queued(count)]);
        let next = format!(
            " Stone Pickaxe (Handle: Oak), {} to {uses} of {uses} uses left",
            uses / 2
        );
        assert_eq!(lines(&after(1), "Gives"), [next]);
        // However many a server says there are, without going through them all.
        for count in [3, u32::MAX] {
            let Foot::Make { make, says, .. } = after(count).foot else {
                panic!("it's mended here");
            };
            assert_eq!((make, says.as_str()), (None, "Nothing left to mend."));
        }
    }

    /// Something kept that's all gone is missing as anything else is, and a
    /// worn part that's there is why there's none.
    #[test]
    fn whats_missing_says_what_it_is_short_of() {
        let stone = fixture().default_item("fixture:stone").unwrap();
        let mut choice = MakeChoice::default();
        choice.keep.insert(stone);
        let view = page(fixture(), &carrying(9, 0), Known::All, PICKAXE, &mut choice);
        let uses = lines(&view, "Uses");
        assert!(uses.contains(&"3 Stone, none".to_owned()), "{uses:?}");

        let content = defaria_core::testing::test_content(&[(
            "recipes/a.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:saw_chain" }],
                 outputs: [{ item: "fixture:lamp" }], time: 1 }"#,
        )]);
        let mut chain = ItemStack::one(content.default_item("fixture:saw_chain").unwrap());
        chain.data.wear = 1;
        let mut inventory = Inventory::new();
        inventory.add(&content, chain);
        let choice = &mut MakeChoice::default();
        let view = page(&content, &inventory, Known::All, "test:a", choice);
        let uses = lines(&view, "Uses");
        assert!(uses[0].ends_with(", only worn, not used"), "{uses:?}");
    }

    /// Of what doesn't stack, All makes only ten, as Shift does, but the
    /// steps go on.
    #[test]
    fn all_of_what_doesnt_stack_is_ten() {
        let view = page(
            fixture(),
            &carrying(30, 99),
            Known::All,
            PICKAXE,
            &mut MakeChoice::default(),
        );
        let Foot::Make { most, all, .. } = view.foot else {
            panic!("{:?}", view.foot);
        };
        assert_eq!(all, UNIQUE_BATCH);
        assert!(most > all);
    }

    /// A queue has to have room for every way that's used, not just the first.
    #[test]
    fn every_way_needs_room_in_the_queue() {
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:{takes}" }}],
                      outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
            )
        };
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &recipe("stone")),
            ("recipes/b.json5", &recipe("lamp")),
        ]);
        let item = |id: &str| content.default_item(id).unwrap();
        let mut inventory = Inventory::new();
        for id in ["fixture:stone", "fixture:lamp"] {
            inventory.add(&content, ItemStack::one(item(id)));
        }
        let job = CraftView {
            id: 0,
            item: item("fixture:bucket"),
            count: 1,
            max_count: 1,
            making: item("fixture:bucket"),
            ticks: 0,
            total: 1,
            ticks_left: 1,
            weight_to_free: None,
            repair: false,
        };
        for (jobs, fits) in [(MAX_JOBS - 2, true), (MAX_JOBS - 1, false)] {
            let mut choice = MakeChoice {
                amount: 2,
                ..default()
            };
            let queue = vec![job.clone(); jobs];
            let (known, id) = (Known::All, "test:a");
            let view = making_page(&content, &inventory, known, id, &mut choice, &queue, true);
            let Foot::Make { make, says, .. } = view.unwrap().foot else {
                panic!("it's made here");
            };
            assert_eq!(make.is_some(), fits, "{jobs} jobs");
            assert_eq!(says == "The queue is full.", !fits);
        }
    }

    /// A power cell isn't used up a use at a time, so mending it says its health.
    #[test]
    fn a_mended_cell_says_its_health() {
        let content = defaria_core::testing::test_content(&[
            (
                "items/cell.json5",
                r#"{ name: "Cell", texture: "fixture:mushroom", hardness: 1, weight: 1, unique: true,
                     category: "fixture:tools", stats: { cell_capacity: 1000 },
                     tool: { kind: "axe", interval: 0.1, durability: 100, damage: 5 } }"#,
            ),
            (
                "recipes/mend.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }], time: 1,
                     repair: { item: "cell", share: 0.25 } }"#,
            ),
        ]);
        let mut cell = ItemStack::one(content.default_item("test:cell").unwrap());
        cell.data.wear = durability::most(&content, cell.item).unwrap() / 2;
        let mut inventory = Inventory::new();
        inventory.add(&content, cell);
        let mend = content.recipe("test:mend").unwrap();
        let rows = mended(&content, &inventory, mend, 1);
        assert_eq!(rows[0].note, "50.0% to 75.0% health");
    }

    /// However many times a server says something's to be mended, and however
    /// little each does, it's worked out at once.
    #[test]
    fn endless_repairs_take_no_time() {
        let content = defaria_core::testing::test_content(&[
            (
                "items/rod.json5",
                r#"{ name: "Rod", texture: "fixture:mushroom", hardness: 1, weight: 1, unique: true,
                     category: "fixture:tools",
                     tool: { kind: "axe", interval: 0.1, durability: 100000, damage: 5 } }"#,
            ),
            (
                "recipes/mend.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }], time: 1,
                     repair: { item: "rod", share: 0.000000001 } }"#,
            ),
        ]);
        let mut rod = ItemStack::one(content.default_item("test:rod").unwrap());
        rod.data.wear = durability::most(&content, rod.item).unwrap();
        let (item, wear) = (rod.item, rod.data.wear);
        let mut inventory = Inventory::new();
        inventory.add(&content, rod);
        let queue = [CraftView {
            id: 0,
            item,
            count: u32::MAX,
            max_count: u32::MAX,
            making: item,
            ticks: 0,
            total: 1,
            ticks_left: 1,
            weight_to_free: None,
            repair: true,
        }];
        let recipe = content.recipe("test:mend").unwrap();
        let after = repaired(&content, &inventory, recipe, &queue).unwrap();
        assert_eq!(after.entries()[0].data.wear, wear - MAX_REQUEST);
    }

    /// The variant that's picked isn't faded if any way to make it will do.
    #[test]
    fn a_variant_is_there_by_any_way() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/press.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:glass" }], time: 1,
                 outputs: [{ item: "fixture:planks", properties: { wood: "fixture:oak" } }] }"#,
        )]);
        let mut choice = MakeChoice::default();
        let view = page(
            &content,
            &carrying(3, 0),
            Known::All,
            "test:press",
            &mut choice,
        );
        let woods = &view.choices[0].choices;
        let able: Vec<(&str, bool)> = (woods.iter())
            .map(|wood| (wood.name.as_str(), wood.able))
            .collect();
        assert!(able.contains(&("Oak", true)), "{able:?}");
        assert!(able.contains(&("Birch", false)), "{able:?}");
    }

    /// Something that's filled isn't used, and it's said that's why; and past
    /// the most that are made at once, that there's enough for more.
    #[test]
    fn what_isnt_used_and_more_than_enough_are_said() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/melt.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:bucket" }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let mut choice = MakeChoice::default();
        let bucket = content.default_item("fixture:bucket").unwrap();
        let mut full = ItemStack::one(bucket);
        full.data = defaria_core::inventory::model::ItemData::holding("fixture:water", 500);
        let mut inventory = Inventory::new();
        inventory.add(&content, full);
        let view = page(&content, &inventory, Known::All, "test:melt", &mut choice);
        assert_eq!(lines(&view, "Uses"), ["1 Bucket, only filled, not used"]);
        for (count, enough) in [(MAX_REQUEST - 1, "999."), (MAX_REQUEST + 5, "1000+.")] {
            let mut inventory = Inventory::new();
            inventory.add(&content, ItemStack::new(bucket, count));
            let view = page(&content, &inventory, Known::All, "test:melt", &mut choice);
            let Foot::Make { says, .. } = view.foot else {
                panic!("it's made here");
            };
            assert!(says.ends_with(&format!("Enough for {enough}")), "{says}");
        }
    }
}
