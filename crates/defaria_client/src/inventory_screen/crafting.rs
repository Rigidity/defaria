//! Crafting on the inventory screen, in survival: every hand recipe as a
//! slot showing what it makes, and the queue of what's being made (see
//! `defaria_core::crafting`; the server runs the queue).
//!
//! - The recipes stay in one order (by their item's category, then item),
//!   so they don't move about as what the player carries changes. One the
//!   player can't make is faded; hovering one says what it takes, how
//!   much of each they have, and what will be made first.
//! - **Left click** crafts one, **right click** five, **Shift** as many as
//!   the inventory allows. Missing ingredients that other hand recipes
//!   make are made first.
//! - The search box narrows the recipes as it does the item lists, by
//!   what they make.
//! - The queue, under the recipes, shows each job's item, how many are to
//!   come and, on the first, how far along it is. **Left click** cancels
//!   the last one asked for, **Shift** or **right click** the whole job;
//!   what they took comes back.
//! - With the screen closed, a small copy of the queue's first job shows
//!   beside the hotbar while anything is queued.

use std::collections::BTreeMap;

use bevy::{
    picking::{events::PointerClick, hover::Hovered, pointer::PointerButton},
    prelude::*,
};

use super::{
    list::{COLUMNS, ListFilter, ListSystems},
    screen::InventoryScreen,
};
use crate::{
    hotbar_ui::BOTTOM,
    net::{FromServer, ToServer},
    session::GameState,
    ui::{
        Bar, ItemSlot, OwnTooltip, PointerTravel, Tooltip, UiTheme, bar, item_slot, scroll_panel,
    },
};
use defaria_core::{
    content::{Content, ItemState, Recipe, RecipeInput},
    crafting::{self, CraftView, Craftable, MAX_REQUEST, craftable_items, input_name},
    inventory::Inventory,
    net::{ClientMessage, ServerMessage},
    network::TICKS_PER_SECOND,
    player::LocalPlayer,
};

/// The recipes' rows that show at once; more scroll.
pub const RECIPE_ROWS: usize = 2;
/// How many a right click crafts.
pub const CRAFT_BATCH: u32 = 5;

pub struct CraftingPlugin;

impl Plugin for CraftingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CraftQueue>()
            .register_type::<RecipeGrid>()
            .register_type::<RecipeEntry>()
            .register_type::<QueueRow>()
            .register_type::<QueueSlot>()
            .add_observer(click_recipe)
            .add_observer(click_queue)
            .add_systems(Startup, spawn_hud)
            .add_systems(OnEnter(GameState::Playing), clear_queue)
            .add_systems(
                Update,
                (
                    take_queue,
                    refresh_recipes.in_set(ListSystems),
                    describe_recipes.after(ListSystems),
                    (show_queue, fill_queue).chain().after(take_queue),
                    (show_time_left, show_hud).after(take_queue),
                ),
            );
    }
}

/// The player's crafting queue, as the server last said.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct CraftQueue(pub Vec<CraftView>);

/// The grid of hand recipes; its children are [`RecipeEntry`]s.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(ListFilter)]
pub struct RecipeGrid;

/// One hand recipe in the grid: what it makes, and whether the player can.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct RecipeEntry {
    /// The recipe's id.
    pub recipe: String,
    /// Whether the player can make it, and whether making it makes
    /// ingredients first.
    pub craftable: bool,
    pub intermediates: bool,
}

/// The row showing the queue.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct QueueRow;

/// A job in the queue's row, by its number.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct QueueSlot(pub u32);

/// The bar under the first job's slot, showing how far along it is.
#[derive(Component, Debug, Clone, Copy)]
struct QueueProgress;

/// The line saying the queue is empty.
#[derive(Component, Debug, Clone, Copy)]
struct QueueHint;

/// The "Crafting" heading's right side: how long the queue has left.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct TimeLeft;

/// The queue's first job beside the hotbar, while the screen is closed.
#[derive(Component, Debug, Clone, Copy)]
struct CraftingHud;

/// The job slots the queue's row shows; more are counted after them.
pub const QUEUE_SHOWN: usize = COLUMNS - 1;

/// Height of a queued job's progress bar.
const PROGRESS_HEIGHT: f32 = 6.0;

fn take_queue(mut from_server: MessageReader<FromServer>, mut queue: ResMut<CraftQueue>) {
    for FromServer(message) in from_server.read() {
        if let ServerMessage::Crafting(views) = message {
            queue.set_if_neq(CraftQueue(views.clone()));
        }
    }
}

/// A new world starts with nothing queued, until the server says.
fn clear_queue(mut queue: ResMut<CraftQueue>) {
    queue.set_if_neq(CraftQueue::default());
}

/// The crafting section, for the inventory screen in survival: a heading,
/// the recipes and the queue.
pub fn crafting_section(panel: &mut ChildSpawnerCommands, theme: &UiTheme) {
    panel.spawn(super::screen::heading(
        theme,
        "Crafting",
        (
            TimeLeft,
            Text::default(),
            theme.text_font(),
            TextColor(theme.text_dim),
        ),
        0.0,
    ));
    let (slot, gap) = (theme.slot_size, theme.slot_gap);
    let width = COLUMNS as f32 * slot + (COLUMNS - 1) as f32 * gap;
    let height = RECIPE_ROWS as f32 * slot + (RECIPE_ROWS - 1) as f32 * gap;
    scroll_panel(
        panel,
        theme,
        Node {
            width: px(width),
            height: px(height),
            flex_wrap: FlexWrap::Wrap,
            align_content: AlignContent::FlexStart,
            column_gap: px(gap),
            row_gap: px(gap),
            ..default()
        },
        slot + gap,
        (Name::new("Recipes"), RecipeGrid),
        |_| {},
    );
    panel
        .spawn((
            Name::new("Crafting queue"),
            QueueRow,
            Node {
                height: px(slot + PROGRESS_HEIGHT + 2.0),
                column_gap: px(gap),
                align_items: AlignItems::FlexStart,
                ..default()
            },
        ))
        .with_children(|row| {
            row.spawn((
                QueueHint,
                Text::new("Nothing queued: click a recipe to craft it."),
                theme.text_font(),
                TextColor(theme.text_dim),
                Node {
                    align_self: AlignSelf::Center,
                    ..default()
                },
            ));
        });
}

/// What the grid shows, in order: a slot for each hand recipe that makes
/// an item the filter matches, by the item's category, then the item, then
/// load order. Of a templated recipe's combinations (a pickaxe of each
/// rock and wood), only those the player can make show, or, if they can
/// make none, the first, faded.
fn shown_recipes(
    content: &Content,
    filter: &ListFilter,
    have: &BTreeMap<ItemState, u32>,
) -> Vec<(RecipeEntry, ItemSlot)> {
    // Each template's matching recipes, in load order.
    let mut groups: Vec<(&str, Vec<(usize, &Recipe, ItemState, u32, Craftable)>)> = Vec::new();
    for (order, recipe) in content.hand_recipes().enumerate() {
        let Some((item, count)) = recipe.item_outputs().next() else {
            continue;
        };
        if !filter.0.matches(content, item) {
            continue;
        }
        let craftable = crafting::craftable(content, have, recipe);
        let shown = (order, recipe, item, count, craftable);
        match groups
            .iter_mut()
            .find(|(template, _)| *template == recipe.template())
        {
            Some((_, recipes)) => recipes.push(shown),
            None => groups.push((recipe.template(), vec![shown])),
        }
    }
    let mut shown: Vec<_> = groups
        .into_iter()
        .flat_map(|(_, recipes)| {
            let can: Vec<_> = recipes
                .iter()
                .copied()
                .filter(|&(.., craftable)| craftable != Craftable::No)
                .collect();
            if can.is_empty() {
                recipes.into_iter().take(1).collect()
            } else {
                can
            }
        })
        .collect();
    let category = |item: ItemState| {
        content
            .item_of(item)
            .and_then(|item| item.category)
            .unwrap_or(usize::MAX)
    };
    shown.sort_by_key(|&(order, _, item, ..)| (category(item), item, order));
    shown
        .into_iter()
        .map(|(_, recipe, item, count, craftable)| {
            let entry = RecipeEntry {
                recipe: recipe.id.clone(),
                craftable: craftable != Craftable::No,
                intermediates: craftable == Craftable::WithIntermediates,
            };
            let slot = ItemSlot {
                item: Some(item),
                count,
                faded: craftable == Craftable::No,
                ..default()
            };
            (entry, slot)
        })
        .collect()
}

/// Fills new grids, and keeps them in step with what the player carries
/// and the search.
fn refresh_recipes(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    grids: Query<(Entity, Ref<ListFilter>, Option<&Children>), With<RecipeGrid>>,
    mut entries: Query<(&mut RecipeEntry, &mut ItemSlot)>,
) {
    let Some(inventory) = player else {
        return;
    };
    for (grid, filter, children) in &grids {
        let fresh = filter.is_changed() || content.is_changed();
        if !fresh && !inventory.is_changed() {
            continue;
        }
        let have = craftable_items(&inventory);
        let wanted = shown_recipes(&content, &filter, &have);
        let children: Vec<Entity> = children.map(|c| c.to_vec()).unwrap_or_default();
        let same = children.len() == wanted.len()
            && children.iter().zip(&wanted).all(|(&child, (entry, _))| {
                entries
                    .get(child)
                    .is_ok_and(|(there, _)| there.recipe == entry.recipe)
            });
        if same {
            for (&child, (entry, slot)) in children.iter().zip(wanted) {
                if let Ok((mut there, mut there_slot)) = entries.get_mut(child) {
                    there.set_if_neq(entry);
                    there_slot.set_if_neq(slot);
                }
            }
            continue;
        }
        for child in children {
            commands.entity(child).despawn();
        }
        commands.entity(grid).with_children(|grid| {
            if wanted.is_empty() {
                grid.spawn((
                    Text::new("No recipes match."),
                    theme.text_font(),
                    TextColor(theme.text_dim),
                ));
            }
            for (entry, slot) in wanted {
                grid.spawn((
                    Name::new("Recipe"),
                    entry,
                    OwnTooltip,
                    item_slot(&theme, slot),
                ));
            }
        });
    }
}

/// Seconds, for people: tenths under ten.
fn seconds(ticks: u32) -> String {
    let seconds = ticks as f32 / TICKS_PER_SECOND as f32;
    if seconds < 10.0 {
        let text = format!("{seconds:.1}");
        format!("{} s", text.trim_end_matches(".0"))
    } else {
        format!("{} s", seconds.round())
    }
}

/// How many of `recipe` the player can make, with what's made first, up to
/// [`MAX_REQUEST`].
fn most(content: &Content, have: &BTreeMap<ItemState, u32>, recipe: &Recipe) -> u32 {
    crafting::plan(content, have, recipe, MAX_REQUEST).units
}

/// What hovering a recipe says: what it makes and in how long, each
/// ingredient with how many the player has, and the clicks.
pub fn describe(content: &Content, inventory: &Inventory, recipe: &Recipe) -> String {
    let have = craftable_items(inventory);
    let mut lines = Vec::new();
    let made: Vec<String> = recipe
        .item_outputs()
        .map(|(item, count)| {
            let name = content.item_name(item).unwrap_or_default();
            if count > 1 {
                format!("{count} {name}")
            } else {
                name.to_owned()
            }
        })
        .collect();
    lines.push(format!("{} ({})", made.join(", "), seconds(recipe.ticks)));
    let plan = crafting::plan(content, &have, recipe, 1);
    for input in &recipe.inputs {
        let RecipeInput::Item { items, count } = input else {
            continue;
        };
        let held = crafting::held(&have, input);
        let name = input_name(content, items);
        let note = if held >= *count {
            String::new()
        } else if plan.units > 0 && held == 0 {
            ", made first".to_owned()
        } else if plan.units > 0 {
            ", the rest made first".to_owned()
        } else {
            format!(", {} missing", count - held)
        };
        lines.push(format!("  {count} {name} (have {held}{note})"));
    }
    let most = most(content, &have, recipe);
    if most == 0 {
        lines.push("Can't be made from what you carry".to_owned());
    } else {
        let more = if most >= MAX_REQUEST {
            format!("{MAX_REQUEST}+")
        } else {
            most.to_string()
        };
        lines.push(format!(
            "Can make {more}: click 1, right click {CRAFT_BATCH}, Shift all"
        ));
    }
    lines.join("\n")
}

/// Keeps the hovered recipe's tooltip up to date.
fn describe_recipes(
    content: Res<Content>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    mut entries: Query<(Ref<RecipeEntry>, Ref<Hovered>, Ref<ItemSlot>, &mut Tooltip)>,
) {
    let Some(inventory) = player else {
        return;
    };
    for (entry, hovered, slot, mut tooltip) in &mut entries {
        if !hovered.get() {
            continue;
        }
        let stale = hovered.is_changed()
            || entry.is_changed()
            || slot.is_changed()
            || inventory.is_changed()
            || content.is_changed();
        if !stale {
            continue;
        }
        let Some(recipe) = content.recipe(&entry.recipe) else {
            continue;
        };
        let text = describe(&content, &inventory, recipe);
        if tooltip.0 != text {
            tooltip.0 = text;
        }
    }
}

/// How many a click on a recipe crafts.
fn craft_count(button: PointerButton, shift: bool) -> Option<u32> {
    match (button, shift) {
        (PointerButton::Middle, _) => None,
        (_, true) => Some(MAX_REQUEST),
        (PointerButton::Secondary, _) => Some(CRAFT_BATCH),
        (PointerButton::Primary, _) => Some(1),
    }
}

fn shift(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
}

fn click_recipe(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    entries: Query<&RecipeEntry>,
    travel: Res<PointerTravel>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(entry) = entries.get(click.entity) else {
        return;
    };
    if !travel.is_click() {
        return;
    }
    let Some(count) = craft_count(click.button, shift(&keys)) else {
        return;
    };
    to_server.write(ToServer(ClientMessage::Craft {
        recipe: entry.recipe.clone(),
        count,
    }));
}

fn click_queue(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    slots: Query<&QueueSlot>,
    travel: Res<PointerTravel>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(&QueueSlot(job)) = slots.get(click.entity) else {
        return;
    };
    if !travel.is_click() || click.button == PointerButton::Middle {
        return;
    }
    let all = shift(&keys) || click.button == PointerButton::Secondary;
    to_server.write(ToServer(ClientMessage::CancelCraft { job, all }));
}

/// What a queued job's slot says when hovered.
fn describe_job(content: &Content, view: &CraftView, first: bool) -> String {
    let name = |item| content.item_name(item).unwrap_or_default();
    let mut lines = vec![format!("{} {} to come", view.count, name(view.item))];
    if first {
        if view.blocked {
            lines.push("Waiting for room in your inventory".to_owned());
        } else if view.making != view.item {
            lines.push(format!("Making {} first", name(view.making)));
        }
    }
    lines.push(format!("{} left", seconds(view.ticks_left)));
    lines.push("Click: cancel one, right click or Shift: cancel all".to_owned());
    lines.join("\n")
}

/// A job in a queue's row: its slot (its item and how many are to
/// come) with a progress bar under it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct QueueHolder(u32);

/// The count of jobs past those a row shows.
#[derive(Component, Debug, Clone, Copy)]
struct QueueMore;

fn queue_slot(theme: &UiTheme, id: u32, pickable: Pickable) -> impl Bundle {
    (
        QueueHolder(id),
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            ..default()
        },
        children![
            (
                QueueSlot(id),
                OwnTooltip,
                pickable,
                item_slot(theme, ItemSlot::default())
            ),
            (
                QueueProgress,
                bar(
                    theme,
                    Bar {
                        fraction: 0.0,
                        color: theme.progress,
                        vertical: false,
                    },
                    theme.slot_size,
                    PROGRESS_HEIGHT,
                ),
            )
        ],
    )
}

/// The fraction of its current step a job has done.
fn fraction(view: &CraftView) -> f32 {
    if view.total == 0 {
        0.0
    } else {
        view.ticks as f32 / view.total as f32
    }
}

/// Keeps the jobs the queue's rows (on the screen and beside the hotbar)
/// show in step with the queue: a slot for each of the first
/// [`QUEUE_SHOWN`], and how many more.
fn show_queue(
    mut commands: Commands,
    theme: Res<UiTheme>,
    queue: Res<CraftQueue>,
    rows: Query<(Entity, Ref<QueueRow>, Option<&Children>, Has<Pickable>)>,
    holders: Query<&QueueHolder>,
    mores: Query<(), With<QueueMore>>,
    mut hints: Query<&mut Node, With<QueueHint>>,
) {
    for (row, added, children, unpickable) in &rows {
        if !queue.is_changed() && !added.is_added() {
            continue;
        }
        let children: Vec<Entity> = children.map(|c| c.to_vec()).unwrap_or_default();
        let shown = &queue.0[..queue.0.len().min(QUEUE_SHOWN)];
        let there: Vec<u32> = children
            .iter()
            .filter_map(|&child| holders.get(child).ok().map(|holder| holder.0))
            .collect();
        let wanted: Vec<u32> = shown.iter().map(|view| view.id).collect();
        let more = queue.0.len() - shown.len();
        for &child in &children {
            if let Ok(mut node) = hints.get_mut(child) {
                let display = if queue.0.is_empty() {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != display {
                    node.display = display;
                }
            }
            let stale_holder = holders.contains(child) && there != wanted;
            if stale_holder || mores.contains(child) {
                commands.entity(child).despawn();
            }
        }
        commands.entity(row).with_children(|row| {
            if there != wanted {
                for &id in &wanted {
                    // The hotbar's copy is only to look at.
                    let pickable = if unpickable {
                        Pickable::IGNORE
                    } else {
                        Pickable::default()
                    };
                    row.spawn(queue_slot(&theme, id, pickable));
                }
            }
            if more > 0 {
                row.spawn((
                    QueueMore,
                    Text::new(format!("+{more}")),
                    theme.text_font(),
                    TextColor(theme.text_dim),
                    Node {
                        align_self: AlignSelf::Center,
                        ..default()
                    },
                ));
            }
        });
    }
}

/// Fills each job's slot and progress bar from the queue.
fn fill_queue(
    theme: Res<UiTheme>,
    content: Res<Content>,
    queue: Res<CraftQueue>,
    mut slots: Query<(Ref<QueueSlot>, &mut ItemSlot, &mut Tooltip)>,
    mut bars: Query<(&ChildOf, &mut Bar, &mut Visibility), With<QueueProgress>>,
    holders: Query<&QueueHolder>,
) {
    let first = queue.0.first().map(|view| view.id);
    for (slot, mut item_slot, mut tooltip) in &mut slots {
        if !queue.is_changed() && !slot.is_added() {
            continue;
        }
        let Some(view) = queue.0.iter().find(|view| view.id == slot.0) else {
            continue;
        };
        item_slot.set_if_neq(ItemSlot {
            item: Some(view.item),
            count: view.count,
            ..default()
        });
        let text = describe_job(&content, view, first == Some(view.id));
        if tooltip.0 != text {
            tooltip.0 = text;
        }
    }
    for (parent, mut bar, mut visibility) in &mut bars {
        let Ok(holder) = holders.get(parent.parent()) else {
            continue;
        };
        let Some(view) = queue.0.iter().find(|view| view.id == holder.0) else {
            continue;
        };
        let running = first == Some(view.id);
        bar.set_if_neq(Bar {
            fraction: if running { fraction(view) } else { 0.0 },
            color: if view.blocked {
                theme.slot_selected
            } else {
                theme.progress
            },
            vertical: false,
        });
        visibility.set_if_neq(if running {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// The heading's line: how long everything queued has left.
fn show_time_left(queue: Res<CraftQueue>, mut labels: Query<(Ref<TimeLeft>, &mut Text)>) {
    let ticks: u32 = queue.0.iter().map(|view| view.ticks_left).sum();
    let text = if queue.0.is_empty() {
        String::new()
    } else {
        format!("{} left", seconds(ticks))
    };
    for (label, mut line) in &mut labels {
        if (queue.is_changed() || label.is_added()) && line.0 != text {
            line.0.clone_from(&text);
        }
    }
}

/// The queue's first job beside the hotbar, while the screen is closed.
fn spawn_hud(mut commands: Commands, theme: Res<UiTheme>) {
    commands
        .spawn((
            Name::new("Crafting"),
            CraftingHud,
            Node {
                position_type: PositionType::Absolute,
                left: px(BOTTOM),
                // Level with the hotbar's slots' bottom edge, growing up.
                bottom: px(BOTTOM),
                padding: UiRect::all(px(theme.slot_gap)),
                ..default()
            },
            BackgroundColor(theme.backdrop),
            Visibility::Hidden,
            Pickable::IGNORE,
        ))
        .with_children(|hud| {
            hud.spawn((
                QueueRow,
                Node {
                    column_gap: px(theme.slot_gap),
                    align_items: AlignItems::FlexStart,
                    ..default()
                },
                Pickable::IGNORE,
            ));
        });
}

/// Shows the hotbar's copy of the queue while something's queued, the
/// game is being played and the inventory is closed.
fn show_hud(
    queue: Res<CraftQueue>,
    state: Option<Res<State<GameState>>>,
    screens: Query<(), With<InventoryScreen>>,
    mut huds: Query<&mut Visibility, With<CraftingHud>>,
) {
    let playing = state.is_some_and(|state| *state.get() == GameState::Playing);
    let wanted = if playing && !queue.0.is_empty() && screens.is_empty() {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for mut visibility in &mut huds {
        visibility.set_if_neq(wanted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{content::fixture, inventory::ItemStack};

    /// The tooltip says what a recipe makes, what it takes and how many
    /// of each the player has, and how many they can make.
    #[test]
    fn a_recipe_says_what_it_takes() {
        let content = fixture();
        let log = content
            .item("fixture:log")
            .unwrap()
            .state(&[("wood", "fixture:oak")])
            .unwrap();
        let stone = content.default_item("fixture:stone").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(log, 3));
        inventory.add(content, ItemStack::new(stone, 7));
        let pickaxe = content
            .recipe("fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]")
            .unwrap();
        let text = describe(content, &inventory, pickaxe);
        assert_eq!(
            text,
            "Stone Pickaxe (1 s)\n  \
             3 Stone (have 7)\n  \
             2 Oak Stick (have 0, made first)\n\
             Can make 2: click 1, right click 5, Shift all"
        );
        let text = describe(content, &Inventory::new(), pickaxe);
        assert!(text.contains("3 Stone (have 0, 3 missing)"), "{text}");
        assert!(
            text.ends_with("Can't be made from what you carry"),
            "{text}"
        );
    }

    #[test]
    fn seconds_read_well() {
        assert_eq!(seconds(10), "0.5 s");
        assert_eq!(seconds(20), "1 s");
        assert_eq!(seconds(240), "12 s");
    }

    #[test]
    fn clicks_craft_one_five_or_all() {
        assert_eq!(craft_count(PointerButton::Primary, false), Some(1));
        assert_eq!(
            craft_count(PointerButton::Secondary, false),
            Some(CRAFT_BATCH)
        );
        assert_eq!(craft_count(PointerButton::Primary, true), Some(MAX_REQUEST));
        assert_eq!(craft_count(PointerButton::Middle, false), None);
    }
}
