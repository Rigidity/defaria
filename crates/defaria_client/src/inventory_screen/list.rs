//! Item lists on screen: a scrolling grid of what an inventory holds,
//! sorted, or of the creative catalog's every item. `gesture` makes their
//! entries respond to the mouse.
//!
//! There's no arranging: a list is always sorted, with an entry per kind
//! of item showing how many. The catalog is under a heading per category
//! in the categories' order (items in none last, under Other), in item
//! order within one, and one entry for all of an item's variants
//! ([`CatalogGroup`]).
//! What the player carries is sorted by kind, weight or how
//! new it is, as they choose ([`SortItems`]). While the pointer is over a
//! list sorted by those, its entries keep their places. Only what matches its filter ([`ListFilter`], set by its
//! screen's search box) shows. When it changes, its entries and headings
//! are updated in place, spawning or despawning only the difference, so
//! the list never draws half-built.
//!
//! So items arriving can put another kind in the entry under the pointer.
//! What a press is on is noted as it's made ([`PressedEntries`]), and clicks
//! and drags go by that.

use std::collections::BTreeMap;

use bevy::{
    ecs::system::SystemParam,
    picking::{
        events::{PointerClick, PointerPress},
        hover::Hovered,
        pointer::PointerButton,
    },
    prelude::*,
};

use super::{
    carried::PickedItem,
    catalog::{CatalogPicks, clicks},
    page::{Looking, Page},
    search::ItemQuery,
};
use crate::{
    settings::PlayerSettings,
    ui::slot::{slot_badge, slot_fluid, slot_number},
    ui::{ItemSlot, PointerTravel, UiTheme, item_slot, screen::CloseScreens, scroll_panel},
};
use defaria_core::inventory::{Inventory, ItemStack, model::ItemData};
use defaria_core::{
    content::{Content, ItemState},
    player::LocalPlayer,
    settings::SortItems,
};

pub struct ListPlugin;

impl Plugin for ListPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ItemList>()
            .register_type::<ListEntry>()
            .register_type::<ListHeading>()
            .register_type::<ListFilter>()
            .register_type::<CatalogGroup>()
            .register_type::<OpensPage>()
            .init_resource::<PressedEntries>()
            .add_observer(note_press)
            // Not filling a list on a screen that's closed this frame.
            .configure_sets(Update, ListSystems.after(CloseScreens))
            // In Update, not just before the UI's own systems: an entry
            // spawned in PostUpdate draws faded for its first frame.
            .add_systems(Update, refresh_lists.in_set(ListSystems));
    }
}

/// Keeps item lists in step with what they show. Screens that spawn lists
/// in Update run before it, so a new list is filled on its first frame, and
/// it runs after screens close ([`CloseScreens`]).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ListSystems;

/// Whose inventory something on screen shows.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Owner {
    /// The local player's, whichever entity that is.
    LocalPlayer,
    /// The inventory on this entity, such as a chest.
    Entity(Entity),
}

impl Owner {
    /// The entity, with the local player being `player`.
    pub fn entity(self, player: Option<Entity>) -> Option<Entity> {
        match self {
            Self::LocalPlayer => player,
            Self::Entity(entity) => Some(entity),
        }
    }
}

/// What a list shows: an inventory, or the catalog of every item.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListSource {
    Catalog,
    Inventory(Owner),
}

/// A scrolling grid of entries, category headings and catalog groups.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[require(Hovered, HeldOrder)]
pub struct ItemList {
    pub source: ListSource,
}

/// On a list whose entries open their page beside it, which then goes by that:
/// what's picked is ringed while its page shows. On any other, the picked
/// item always is.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct OpensPage;

/// On the one entry the catalog has for an item that comes in several
/// variants: which item, by its first state, and how many of them match the
/// search. The entry is of the variant last picked, so it's clicked and
/// dragged as any other is, and the rest are on its page.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct CatalogGroup {
    pub kind: u32,
    pub count: usize,
}

/// On the corner of an entry for an item that comes in several variants.
pub(super) fn variants_badge(theme: &UiTheme, text: impl Into<String>) -> impl Bundle {
    slot_badge(
        theme,
        UiRect {
            left: px(-theme.slot_border),
            top: px(-theme.slot_border),
            ..UiRect::all(auto())
        },
        (),
        text,
        theme.slot_selected,
    )
}

/// Whether a list's entries aren't in the order they'd be sorted in now:
/// held in their places while the pointer is over it.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeldOrder(bool);

/// One entry of an [`ItemList`]: a kind of item, and how many (for the
/// catalog, one, standing for as many as you like).
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
pub struct ListEntry {
    pub source: ListSource,
    pub stack: ItemStack,
}

/// Two copies just alike aren't the same entry: what's asked of one is
/// asked of that copy.
impl PartialEq for ListEntry {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.stack.identical(&other.stack)
    }
}

/// What the entry each mouse button was last pressed on showed then.
#[derive(Resource, Debug, Default)]
pub struct PressedEntries([Option<ListEntry>; 3]);

impl PressedEntries {
    /// What `button` was pressed on, for a drag or click that began on an
    /// entry.
    pub fn get(&self, button: PointerButton) -> Option<&ListEntry> {
        self.0[button as usize].as_ref()
    }
}

fn note_press(
    press: On<PointerPress>,
    entries: Query<&ListEntry>,
    mut pressed: ResMut<PressedEntries>,
) {
    if let Ok(entry) = entries.get(press.entity) {
        pressed.0[press.button as usize] = Some(entry.clone());
    }
}

/// Clicks on lists' entries.
#[derive(SystemParam)]
pub struct EntryClicks<'w, 's> {
    entries: Query<'w, 's, &'static ListEntry>,
    pressed: Res<'w, PressedEntries>,
    travel: Res<'w, PointerTravel>,
}

impl EntryClicks<'_, '_> {
    /// The entry `click` is on, if it's on one with the left or right
    /// button. Not at the end of a drag that came back where it started,
    /// nor if the entry shows another kind than when it was pressed: the
    /// player didn't mean that one.
    pub fn clicked(&self, click: &PointerClick) -> Option<&ListEntry> {
        let entry = self.entries.get(click.entity).ok()?;
        let pressed = self.pressed.get(click.button)?;
        let same = pressed.source == entry.source && entry.stack.is(&pressed.stack);
        let counts = click.button != PointerButton::Middle && self.travel.is_click(click.button);
        (same && counts).then_some(entry)
    }
}

/// `list`, with `columns` slots in a row, taking what room is left in the
/// column it's in (more scroll), spawned under `parent`. `extra` goes on
/// the list's node. Returns the list.
pub fn item_list(
    parent: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    list: ItemList,
    columns: usize,
    extra: impl Bundle,
) -> Entity {
    let (slot, gap) = (theme.slot_size, theme.slot_gap);
    let width = columns as f32 * (slot + gap) - gap;
    scroll_panel(
        parent,
        theme,
        Node {
            width: px(width),
            height: percent(100),
            flex_wrap: FlexWrap::Wrap,
            align_content: AlignContent::FlexStart,
            column_gap: px(gap),
            row_gap: px(gap),
            ..default()
        },
        slot + gap,
        (list, ListFilter::default(), extra),
        |_| {},
    )
}

/// What an inventory's list shows: an entry per kind, sorted. By kind,
/// that's by item (unique items, one per copy, next to each other).
pub fn sorted_entries(content: &Content, inventory: &Inventory, sort: SortItems) -> Vec<ItemStack> {
    let mut entries = inventory.entries().to_vec();
    match sort {
        SortItems::Kind => entries.sort_by_key(|stack| stack.item),
        SortItems::Heaviest => entries.sort_by(|a, b| {
            (b.weight(content).total_cmp(&a.weight(content))).then(a.item.cmp(&b.item))
        }),
        // An inventory keeps its kinds in the order they came.
        SortItems::Newest => entries.reverse(),
    }
    entries
}

/// `wanted` in the order `there` has them, those it doesn't have last.
fn keep_places(wanted: &mut [ItemStack], there: &[ItemStack]) {
    wanted.sort_by_key(|stack| {
        let place = there.iter().position(|old| stack.is(old));
        place.unwrap_or(there.len())
    });
}

/// One heading's worth of a list: its category (`None` for items in none)
/// and its entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub category: Option<usize>,
    pub entries: Vec<ItemStack>,
}

/// `entries` (in the order they're in) under their categories, in the
/// categories' order, then those in none. Empty sections are left out.
pub fn sections(content: &Content, entries: Vec<ItemStack>) -> Vec<Section> {
    let other = content.categories.len();
    let mut sections: Vec<Section> = (0..other)
        .map(Some)
        .chain([None])
        .map(|category| Section {
            category,
            entries: Vec::new(),
        })
        .collect();
    for stack in entries {
        let category = content.item_of(stack.item).and_then(|item| item.category);
        sections[category.unwrap_or(other)].entries.push(stack);
    }
    sections.retain(|section| !section.entries.is_empty());
    sections
}

/// Whether a list shows headings: once there's a category to name.
fn headed(sections: &[Section]) -> bool {
    sections.len() > 1 || sections.iter().any(|section| section.category.is_some())
}

/// What a list shows of its items: those that match, all by default.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq, Eq)]
#[reflect(Component)]
pub struct ListFilter(#[reflect(ignore)] pub ItemQuery);

/// A category's heading in a list (or the line saying nothing matches).
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct ListHeading;

/// Every item state, each as a catalog entry, in item order.
pub fn catalog_entries(content: &Content) -> Vec<ItemStack> {
    (0..content.item_states.len() as u32)
        .map(|index| ItemStack {
            item: ItemState(index),
            data: ItemData::default(),
            count: 1,
        })
        .collect()
}

/// Fills new lists, and keeps inventories' lists in step with them.
fn refresh_lists(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    settings: Option<Res<PlayerSettings>>,
    picked: Res<PickedItem>,
    catalog: Res<CatalogPicks>,
    page: Res<Page>,
    player: Option<Single<Entity, With<LocalPlayer>>>,
    inventories: Query<Ref<Inventory>>,
    mut lists: Query<(
        Entity,
        Ref<ItemList>,
        Ref<ListFilter>,
        &Hovered,
        &mut HeldOrder,
        Option<&Children>,
        Has<OpensPage>,
    )>,
    mut entries: Query<(&mut ListEntry, &mut ItemSlot)>,
    groups: Query<&CatalogGroup>,
    mut headings: Query<&mut Text, With<ListHeading>>,
) {
    let player = player.map(|player| *player);
    let sort = (settings.as_ref()).map_or_else(SortItems::default, |s| s.0.sort_items);
    let sort_changed = settings.is_some_and(|settings| settings.is_changed());
    for (list, item_list, filter, hovered, mut held, children, with_page) in &mut lists {
        let carried = page.at == Looking::Carried || !with_page;
        let fresh = item_list.is_added() || filter.is_changed();
        let children: &[Entity] = children.map_or(&[], |c| &c[..]);
        let mut headings_wanted = true;
        let mut wanted = match item_list.source {
            ListSource::Catalog => {
                if !(fresh || catalog.is_changed()) {
                    continue;
                }
                catalog_entries(&content)
            }
            ListSource::Inventory(owner) => {
                let Some(inventory) = owner
                    .entity(player)
                    .and_then(|entity| inventories.get(entity).ok())
                else {
                    continue;
                };
                let settle = held.0 && !hovered.get();
                let changed = inventory.is_changed() || picked.is_changed() || page.is_changed();
                if !(changed || fresh || sort_changed || settle) {
                    continue;
                }
                headings_wanted = sort == SortItems::Kind;
                let mut sorted = sorted_entries(&content, &inventory, sort);
                let hold = hovered.get() && !headings_wanted && !fresh && !sort_changed;
                if hold {
                    let there: Vec<ItemStack> = children
                        .iter()
                        .filter_map(|&child| entries.get(child).ok())
                        .map(|(entry, _)| entry.stack.clone())
                        .collect();
                    let unheld = sorted.clone();
                    keep_places(&mut sorted, &there);
                    held.set_if_neq(HeldOrder(sorted != unheld));
                } else {
                    held.set_if_neq(HeldOrder(false));
                }
                sorted
            }
        };
        wanted.retain(|stack| filter.0.matches_stack(&content, stack));
        let grouped = if headings_wanted {
            sections(&content, wanted)
        } else {
            let all = Section {
                category: None,
                entries: wanted,
            };
            Vec::from_iter((!all.entries.is_empty()).then_some(all))
        };
        let headed = headings_wanted && headed(&grouped);
        // A filter that leaves nothing says so, in a heading.
        let nothing = grouped.is_empty() && !filter.0.is_empty();
        // What's there now, to reuse in order.
        let spare: Vec<Entity> = children
            .iter()
            .copied()
            .filter(|&e| entries.contains(e) && !groups.contains(e))
            .collect();
        let mut spare_entries = spare.into_iter();
        let mut spare_groups: BTreeMap<u32, Entity> = (children.iter())
            .filter_map(|&e| Some((groups.get(e).ok()?.kind, e)))
            .collect();
        let spare: Vec<Entity> = children
            .iter()
            .copied()
            .filter(|&e| headings.contains(e))
            .collect();
        let mut spare_headings = spare.into_iter();
        let source = item_list.source;
        let mut order = Vec::new();
        let mut heading = |name: &str, commands: &mut Commands| match spare_headings.next() {
            Some(heading) => {
                if let Ok(mut text) = headings.get_mut(heading)
                    && text.0 != name
                {
                    text.0 = name.to_owned();
                }
                heading
            }
            None => commands.spawn(list_heading(&theme, name)).id(),
        };
        if nothing {
            order.push(heading("No items match", &mut commands));
        }
        for section in grouped {
            if headed {
                let name = section
                    .category
                    .and_then(|index| content.categories.get(index))
                    .map_or("Other", |category| category.name.as_str());
                order.push(heading(name, &mut commands));
            }
            // Filtering preserves the order of each item's contiguous states.
            // Inventories always expose each stack, including unique copies.
            let of_catalog = source == ListSource::Catalog;
            let mut stacks = section.entries.into_iter();
            while let Some(stack) = stacks.next() {
                if of_catalog {
                    let kind = |stack: &ItemStack| content.item_states[stack.item.0 as usize].item;
                    let item = kind(&stack);
                    let rest = (stacks.as_slice().iter())
                        .take_while(|s| kind(s) == item)
                        .count();
                    if rest > 0 {
                        let mut all = vec![stack];
                        all.extend(stacks.by_ref().take(rest));
                        let Some(stack) = catalog.shown(&content, &all) else {
                            continue;
                        };
                        let group = CatalogGroup {
                            kind: content.items[item].first_state,
                            count: all.len(),
                        };
                        let slot = ItemSlot {
                            note: Some(format!(
                                "{} variants\n{}",
                                group.count,
                                clicks(&content, &stack)
                            )),
                            ..entry_slot(&content, source, &stack)
                        };
                        // Its own again, if it's there, as it may be under
                        // the pointer. The badge says how many, so another
                        // number of them is another tile.
                        let there = spare_groups
                            .get(&group.kind)
                            .copied()
                            .filter(|&e| groups.get(e) == Ok(&group));
                        let entry = ListEntry { source, stack };
                        order.push(match there {
                            Some(entity) => {
                                spare_groups.remove(&group.kind);
                                if let Ok((mut shown, mut is)) = entries.get_mut(entity) {
                                    is.set_if_neq(slot);
                                    shown.set_if_neq(entry);
                                }
                                entity
                            }
                            None => commands
                                .spawn((group, entry, item_slot(&theme, slot)))
                                .with_child(variants_badge(&theme, format!("+{}", group.count)))
                                .id(),
                        });
                        continue;
                    }
                }
                let note = of_catalog.then(|| clicks(&content, &stack));
                let selected = !of_catalog && carried && picked.is(&stack);
                let new_slot = ItemSlot {
                    selected,
                    explained: selected && with_page,
                    note,
                    ..entry_slot(&content, source, &stack)
                };
                let entry = match spare_entries.next() {
                    Some(entity) => {
                        if let Ok((mut entry, mut slot)) = entries.get_mut(entity) {
                            slot.set_if_neq(new_slot);
                            entry.set_if_neq(ListEntry { source, stack });
                        }
                        entity
                    }
                    None => commands
                        .spawn((ListEntry { source, stack }, item_slot(&theme, new_slot)))
                        .id(),
                };
                order.push(entry);
            }
        }
        drop(heading);
        for unused in (spare_entries.chain(spare_headings)).chain(spare_groups.into_values()) {
            commands.entity(unused).despawn();
        }
        if order != children {
            commands.entity(list).replace_children(&order);
        }
    }
}

/// A category's heading, on a line of its own.
fn list_heading(theme: &UiTheme, name: &str) -> impl Bundle {
    (
        ListHeading,
        Text::new(name),
        theme.text_font(),
        TextColor(theme.text_dim),
        Node {
            width: percent(100),
            ..default()
        },
    )
}

/// What an entry's slot shows.
pub(super) fn entry_slot(content: &Content, source: ListSource, stack: &ItemStack) -> ItemSlot {
    ItemSlot {
        count: shown_count(source, stack),
        fluid: slot_fluid(content, stack),
        durability: defaria_core::durability::durability(content, stack),
        number: slot_number(content, stack),
        packed: stack.data.packed.clone(),
        missing: stack.data.missing_name(),
        ..ItemSlot::item(stack.item)
    }
}

/// The count an entry shows: none for the catalog's.
fn shown_count(source: ListSource, stack: &ItemStack) -> u32 {
    match source {
        ListSource::Catalog => 1,
        ListSource::Inventory(_) => stack.count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::fixture;

    #[test]
    fn an_inventory_lists_sorted_by_item() {
        let content = fixture();
        let item = |id| content.default_item(id).unwrap();
        let mut inventory = Inventory::new();
        for (id, count) in [
            ("fixture:lamp", 3),
            ("fixture:glass", 5),
            ("fixture:pickaxe", 2),
        ] {
            inventory.add(content, ItemStack::new(item(id), count));
        }
        let sorted: Vec<(ItemState, u32)> = sorted_entries(content, &inventory, SortItems::Kind)
            .iter()
            .map(|stack| (stack.item, stack.count))
            .collect();
        let mut expected = vec![
            (item("fixture:lamp"), 3),
            (item("fixture:glass"), 5),
            (item("fixture:pickaxe"), 1),
            (item("fixture:pickaxe"), 1),
        ];
        expected.sort();
        assert_eq!(sorted, expected);
        assert_eq!(catalog_entries(content).len(), content.item_states.len());
    }

    /// By weight, what weighs the most in all comes first; by newest, the
    /// kind that came last. Held, they keep the places they had, with what's
    /// new at the end.
    #[test]
    fn an_inventory_sorts_by_weight_and_by_how_new() {
        let content = fixture();
        let item = |id| content.default_item(id).unwrap();
        let (stone, glass, lamp) = (
            item("fixture:stone"),
            item("fixture:glass"),
            item("fixture:lamp"),
        );
        let mut inventory = Inventory::new();
        for (item, count) in [(glass, 1), (stone, 90), (lamp, 2)] {
            inventory.add(content, ItemStack::new(item, count));
        }
        let order = |inventory: &Inventory, sort| -> Vec<ItemState> {
            let sorted = sorted_entries(content, inventory, sort);
            sorted.iter().map(|stack| stack.item).collect()
        };
        assert_eq!(order(&inventory, SortItems::Heaviest)[0], stone);
        assert_eq!(order(&inventory, SortItems::Newest), [lamp, stone, glass]);
        // More of what's there already doesn't make it new.
        inventory.add(content, ItemStack::new(glass, 5));
        assert_eq!(order(&inventory, SortItems::Newest), [lamp, stone, glass]);

        let there = sorted_entries(content, &inventory, SortItems::Newest);
        inventory.remove(stone, 90);
        let planks = item("fixture:planks");
        inventory.add(content, ItemStack::new(planks, 1));
        let mut held = sorted_entries(content, &inventory, SortItems::Newest);
        assert_eq!(held[0].item, planks);
        keep_places(&mut held, &there);
        let held: Vec<ItemState> = held.iter().map(|stack| stack.item).collect();
        assert_eq!(held, [lamp, glass, planks]);
    }

    #[test]
    fn lists_are_grouped_by_category_in_order() {
        let content = fixture();
        let grouped = sections(content, catalog_entries(content));
        let names: Vec<&str> = grouped
            .iter()
            .map(|section| {
                section
                    .category
                    .map_or("Other", |index| content.categories[index].name.as_str())
            })
            .collect();
        assert_eq!(
            names,
            [
                "Natural",
                "Materials",
                "Building",
                "Lighting",
                "Machines",
                "Tools"
            ]
        );
        // Every item, once, in item order within each.
        let total: usize = grouped.iter().map(|section| section.entries.len()).sum();
        assert_eq!(total, content.item_states.len());
        assert!(grouped.iter().all(|section| {
            section
                .entries
                .windows(2)
                .all(|pair| pair[0].item < pair[1].item)
        }));
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        assert!(grouped[5].entries.iter().any(|stack| stack.item == pickaxe));
        // An inventory's few: only their sections.
        let stone = content.default_item("fixture:stone").unwrap();
        let grouped = sections(content, vec![ItemStack::new(stone, 4)]);
        assert_eq!(grouped.len(), 1);
        assert_eq!(
            grouped[0].category,
            content.item("fixture:stone").unwrap().category
        );
    }
}
