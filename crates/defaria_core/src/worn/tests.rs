use super::*;
use crate::{content::fixture, testing::test_content};

fn item(id: &str) -> ItemState {
    fixture().default_item(id).unwrap()
}

fn stack(id: &str, count: u32) -> ItemStack {
    ItemStack::new(item(id), count)
}

fn carrying(stacks: &[ItemStack]) -> Inventory {
    let content = fixture();
    let mut inventory = Inventory::new().with_max_weight(max_weight(content, &Worn::default()));
    for stack in stacks {
        assert_eq!(inventory.add(content, stack.clone()), None);
    }
    inventory
}

fn put_on(id: &str) -> WearChange {
    WearChange::PutOn {
        stack: stack(id, 1),
        slot: None,
    }
}

fn take_off(slot: &str) -> WearChange {
    WearChange::TakeOff {
        slot: slot.into(),
        bind: None,
    }
}

/// How many of each there are, on and off.
fn all(inventory: &Inventory, worn: &Worn) -> BTreeMap<ItemState, u32> {
    let mut all = BTreeMap::new();
    for stack in inventory.entries().iter().chain(worn.0.values()) {
        *all.entry(stack.item).or_default() += stack.count;
    }
    all
}

/// A pack is out of what's carried once it's on, and they can carry more;
/// there's one to a slot, and other gear beside it.
#[test]
fn a_pack_is_worn_and_adds_to_what_can_be_carried() {
    let content = fixture();
    let bare = Worn::default();
    let inventory = carrying(&[
        stack("fixture:pack", 2),
        stack("fixture:lamp_cap", 1),
        stack("fixture:stone", 10),
    ]);
    let base = content.player_rules().max_weight;
    let there = all(&inventory, &bare);
    let (inventory, worn) = change(content, &inventory, &bare, &put_on("fixture:pack")).unwrap();
    assert_eq!(worn.0["back"], stack("fixture:pack", 1));
    assert_eq!(inventory.count(item("fixture:pack")), 1);
    assert_eq!(inventory.max_weight, Some(base + 100.0));
    // The second only takes the first's place.
    let (inventory, worn) = change(content, &inventory, &worn, &put_on("fixture:pack")).unwrap();
    assert_eq!(
        (worn.0.len(), inventory.max_weight),
        (1, Some(base + 100.0))
    );
    let (inventory, worn) =
        change(content, &inventory, &worn, &put_on("fixture:lamp_cap")).unwrap();
    let slots: Vec<_> = worn.0.keys().collect();
    assert_eq!(slots, ["back", "head"]);
    assert_eq!(inventory.max_weight, Some(base + 100.0));
    assert_eq!(all(&inventory, &worn), there);
    assert!(worn.weight(content) > 0.0);

    let (inventory, worn) = change(content, &inventory, &worn, &take_off("back")).unwrap();
    let (inventory, worn) = change(content, &inventory, &worn, &take_off("head")).unwrap();
    assert_eq!((worn, inventory.max_weight), (Worn::default(), Some(base)));
    assert_eq!(all(&inventory, &Worn::default()), there);
}

/// What can't be: what isn't there, isn't worn, or isn't worn there.
#[test]
fn only_what_fits_a_slot_goes_in_it() {
    let content = fixture();
    let inventory = carrying(&[stack("fixture:pack", 1), stack("fixture:stone", 1)]);
    let bare = Worn::default();
    let refused = |to: &WearChange| change(content, &inventory, &bare, to).unwrap_err();
    assert_eq!(refused(&put_on("fixture:lamp_cap")), Refused::Gone);
    assert_eq!(refused(&take_off("back")), Refused::Gone);
    assert_eq!(refused(&put_on("fixture:stone")), Refused::DoesntFit);
    for slot in ["head", "tail"] {
        let there = WearChange::PutOn {
            stack: stack("fixture:pack", 1),
            slot: Some(slot.into()),
        };
        assert_eq!(refused(&there), Refused::DoesntFit);
    }
}

/// A pack that's needed stays on, and says by how much, its own weight
/// counted; a better one goes on in its place; and without a limit
/// (creative) anything goes.
#[test]
fn a_pack_thats_needed_stays_on() {
    let content = &test_content(&[
        (
            "items/big_pack.json5",
            r#"{ texture: "fixture:thatch", weight: 3,
                 wear: { slots: ["back"], adds: { max_weight: 300 } } }"#,
        ),
        (
            "items/small_pack.json5",
            r#"{ texture: "fixture:thatch", weight: 1,
                 wear: { slots: ["back"], adds: { max_weight: 10 } } }"#,
        ),
        (
            "items/lead.json5",
            r#"{ texture: "fixture:moss", weight: 10 }"#,
        ),
    ]);
    let of = |id: &str, count| ItemStack::new(content.default_item(id).unwrap(), count);
    let on = |id: &str| WearChange::PutOn {
        stack: of(id, 1),
        slot: None,
    };
    let base = content.player_rules().max_weight;
    let pack = of("fixture:pack", 1);
    let mut inventory = Inventory::new().with_max_weight(base);
    inventory.add(content, pack.clone());
    let (mut inventory, worn) =
        change(content, &inventory, &Worn::default(), &on("fixture:pack")).unwrap();
    // Full to the last: 100 more than without it.
    let lead = of("test:lead", (base as u32 + 100) / 10);
    assert_eq!(inventory.add(content, lead.clone()), None);
    assert_eq!(inventory.room_for(content, &lead), 0);
    let refused = change(content, &inventory, &worn, &take_off("back")).unwrap_err();
    let Refused::TooHeavy { by, without, .. } = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(without, pack.item);
    assert!((by - (100.0 + pack.weight(content))).abs() < 0.01, "{by}");

    // Bigger or smaller, by how it ends up.
    inventory.max_weight = None;
    inventory.add(content, of("test:big_pack", 1));
    inventory.add(content, of("test:small_pack", 1));
    inventory.max_weight = Some(base + 100.0);
    let small = change(content, &inventory, &worn, &on("test:small_pack")).unwrap_err();
    assert!(matches!(small, Refused::TooHeavy { without, .. } if without == pack.item));
    let (bigger, worn_now) = change(content, &inventory, &worn, &on("test:big_pack")).unwrap();
    assert_eq!(bigger.max_weight, Some(base + 300.0));
    assert_eq!(all(&bigger, &worn_now), all(&inventory, &worn));

    // As much as can be carried without it, it comes off.
    let mut light = inventory.clone();
    assert!(light.remove(lead.item, 11));
    assert!(change(content, &light, &worn, &take_off("back")).is_ok());
    let mut creative = inventory.clone();
    creative.max_weight = None;
    let (after, worn) = change(content, &creative, &worn, &take_off("back")).unwrap();
    assert_eq!((after.max_weight, worn), (None, Worn::default()));
}

/// Someone carrying too much some other way can change what doesn't make it
/// worse.
#[test]
fn being_over_the_limit_locks_nothing_that_helps() {
    let content = fixture();
    let mut inventory = Inventory::new();
    for (id, count) in [
        ("fixture:stone", 400),
        ("fixture:pack", 1),
        ("fixture:lamp_cap", 1),
    ] {
        inventory.add(content, stack(id, count));
    }
    inventory.max_weight = Some(content.player_rules().max_weight);
    let bare = Worn::default();
    let (inventory, worn) = change(content, &inventory, &bare, &put_on("fixture:pack")).unwrap();
    let (inventory, worn) =
        change(content, &inventory, &worn, &put_on("fixture:lamp_cap")).unwrap();
    // Off, it'd weigh on them.
    for slot in ["head", "back"] {
        let off = change(content, &inventory, &worn, &take_off(slot));
        assert!(matches!(off, Err(Refused::TooHeavy { .. })), "{slot}");
    }
}

/// The brightest of each colour shows, of a lamp worn and one in hand:
/// never more than either, and still there with a tool in hand.
#[test]
fn a_worn_lamp_shines_with_whats_in_hand() {
    let content = fixture();
    let worn = Worn([("head".to_owned(), stack("fixture:lamp_cap", 1))].into());
    let cap = content.wear(item("fixture:lamp_cap")).unwrap().light;
    let held = |id: &str| {
        let mut bar = Hotbar::default();
        bar.0[0] = Some(item(id));
        let by = |worn| light(content, &bar, ActiveSlot(0), None, GameMode::Creative, worn);
        (by(None).emission(), by(Some(&worn)).emission())
    };
    assert_eq!(held("fixture:pickaxe"), ([0; 3], cap));
    let (alone, both) = held("fixture:red_lamp");
    assert_ne!(alone, [0; 3]);
    for channel in 0..3 {
        assert_eq!(both[channel], alone[channel].max(cap[channel]));
    }
    let bare = Worn::default();
    let bar = Hotbar::default();
    let none = light(
        content,
        &bar,
        ActiveSlot(0),
        None,
        GameMode::Survival,
        Some(&bare),
    );
    assert_eq!(none, HandLight::default());
}

/// On another planet's player, or once a mod's changed, what isn't worn
/// there comes off, but not what a mod may define again.
#[test]
fn what_isnt_worn_there_comes_off() {
    let content = fixture();
    let missing = ItemStack::one(ItemState::MISSING);
    let mut worn = Worn(
        [
            ("back".to_owned(), stack("fixture:pack", 1)),
            ("head".to_owned(), missing.clone()),
            ("belt".to_owned(), stack("fixture:lamp_cap", 1)),
            ("tail".to_owned(), stack("fixture:lamp_cap", 1)),
        ]
        .into(),
    );
    let off = worn.take_misplaced(content);
    assert_eq!(off, vec![stack("fixture:lamp_cap", 1); 2]);
    let left: Vec<_> = worn.0.into_values().collect();
    assert_eq!(left, [stack("fixture:pack", 1), missing]);
}

#[test]
fn held_block_and_worn_light_choose_their_own_curve() {
    let content = fixture();
    let worn = Worn([("head".to_owned(), stack("fixture:long_cap", 1))].into());
    let mut bar = Hotbar::default();
    bar.0[0] = Some(item("fixture:long_cap"));
    bar.0[1] = Some(item("fixture:long_lamp"));
    bar.0[2] = Some(item("fixture:long_hand_lamp"));
    let by = |slot| {
        light(
            content,
            &bar,
            ActiveSlot(slot),
            None,
            GameMode::Creative,
            Some(&worn),
        )
        .visual_sources()
        .collect::<Vec<_>>()
    };
    assert_eq!(by(2), [([5, 4, 2], true), ([4, 9, 6], true)]);
    assert_eq!(by(0), [([4, 9, 6], false), ([4, 9, 6], true)]);
    assert_eq!(by(1), [([4, 9, 6], true), ([15, 14, 12], true)]);
}
