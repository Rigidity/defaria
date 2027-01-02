use super::*;
use defaria_core::content::fixture;

const PICKAXE: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]";

fn item(content: &Content, id: &str, values: &[(&str, &str)]) -> ItemState {
    content.item(id).unwrap().state(values).unwrap()
}

struct Items {
    log: ItemState,
    stone: ItemState,
    planks: ItemState,
    sticks: ItemState,
    pickaxe: ItemState,
}

fn items(content: &Content) -> Items {
    let oak = [("wood", "fixture:oak")];
    Items {
        log: item(content, "fixture:log", &oak),
        stone: content.default_item("fixture:stone").unwrap(),
        planks: item(content, "fixture:planks", &oak),
        sticks: item(content, "fixture:stick", &oak),
        pickaxe: item(
            content,
            "fixture:pickaxe",
            &[("head", "fixture:stone"), ("handle", "fixture:oak")],
        ),
    }
}

/// An inventory of 5 oak logs and 10 stone.
fn inventory(content: &Content) -> Inventory {
    let items = items(content);
    let mut inventory = Inventory::new();
    inventory.add(content, ItemStack::new(items.log, 5));
    inventory.add(content, ItemStack::new(items.stone, 10));
    inventory
}

/// The inventory allows a millionth of its limit for rounding.
fn assert_waiting(view: &CraftView, expected: f32) {
    let shortfall = view.weight_to_free.expect("waiting for room");
    assert!(
        (shortfall - expected).abs() < 1e-4,
        "{shortfall} vs {expected}"
    );
}

/// Ticks the queue until it's empty, at most `limit` times; returns how
/// many it took.
fn run(queue: &mut CraftingQueue, content: &Content, inventory: &mut Inventory, limit: u32) -> u32 {
    let mut rng = 0;
    for n in 1..=limit {
        queue.tick(content, inventory, &mut Vec::new(), &mut rng);
        if queue.jobs.is_empty() {
            return n;
        }
    }
    panic!(
        "still crafting after {limit} ticks: {:?}",
        queue.views(content)
    );
}

/// A request takes everything it needs at once, makes the intermediate
/// items, then the one asked for, each taking its recipe's time, and
/// gives the player what's left over at the end.
#[test]
fn a_request_makes_its_ingredients_then_the_item() {
    let content = fixture();
    let items = items(content);
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    assert_eq!(queue.request(content, &mut inventory, PICKAXE, 1), 1);
    // A log and 3 stone are gone already.
    assert_eq!(inventory.count(items.log), 4);
    assert_eq!(inventory.count(items.stone), 7);
    let view = &queue.views(content)[0];
    assert_eq!((view.item, view.count), (items.pickaxe, 1));
    // First the planks, half a second.
    assert_eq!((view.making, view.total), (items.planks, 10));
    // Planks (10 ticks), sticks (10), the pickaxe (20).
    let mut made = Vec::new();
    let mut ticks = 0;
    while !queue.jobs.is_empty() && ticks < 100 {
        queue.tick(content, &mut inventory, &mut made, &mut 0);
        ticks += 1;
    }
    assert_eq!(ticks, 40);
    // Only what was asked for counts as made, not what it took.
    assert_eq!(made, [(items.pickaxe, 1)]);
    assert_eq!(inventory.count(items.pickaxe), 1);
    // 4 planks made, 2 used; 4 sticks made, 2 used.
    assert_eq!(inventory.count(items.planks), 2);
    assert_eq!(inventory.count(items.sticks), 2);
}

/// Nothing is queued for a request the player has nothing for, or for a
/// recipe that isn't a hand recipe.
#[test]
fn impossible_requests_are_dropped() {
    let content = fixture();
    let mut inventory = Inventory::new();
    let mut queue = CraftingQueue::default();
    assert_eq!(queue.request(content, &mut inventory, PICKAXE, 1), 0);
    let mut inventory = self::inventory(content);
    let before = inventory.clone();
    let smelting = "fixture:smelt_sand";
    assert_eq!(queue.request(content, &mut inventory, smelting, 1), 0);
    assert_eq!(queue.request(content, &mut inventory, "nope", 1), 0);
    assert!(queue.jobs.is_empty());
    assert_eq!(inventory, before);
}

/// Cancelling gives back what was taken: the last pickaxe asked for alone,
/// or the whole job, what it made along the way included.
#[test]
fn cancelling_gives_back_what_was_taken() {
    let content = fixture();
    let items = items(content);
    let mut inventory = inventory(content);
    let before = inventory.clone();
    let mut queue = CraftingQueue::default();
    assert_eq!(queue.request(content, &mut inventory, PICKAXE, 3), 3);
    assert_eq!(inventory.count(items.stone), 1);
    let id = queue.jobs[0].id;
    // The planks and the first sticks are made.
    for _ in 0..20 {
        queue.tick(content, &mut inventory, &mut Vec::new(), &mut 0);
    }
    assert!(queue.cancel(content, &mut inventory, id, false));
    assert_eq!(queue.views(content)[0].count, 2);
    assert_eq!(inventory.count(items.stone), 4);
    assert!(queue.cancel(content, &mut inventory, id, true));
    assert!(queue.jobs.is_empty());
    // The planks and sticks made so far come back as they are.
    assert_eq!(inventory.count(items.stone), 10);
    assert_eq!(inventory.count(items.log), 4);
    assert_eq!(inventory.count(items.planks), 2);
    assert_eq!(inventory.count(items.sticks), 4);
    assert_ne!(inventory, before);
    assert!(!queue.cancel(content, &mut inventory, id, true));
}

/// Jobs run one after another, in the order they were asked for, and a
/// later job can use what an earlier one left the player.
#[test]
fn jobs_run_in_order() {
    let content = fixture();
    let items = items(content);
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    let planks = "fixture:planks[wood=fixture:oak]";
    assert_eq!(queue.request(content, &mut inventory, planks, 2), 2);
    assert_eq!(queue.request(content, &mut inventory, PICKAXE, 1), 1);
    assert_eq!(queue.jobs.len(), 2);
    let view = &queue.views(content)[0];
    assert_eq!(
        (view.item, view.count, view.max_count),
        (items.planks, 8, 8)
    );
    run(&mut queue, content, &mut inventory, 200);
    assert_eq!(inventory.count(items.pickaxe), 1);
    assert_eq!(inventory.count(items.log), 2);
}

/// No roll before delivery, even with room for everything but the bonus.
/// Both the range and the bonus are for the same item.
#[test]
fn random_crafts_roll_once_per_finished_unit() {
    let content = defaria_core::testing::test_content(&[(
        "recipes/split.json5",
        r#"{ tags: "hand", time: 0.1,
             inputs: [{ item: "fixture:stone" }],
             outputs: [{ item: "fixture:glass", count: [2, 3] },
                       { item: "fixture:glass", chance: 0.5 }] }"#,
    )]);
    let stone = items(&content).stone;
    let glass = content.default_item("fixture:glass").unwrap();
    let mut inventory = Inventory::new();
    inventory.add(&content, ItemStack::new(stone, 5));
    let mut queue = CraftingQueue::default();
    assert_eq!(queue.request(&content, &mut inventory, "test:split", 5), 5);
    let view = &queue.views(&content)[0];
    assert_eq!((view.count, view.max_count), (10, 20));
    let id = view.id;
    let mut rng = 3;
    let mut made = Vec::new();
    inventory.max_weight = Some(ItemStack::new(glass, 3).weight(&content));
    for _ in 0..10 {
        assert!(!queue.tick(&content, &mut inventory, &mut made, &mut rng));
    }
    assert_waiting(
        &queue.views(&content)[0],
        ItemStack::one(glass).weight(&content),
    );
    assert_eq!(rng, 3);
    assert!(made.is_empty());
    assert_eq!(queue.refund(), [(stone, 5)]);
    assert!(queue.cancel(&content, &mut inventory, id, false));
    assert_eq!(inventory.count(stone), 1);
    assert!(!queue.tick(&content, &mut inventory, &mut made, &mut rng));
    assert_waiting(
        &queue.views(&content)[0],
        ItemStack::one(glass).weight(&content) + inventory.weight(&content),
    );
    assert_eq!(rng, 3);
    inventory.max_weight =
        Some(inventory.weight(&content) + ItemStack::new(glass, 4).weight(&content));
    let mut expected_rng = rng;
    let expected = content
        .recipe("test:split")
        .unwrap()
        .roll_outputs(&mut expected_rng);
    assert!(queue.tick(&content, &mut inventory, &mut made, &mut rng));
    assert_eq!(rng, expected_rng);
    assert_eq!(made, expected);
    let view = &queue.views(&content)[0];
    assert_eq!((view.count, view.max_count), (6, 12));
    assert_eq!(view.weight_to_free, None);
    assert_eq!(queue.refund(), [(stone, 3)]);
    assert!(queue.cancel(&content, &mut inventory, id, true));
    assert_eq!(inventory.count(stone), 4);
    assert_eq!(inventory.count(glass), expected[0].1);
}

/// A chance output listed first never changes the step's identity, even
/// when another item is guaranteed.
#[test]
fn a_chance_output_does_not_choose_the_item_being_made() {
    let content = defaria_core::testing::test_content(&[(
        "recipes/split.json5",
        r#"{ tags: "hand", time: 1,
             inputs: [{ item: "fixture:stone" }],
             outputs: [{ item: "fixture:knife", chance: 0.5 }, { item: "fixture:glass" }] }"#,
    )]);
    let knife = content.default_item("fixture:knife").unwrap();
    let mut inventory = inventory(&content);
    let mut queue = CraftingQueue::default();
    assert_eq!(queue.request(&content, &mut inventory, "test:split", 2), 2);
    let view = &queue.views(&content)[0];
    assert_eq!((view.item, view.making), (knife, knife));
    assert_eq!((view.count, view.max_count), (0, 2));
}

/// Even when nothing is guaranteed, freeing some room updates the
/// shortfall without rolling anything the player could cancel.
#[test]
fn an_optional_output_waits_for_its_maximum() {
    let content = defaria_core::testing::test_content(&[(
        "recipes/split.json5",
        r#"{ tags: "hand", time: 0.1, inputs: [{ item: "fixture:stone" }],
             outputs: [{ item: "fixture:glass", count: 2, chance: 0.5 }] }"#,
    )]);
    let stone = items(&content).stone;
    let mut inventory = Inventory::new();
    inventory.add(&content, ItemStack::new(stone, 3));
    let mut queue = CraftingQueue::default();
    assert_eq!(queue.request(&content, &mut inventory, "test:split", 1), 1);
    inventory.max_weight = Some(4.0);
    let mut rng = 7;
    for _ in 0..2 {
        assert!(!queue.tick(&content, &mut inventory, &mut Vec::new(), &mut rng));
    }
    let view = &queue.views(&content)[0];
    assert_eq!((view.count, view.max_count), (0, 2));
    assert_waiting(view, 4.0);
    assert!(inventory.remove(stone, 1));
    assert!(!queue.tick(&content, &mut inventory, &mut Vec::new(), &mut rng));
    assert_waiting(&queue.views(&content)[0], 2.0);
    assert_eq!(rng, 7);
    assert!(queue.cancel(&content, &mut inventory, view.id, true));
    assert_eq!(inventory.count(stone), 2);
}

/// Cancelling after an intermediate step returns what it actually made,
/// and the unused inputs of the requested recipe.
#[test]
fn an_intermediate_rolls_only_when_it_finishes() {
    let content = defaria_core::testing::test_content(&[
        (
            "recipes/split.json5",
            r#"{ tags: "hand", time: 0.1,
                 inputs: [{ item: "fixture:stone" }],
                 outputs: [{ item: "fixture:glass", count: [1, 2] }] }"#,
        ),
        (
            "recipes/use_glass.json5",
            r#"{ tags: "hand", time: 1,
                 inputs: [{ item: "fixture:glass" }, { item: "fixture:stone" }],
                 outputs: [{ item: "fixture:knife" }] }"#,
        ),
    ]);
    let glass = content.default_item("fixture:glass").unwrap();
    let stone = items(&content).stone;
    let mut inventory = inventory(&content);
    let mut queue = CraftingQueue::default();
    assert_eq!(
        queue.request(&content, &mut inventory, "test:use_glass", 1),
        1
    );
    let view = &queue.views(&content)[0];
    assert_eq!(view.making, glass);
    let mut rng = 0;
    let mut made = Vec::new();
    assert!(!queue.tick(&content, &mut inventory, &mut made, &mut rng));
    assert_eq!(rng, 0);
    assert!(!queue.tick(&content, &mut inventory, &mut made, &mut rng));
    assert!(made.is_empty());
    assert_ne!(rng, 0);
    assert!(queue.cancel(&content, &mut inventory, view.id, true));
    assert_eq!(inventory.count(stone), 9);
    assert_eq!(inventory.count(glass), 2, "the roll included a bonus");
}

/// The item asked for waits until it fits in the inventory.
#[test]
fn the_item_waits_for_room() {
    let content = fixture();
    let items = items(content);
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    let planks = "fixture:planks[wood=fixture:oak]";
    queue.request(content, &mut inventory, planks, 1);
    // No room for anything more.
    inventory.max_weight = Some(inventory.weight(content));
    for _ in 0..30 {
        assert!(!queue.tick(content, &mut inventory, &mut Vec::new(), &mut 0));
    }
    assert_waiting(
        &queue.views(content)[0],
        ItemStack::new(items.planks, 4).weight(content),
    );
    inventory.max_weight = None;
    let mut made = Vec::new();
    assert!(queue.tick(content, &mut inventory, &mut made, &mut 0));
    assert!(queue.jobs.is_empty());
    assert_eq!(inventory.count(items.planks), 4);
    assert_eq!(made, [(items.planks, 4)], "what it made, as it's given");
}

/// A queue's refund is everything its jobs took and hold.
#[test]
fn a_queue_refunds_everything() {
    let content = fixture();
    let mut inventory = inventory(content);
    let before = inventory.clone();
    let mut queue = CraftingQueue::default();
    queue.request(content, &mut inventory, PICKAXE, 2);
    let mut back = inventory.clone();
    give_back(content, &mut back, &queue.refund());
    let sorted = |inventory: &Inventory| {
        let mut entries = inventory.entries().to_vec();
        entries.sort_by_key(|stack| stack.item);
        entries
    };
    assert_eq!(sorted(&back), sorted(&before));
}

/// A queue holds at most [`MAX_JOBS`] jobs: a request past it takes
/// nothing and queues nothing.
#[test]
fn a_full_queue_takes_no_more() {
    let content = fixture();
    let items = items(content);
    let mut inventory = Inventory::new();
    inventory.add(content, ItemStack::new(items.log, MAX_JOBS as u32 + 5));
    let mut queue = CraftingQueue::default();
    let planks = "fixture:planks[wood=fixture:oak]";
    for _ in 0..MAX_JOBS {
        assert_eq!(queue.request(content, &mut inventory, planks, 1), 1);
    }
    let before = inventory.clone();
    assert_eq!(queue.request(content, &mut inventory, planks, 1), 0);
    assert_eq!(inventory, before);
    assert_eq!(queue.jobs.len(), MAX_JOBS);
}

/// Cancelling the one recipe a job has left, partway through its
/// intermediate steps, cancels the job: what it took and what it made so
/// far come back.
#[test]
fn cancelling_the_last_unit_cancels_the_job() {
    let content = fixture();
    let items = items(content);
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    queue.request(content, &mut inventory, PICKAXE, 1);
    let id = queue.jobs[0].id;
    // The planks are made; the sticks are under way.
    for _ in 0..15 {
        queue.tick(content, &mut inventory, &mut Vec::new(), &mut 0);
    }
    assert!(queue.cancel(content, &mut inventory, id, false));
    assert!(queue.jobs.is_empty());
    assert_eq!(inventory.count(items.stone), 10);
    assert_eq!(inventory.count(items.log), 4);
    assert_eq!(inventory.count(items.planks), 4);
}

/// The last step waits for room for what's left over too: the leftover
/// sticks and planks never take the player past their weight limit.
#[test]
fn leftovers_wait_for_room_too() {
    let content = fixture();
    let items = items(content);
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    queue.request(content, &mut inventory, PICKAXE, 1);
    // Room for the pickaxe alone.
    let pickaxe = ItemStack::new(items.pickaxe, 1).weight(content);
    inventory.max_weight = Some(inventory.weight(content) + pickaxe);
    for _ in 0..100 {
        queue.tick(content, &mut inventory, &mut Vec::new(), &mut 0);
    }
    assert_waiting(
        &queue.views(content)[0],
        ItemStack::new(items.planks, 2).weight(content)
            + ItemStack::new(items.sticks, 2).weight(content),
    );
    assert_eq!(inventory.count(items.pickaxe), 0);
    inventory.max_weight = None;
    queue.tick(content, &mut inventory, &mut Vec::new(), &mut 0);
    assert!(queue.jobs.is_empty());
    assert_eq!(inventory.count(items.pickaxe), 1);
}

/// Room for exactly what the job gives, the pickaxe and the true
/// leftovers (2 planks, 2 sticks), is enough: what the last step uses up
/// of what the job made isn't counted.
#[test]
fn leftovers_are_weighed_after_the_last_step() {
    let content = fixture();
    let items = items(content);
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    queue.request(content, &mut inventory, PICKAXE, 1);
    let weight = |item, count| ItemStack::new(item, count).weight(content);
    let gives = weight(items.pickaxe, 1) + weight(items.planks, 2) + weight(items.sticks, 2);
    inventory.max_weight = Some(inventory.weight(content) + gives);
    for _ in 0..100 {
        queue.tick(content, &mut inventory, &mut Vec::new(), &mut 0);
    }
    assert!(queue.jobs.is_empty(), "{:?}", queue.views(content));
    assert_eq!(inventory.count(items.pickaxe), 1);
}

/// A player's queue run on the server's systems says what it made, as
/// it's given: the item asked for, once.
#[test]
fn running_the_queue_says_what_it_made() {
    #[derive(Resource, Default)]
    struct Heard(Vec<Crafted>);
    let content = fixture();
    let items = items(content);
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(content.clone())
        .init_resource::<DropRng>()
        .init_resource::<Heard>()
        .add_message::<Crafted>()
        .add_systems(
            Update,
            (
                run_crafting,
                |mut read: MessageReader<Crafted>, mut heard: ResMut<Heard>| {
                    heard.0.extend(read.read().copied())
                },
            )
                .chain(),
        );
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    queue.request(content, &mut inventory, PICKAXE, 1);
    let player = app.world_mut().spawn((inventory, queue)).id();
    for _ in 0..45 {
        app.update();
    }
    assert_eq!(
        app.world().resource::<Heard>().0,
        [Crafted {
            player,
            item: items.pickaxe,
            count: 1
        }]
    );
}

/// Switching to creative cancels the queue, giving back what it took.
#[test]
fn creative_cancels_the_queue() {
    let content = fixture();
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(content.clone())
        .add_systems(Update, cancel_in_creative);
    let mut inventory = inventory(content);
    let before = inventory.clone();
    let mut queue = CraftingQueue::default();
    queue.request(content, &mut inventory, PICKAXE, 2);
    let player = app
        .world_mut()
        .spawn((inventory, queue, GameMode::Survival))
        .id();
    app.update();
    assert_eq!(
        app.world().get::<CraftingQueue>(player).unwrap().jobs.len(),
        1
    );
    *app.world_mut().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    app.update();
    assert!(
        app.world()
            .get::<CraftingQueue>(player)
            .unwrap()
            .jobs
            .is_empty()
    );
    let after = app.world().get::<Inventory>(player).unwrap();
    for stack in before.entries() {
        assert_eq!(after.count(stack.item), stack.count);
    }
}

/// A recipe that keeps an input takes it with the job and gives it back
/// once the job's done.
#[test]
fn a_kept_input_comes_back_when_the_job_is_done() {
    let content = defaria_core::testing::test_content(&[(
        "recipes/carve.json5",
        r#"{ tags: "hand",
             inputs: [{ item: "fixture:knife", keep: true }, { item: "fixture:planks", when: { wood: "fixture:oak" } }],
             outputs: [{ item: "fixture:stick", properties: { wood: "fixture:oak" }, count: 2 }],
             time: 1 }"#,
    )]);
    let items = items(&content);
    let knife = content.default_item("fixture:knife").unwrap();
    let mut inventory = Inventory::new();
    inventory.add(&content, ItemStack::new(knife, 1));
    inventory.add(&content, ItemStack::new(items.planks, 3));
    let mut queue = CraftingQueue::default();
    assert_eq!(queue.request(&content, &mut inventory, "test:carve", 3), 3);
    // Taken while it works.
    assert_eq!(inventory.count(knife), 0);
    // The six sticks fit, but the last two come with the knife.
    inventory.max_weight = Some(ItemStack::new(items.sticks, 6).weight(&content));
    for _ in 0..60 {
        queue.tick(&content, &mut inventory, &mut Vec::new(), &mut 0);
    }
    assert_waiting(
        &queue.views(&content)[0],
        ItemStack::one(knife).weight(&content),
    );
    inventory.max_weight = None;
    run(&mut queue, &content, &mut inventory, 1);
    assert_eq!(inventory.count(knife), 1);
    assert_eq!(inventory.count(items.planks), 0);
    assert_eq!(inventory.count(items.sticks), 6);
}

const REPAIR: &str = "fixture:repair_pickaxe[rock=fixture:stone]";

/// A stone pickaxe worn by `wear`.
fn worn(content: &Content, wear: u32) -> ItemStack {
    let mut stack = ItemStack::one(items(content).pickaxe);
    stack.data.wear = wear;
    stack
}

/// The wear of each pickaxe the inventory holds, in order.
fn wears(content: &Content, inventory: &Inventory) -> Vec<u32> {
    let pickaxe = items(content).pickaxe;
    (inventory.entries().iter())
        .filter(|stack| stack.item == pickaxe)
        .map(|stack| stack.data.wear)
        .collect()
}

/// A repair takes its stone when it's queued and, when it's done, takes
/// half the pickaxe's durability off its wear; it's made at most once for
/// each worn pickaxe, and not at all with none worn.
#[test]
fn a_repair_mends_the_most_worn_tool() {
    let content = fixture();
    let items = items(content);
    let most = defaria_core::durability::most(content, items.pickaxe).unwrap();
    let half = (most as f32 * 0.5).round() as u32;
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    // Nothing worn: nothing to do.
    inventory.add(content, ItemStack::one(items.pickaxe));
    assert_eq!(queue.request(content, &mut inventory, REPAIR, 1), 0);
    inventory.add(content, worn(content, most - 1));
    inventory.add(content, worn(content, 5));
    // Asked for five: two worn pickaxes, so two.
    assert_eq!(queue.request(content, &mut inventory, REPAIR, 5), 2);
    assert_eq!(inventory.count(items.stone), 8);
    let view = &queue.views(content)[0];
    assert_eq!(view.item, items.pickaxe);
    // It makes nothing, but it's still two to do.
    assert_eq!((view.count, view.max_count), (2, 2));
    run(&mut queue, content, &mut inventory, 100);
    // Each mends the most worn there is: the first takes the nearly broken
    // one down by half, which leaves it still the most worn, and the
    // second mends it the rest of the way (to new, not below).
    assert!(most - 1 - half <= half, "two halves mend it fully");
    assert_eq!(wears(content, &inventory), [0, 0, 5]);
    assert_eq!(inventory.count(items.stone), 8);
}

/// A repair whose tool is gone by the time it's done (mended by an
/// earlier one) gives back what it took.
#[test]
fn a_repair_with_nothing_left_to_mend_gives_back_its_stone() {
    let content = fixture();
    let items = items(content);
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    inventory.add(content, worn(content, 3));
    // Two requests for the one worn pickaxe: the second finds it mended.
    assert_eq!(queue.request(content, &mut inventory, REPAIR, 1), 1);
    assert_eq!(queue.request(content, &mut inventory, REPAIR, 1), 1);
    assert_eq!(inventory.count(items.stone), 8);
    run(&mut queue, content, &mut inventory, 100);
    assert_eq!(wears(content, &inventory), [0]);
    assert_eq!(inventory.count(items.stone), 9);
}

/// What a player asks to keep is left alone, in the recipe and in what's made
/// for it first. A request to keep more than anyone would name does nothing.
#[test]
fn whats_to_be_kept_isnt_used() {
    use defaria_core::recipe_knowledge::Known;
    let content = fixture();
    let items = items(content);
    let mut queue = CraftingQueue::default();
    let mut inventory = inventory(content);
    let mut ask = |inventory: &mut Inventory, keep: &[ItemState]| {
        let asked = queue.request_known(content, inventory, PICKAXE, 1, Known::All, keep);
        queue = CraftingQueue::default();
        asked
    };
    let before = inventory.clone();
    assert_eq!(ask(&mut inventory, &[items.stone]), 0);
    let too_many: Vec<ItemState> = (0..=MAX_KEEP as u32).map(|n| ItemState(n + 9000)).collect();
    assert_eq!(ask(&mut inventory, &too_many), 0);
    assert_eq!(inventory, before);
    // As many as the client may ask for.
    let mut asked = inventory.clone();
    assert_eq!(ask(&mut asked, &too_many[1..]), 1);
    // Two sticks are all it needs, but keeping them has others made of a log.
    inventory.add(content, ItemStack::new(items.sticks, 2));
    assert_eq!(ask(&mut inventory, &[items.sticks]), 1);
    assert_eq!(inventory.count(items.sticks), 2);
    assert_eq!(inventory.count(items.log), before.count(items.log) - 1);
}

/// A request for a recipe the player doesn't know queues nothing.
#[test]
fn unknown_recipes_arent_made() {
    use defaria_core::recipe_knowledge::Known;
    let content = fixture();
    let mut inventory = inventory(content);
    let mut queue = CraftingQueue::default();
    let none = std::collections::BTreeSet::new();
    assert_eq!(
        queue.request_known(content, &mut inventory, PICKAXE, 1, Known::Only(&none), &[]),
        0
    );
    assert_eq!(inventory, self::inventory(content));
    let known = defaria_core::recipe_knowledge::known_recipes(
        content,
        &inventory.entries().iter().map(|stack| stack.item).collect(),
        &Default::default(),
    );
    assert!(known.contains(PICKAXE));
    assert_eq!(
        queue.request_known(
            content,
            &mut inventory,
            PICKAXE,
            1,
            Known::Only(&known),
            &[]
        ),
        1
    );
}

#[test]
fn a_chainsaw_is_mended_with_its_chains_metal() {
    use defaria_core::durability;
    let content = fixture();
    let mut inventory = Inventory::new();
    let mut queue = CraftingQueue::default();
    let iron = item(content, "fixture:ingot", &[("metal", "fixture:iron")]);
    let copper = item(content, "fixture:ingot", &[("metal", "fixture:copper")]);
    let saw = item(
        content,
        "fixture:chainsaw",
        &[("chain", "fixture:iron"), ("body", "fixture:copper")],
    );
    inventory.add(content, ItemStack::new(iron, 3));
    inventory.add(content, ItemStack::new(copper, 5));
    let recipe = "fixture:chainsaw[body=fixture:copper,chain=fixture:iron]";
    assert_eq!(queue.request(content, &mut inventory, recipe, 1), 1);
    assert_eq!(run(&mut queue, content, &mut inventory, 100), 60);
    assert_eq!((inventory.count(iron), inventory.count(copper)), (0, 0));
    assert_eq!(inventory.count(saw), 1);

    let stats = content.tool(saw).unwrap();
    assert_eq!((stats.damage, stats.level), (0.4, 2.0));
    let heat = stats.heat.unwrap();
    assert_eq!((heat.heating, heat.cooling), (0.16, 1.2));
    let half = durability::most(content, saw).unwrap() / 2;
    let copy = inventory.latest(saw).unwrap().data.copy.unwrap();
    durability::wear(content, &mut inventory, copy, half + 1);
    inventory.add(content, ItemStack::new(copper, 2));
    inventory.add(content, ItemStack::new(iron, 2));
    let wrong = "fixture:repair_saw_chain[metal=fixture:copper]";
    assert_eq!(queue.request(content, &mut inventory, wrong, 1), 0);
    let repair = "fixture:repair_saw_chain[metal=fixture:iron]";
    assert_eq!(queue.request(content, &mut inventory, repair, 1), 1);
    assert_eq!(run(&mut queue, content, &mut inventory, 100), 20);
    assert_eq!((inventory.count(iron), inventory.count(copper)), (0, 2));
    assert_eq!(inventory.latest(saw).unwrap().data.wear, 1);
}

const CRACK: &str = "test:crack";

/// Mod `test`'s `crack`: iron ore gives an ingot, and the rock it was in.
/// Then the ore, the ingot and the rock.
fn cracking() -> (Content, ItemState, ItemState, ItemState) {
    let content = defaria_core::testing::test_content(&[(
        "recipes/crack.json5",
        r#"{ tags: "hand", time: 1,
             inputs: [{ item: "fixture:stone", when: { ore: "fixture:iron" } }],
             outputs: [{ item: "fixture:ingot", properties: { metal: "fixture:iron" } },
                       { item: "fixture:stone" }] }"#,
    )]);
    let ore = item(&content, "fixture:stone", &[("ore", "fixture:iron")]);
    let ingot = item(&content, "fixture:ingot", &[("metal", "fixture:iron")]);
    let rock = content.default_item("fixture:stone").unwrap();
    (content, ore, ingot, rock)
}

/// Each ore of a batch gives its ingot and its rock together, as it's
/// cracked, once a second.
#[test]
fn a_batch_gives_the_by_product_with_each() {
    let (content, ore, ingot, rock) = cracking();
    let mut inventory = Inventory::new();
    inventory.add(&content, ItemStack::new(ore, 5));
    let mut queue = CraftingQueue::default();
    // Asked for more than there is: as many as there are.
    assert_eq!(queue.request(&content, &mut inventory, CRACK, 9), 5);
    assert_eq!(inventory.count(ore), 0);
    let mut made = Vec::new();
    for cracked in 1..=5 {
        for _ in 0..19 {
            assert!(!queue.tick(&content, &mut inventory, &mut made, &mut 0));
        }
        assert_eq!(inventory.count(ingot), cracked - 1);
        assert_eq!(inventory.count(rock), cracked - 1);
        assert!(queue.tick(&content, &mut inventory, &mut made, &mut 0));
        assert_eq!(made, [(ingot, 1), (rock, 1)]);
        assert_eq!(inventory.count(ingot), cracked);
        assert_eq!(inventory.count(rock), cracked);
        made.clear();
    }
    assert!(queue.jobs.is_empty());
}

/// An item waits until its by-product fits too: neither is given alone, or
/// lost.
#[test]
fn an_item_waits_for_room_for_its_by_product() {
    let (content, ore, ingot, rock) = cracking();
    let weight = |item| ItemStack::new(item, 1).weight(&content);
    let mut inventory = Inventory::new();
    inventory.add(&content, ItemStack::new(ore, 2));
    let mut queue = CraftingQueue::default();
    assert_eq!(queue.request(&content, &mut inventory, CRACK, 2), 2);
    let both = weight(ingot) + weight(rock);
    inventory.max_weight = Some(both - 0.1);
    for _ in 0..60 {
        assert!(!queue.tick(&content, &mut inventory, &mut Vec::new(), &mut 0));
    }
    assert_waiting(&queue.views(&content)[0], 0.1);
    assert_eq!((inventory.count(ingot), inventory.count(rock)), (0, 0));
    // Room for the first ore's exactly; the second's then waits.
    inventory.max_weight = Some(both);
    for _ in 0..60 {
        queue.tick(&content, &mut inventory, &mut Vec::new(), &mut 0);
    }
    assert_waiting(&queue.views(&content)[0], both);
    assert_eq!((inventory.count(ingot), inventory.count(rock)), (1, 1));
    // Cancelled while it waits, it's still ore.
    let id = queue.jobs[0].id;
    assert!(queue.cancel(&content, &mut inventory, id, true));
    assert_eq!(inventory.count(ore), 1);
    assert_eq!((inventory.count(ingot), inventory.count(rock)), (1, 1));
}

/// Cancelling gives back the ore that hasn't been cracked and nothing of
/// what it would have given, so no rock comes of asking and cancelling.
#[test]
fn cancelling_gives_no_by_product() {
    let (content, ore, ingot, rock) = cracking();
    let mut inventory = Inventory::new();
    inventory.add(&content, ItemStack::new(ore, 5));
    let mut queue = CraftingQueue::default();
    let mut left = 5;
    for all in [false, true] {
        queue.request(&content, &mut inventory, CRACK, left);
        // One done, and the next almost.
        for _ in 0..39 {
            queue.tick(&content, &mut inventory, &mut Vec::new(), &mut 0);
        }
        left -= 1;
        let id = queue.jobs[0].id;
        assert!(queue.cancel(&content, &mut inventory, id, all));
        assert_eq!(inventory.count(ore), if all { left } else { 1 });
        assert_eq!(inventory.count(ingot), 5 - left);
        assert_eq!(inventory.count(rock), 5 - left);
        if !all {
            assert!(queue.cancel(&content, &mut inventory, id, true));
            assert_eq!(inventory.count(ore), left);
        }
        assert!(queue.jobs.is_empty());
    }
}
