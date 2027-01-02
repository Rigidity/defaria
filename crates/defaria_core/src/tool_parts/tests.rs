use super::*;
use crate::{
    content::fixture,
    durability::{is_broken, most},
    hotbar::{ActiveSlot, Hotbar},
};

fn state(id: &str, values: &[(&str, &str)]) -> ItemState {
    fixture().item(id).unwrap().state(values).unwrap()
}

fn chain(metal: &str) -> ItemState {
    state("fixture:saw_chain", &[("metal", metal)])
}

fn body(metal: &str) -> ItemState {
    state("fixture:chainsaw_body", &[("metal", metal)])
}

fn saw(chain: &str, body: &str) -> ItemState {
    state("fixture:chainsaw", &[("chain", chain), ("body", body)])
}

const IRON: &str = "fixture:iron";
const COPPER: &str = "fixture:copper";
/// Where they are among a chainsaw's parts, in the order of their names.
const BODY: usize = 0;
const CHAIN: usize = 1;

fn worn(item: ItemState, wear: u32) -> ItemStack {
    let mut stack = ItemStack::one(item);
    stack.data.wear = wear;
    stack
}

fn holding(stacks: impl IntoIterator<Item = ItemStack>) -> Inventory {
    let mut inventory = Inventory::new();
    for stack in stacks {
        inventory.add(fixture(), stack);
    }
    inventory
}

fn copy(inventory: &Inventory, item: ItemState) -> u64 {
    inventory.latest(item).unwrap().data.copy.unwrap()
}

/// What's there, whatever its order and numbers.
fn contents(inventory: &Inventory) -> Vec<(ItemState, u32, u32)> {
    let mut contents: Vec<_> = (inventory.entries().iter())
        .map(|stack| (stack.item, stack.count, stack.data.wear))
        .collect();
    contents.sort();
    contents
}

fn sorted(mut list: Vec<(ItemState, u32, u32)>) -> Vec<(ItemState, u32, u32)> {
    list.sort();
    list
}

/// Another chain goes on with its own wear, the old one comes off with the
/// tool's, and the tool stays the same copy, in the same hotbar slot, in a
/// pack that has no room for more.
#[test]
fn a_swapped_part_takes_its_wear_with_it() {
    let content = fixture();
    let mut before = holding([
        worn(saw(IRON, COPPER), 700),
        worn(chain(COPPER), 30),
        ItemStack::new(body(IRON), 2),
    ]);
    before.max_weight = Some(before.weight(content));
    let tool = copy(&before, saw(IRON, COPPER));
    let mut hotbar = Hotbar::default();
    hotbar.bind(2, before.copy(tool).unwrap());
    let swap = |part, with: ItemStack| PartsChange::Swap { tool, part, with };

    let with = before.latest(chain(COPPER)).unwrap().clone();
    let after = change(content, &before, None, &swap(CHAIN, with)).unwrap();
    assert_eq!(
        contents(&after),
        sorted(vec![
            (saw(COPPER, COPPER), 1, 30),
            (chain(IRON), 1, 700),
            (body(IRON), 2, 0),
        ])
    );
    assert_eq!(copy(&after, saw(COPPER, COPPER)), tool);
    assert_eq!(after.max_weight, before.max_weight);
    assert!((after.weight(content) - before.weight(content)).abs() < 1e-4);
    hotbar.follow(&after);
    assert_eq!(hotbar.item(ActiveSlot(2)), Some(saw(COPPER, COPPER)));

    // A body has no wear to give or take.
    let after = change(
        content,
        &after,
        None,
        &swap(BODY, ItemStack::one(body(IRON))),
    )
    .unwrap();
    assert_eq!(
        contents(&after),
        sorted(vec![
            (saw(COPPER, IRON), 1, 30),
            (chain(IRON), 1, 700),
            (body(IRON), 1, 0),
            (body(COPPER), 1, 0),
        ])
    );
}

/// A broken chain stays broken off the tool and on another, and the tool
/// works again with one that isn't.
#[test]
fn a_broken_part_is_broken_wherever_it_is() {
    let content = fixture();
    let most = most(content, chain(IRON)).unwrap();
    let before = holding([worn(saw(IRON, IRON), most), worn(chain(IRON), 5)]);
    let tool = copy(&before, saw(IRON, IRON));
    assert!(is_broken(content, before.copy(tool).unwrap()));
    let with = before.latest(chain(IRON)).unwrap().clone();
    let swapped = PartsChange::Swap {
        tool,
        part: CHAIN,
        with,
    };
    let after = change(content, &before, None, &swapped).unwrap();
    assert!(!is_broken(content, after.copy(tool).unwrap()));
    assert_eq!(after.copy(tool).unwrap().data.wear, 5);
    let off = after.latest(chain(IRON)).unwrap().clone();
    assert!(is_broken(content, &off));

    // Taken apart and put back together, it's no better.
    let apart = change(content, &before, None, &PartsChange::TakeApart { tool }).unwrap();
    assert_eq!(
        contents(&apart),
        sorted(vec![
            (chain(IRON), 1, 5),
            (chain(IRON), 1, most),
            (body(IRON), 1, 0),
        ])
    );
    let broken = (apart.entries().iter())
        .find(|stack| is_broken(content, stack))
        .unwrap();
    let assemble = PartsChange::Assemble {
        item: saw(COPPER, COPPER),
        parts: vec![ItemStack::one(body(IRON)), broken.clone()],
    };
    let after = change(content, &apart, None, &assemble).unwrap();
    assert_eq!(contents(&after), contents(&before));
}

/// What can't be done is refused, whoever asks.
#[test]
fn what_cant_be_done_is_refused() {
    let content = fixture();
    let ingot = content.default_item("fixture:ingot").unwrap();
    let inventory = holding([
        worn(saw(IRON, IRON), 9),
        worn(chain(IRON), 9),
        ItemStack::new(body(IRON), 1),
        ItemStack::new(ingot, 4),
    ]);
    let tool = copy(&inventory, saw(IRON, IRON));
    let loose = inventory.latest(chain(IRON)).unwrap().clone();
    let refused = |asked: &PartsChange| change(content, &inventory, None, asked).unwrap_err();
    let swap = |tool, part, with: &ItemStack| PartsChange::Swap {
        tool,
        part,
        with: with.clone(),
    };
    let one = |item| ItemStack::one(item);
    for (asked, why) in [
        // Not where it goes, or not a part at all.
        (swap(tool, BODY, &loose), Refused::DoesntFit),
        (swap(tool, 2, &loose), Refused::DoesntFit),
        (swap(tool, usize::MAX, &loose), Refused::DoesntFit),
        (swap(tool, BODY, &one(ingot)), Refused::DoesntFit),
        // Itself.
        (
            swap(tool, CHAIN, inventory.copy(tool).unwrap()),
            Refused::DoesntFit,
        ),
        // As it is already.
        (swap(tool, BODY, &one(body(IRON))), Refused::Same),
        (swap(tool, CHAIN, &loose), Refused::Same),
        // What isn't there.
        (swap(tool, BODY, &one(body(COPPER))), Refused::Gone),
        (swap(u64::MAX, CHAIN, &loose), Refused::Gone),
        (PartsChange::TakeApart { tool: u64::MAX }, Refused::Gone),
        // Not a tool with parts.
        (
            PartsChange::TakeApart {
                tool: loose.data.copy.unwrap(),
            },
            Refused::DoesntFit,
        ),
        (
            PartsChange::Assemble {
                item: ingot,
                parts: vec![],
            },
            Refused::DoesntFit,
        ),
        (
            PartsChange::Assemble {
                item: saw(IRON, IRON),
                parts: vec![one(body(IRON))],
            },
            Refused::DoesntFit,
        ),
        // The same chain twice.
        (
            PartsChange::Assemble {
                item: saw(IRON, IRON),
                parts: vec![loose.clone(), loose.clone()],
            },
            Refused::Gone,
        ),
        // In the wrong places.
        (
            PartsChange::Assemble {
                item: saw(IRON, IRON),
                parts: vec![loose.clone(), one(body(IRON))],
            },
            Refused::DoesntFit,
        ),
    ] {
        assert_eq!(refused(&asked), why, "{asked:?}");
    }
}

/// A hot tool can't be changed, nor taken apart, until it's cold; one with
/// a script's data can be changed but not taken apart.
#[test]
fn heat_and_data_cant_be_dodged() {
    let content = fixture();
    let mut inventory = holding([
        ItemStack::one(saw(IRON, IRON)),
        ItemStack::one(body(COPPER)),
    ]);
    let tool = copy(&inventory, saw(IRON, IRON));
    let swap = PartsChange::Swap {
        tool,
        part: BODY,
        with: ItemStack::one(body(COPPER)),
    };
    let apart = PartsChange::TakeApart { tool };
    let mut heats = ToolHeats::default();
    heats.add(content, saw(IRON, IRON), 0.2);
    for asked in [&swap, &apart] {
        let hot = change(content, &inventory, Some(&heats), asked);
        assert_eq!(hot, Err(Refused::Hot));
        let cold = change(content, &inventory, Some(&ToolHeats::default()), asked);
        assert!(cold.is_ok());
    }
    let table = [("charge".to_owned(), crate::block_entity::Value::Int(3))];
    assert!(inventory.set_table(content, tool, table.clone().into()));
    assert_eq!(
        change(content, &inventory, None, &apart),
        Err(Refused::HasData)
    );
    let after = change(content, &inventory, None, &swap).unwrap();
    let kept = after.copy(tool).unwrap().data.table.clone();
    assert_eq!(kept, Some(table.into()));
    // So what's shown of the part on it has none of that.
    let wears = content
        .wearing_part(after.copy(tool).unwrap().item)
        .unwrap();
    let on = part_on(content, inventory.copy(tool).unwrap(), wears).unwrap();
    assert_eq!(on.data.table, None);
}

/// A loose part a script keeps data on isn't fitted, which would lose it:
/// not to a tool, nor to other parts.
#[test]
fn a_part_with_data_is_never_used_up() {
    let content = fixture();
    let mut inventory = holding([
        ItemStack::one(saw(IRON, IRON)),
        ItemStack::one(chain(COPPER)),
        ItemStack::one(body(COPPER)),
    ]);
    let loose = copy(&inventory, chain(COPPER));
    let asks = |inventory: &Inventory| {
        let with = inventory.copy(loose).unwrap().clone();
        let parts = vec![ItemStack::one(body(COPPER)), with.clone()];
        [
            PartsChange::Swap {
                tool: copy(inventory, saw(IRON, IRON)),
                part: CHAIN,
                with,
            },
            PartsChange::Assemble {
                item: saw(IRON, IRON),
                parts,
            },
        ]
    };
    for asked in asks(&inventory) {
        assert!(change(content, &inventory, None, &asked).is_ok());
    }
    let table = [("charge".to_owned(), crate::block_entity::Value::Int(3))];
    assert!(inventory.set_table(content, loose, table.into()));
    for asked in asks(&inventory) {
        let after = change(content, &inventory, None, &asked);
        assert_eq!(after, Err(Refused::HasData), "{asked:?}");
    }
}

/// Thousands of changes, asked for at random, sensible or not, never make or
/// lose a part, a bit of wear or any weight.
#[test]
fn nothings_made_or_lost() {
    let content = fixture();
    let metals = [IRON, COPPER, "fixture:gold"];
    let mut inventory = Inventory::new();
    for (index, &metal) in metals.iter().enumerate() {
        inventory.add(
            content,
            worn(saw(metal, metals[(index + 1) % 3]), index as u32 * 100),
        );
        inventory.add(content, worn(chain(metal), 1000 + index as u32));
        inventory.add(content, ItemStack::new(body(metal), 2));
    }
    // Every part there is, on a tool or off it.
    let parts = |inventory: &Inventory| {
        let mut parts = Vec::new();
        for stack in inventory.entries() {
            let fitted = content.parts(stack.item);
            for (index, part) in fitted.iter().enumerate() {
                let wear = if part.wears { stack.data.wear } else { 0 };
                parts.push((content.part(stack.item, index).unwrap(), wear));
            }
            if fitted.is_empty() {
                parts.extend((0..stack.count).map(|_| (stack.item, stack.data.wear)));
            }
        }
        parts.sort();
        parts
    };
    let (had, weight) = (parts(&inventory), inventory.weight(content));
    let mut random = 12345u64;
    let mut pick = |below: usize| {
        random = random
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (random >> 33) as usize % below
    };
    let mut done = [0; 3];
    for _ in 0..5000 {
        let entries = inventory.entries();
        let mut any = || entries[pick(entries.len())].clone();
        let (a, b, c) = (any(), any(), any());
        let tool = a.data.copy.unwrap_or(0);
        let kind = pick(3);
        let asked = match kind {
            0 => PartsChange::Swap {
                tool,
                part: pick(3),
                with: b,
            },
            1 => PartsChange::TakeApart { tool },
            _ => PartsChange::Assemble {
                item: saw(IRON, IRON),
                parts: vec![b, c],
            },
        };
        if let Ok(after) = change(content, &inventory, None, &asked) {
            inventory = after;
            done[kind] += 1;
        }
        assert_eq!(parts(&inventory), had, "{asked:?}");
        assert!((inventory.weight(content) - weight).abs() < 1e-3);
    }
    assert!(done.iter().all(|&done| done > 50), "{done:?}");
}

/// What never wears out comes apart too: a mallet into a head and a stick
/// with no wear on them, and back, and it takes another metal's head.
#[test]
fn what_never_wears_comes_apart_and_goes_back_together() {
    let content = fixture();
    let of = |id: &str, values: &[(&str, &str)]| content.item(id).unwrap().state(values).unwrap();
    let (iron, copper, wood) = ("fixture:iron", "fixture:copper", "fixture:birch");
    let mallet = |head| of("fixture:mallet", &[("head", head), ("handle", wood)]);
    let head = |metal| of("fixture:mallet_head", &[("metal", metal)]);
    let stick = of("fixture:stick", &[("wood", wood)]);
    assert_eq!(content.durability(mallet(iron)), None);
    let mut inventory = Inventory::new();
    inventory.add(content, ItemStack::one(mallet(iron)));
    inventory.add(content, ItemStack::one(head(copper)));

    let tool = copy(&inventory, mallet(iron));
    let part = (content.parts(mallet(iron)).iter()).position(|part| part.name == "head");
    let asked = PartsChange::Swap {
        tool,
        part: part.unwrap(),
        with: ItemStack::one(head(copper)),
    };
    let swapped = change(content, &inventory, None, &asked).unwrap();
    let is = [(mallet(copper), 1, 0), (head(iron), 1, 0)];
    assert_eq!(contents(&swapped), sorted(is.to_vec()));
    assert_eq!(copy(&swapped, mallet(copper)), tool, "the same copy");

    let apart = change(content, &swapped, None, &PartsChange::TakeApart { tool }).unwrap();
    let is = [(head(copper), 1, 0), (head(iron), 1, 0), (stick, 1, 0)];
    assert_eq!(contents(&apart), sorted(is.to_vec()));

    // In the order of its parts: the handle, then the head.
    let asked = PartsChange::Assemble {
        item: mallet(iron),
        parts: vec![ItemStack::one(stick), ItemStack::one(head(copper))],
    };
    let back = change(content, &apart, None, &asked).unwrap();
    assert_eq!(contents(&back), contents(&swapped));
}
