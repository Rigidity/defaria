//! A slot group limited by weight alone (its `max_weight`), such as a
//! crate's: how much of that it holds, over slots in rows that are added as
//! more goes in, and scroll. What's in it is sorted by kind, with no gaps,
//! but holds its places while the pointer is over it, so that nothing moves
//! under a click, and while something's dragged out of it.

use bevy::{picking::hover::Hovered, prelude::*};

use super::{MachineScreen, MachineSlot, keeping, moving};
use crate::{
    frame::RIGHT_COLUMNS,
    inventory_screen::{
        gesture::Dragging,
        screen::{heading, weight_text},
    },
    ui::{Bar, ItemSlot, UiTheme, item_slot, line_bar, scroll_panel},
};
use defaria_core::{
    content::Content,
    machine::{SlotGroup, Slots},
};

/// How many rows show at once (more scroll): what fills a crate's half of
/// the frame, and what leaves room for a machine's other parts.
const ROWS_ALONE: usize = 7;
const ROWS_BESIDE: usize = 3;

/// The slots of a group with a `max_weight`, in rows: each a
/// [`MachineSlot`], the empty ones at the end naming none of the group's.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
#[require(Hovered)]
pub struct WeightSlots {
    pub group: usize,
    /// Which of the group's slots each shows, in order.
    pub order: Vec<usize>,
}

/// How much slot group `.0` weighs, in words, and as a bar.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct GroupWeight(pub usize);

/// The slots of slot group `group`, under its name and what it weighs.
/// `alone` in a machine with nothing else to show. `take` as for
/// [`super::group_section`], and `storage` too.
pub fn weight_section(
    row: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    name: &str,
    group: usize,
    alone: bool,
    take: Option<bool>,
    storage: bool,
) {
    let (slot, gap) = (theme.slot_size, theme.slot_gap);
    // What says which items tubes bring takes the room of a row.
    let rows = if alone { ROWS_ALONE } else { ROWS_BESIDE } - usize::from(storage);
    let rows = rows as f32;
    row.spawn(Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(10),
        ..default()
    })
    .with_children(|section| {
        let words = (
            GroupWeight(group),
            Text::default(),
            theme.text_font(),
            TextColor(theme.text_dim),
        );
        section.spawn(heading(theme, name, words));
        let empty = Bar {
            fraction: 0.0,
            color: theme.text,
            vertical: false,
        };
        section.spawn((GroupWeight(group), line_bar(theme, empty, percent(100))));
        let grid = Node {
            width: px(RIGHT_COLUMNS as f32 * (slot + gap) - gap),
            height: px(rows * (slot + gap) - gap),
            flex_wrap: FlexWrap::Wrap,
            align_content: AlignContent::FlexStart,
            column_gap: px(gap),
            row_gap: px(gap),
            ..default()
        };
        let slots = WeightSlots {
            group,
            order: Vec::new(),
        };
        let extra = (Name::new("Slot group"), slots);
        scroll_panel(section, theme, grid, slot + gap, extra, |_| {});
        if let Some(made) = take {
            let middle = Node {
                justify_content: JustifyContent::Center,
                ..default()
            };
            section
                .spawn(middle)
                .with_children(|middle| moving::take_button(middle, theme, group, made));
        }
        if storage {
            keeping::keep_controls(section, theme, group);
        }
    });
}

/// Which of `group`'s slots to show, in order: those with something in
/// them, sorted by kind, or while they're `held` in place, those shown
/// already, then any more.
fn arranged(group: &SlotGroup, shown: &[usize], held: bool) -> Vec<usize> {
    let used = (group.slots.iter().enumerate())
        .filter_map(|(index, stack)| Some((index, stack.as_ref()?.item)));
    if held {
        let new = used
            .map(|(index, _)| index)
            .filter(|index| !shown.contains(index));
        return shown.iter().copied().chain(new).collect();
    }
    let mut used: Vec<_> = used.collect();
    used.sort_by_key(|&(_, item)| item);
    used.into_iter().map(|(index, _)| index).collect()
}

/// Gives each kind in the group its slot, and as many empty ones as end the
/// row, or another row if that's full: there's always one to drop things
/// on.
pub fn arrange_by_weight(
    mut commands: Commands,
    theme: Res<UiTheme>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    dragging: Option<Res<Dragging>>,
    mut grids: Query<(Entity, &mut WeightSlots, &Hovered, Option<&Children>)>,
    mut slots: Query<&mut MachineSlot>,
) {
    let Some(held) = screen.and_then(|screen| machines.get(screen.machine).ok()) else {
        return;
    };
    let dragged = dragging.and_then(|dragging| dragging.machine_slot());
    for (entity, mut grid, hovered, children) in &mut grids {
        let index = grid.group;
        let Some(group) = held.0.get(index) else {
            continue;
        };
        let there = children.map_or(&[][..], |children| children);
        // A drag ends if the slot it's from goes.
        let hold = hovered.get() || dragged.is_some_and(|slot| there.contains(&slot));
        let order = arranged(group, &grid.order, hold);
        let mut wanted = (order.len() / RIGHT_COLUMNS + 1) * RIGHT_COLUMNS;
        if hold {
            wanted = wanted.max(there.len());
        }
        let at = |place: usize| MachineSlot {
            group: index,
            // None of the group's.
            index: order.get(place).copied().unwrap_or(usize::MAX),
        };
        for (place, &child) in there.iter().enumerate() {
            if place >= wanted {
                commands.entity(child).despawn();
            } else if let Ok(mut slot) = slots.get_mut(child) {
                slot.set_if_neq(at(place));
            }
        }
        if there.len() < wanted {
            commands.entity(entity).with_children(|grid| {
                for place in there.len()..wanted {
                    grid.spawn((at(place), item_slot(&theme, ItemSlot::default())));
                }
            });
        }
        if grid.order != order {
            grid.order = order;
        }
    }
}

/// Keeps the groups' weights up to date.
pub fn show_group_weight(
    content: Res<Content>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    mut labels: Query<(&GroupWeight, &mut Text)>,
    mut bars: Query<(&GroupWeight, &mut Bar)>,
) {
    let Some(held) = screen.and_then(|screen| machines.get(screen.machine).ok()) else {
        return;
    };
    let of = |group: usize| {
        let group = held.0.get(group)?;
        Some((group.weight(&content), group.max_weight? as f32))
    };
    for (&GroupWeight(group), mut label) in &mut labels {
        if let Some((weight, max)) = of(group) {
            label.set_if_neq(Text(weight_text(weight, Some(max))));
        }
    }
    for (&GroupWeight(group), mut bar) in &mut bars {
        if let Some((weight, max)) = of(group) {
            let fraction = (weight / max).clamp(0.0, 1.0);
            if bar.fraction != fraction {
                bar.fraction = fraction;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use defaria_core::{block_entity::BlockEntityPart, content::fixture, inventory::ItemStack};

    use super::*;

    fn stack(id: &str, count: u32) -> ItemStack {
        ItemStack::new(fixture().default_item(id).unwrap(), count)
    }

    /// The items shown, `None` for an empty slot.
    fn shown(app: &mut App) -> Vec<Option<ItemStack>> {
        let world = app.world_mut();
        let held = world.query::<&Slots>().single(world).unwrap().0[0].clone();
        let grid = world.query::<(&WeightSlots, &Children)>();
        let mut grid = grid;
        let (_, children) = grid.single(world).unwrap();
        (children.iter())
            .map(|child| {
                let at = world.get::<MachineSlot>(child).unwrap();
                held.slots.get(at.index).cloned().flatten()
            })
            .collect()
    }

    /// Rows come and go with what's in it, sorted and without gaps, but
    /// nothing moves while the pointer is there.
    #[test]
    fn slots_are_added_as_theyre_needed() {
        let content = fixture();
        let state = content.default_state("fixture:bin").unwrap();
        let mut app = App::new();
        app.insert_resource(content.clone())
            .insert_resource(UiTheme::default())
            .add_systems(Update, arrange_by_weight);
        let held = Slots::new(state, content).unwrap();
        let machine = app.world_mut().spawn(held).id();
        app.world_mut().spawn(MachineScreen {
            pos: IVec3::ZERO,
            state,
            machine,
        });
        let grid = WeightSlots {
            group: 0,
            order: Vec::new(),
        };
        let grid = app.world_mut().spawn(grid).id();
        app.update();
        assert_eq!(shown(&mut app), vec![None; 8]);

        // Eight tools fill a row, so there's another.
        let put = |app: &mut App, stack: ItemStack| {
            let mut slots = app.world_mut().get_mut::<Slots>(machine).unwrap();
            assert_eq!(slots.0[0].insert(content, stack), None);
        };
        for _ in 0..7 {
            put(&mut app, stack("fixture:pickaxe", 1));
        }
        put(&mut app, stack("fixture:stone", 3));
        app.update();
        let items = shown(&mut app);
        assert_eq!(items.len(), 16);
        assert!(items[..8].iter().all(Option::is_some), "{items:?}");
        assert!(items[8..].iter().all(Option::is_none), "{items:?}");
        let kinds: Vec<_> = items.iter().flatten().map(|stack| stack.item).collect();
        assert!(kinds.is_sorted(), "{kinds:?}");

        // Under the pointer, one taken out leaves its place empty.
        app.world_mut().entity_mut(grid).insert(Hovered(true));
        let first = app.world().get::<WeightSlots>(grid).unwrap().order[0];
        let mut slots = app.world_mut().get_mut::<Slots>(machine).unwrap();
        slots.0[0].take(first, u32::MAX).unwrap();
        app.update();
        let after = shown(&mut app);
        assert_eq!((after.len(), &after[0]), (16, &None));
        assert_eq!(after[1..], items[1..]);
        // Two put in: one takes the place that's free, and the other goes
        // after the rest.
        put(&mut app, stack("fixture:glass", 2));
        put(&mut app, stack("fixture:stick", 5));
        app.update();
        let more = shown(&mut app);
        assert_eq!((more.len(), &more[1..8]), (16, &items[1..8]));
        assert_eq!(more[0], Some(stack("fixture:glass", 2)));
        assert_eq!(more[8], Some(stack("fixture:stick", 5)));
        for kind in [stack("fixture:glass", 2), stack("fixture:stick", 5)] {
            let mut slots = app.world_mut().get_mut::<Slots>(machine).unwrap();
            let mut there = slots.0[0].slots.iter();
            let at = there.position(|slot| slot.as_ref() == Some(&kind)).unwrap();
            slots.0[0].take(at, u32::MAX).unwrap();
        }

        app.world_mut().entity_mut(grid).insert(Hovered(false));
        app.update();
        let after = shown(&mut app);
        assert_eq!(after.len(), 8);
        assert_eq!(after[..7], items[1..8]);
    }

    /// Its weight is over its slots, of the most, in words and as a bar.
    #[test]
    fn the_weight_it_holds_is_shown() {
        let content = fixture();
        let state = content.default_state("fixture:bin").unwrap();
        let mut held = Slots::new(state, content).unwrap();
        let stone = stack("fixture:stone", 90);
        assert_eq!(held.0[0].insert(content, stone.clone()), None);
        let mut app = App::new();
        app.insert_resource(content.clone())
            .add_systems(Update, show_group_weight);
        let machine = app.world_mut().spawn(held).id();
        app.world_mut().spawn(MachineScreen {
            pos: IVec3::ZERO,
            state,
            machine,
        });
        let label = (app.world_mut()).spawn((GroupWeight(0), Text::default()));
        let label = label.id();
        let empty = Bar {
            fraction: 0.0,
            color: Color::WHITE,
            vertical: false,
        };
        let bar = app.world_mut().spawn((GroupWeight(0), empty)).id();
        app.update();
        let weight = stone.weight(content);
        let text = &app.world().get::<Text>(label).unwrap().0;
        assert_eq!(*text, weight_text(weight, Some(900.0)));
        let fraction = app.world().get::<Bar>(bar).unwrap().fraction;
        assert!((fraction - weight / 900.0).abs() < 1e-6, "{fraction}");
    }
}
