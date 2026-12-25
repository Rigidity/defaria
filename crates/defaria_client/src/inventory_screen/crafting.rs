//! Crafting on the inventory screen, in survival: every hand recipe as a
//! slot showing what it makes, and the queue of what's being made (see
//! `defaria_core::crafting`; the server runs the queue).
//!
//! - The recipes stay in one order (by their item's category, then item),
//!   so they don't move about as what the player carries changes, and
//!   hold still while the pointer is over them, so clicking again crafts
//!   the same recipe. One the
//!   player can't make is faded; hovering one says what it takes, how
//!   much of each they have, and what will be made first.
//! - **Left click** crafts one, **right click** five, **Shift** as many as
//!   the inventory allows (of a unique item, such as a pickaxe, ten). Missing ingredients that other hand recipes
//!   make are made first.
//! - The search box narrows the recipes as it does the item lists, by
//!   what they make.
//! - The queue, under the recipes, shows each job's item, how many are to
//!   come and, on the first, how far along it is. **Left click** cancels
//!   the last one asked for, **Shift** or **right click** the whole job;
//!   what they took comes back.
//! - With the screen closed, a small copy of the queue's first job (and
//!   how many more) shows beside the hotbar while anything is queued.
//! - While the first job waits for room in the inventory, its bar turns
//!   gold and the heading says so.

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
    machine_screen::shift,
    net::{FromServer, ToServer},
    session::GameState,
    ui::{
        Bar, ItemSlot, OwnTooltip, PointerTravel, Tooltip, UiTheme, bar, item_slot, scroll_panel,
    },
};
use defaria_core::{
    content::{Content, ItemOutput, ItemState, Recipe, RecipeInput},
    crafting::{self, CraftView, Craftable, MAX_REQUEST, craftable_items, input_name},
    inventory::{Inventory, model::is_unique},
    net::{ClientMessage, ServerMessage},
    network::TICKS_PER_SECOND,
    player::LocalPlayer,
    recipe_knowledge::Known,
};

/// The recipes' rows that show at once; more scroll.
pub const RECIPE_ROWS: usize = 2;
/// How many a right click crafts.
pub const CRAFT_BATCH: u32 = 5;
/// The most Shift crafts of a unique item (a pickaxe), each its own entry
/// in the inventory.
pub const UNIQUE_BATCH: u32 = 10;

pub struct CraftingPlugin;

impl Plugin for CraftingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CraftQueue>()
            .init_resource::<KnownByServer>()
            .register_type::<RecipeGrid>()
            .register_type::<RecipeEntry>()
            .register_type::<QueueRow>()
            .register_type::<QueueSlot>()
            .add_observer(click_recipe)
            .add_observer(click_queue)
            .add_systems(Startup, spawn_hud)
            .add_systems(OnEnter(GameState::Playing), (clear_queue, clear_known))
            .add_systems(
                Update,
                (
                    take_queue,
                    take_known.before(ListSystems),
                    refresh_recipes.in_set(ListSystems),
                    describe_recipes.after(ListSystems),
                    // After the screen spawns (`ListSystems` comes after
                    // it), so it opens showing the queue.
                    (show_queue, fill_queue)
                        .chain()
                        .after(take_queue)
                        .after(ListSystems),
                    (show_time_left, show_hud)
                        .after(take_queue)
                        .after(ListSystems),
                ),
            );
    }
}

/// The recipes the player knows, as the server last said
/// (`recipe_knowledge`); `None` until it has, when every recipe shows.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct KnownByServer(pub Option<std::collections::BTreeSet<String>>);

impl KnownByServer {
    /// What crafting may use: what's known, or all before the server says.
    pub fn known(&self) -> Known<'_> {
        self.0.as_ref().map_or(Known::All, Known::Only)
    }
}

/// The player's crafting queue, as the server last said.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct CraftQueue(pub Vec<CraftView>);

/// The grid of hand recipes; its children are [`RecipeEntry`]s.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
#[require(ListFilter, Hovered)]
pub struct RecipeGrid {
    /// Whether the tiles it shows aren't those it would lay out now: held
    /// while the pointer is over it, laid out afresh once it leaves.
    pub stale: bool,
}

/// One hand recipe in the grid, by its id. Its [`ItemSlot`] shows what it
/// makes, faded if the player can't.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct RecipeEntry {
    pub recipe: String,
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

fn take_known(mut from_server: MessageReader<FromServer>, mut known: ResMut<KnownByServer>) {
    for FromServer(message) in from_server.read() {
        if let ServerMessage::KnownRecipes(ids) = message {
            known.set_if_neq(KnownByServer(Some(ids.iter().cloned().collect())));
        }
    }
}

/// A new world knows what its server says, once it has.
fn clear_known(mut known: ResMut<KnownByServer>) {
    known.set_if_neq(KnownByServer::default());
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
        (Name::new("Recipes"), RecipeGrid::default()),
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
/// (or, while a tool it mends is worn, repairs)
/// an item the filter matches, by the item's category, then the item, then
/// load order. Of a templated recipe's combinations (a pickaxe of each
/// rock and wood), only those the player can make show, or, if they can
/// make none, the first, faded.
fn shown_recipes(
    content: &Content,
    filter: &ListFilter,
    inventory: &Inventory,
    have: &BTreeMap<ItemState, u32>,
    known: Known,
) -> Vec<(RecipeEntry, ItemSlot)> {
    // Each template's matching recipes, in load order.
    let mut groups: Vec<(&str, Vec<(usize, &Recipe, ItemState, u32, Craftable)>)> = Vec::new();
    for (order, recipe) in content.hand_recipes().enumerate() {
        // Only those the player knows.
        if !known.allows(&recipe.id) {
            continue;
        }
        // A repair shows the tool it mends, and only while there's a worn
        // one to mend, so the grid isn't full of repairs.
        if recipe.repair.is_some() && crafting::repairs_left(content, inventory, recipe) == 0 {
            continue;
        }
        let Some(item) = crafting::shown_item(content, inventory, recipe) else {
            continue;
        };
        let count = recipe
            .item_outputs()
            .next()
            .map_or(1, |output| output.min.max(1));
        if !filter.0.matches(content, item) {
            continue;
        }
        let craftable = status(content, inventory, have, recipe, known);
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
            };
            let slot = ItemSlot {
                item: Some(item),
                count,
                faded: craftable == Craftable::No,
                // A repair shows how worn what it mends is, which tells it
                // from the recipe making a new one.
                durability: crafting::most_worn(content, inventory, recipe)
                    .and_then(|stack| defaria_core::durability::durability(content, stack)),
                ..default()
            };
            (entry, slot)
        })
        .collect()
}

/// Whether the player can make `recipe`: as [`crafting::craftable`], and
/// for a repair, only with a worn tool for it to mend.
fn status(
    content: &Content,
    inventory: &Inventory,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    known: Known,
) -> Craftable {
    if crafting::repairs_left(content, inventory, recipe) == 0 {
        return Craftable::No;
    }
    crafting::craftable_known(content, have, recipe, known)
}

/// Fills new grids, and keeps them in step with what the player carries
/// and the search. While the pointer is over a grid its tiles hold still,
/// so clicking one again crafts the same recipe: a recipe that can no
/// longer be made fades where it is, and the tiles are laid out afresh
/// once the pointer leaves ([`RecipeGrid::stale`]).
fn refresh_recipes(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    known: Res<KnownByServer>,
    mut grids: Query<(
        Entity,
        &mut RecipeGrid,
        Ref<ListFilter>,
        &Hovered,
        Option<&Children>,
    )>,
    mut entries: Query<(&RecipeEntry, &mut ItemSlot)>,
) {
    let Some(inventory) = player else {
        return;
    };
    for (grid, mut state, filter, hovered, children) in &mut grids {
        let children: Vec<Entity> = children.map(|c| c.to_vec()).unwrap_or_default();
        // Anywhere over it, its tiles or the gaps between them.
        let hovered = hovered.get();
        let fresh = filter.is_changed() || content.is_changed() || known.is_changed();
        let settle = state.stale && !hovered;
        if !fresh && !settle && !inventory.is_changed() {
            continue;
        }
        let have = craftable_items(&inventory);
        let wanted = shown_recipes(&content, &filter, &inventory, &have, known.known());
        let same = children.len() == wanted.len()
            && children.iter().zip(&wanted).all(|(&child, (entry, _))| {
                entries
                    .get(child)
                    .is_ok_and(|(there, _)| there.recipe == entry.recipe)
            });
        if same {
            for (&child, (_, slot)) in children.iter().zip(wanted) {
                if let Ok((_, mut there)) = entries.get_mut(child) {
                    there.set_if_neq(slot);
                }
            }
            if state.stale {
                state.stale = false;
            }
            continue;
        }
        if hovered && !fresh {
            // Held: the same tiles, each faded or not as it is now.
            for &child in &children {
                let Ok((entry, mut slot)) = entries.get_mut(child) else {
                    continue;
                };
                let faded = content.recipe(&entry.recipe).is_none_or(|recipe| {
                    status(&content, &inventory, &have, recipe, known.known()) == Craftable::No
                });
                if slot.faded != faded {
                    slot.faded = faded;
                }
            }
            if !state.stale {
                state.stale = true;
            }
            continue;
        }
        if state.stale {
            state.stale = false;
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
/// [`MAX_REQUEST`]; a repair, at most once for each worn tool it mends.
fn most(
    content: &Content,
    inventory: &Inventory,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    known: Known,
) -> u32 {
    let repairs = crafting::repairs_left(content, inventory, recipe);
    if repairs == 0 {
        return 0;
    }
    crafting::plan_known(content, have, recipe, MAX_REQUEST.min(repairs), known).units
}

/// What hovering a recipe says: what it makes and in how long, each
/// ingredient with how many the player has, and the clicks.
pub fn describe(content: &Content, inventory: &Inventory, recipe: &Recipe, known: Known) -> String {
    let have = craftable_items(inventory);
    let mut lines = Vec::new();
    let mut made: Vec<String> = recipe
        .item_outputs()
        .map(|output| output_text(content, output))
        .collect();
    if let Some(repair) = &recipe.repair {
        made.push(repair_text(content, inventory, recipe, repair.share));
    }
    lines.push(format!("{} ({})", made.join(", "), seconds(recipe.ticks)));
    let most = most(content, inventory, &have, recipe, known);
    // Inputs that take the same (a drill's bit and body of one metal) are
    // one line, or each would seem to be there.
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
    for (input, count) in inputs {
        let RecipeInput::Item { items, keep, .. } = input else {
            continue;
        };
        let held = crafting::held(&have, input);
        let name = input_name(content, items);
        let note = if held >= count {
            String::new()
        } else if most > 0 && held == 0 {
            ", made first".to_owned()
        } else if most > 0 {
            ", the rest made first".to_owned()
        } else {
            format!(", {} missing", count - held)
        };
        let kept = if *keep { ", kept" } else { "" };
        lines.push(format!("  {count} {name} (have {held}{note}{kept})"));
    }
    if most == 0 && crafting::repairs_left(content, inventory, recipe) == 0 {
        lines.push("Nothing of yours to repair".to_owned());
    } else if most == 0 {
        lines.push("Can't be made from what you carry".to_owned());
    } else {
        let more = if most >= MAX_REQUEST {
            format!("{MAX_REQUEST}+")
        } else {
            most.to_string()
        };
        let all = if unique_output(content, recipe) {
            format!("Shift {UNIQUE_BATCH}")
        } else {
            "Shift all".to_owned()
        };
        lines.push(format!(
            "Can make {more}: click 1, right click {CRAFT_BATCH}, {all}"
        ));
    }
    lines.join("\n")
}

/// How a repair reads: what it mends (the most worn copy carried, or the
/// first it could mend), and by how much.
fn repair_text(content: &Content, inventory: &Inventory, recipe: &Recipe, share: f32) -> String {
    let name = crafting::shown_item(content, inventory, recipe)
        .and_then(|item| content.item_full_name(item))
        .unwrap_or_default();
    if share >= 1.0 {
        format!("Repairs {name} fully")
    } else {
        format!("Repairs {name} by {}%", (share * 100.0).round())
    }
}

/// How a recipe's item output reads: "2 Sticks", "1-3 Sticks", "Stick
/// (25%)", with the property values its name doesn't give ("Stone
/// Pickaxe (Handle: Birch)").
pub fn output_text(content: &Content, output: &ItemOutput) -> String {
    let name = content.item_full_name(output.item).unwrap_or_default();
    let count = if output.max > output.min {
        format!("{}-{} ", output.min, output.max)
    } else if output.min > 1 {
        format!("{} ", output.min)
    } else {
        String::new()
    };
    let chance = if output.chance < 1.0 {
        format!(" ({}%)", (output.chance * 100.0).round())
    } else {
        String::new()
    };
    format!("{count}{name}{chance}")
}

/// Keeps the hovered recipe's tooltip up to date.
fn describe_recipes(
    content: Res<Content>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    known: Res<KnownByServer>,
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
            || known.is_changed()
            || content.is_changed();
        if !stale {
            continue;
        }
        let Some(recipe) = content.recipe(&entry.recipe) else {
            continue;
        };
        let text = describe(&content, &inventory, recipe, known.known());
        if tooltip.0 != text {
            tooltip.0 = text;
        }
    }
}

/// Whether what `recipe` makes is unique: each one its own entry in the
/// inventory, so Shift makes at most [`UNIQUE_BATCH`] rather than flooding
/// it.
fn unique_output(content: &Content, recipe: &Recipe) -> bool {
    recipe.repair.is_some()
        || recipe
            .item_outputs()
            .next()
            .is_some_and(|output| is_unique(content, output.item))
}

/// How many a click on a recipe crafts.
fn craft_count(button: PointerButton, shift: bool, unique: bool) -> Option<u32> {
    match (button, shift) {
        (PointerButton::Middle, _) => None,
        (_, true) if unique => Some(UNIQUE_BATCH),
        (_, true) => Some(MAX_REQUEST),
        (PointerButton::Secondary, _) => Some(CRAFT_BATCH),
        (PointerButton::Primary, _) => Some(1),
    }
}

fn click_recipe(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    content: Res<Content>,
    entries: Query<&RecipeEntry>,
    travel: Res<PointerTravel>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(entry) = entries.get(click.entity) else {
        return;
    };
    if !travel.is_click(click.button) {
        return;
    }
    let unique = content
        .recipe(&entry.recipe)
        .is_some_and(|recipe| unique_output(&content, recipe));
    let Some(count) = craft_count(click.button, shift(&keys), unique) else {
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
    if !travel.is_click(click.button) || click.button == PointerButton::Middle {
        return;
    }
    let all = shift(&keys) || click.button == PointerButton::Secondary;
    to_server.write(ToServer(ClientMessage::CancelCraft { job, all }));
}

/// What a queued job's slot says when hovered.
fn describe_job(content: &Content, view: &CraftView, first: bool) -> String {
    let name = |item| content.item_full_name(item).unwrap_or_default();
    // A repair gives nothing new: it says what it mends.
    let mut lines = vec![if view.repair {
        format!("Repairing {}", name(view.item))
    } else {
        format!("{} {} to come", view.count, name(view.item))
    }];
    if first {
        if view.blocked {
            lines.push("Waiting for room in your inventory".to_owned());
        } else if view.making != view.item {
            lines.push(format!("Making {} first", name(view.making)));
        }
    }
    // A blocked job's time doesn't pass.
    if !(first && view.blocked) {
        lines.push(format!("{} left", seconds(view.ticks_left)));
    }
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
/// [`QUEUE_SHOWN`] (the hotbar's copy, one), and how many more.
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
        // The hotbar's copy (not to be clicked) shows only the first, so
        // it stays clear of the hotbar.
        let room = if unpickable { 1 } else { QUEUE_SHOWN };
        let shown = &queue.0[..queue.0.len().min(room)];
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
    let text = match queue.0.first() {
        None => String::new(),
        Some(first) if first.blocked => "Waiting for room in your inventory".to_owned(),
        Some(_) => format!("{} left", seconds(ticks)),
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
                border_radius: BorderRadius::MAX,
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
        let text = describe(content, &inventory, pickaxe, Known::All);
        assert_eq!(
            text,
            "Stone Pickaxe (Handle: Oak) (1 s)\n  \
             3 Stone (have 7)\n  \
             2 Oak Stick (have 0, made first)\n\
             Can make 2: click 1, right click 5, Shift 10"
        );
        let text = describe(content, &Inventory::new(), pickaxe, Known::All);
        assert!(text.contains("3 Stone (have 0, 3 missing)"), "{text}");
        assert!(
            text.ends_with("Can't be made from what you carry"),
            "{text}"
        );
    }

    /// Two inputs of the same thing are said as one, so that having enough
    /// for either but not both doesn't look like enough.
    #[test]
    fn a_recipe_adds_up_what_it_takes_twice() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/twice.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:stone", count: 3 }, { item: "fixture:stone", count: 5 }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let twice = content.recipe("test:twice").unwrap();
        let mut inventory = Inventory::new();
        let stone = content.default_item("fixture:stone").unwrap();
        inventory.add(&content, ItemStack::new(stone, 6));
        let text = describe(&content, &inventory, twice, Known::All);
        assert!(
            text.contains("8 Stone or similar (have 6, 2 missing)"),
            "{text}"
        );
        assert_eq!(text.matches("(have").count(), 1, "{text}");
    }

    /// The tooltip says which inputs a recipe keeps, and each output's
    /// count range and chance.
    #[test]
    fn a_recipe_says_what_it_keeps_and_its_chances() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/carve.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:knife", keep: true }, { item: "fixture:planks", when: { wood: "fixture:oak" } }],
                 outputs: [{ item: "fixture:stick", properties: { wood: "fixture:oak" }, count: [1, 3] },
                           { item: "fixture:glass", chance: 0.25 }],
                 time: 1 }"#,
        )]);
        let carve = content.recipe("test:carve").unwrap();
        let text = describe(&content, &Inventory::new(), carve, Known::All);
        let first = text.lines().next().unwrap();
        assert_eq!(first, "1-3 Oak Stick, Glass (25%) (1 s)");
        assert!(text.contains("Knife (have 0, 1 missing, kept)"), "{text}");
    }

    /// Of a templated recipe's combinations, only those the player can
    /// make show, or the first, faded, if none; the search narrows them.
    #[test]
    fn the_grid_shows_what_can_be_made() {
        let content = fixture();
        let wood = |wood: &str| {
            content
                .item("fixture:log")
                .unwrap()
                .state(&[("wood", wood)])
                .unwrap()
        };
        let stone = content.default_item("fixture:stone").unwrap();
        let pickaxes = |have: &[(ItemState, u32)]| -> Vec<(String, bool)> {
            let have: BTreeMap<ItemState, u32> = have.iter().copied().collect();
            shown_recipes(
                content,
                &ListFilter::default(),
                &Inventory::new(),
                &have,
                Known::All,
            )
            .into_iter()
            .filter(|(entry, _)| entry.recipe.starts_with("fixture:rock_pickaxe"))
            .map(|(entry, slot)| (entry.recipe, slot.faded))
            .collect()
        };
        let first = content
            .hand_recipes()
            .find(|r| r.template() == "fixture:rock_pickaxe")
            .unwrap()
            .id
            .clone();
        assert_eq!(pickaxes(&[]), [(first, true)]);
        assert_eq!(
            pickaxes(&[(wood("fixture:oak"), 4), (stone, 9)]),
            [(
                "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]".to_owned(),
                false
            )]
        );
        let both = pickaxes(&[
            (wood("fixture:oak"), 4),
            (wood("fixture:spruce"), 4),
            (stone, 9),
        ]);
        assert_eq!(both.len(), 2, "{both:?}");
        assert!(both.iter().all(|(_, faded)| !faded));
        // Searching for sticks shows only sticks.
        let filter = ListFilter(crate::inventory_screen::search::ItemQuery::parse("stick"));
        let shown = shown_recipes(
            content,
            &filter,
            &Inventory::new(),
            &Default::default(),
            Known::All,
        );
        assert!(!shown.is_empty());
        assert!(
            shown
                .iter()
                .all(|(entry, _)| entry.recipe.starts_with("fixture:sticks"))
        );
    }

    /// A repair shows only while there's a worn tool for it, as the tool
    /// it mends, and says what it does.
    #[test]
    fn repairs_show_for_worn_tools() {
        let content = fixture();
        let pickaxe = content
            .item("fixture:pickaxe")
            .unwrap()
            .state(&[("head", "fixture:stone"), ("handle", "fixture:birch")])
            .unwrap();
        let stone = content.default_item("fixture:stone").unwrap();
        let repairs = |inventory: &Inventory| -> Vec<(Option<ItemState>, bool)> {
            let have = craftable_items(inventory);
            shown_recipes(
                content,
                &ListFilter::default(),
                inventory,
                &have,
                Known::All,
            )
            .into_iter()
            .filter(|(entry, _)| entry.recipe.starts_with("fixture:repair_pickaxe"))
            .map(|(_, slot)| (slot.item, slot.faded))
            .collect()
        };
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(pickaxe));
        assert_eq!(repairs(&inventory), []);
        let mut worn = ItemStack::one(pickaxe);
        worn.data.wear = 40;
        inventory.add(content, worn);
        // Worn, but no stone: shown, faded.
        assert_eq!(repairs(&inventory), [(Some(pickaxe), true)]);
        inventory.add(content, ItemStack::new(stone, 2));
        assert_eq!(repairs(&inventory), [(Some(pickaxe), false)]);
        // With the worn one's durability, to tell it from making one.
        let have = craftable_items(&inventory);
        let (_, slot) = shown_recipes(
            content,
            &ListFilter::default(),
            &inventory,
            &have,
            Known::All,
        )
        .into_iter()
        .find(|(entry, _)| entry.recipe.starts_with("fixture:repair_pickaxe"))
        .unwrap();
        let most = defaria_core::durability::most(content, pickaxe).unwrap();
        assert_eq!(slot.durability.map(|d| d.left), Some(most - 40));
        let recipe = content
            .recipe("fixture:repair_pickaxe[rock=fixture:stone]")
            .unwrap();
        let text = describe(content, &inventory, recipe, Known::All);
        assert!(
            text.starts_with("Repairs Stone Pickaxe (Handle: Birch) by 50% (1 s)\n"),
            "{text}"
        );
        // Once for the one worn pickaxe.
        assert!(text.contains("Can make 1:"), "{text}");
    }

    /// Only known recipes show.
    #[test]
    fn the_grid_shows_only_known_recipes() {
        let content = fixture();
        let ids = |known: Known| -> Vec<String> {
            shown_recipes(
                content,
                &ListFilter::default(),
                &Inventory::new(),
                &Default::default(),
                known,
            )
            .into_iter()
            .map(|(entry, _)| entry.recipe)
            .collect()
        };
        assert!(ids(Known::All).len() > 1);
        let sticks: std::collections::BTreeSet<String> =
            ["fixture:sticks[wood=fixture:oak]".to_owned()].into();
        assert_eq!(
            ids(Known::Only(&sticks)),
            ["fixture:sticks[wood=fixture:oak]"]
        );
        assert!(ids(Known::Only(&Default::default())).is_empty());
    }

    /// The grid's recipes, in order, and which are faded.
    fn tiles(app: &mut App) -> Vec<(String, bool)> {
        let mut grids = app
            .world_mut()
            .query_filtered::<&Children, With<RecipeGrid>>();
        let children = grids.single(app.world()).unwrap().to_vec();
        children
            .iter()
            .filter_map(|&c| {
                let entry = app.world().get::<RecipeEntry>(c)?;
                Some((entry.recipe.clone(), app.world().get::<ItemSlot>(c)?.faded))
            })
            .collect()
    }

    /// While the pointer is over the grid, a tile that can no longer be
    /// made fades where it is rather than the tiles moving under it; once
    /// the pointer leaves, they're laid out afresh.
    #[test]
    fn the_grid_holds_still_while_hovered() {
        let content = fixture();
        let oak = content
            .item("fixture:log")
            .unwrap()
            .state(&[("wood", "fixture:oak")])
            .unwrap();
        let spruce = content
            .item("fixture:log")
            .unwrap()
            .state(&[("wood", "fixture:spruce")])
            .unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(oak, 1));
        inventory.add(content, ItemStack::new(spruce, 1));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .init_resource::<UiTheme>()
            .init_resource::<KnownByServer>()
            .add_systems(Update, refresh_recipes);
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let grid = app.world_mut().spawn(RecipeGrid::default()).id();
        app.update();
        let planks = |wood: &str| format!("fixture:planks[wood=fixture:{wood}]");
        let before = tiles(&mut app);
        assert!(before.contains(&(planks("oak"), false)), "{before:?}");
        assert!(before.contains(&(planks("spruce"), false)));

        // Over the grid, the oak log goes: the oak planks fade in place.
        app.world_mut().entity_mut(grid).insert(Hovered(true));
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.remove(oak, 1);
        app.update();
        let held = tiles(&mut app);
        let names: Vec<&String> = held.iter().map(|(id, _)| id).collect();
        let names_before: Vec<&String> = before.iter().map(|(id, _)| id).collect();
        assert_eq!(names, names_before);
        assert!(held.contains(&(planks("oak"), true)));
        assert!(app.world().get::<RecipeGrid>(grid).unwrap().stale);

        // Off it, laid out afresh: no oak planks.
        app.world_mut().entity_mut(grid).insert(Hovered(false));
        app.update();
        let after = tiles(&mut app);
        assert!(
            !after.iter().any(|(id, _)| *id == planks("oak")),
            "{after:?}"
        );
        assert!(!app.world().get::<RecipeGrid>(grid).unwrap().stale);
    }

    fn view(id: u32, item: ItemState, blocked: bool) -> CraftView {
        CraftView {
            id,
            item,
            count: 1,
            making: item,
            ticks: 5,
            total: 10,
            ticks_left: 25,
            blocked,
            repair: false,
        }
    }

    /// The screen's queue row shows each job; the hotbar's copy (not to be
    /// clicked) only the first and how many more, clear of the hotbar. The
    /// heading says how long they've left, or that the first waits for
    /// room.
    #[test]
    fn the_queue_shows_its_jobs() {
        let stone = fixture().default_item("fixture:stone").unwrap();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .insert_resource(CraftQueue(
                (0..3).map(|id| view(id, stone, false)).collect(),
            ))
            .add_systems(Update, ((show_queue, fill_queue).chain(), show_time_left));
        let screen = app.world_mut().spawn(QueueRow).id();
        let hud = app.world_mut().spawn((QueueRow, Pickable::IGNORE)).id();
        let label = app.world_mut().spawn((TimeLeft, Text::default())).id();
        app.update();
        let shown = |app: &mut App, row: Entity| -> (usize, Vec<String>) {
            let world = app.world();
            let children: Vec<Entity> = world
                .get::<Children>(row)
                .map(|c| c.to_vec())
                .unwrap_or_default();
            let jobs = children
                .iter()
                .filter(|&&c| world.get::<QueueHolder>(c).is_some())
                .count();
            let more = children
                .iter()
                .filter(|&&c| world.get::<QueueMore>(c).is_some())
                .map(|&c| world.get::<Text>(c).unwrap().0.clone())
                .collect();
            (jobs, more)
        };
        assert_eq!(shown(&mut app, screen), (3, vec![]));
        assert_eq!(shown(&mut app, hud), (1, vec!["+2".to_owned()]));
        assert_eq!(app.world().get::<Text>(label).unwrap().0, "3.8 s left");
        app.world_mut().resource_mut::<CraftQueue>().0[0].blocked = true;
        app.update();
        assert_eq!(
            app.world().get::<Text>(label).unwrap().0,
            "Waiting for room in your inventory"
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
        use PointerButton::*;
        assert_eq!(craft_count(Primary, false, false), Some(1));
        assert_eq!(craft_count(Secondary, false, false), Some(CRAFT_BATCH));
        assert_eq!(craft_count(Primary, true, false), Some(MAX_REQUEST));
        // Unique items, each its own entry: a handful.
        assert_eq!(craft_count(Primary, true, true), Some(UNIQUE_BATCH));
        assert_eq!(craft_count(Middle, false, false), None);
    }
}
