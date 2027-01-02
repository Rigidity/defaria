//! Crafting by what's wanted rather than by recipe: a [`Batch`] makes some
//! of one item by every way the player knows and has the makings for, and
//! its [`Ledger`] is exactly what that takes from them and gives.
//!
//! The server makes one recipe a request, so a batch is a request for each
//! way it uses, one after another. Each is planned here from what those
//! before it leave, by the same rules (`defaria_core::crafting`), so what
//! the ledger says is what happens.

use std::collections::{BTreeMap, BTreeSet};

use defaria_core::{
    content::{Content, ItemState, Recipe},
    crafting::{Plan, plan_known},
    recipe_knowledge::Known,
};

/// What the player carries that recipes can take.
pub type Have = BTreeMap<ItemState, u32>;

/// Some crafts of one item, by one or more recipes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Batch<'a> {
    pub parts: Vec<(&'a Recipe, Plan)>,
}

impl<'a> Batch<'a> {
    /// Up to `crafts` by `ways`, the first as far as it goes, then the next.
    pub fn plan(
        content: &Content,
        have: &Have,
        ways: &[&'a Recipe],
        known: Known,
        crafts: u32,
    ) -> Self {
        let mut have = have.clone();
        let mut parts = Vec::new();
        let mut left = crafts;
        for &way in ways {
            if left == 0 {
                break;
            }
            let plan = plan_known(content, &have, way, left, known);
            if plan.units == 0 {
                continue;
            }
            left -= plan.units;
            for (item, count) in plan.taken() {
                if let Some(there) = have.get_mut(&item) {
                    *there = there.saturating_sub(count);
                }
            }
            have.retain(|_, count| *count > 0);
            parts.push((way, plan));
        }
        Self { parts }
    }

    /// The first `crafts` of it, which is what planning so many gives: each is
    /// planned from what those before it leave.
    pub fn first(&self, crafts: u32) -> Self {
        let mut left = crafts;
        let mut parts = Vec::new();
        for (way, plan) in &self.parts {
            let units = plan.units.min(left);
            if units == 0 {
                break;
            }
            left -= units;
            let steps = plan.steps.iter().filter(|step| step.unit < units);
            let steps = steps.cloned().collect();
            parts.push((*way, Plan { steps, units }));
        }
        Self { parts }
    }

    /// How many times the item's made.
    pub fn crafts(&self) -> u32 {
        self.parts.iter().map(|(_, plan)| plan.units).sum()
    }
}

/// What comes of a [`Batch`], with what's made on the way and used up again
/// left out of both sides.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ledger {
    /// What's used up, in the order it is.
    pub takes: Vec<(ItemState, u32)>,
    /// Needed, and there again afterwards.
    pub keeps: Vec<ItemState>,
    /// The least and most of each thing it gives.
    pub gives: Vec<(ItemState, u32, u32)>,
    /// What's made first, to be used in the rest.
    pub on_the_way: Vec<(ItemState, u32)>,
    /// Network ticks it takes.
    pub ticks: u32,
}

impl Ledger {
    /// What `recipe` gives, made once, with nothing said of what it takes.
    pub fn once(recipe: &Recipe) -> Self {
        let gives = recipe.item_outputs();
        Self {
            gives: gives
                .map(|output| (output.item, output.sure(), output.max))
                .collect(),
            ticks: recipe.ticks,
            ..Self::default()
        }
    }

    pub fn of(content: &Content, batch: &Batch) -> Self {
        let mut least: BTreeMap<ItemState, i64> = BTreeMap::new();
        let mut extra: BTreeMap<ItemState, i64> = BTreeMap::new();
        let mut on_the_way: BTreeMap<ItemState, u32> = BTreeMap::new();
        let mut kept = BTreeSet::new();
        // What's taken, in the order it is.
        let mut taken: Vec<ItemState> = Vec::new();
        let mut ticks = 0u32;
        for step in batch.parts.iter().flat_map(|(_, plan)| &plan.steps) {
            ticks = ticks.saturating_add(step.ticks);
            for &(item, count) in step.from_player.iter().chain(&step.from_job) {
                *least.entry(item).or_default() -= i64::from(count);
                if !taken.contains(&item) {
                    taken.push(item);
                }
            }
            for &(item, count) in step.outputs.iter().chain(&step.kept) {
                *least.entry(item).or_default() += i64::from(count);
            }
            kept.extend(step.kept.iter().map(|(item, _)| *item));
            if !step.last {
                for &(item, count) in &step.outputs {
                    *on_the_way.entry(item).or_default() += count;
                }
            }
            for output in (content.recipe(&step.recipe).into_iter()).flat_map(Recipe::item_outputs)
            {
                *extra.entry(output.item).or_default() += i64::from(output.max - output.sure());
            }
        }
        // A chance of some more of what it takes still takes it.
        let takes = (taken.into_iter())
            .filter_map(|item| {
                let count = least[&item];
                (count < 0).then_some((item, count.unsigned_abs() as u32))
            })
            .collect();
        let gives = (extra.iter())
            .filter_map(|(&item, &extra)| {
                let least = least.get(&item).copied().unwrap_or(0).max(0);
                let most = least + extra;
                (most > 0).then_some((item, least as u32, most as u32))
            })
            .collect();
        let keeps = (kept.into_iter())
            .filter(|item| least.get(item).is_none_or(|count| *count == 0))
            .collect();
        Self {
            takes,
            keeps,
            gives,
            on_the_way: on_the_way.into_iter().collect(),
            ticks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::testing::test_content;

    /// Ways are used one after another, each with what the others left, and
    /// the ledger adds them all up: what's made and used again on the way is
    /// on neither side, what isn't used up is there still, and what may or
    /// may not come is a range.
    #[test]
    fn a_batch_adds_up_what_every_way_takes_and_gives() {
        let recipe = |takes: &str, gives: &str| {
            format!(r#"{{ tags: "hand", inputs: [{takes}], outputs: [{gives}], time: 1 }}"#)
        };
        let content = test_content(&[
            (
                "recipes/melt.json5",
                &recipe(
                    r#"{ item: "fixture:lamp" }, { item: "fixture:wrench", keep: true }"#,
                    r#"{ item: "fixture:glass" }, { item: "fixture:cobblestone", count: [0, 2] }"#,
                ),
            ),
            (
                "recipes/scrape.json5",
                &recipe(
                    r#"{ item: "fixture:mossy_stone", count: 2 }"#,
                    r#"{ item: "fixture:glass" }"#,
                ),
            ),
            (
                "recipes/grow.json5",
                &recipe(
                    r#"{ item: "fixture:bluebell" }"#,
                    r#"{ item: "fixture:mossy_stone", count: 3 }"#,
                ),
            ),
        ]);
        let item = |id: &str| content.default_item(&format!("fixture:{id}")).unwrap();
        let have = Have::from([
            (item("lamp"), 2),
            (item("wrench"), 1),
            (item("bluebell"), 1),
        ]);
        let ways = ["test:melt", "test:scrape"].map(|id| content.recipe(id).unwrap());
        let batch = Batch::plan(&content, &have, &ways, Known::All, 10);
        let units: Vec<u32> = batch.parts.iter().map(|(_, plan)| plan.units).collect();
        assert_eq!(units, [2, 1]);
        assert_eq!(batch.crafts(), 3);

        let ledger = Ledger::of(&content, &batch);
        let sorted = |mut all: Vec<(ItemState, u32)>| {
            all.sort();
            all
        };
        assert_eq!(
            sorted(ledger.takes),
            sorted(vec![(item("lamp"), 2), (item("bluebell"), 1)])
        );
        assert_eq!(ledger.keeps, [item("wrench")]);
        assert_eq!(ledger.on_the_way, [(item("mossy_stone"), 3)]);
        let given = |id| {
            let mut gives = ledger.gives.iter();
            let found = gives.find(|(given, ..)| *given == item(id));
            found.map(|&(_, least, most)| (least, most))
        };
        assert_eq!(given("glass"), Some((3, 3)));
        assert_eq!(given("cobblestone"), Some((0, 4)));
        assert_eq!(given("mossy_stone"), Some((1, 1)), "what's left over");
        // Four crafts of a second, at the network's ticks.
        assert_eq!(ledger.ticks, 4 * ways[0].ticks);

        // Fewer are the start of the same plan, by the first way alone if it's
        // enough.
        for crafts in 0..=4 {
            let fewer = Batch::plan(&content, &have, &ways, Known::All, crafts);
            assert_eq!(batch.first(crafts), fewer);
            assert_eq!(fewer.parts.len() as u32, crafts.div_ceil(2).min(2));
        }
    }

    /// Two ways that take the same have only what there is of it between them.
    #[test]
    fn ways_share_what_there_is() {
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{takes}], outputs: [{{ item: "fixture:glass" }}], time: 1 }}"#
            )
        };
        let content = test_content(&[
            (
                "recipes/a.json5",
                &recipe(r#"{ item: "fixture:lamp", count: 2 }, { item: "fixture:stone" }"#),
            ),
            (
                "recipes/b.json5",
                &recipe(r#"{ item: "fixture:lamp", count: 3 }"#),
            ),
        ]);
        let item = |id: &str| content.default_item(&format!("fixture:{id}")).unwrap();
        let have = Have::from([(item("lamp"), 9), (item("stone"), 2)]);
        let ways = ["test:a", "test:b"].map(|id| content.recipe(id).unwrap());
        let batch = Batch::plan(&content, &have, &ways, Known::All, 10);
        let units: Vec<u32> = batch.parts.iter().map(|(_, plan)| plan.units).collect();
        assert_eq!(units, [2, 1], "five lamps are left, which is once");
        let ledger = Ledger::of(&content, &batch);
        assert!(ledger.takes.contains(&(item("lamp"), 7)));

        // Just as many as were asked for, though the second way could go on.
        let have = Have::from([(item("lamp"), 13), (item("stone"), 2)]);
        let all = Batch::plan(&content, &have, &ways, Known::All, 10);
        assert_eq!(all.crafts(), 5);
        let some = Batch::plan(&content, &have, &ways, Known::All, 3);
        let units: Vec<u32> = some.parts.iter().map(|(_, plan)| plan.units).collect();
        assert_eq!(units, [2, 1]);
        for crafts in 0..=6 {
            let some = Batch::plan(&content, &have, &ways, Known::All, crafts);
            assert_eq!(some.crafts(), crafts.min(5));
            assert_eq!(all.first(crafts), some);
        }
    }

    /// What's used up isn't also said to be kept, where a recipe does both.
    #[test]
    fn whats_used_up_isnt_kept_too() {
        let content = test_content(&[(
            "recipes/spark.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:lamp" }, { item: "fixture:lamp", keep: true }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let lamp = content.default_item("fixture:lamp").unwrap();
        let spark = content.recipe("test:spark").unwrap();
        let batch = Batch::plan(&content, &Have::from([(lamp, 2)]), &[spark], Known::All, 1);
        let ledger = Ledger::of(&content, &batch);
        assert_eq!((ledger.takes, ledger.keeps), (vec![(lamp, 1)], vec![]));
    }

    /// What's used up is in the order it is: the first way's first.
    #[test]
    fn whats_used_first_is_first() {
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:{takes}" }}],
                      outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
            )
        };
        let content = test_content(&[
            ("recipes/a.json5", &recipe("glass")),
            ("recipes/b.json5", &recipe("lamp")),
        ]);
        let item = |id: &str| content.default_item(&format!("fixture:{id}")).unwrap();
        let (glass, lamp) = (item("glass"), item("lamp"));
        for (ways, first) in [(["test:a", "test:b"], glass), (["test:b", "test:a"], lamp)] {
            let ways = ways.map(|id| content.recipe(id).unwrap());
            let have = Have::from([(glass, 1), (lamp, 1)]);
            let batch = Batch::plan(&content, &have, &ways, Known::All, 2);
            let takes = Ledger::of(&content, &batch).takes;
            assert_eq!((takes.len(), takes[0]), (2, (first, 1)));
        }
    }
}
