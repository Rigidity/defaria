//! Moving items between an inventory (the player's) and a machine's
//! [`Slots`]. Plain functions, so the rules are tested without a screen:
//! nothing is made or lost, the machine's slots hold no more than they
//! hold, and the inventory's weight limit holds.

use super::{Orders, Slots};
use crate::{
    content::{Content, Machine},
    inventory::{Inventory, ItemStack},
};

/// Players may put items in any group except an output-only group.
pub fn can_put(machine: &Machine, group: usize) -> bool {
    group < machine.slots.len()
        && !machine.recipes.as_ref().is_some_and(|recipes| {
            recipes.output_slots.contains(&group) && !recipes.input_slots.contains(&group)
        })
}

impl Slots {
    /// Move the actual stack between groups, with no intermediate inventory
    /// or fallback destination. Scripts can write outputs, players must
    /// additionally check [`can_put`].
    pub fn move_between(
        &mut self,
        content: &Content,
        machine: Option<&Machine>,
        orders: Option<&Orders>,
        from: usize,
        index: usize,
        to: usize,
        count: u32,
    ) -> u32 {
        let Some(Some(there)) = self.0.get(from).and_then(|g| g.slots.get(index)) else {
            return 0;
        };
        let Some(target) = self.0.get(to) else {
            return 0;
        };
        if from == to || machine.is_some_and(|m| !content.group_takes(m, to, there.item, orders)) {
            return 0;
        }
        let count = count.min(there.count).min(target.room_for(content, there));
        let Some(taken) = self.0[from].take(index, count) else {
            return 0;
        };
        if let Some(back) = self.0[to].insert(content, taken) {
            let moved = count - back.count;
            self.0[from].put_back(index, back);
            return moved;
        }
        count
    }
}

/// The slot groups a player's items go into: a recipe machine's input
/// groups, then the one it burns fuel from, or every group of any other
/// machine. Indices into [`Slots`].
pub fn input_groups(machine: &Machine) -> Vec<usize> {
    match &machine.recipes {
        Some(recipes) => {
            let mut groups = recipes.input_slots.clone();
            if let Some(burns) = &machine.burns
                && !groups.contains(&burns.slots)
            {
                groups.push(burns.slots);
            }
            groups
        }
        None => (0..machine.slots.len()).collect(),
    }
}

/// The slot groups a player's items go into, in order, when they're put
/// on group `first`: that one, then the rest of the [`input_groups`]. Any
/// group but a recipe machine's outputs can be filled this way, so a
/// group the recipes don't name (one a script reads) can be filled by
/// hand.
pub fn input_groups_from(machine: &Machine, first: Option<usize>) -> Vec<usize> {
    let mut groups = input_groups(machine);
    if let Some(first) = first.filter(|&group| can_put(machine, group)) {
        groups.retain(|&group| group != first);
        groups.insert(0, first);
    }
    groups
}

/// Moves up to `count` of what `kind` names ([`ItemStack::is`]) from `inventory`
/// into `machine`'s [`input_groups`] in `slots`, in order, onto slots of
/// the same kind first within each. No more than the inventory has nor
/// than the groups have room for, and only into groups that take it
/// ([`Content::slot_group_takes`]: a recipe machine's take only what one
/// of its recipes takes). Returns how many moved.
pub fn into_machine(
    content: &Content,
    inventory: &mut Inventory,
    slots: &mut Slots,
    machine: &Machine,
    kind: &ItemStack,
    count: u32,
) -> u32 {
    into_machine_from(content, inventory, slots, machine, None, kind, count, None)
}

/// [`into_machine`] a machine told `orders`, into group `first` first
/// ([`input_groups_from`]).
pub fn into_machine_from(
    content: &Content,
    inventory: &mut Inventory,
    slots: &mut Slots,
    machine: &Machine,
    orders: Option<&Orders>,
    kind: &ItemStack,
    count: u32,
    first: Option<usize>,
) -> u32 {
    let Some(kind) = (inventory.entries().iter()).find(|stack| stack.is(kind)) else {
        return 0;
    };
    let kind = &kind.clone();
    let mut left = count.min(inventory.count_kind(kind));
    let mut moved = 0;
    // Fuel a recipe takes (a log in a furnace) goes into the fuel group
    // only when it's put there: otherwise what doesn't fit the inputs
    // would be burnt.
    let smelted = machine.recipes.as_ref().is_some_and(|recipes| {
        (recipes.input_slots.iter())
            .any(|&group| content.group_takes(machine, group, kind.item, orders))
    });
    for index in input_groups_from(machine, first) {
        if !content.group_takes(machine, index, kind.item, orders) {
            continue;
        }
        let fuel = (machine.burns.as_ref()).is_some_and(|burns| burns.slots == index);
        if fuel && smelted && first != Some(index) {
            continue;
        }
        let Some(group) = slots.0.get_mut(index) else {
            continue;
        };
        let room = left.min(group.room_for(content, kind));
        if room == 0 {
            continue;
        }
        let stack = ItemStack {
            count: room,
            ..kind.clone()
        };
        let went = room - group.insert(content, stack).map_or(0, |back| back.count);
        moved += went;
        left -= went;
    }
    // Out of the inventory only what went in.
    inventory.remove_kind(kind, moved);
    moved
}

/// Moves up to `count` out of slot `index` of `group` in `slots` into
/// `inventory`: no more than the slot holds, nor than the inventory's
/// weight limit lets in. Returns how many moved.
pub fn out_of_machine(
    content: &Content,
    inventory: &mut Inventory,
    slots: &mut Slots,
    group: usize,
    index: usize,
    count: u32,
) -> u32 {
    let Some(group) = slots.0.get_mut(group) else {
        return 0;
    };
    let Some(Some(there)) = group.slots.get(index) else {
        return 0;
    };
    let room = inventory.room_for(content, there);
    let Some(taken) = group.take(index, count.min(room)) else {
        return 0;
    };
    let wanted = taken.count;
    // What the inventory still refuses (a count at its largest) goes back.
    let refused = inventory.add(content, taken);
    let back = refused.as_ref().map_or(0, |stack| stack.count);
    if let Some(stack) = refused {
        group.put_back(index, stack);
    }
    wanted - back
}

/// Moves all that's in `group` of `slots` into `inventory`, slot by slot, as
/// much of each as its weight limit lets in. Returns how many moved.
pub fn all_out_of_machine(
    content: &Content,
    inventory: &mut Inventory,
    slots: &mut Slots,
    group: usize,
) -> u32 {
    // What's taken out may leave the group with fewer slots.
    let count = slots.0.get(group).map_or(0, |group| group.slots.len());
    // Weighed again only once something's moved: it can hold as many kinds
    // as the group does, and be asked for over and over with no room.
    let mut spare = inventory.spare_weight(content);
    let mut moved = 0u32;
    for index in 0..count {
        let Some(Some(there)) = slots.0[group].slots.get(index) else {
            continue;
        };
        if Inventory::room_in(spare, there.weight_each(content)) == 0 {
            continue;
        }
        let more = out_of_machine(content, inventory, slots, group, index, u32::MAX);
        if more > 0 {
            spare = inventory.spare_weight(content);
        }
        moved = moved.saturating_add(more);
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        block_entity::BlockEntityPart,
        content::{block, fixture},
        inventory::model::item_weight,
        testing::test_content,
    };

    fn item(id: &str) -> ItemStack {
        ItemStack::one(fixture().default_item(id).unwrap())
    }

    fn ore() -> ItemStack {
        let stone = fixture().item("fixture:stone").unwrap();
        ItemStack::one(stone.state(&[("ore", "fixture:iron")]).unwrap())
    }

    /// An electric furnace's slots: `input` and `output`, one slot each.
    fn furnace() -> (&'static Machine, Slots) {
        let state = block("electric_furnace");
        let machine = fixture().machine(state).unwrap();
        let slots = Slots::new(state, fixture()).unwrap();
        (machine, slots)
    }

    fn with(stack: &ItemStack, count: u32) -> Inventory {
        let mut inventory = Inventory::new();
        inventory.add(
            fixture(),
            ItemStack {
                count,
                ..stack.clone()
            },
        );
        inventory
    }

    /// Everything of `kind` in the inventory and the slots.
    fn total(inventory: &Inventory, slots: &Slots, kind: &ItemStack) -> u64 {
        let in_slots: u64 = slots
            .0
            .iter()
            .flat_map(|group| group.slots.iter().flatten())
            .filter(|stack| stack.same_kind(kind))
            .map(|stack| stack.count as u64)
            .sum();
        inventory.count_kind(kind) as u64 + in_slots
    }

    /// What's put in by hand or dragged within a machine goes by what it's
    /// told to make, as what tubes bring does.
    #[test]
    fn a_machine_takes_only_what_its_told_to_make_needs() {
        let state = block("assembler");
        let machine = fixture().machine(state).unwrap();
        let mut slots = Slots::new(state, fixture()).unwrap();
        let planks = |wood| {
            let planks = fixture().item("fixture:planks").unwrap();
            ItemStack::one(planks.state(&[("wood", wood)]).unwrap())
        };
        let orders = Orders {
            make: vec!["fixture:sticks[wood=fixture:oak]".into()],
            ..Orders::default()
        };
        let input = machine.slot_group("input").unwrap();
        let output = machine.slot_group("output").unwrap();
        for (wood, goes) in [("fixture:birch", 0), ("fixture:oak", 2)] {
            let planks = planks(wood);
            let mut pack = with(&planks, 2);
            let told = Some(&orders);
            let put = into_machine_from(
                fixture(),
                &mut pack,
                &mut slots,
                machine,
                told,
                &planks,
                2,
                None,
            );
            assert_eq!((put, pack.count_kind(&planks)), (goes, 2 - goes), "{wood}");
            slots.0[output].slots[0] = Some(planks);
            let moved = slots.move_between(fixture(), Some(machine), told, output, 0, input, 1);
            assert_eq!(moved, goes.min(1), "{wood}");
            slots.0[output].slots[0] = None;
        }
    }

    /// What storage is told to keep is for tubes: a player puts in what
    /// they like.
    #[test]
    fn a_player_puts_anything_in_storage() {
        let state = block("store");
        let machine = fixture().machine(state).unwrap();
        let mut slots = Slots::new(state, fixture()).unwrap();
        let [glass, stone] = ["fixture:glass", "fixture:stone"]
            .map(|id| ItemStack::one(fixture().default_item(id).unwrap()));
        let mut orders = Orders::new(state, fixture()).unwrap();
        let keep = crate::machine::Keep {
            only: Some(vec![glass.item]),
            most: Some(1),
            ..Default::default()
        };
        orders.keep.insert("items".into(), keep);
        let mut pack = with(&stone, 3);
        let told = Some(&orders);
        let put = into_machine_from(
            fixture(),
            &mut pack,
            &mut slots,
            machine,
            told,
            &stone,
            3,
            None,
        );
        assert_eq!(put, 3);
    }

    #[test]
    fn a_furnace_takes_items_into_its_input_only() {
        let (machine, mut slots) = furnace();
        let groups = input_groups(machine);
        assert_eq!(groups, [machine.slot_group("input").unwrap()]);
        let generator = fixture().machine(block("combustion_generator")).unwrap();
        assert_eq!(
            input_groups(generator),
            [generator.slot_group("fuel").unwrap()]
        );

        let ore = ore();
        let mut inventory = with(&ore, 100);
        let limit = slots.0[groups[0]].slot_size(fixture(), &ore);
        assert_eq!(
            into_machine(fixture(), &mut inventory, &mut slots, machine, &ore, 1),
            1
        );
        // No more than the slot holds; the rest stays with the player.
        assert_eq!(
            into_machine(fixture(), &mut inventory, &mut slots, machine, &ore, 500),
            limit - 1
        );
        assert_eq!(inventory.count_kind(&ore), 100 - limit);
        assert_eq!(total(&inventory, &slots, &ore), 100);
        let output = machine.slot_group("output").unwrap();
        assert!(slots.0[output].slots[0].is_none());

        // A full slot, or another kind in it, takes nothing.
        let sand = ItemStack::one(
            fixture()
                .item("fixture:soil")
                .unwrap()
                .state(&[("soil", "fixture:sand")])
                .unwrap(),
        );
        let mut sand_inventory = with(&sand, 5);
        assert_eq!(
            into_machine(
                fixture(),
                &mut sand_inventory,
                &mut slots,
                machine,
                &sand,
                5
            ),
            0
        );
        assert_eq!(sand_inventory.count_kind(&sand), 5);
        // Not more than the player has.
        let (_, mut empty) = furnace();
        assert_eq!(
            into_machine(
                fixture(),
                &mut sand_inventory,
                &mut empty,
                machine,
                &sand,
                9
            ),
            5
        );
        assert!(sand_inventory.is_empty());

        // Nor does it take what no smelting recipe takes; another machine
        // takes anything.
        let glass = item("fixture:glass");
        let mut glass_inventory = with(&glass, 5);
        let (_, mut empty) = furnace();
        assert_eq!(
            into_machine(
                fixture(),
                &mut glass_inventory,
                &mut empty,
                machine,
                &glass,
                5
            ),
            0
        );
        assert_eq!(glass_inventory.count_kind(&glass), 5);
        let state = block("crate");
        let crate_machine = fixture().machine(state).unwrap();
        let mut crate_slots = Slots::new(state, fixture()).unwrap();
        assert_eq!(
            into_machine(
                fixture(),
                &mut glass_inventory,
                &mut crate_slots,
                crate_machine,
                &glass,
                5
            ),
            5
        );
    }

    #[test]
    fn taking_out_moves_what_the_slot_holds() {
        let (machine, mut slots) = furnace();
        let output = machine.slot_group("output").unwrap();
        let ore = ore();
        slots.0[output].insert(
            fixture(),
            ItemStack {
                count: 10,
                ..ore.clone()
            },
        );
        let mut inventory = Inventory::new();
        assert_eq!(
            out_of_machine(fixture(), &mut inventory, &mut slots, output, 0, 3),
            3
        );
        assert_eq!(
            out_of_machine(fixture(), &mut inventory, &mut slots, output, 0, 99),
            7
        );
        assert_eq!(inventory.count_kind(&ore), 10);
        assert!(slots.0[output].slots[0].is_none());
        // An empty slot, or one that isn't there, gives nothing.
        assert_eq!(
            out_of_machine(fixture(), &mut inventory, &mut slots, output, 0, 1),
            0
        );
        assert_eq!(
            out_of_machine(fixture(), &mut inventory, &mut slots, output, 5, 1),
            0
        );
        assert_eq!(
            out_of_machine(fixture(), &mut inventory, &mut slots, 9, 0, 1),
            0
        );
    }

    /// Put on a group of their choice, items go there first, then into
    /// the input groups as usual: so a recipe machine's group that no
    /// recipe names (a script's) can be filled by hand. Its outputs
    /// can't be chosen.
    #[test]
    fn items_put_on_a_group_go_there_first() {
        let content = test_content(&[
            (
                "blocks/bench.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:machine_side" }, machine: { slots: { work: 1, catalyst: 1, done: 1 }, recipes: { tags: "polish", inputs: ["work"], outputs: ["done"] } } }"#,
            ),
            (
                "recipes/polish.json5",
                r#"{ tags: "polish", inputs: [{ item: "fixture:planks" }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
            ),
        ]);
        let state = content.default_state("test:bench").unwrap();
        let machine = content.machine(state).unwrap();
        let group = |name| machine.slot_group(name).unwrap();
        let (work, catalyst, done) = (group("work"), group("catalyst"), group("done"));
        assert_eq!(input_groups_from(machine, None), [work]);
        assert_eq!(input_groups_from(machine, Some(catalyst)), [catalyst, work]);
        assert_eq!(input_groups_from(machine, Some(done)), [work]);
        assert_eq!(input_groups_from(machine, Some(99)), [work]);

        let one = |id| ItemStack::one(content.default_item(id).unwrap());
        let (glass, planks) = (one("fixture:glass"), one("fixture:planks"));
        let mut slots = Slots::new(state, &content).unwrap();
        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(glass.item, 5));
        inventory.add(&content, ItemStack::new(planks.item, 100));
        let mut put = |kind: &ItemStack, count, first| {
            into_machine_from(
                &content,
                &mut inventory,
                &mut slots,
                machine,
                None,
                kind,
                count,
                first,
            )
        };
        // Glass no recipe takes: only where it's put.
        assert_eq!(put(&glass, 5, None), 0);
        assert_eq!(put(&glass, 5, Some(done)), 0);
        assert_eq!(put(&glass, 3, Some(catalyst)), 3);
        // Planks put on the outputs go to the work slot; on the catalyst's
        // (taken by glass), past it to the work slot too.
        assert_eq!(put(&planks, 10, Some(done)), 10);
        assert_eq!(put(&planks, 10, Some(catalyst)), 10);
        let held = |group: usize| slots.0[group].slots[0].clone().map(|stack| stack.count);
        assert_eq!(
            (held(work), held(catalyst), held(done)),
            (Some(20), Some(3), None)
        );
    }

    #[test]
    fn a_dual_use_item_moves_both_ways_only_as_far_as_it_fits() {
        let content = test_content(&[(
            "recipes/wood.json5",
            r#"{ tags: "smelting", inputs: [{ item: "fixture:log" }], outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let state = content.default_state("fixture:forge").unwrap();
        let machine = content.machine(state).unwrap();
        let mut slots = Slots::new(state, &content).unwrap();
        let [input, fuel, output] =
            ["input", "fuel", "output"].map(|name| machine.slot_group(name).unwrap());
        let log = content.default_item("fixture:log").unwrap();
        slots.0[input].slots[0] = Some(ItemStack::new(log, 4));
        let cap = slots.0[fuel].slot_size(&content, &ItemStack::one(log));
        slots.0[fuel].slots[0] = Some(ItemStack::new(log, cap - 1));
        let mut move_items = |from, index, to, n| {
            slots.move_between(&content, Some(machine), None, from, index, to, n)
        };
        assert_eq!(move_items(input, 0, fuel, 4), 1);
        assert_eq!(move_items(input, 0, fuel, 4), 0);
        assert_eq!(move_items(fuel, 0, input, 2), 2);
        assert_eq!(move_items(input, 0, input, 2), 0);
        assert_eq!(move_items(input, 9, fuel, 2), 0);
        assert_eq!(move_items(input, 0, 99, 2), 0);
        assert_eq!(slots.0[input].total(), 5);
        assert_eq!(slots.0[fuel].total(), u64::from(cap - 2));
        assert!(!can_put(machine, output));
    }

    /// Between a group with a number of slots and one limited by weight, each
    /// way, only as much goes as fits, and nothing's lost.
    #[test]
    fn items_move_between_slots_and_a_group_by_weight() {
        let content = fixture();
        let by_weight = Slots::new(block("bin"), content).unwrap().0.remove(0);
        let mut by_slots = Slots::new(block("crate"), content).unwrap().0.remove(0);
        by_slots.slots.truncate(1);
        let mut slots = Slots(vec![by_slots, by_weight]);
        let stone = item("fixture:stone");
        let slot = slots.0[0].slot_size(content, &stone);
        let most = slots.0[1].room_for(content, &stone);
        assert!(slot < most, "{slot} {most}");
        let of = |count| ItemStack::new(stone.item, count);

        // All but three of the weight taken: three go, and the rest stay.
        assert_eq!(slots.0[1].insert(content, of(most - 3)), None);
        assert_eq!(slots.0[0].insert(content, of(slot)), None);
        assert_eq!(
            slots.move_between(content, None, None, 0, 0, 1, u32::MAX),
            3
        );
        assert_eq!(slots.0[0].slots[0], Some(of(slot - 3)));
        assert_eq!(
            slots.move_between(content, None, None, 0, 0, 1, u32::MAX),
            0
        );
        // Back, the one slot takes those three, and no more.
        assert_eq!(
            slots.move_between(content, None, None, 1, 0, 0, u32::MAX),
            3
        );
        assert_eq!(
            slots.move_between(content, None, None, 1, 0, 0, u32::MAX),
            0
        );
        assert_eq!(slots.0[1].slots, vec![Some(of(most - 3))]);
        assert_eq!(slots.0[0].total(), u64::from(slot));
    }

    /// A player near their weight limit takes only what they can carry,
    /// and the rest stays in the machine.
    #[test]
    fn the_players_weight_limit_holds() {
        let (machine, mut slots) = furnace();
        let output = machine.slot_group("output").unwrap();
        let stone = item("fixture:stone");
        let each = item_weight(fixture(), stone.item);
        slots.0[output].insert(
            fixture(),
            ItemStack {
                count: 20,
                ..stone.clone()
            },
        );
        let mut inventory = Inventory::new().with_max_weight(each * 5.0);
        inventory.add(
            fixture(),
            ItemStack {
                count: 2,
                ..stone.clone()
            },
        );
        assert_eq!(
            out_of_machine(fixture(), &mut inventory, &mut slots, output, 0, 20),
            3
        );
        assert_eq!(inventory.count_kind(&stone), 5);
        assert_eq!(slots.0[output].slots[0].as_ref().unwrap().count, 17);
        assert_eq!(total(&inventory, &slots, &stone), 22);
        assert_eq!(
            out_of_machine(fixture(), &mut inventory, &mut slots, output, 0, 1),
            0
        );
        assert_eq!(slots.0[output].slots[0].as_ref().unwrap().count, 17);
    }

    /// A count the inventory can't take any higher stays in the slot.
    #[test]
    fn nothing_is_lost_at_the_largest_count() {
        let (machine, mut slots) = furnace();
        let output = machine.slot_group("output").unwrap();
        let stone = item("fixture:stone");
        slots.0[output].insert(
            fixture(),
            ItemStack {
                count: 10,
                ..stone.clone()
            },
        );
        let mut inventory = with(&stone, u32::MAX - 4);
        assert_eq!(
            out_of_machine(fixture(), &mut inventory, &mut slots, output, 0, 10),
            4
        );
        assert_eq!(inventory.count_kind(&stone), u32::MAX);
        assert_eq!(slots.0[output].slots[0].as_ref().unwrap().count, 6);
    }

    /// Everything comes out of a group at once, up to what the player can
    /// carry; the rest stays.
    #[test]
    fn a_group_empties_into_the_inventory() {
        let content = fixture();
        let mut slots = Slots::new(block("bin"), content).unwrap();
        let kinds = ["stone", "planks", "glass", "moss"].map(|id| item(&format!("fixture:{id}")));
        for kind in &kinds {
            let some = ItemStack::new(kind.item, 60);
            assert_eq!(slots.0[0].insert(content, some), None);
        }
        let full = slots.clone();
        let mut inventory = Inventory::new();
        let moved = all_out_of_machine(content, &mut inventory, &mut slots, 0);
        assert_eq!((moved, slots.0[0].slots.len()), (240, 0));
        assert!(kinds.iter().all(|kind| inventory.count_kind(kind) == 60));
        assert_eq!(
            all_out_of_machine(content, &mut inventory, &mut slots, 0),
            0
        );
        assert_eq!(
            all_out_of_machine(content, &mut inventory, &mut slots, 1),
            0
        );

        let mut slots = full;
        let mut inventory = Inventory::new().with_max_weight(100.0);
        let moved = all_out_of_machine(content, &mut inventory, &mut slots, 0);
        assert!(moved > 0 && moved < 240, "{moved}");
        assert!(inventory.weight(content) <= 100.0);
        for kind in &kinds {
            assert_eq!(total(&inventory, &slots, kind), 60);
        }
        assert!(slots.0[0].slots.last().unwrap().is_some());
    }
}
