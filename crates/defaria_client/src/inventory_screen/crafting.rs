//! Crafting on the inventory screen, in survival: everything made by hand as
//! a slot, whichever recipe makes it, and the queue of what's being made (see
//! `defaria_core::crafting`; the server runs the queue).
//!
//! - The recipes stay in one order (by their item's category, then item),
//!   so they don't move about as what the player carries changes, and
//!   hold still while the pointer is over them, so clicking again crafts
//!   the same one. One the player can't make is faded; hovering one
//!   says what it makes and what's missing for it.
//! - **Clicking** a tile opens its page over them (`making`), which says
//!   what making it uses and gives, and makes as many as the player says.
//!   With the list still there, **right click** crafts five and **Shift** as
//!   many as the inventory allows (of a unique item, such as a pickaxe, ten).
//!   Missing ingredients that other hand recipes make are made first.
//! - Two buttons over the grid ([`ShowButton`]) show everything, or only
//!   what the player can make now.
//! - There's one tile per item, with a + for several known states. The search
//!   narrows those states before choosing which to show. Its page lets the
//!   player choose the values of the properties that vary.
//! - A tile is for what comes out. Where several recipes make that (a torch,
//!   of leaves or of charcoal), a click uses whichever the player has the
//!   makings for (`making::plan_outcome`).
//! - The search box narrows the recipes as it does the item lists, by
//!   what they make.
//! - The queue, under the recipes, shows each job's item, how many are to
//!   come and, on the first, how far along it is. **Left click** cancels
//!   the last one asked for, **Shift** or **right click** the whole job;
//!   what they took comes back.
//! - With the screen closed, a small copy of the queue's first job (and
//!   how many more) shows beside the hotbar while anything is queued.
//! - While the first job waits for room in the inventory, its bar turns
//!   gold and the line beside the queue says how much weight to free.

use std::collections::BTreeMap;

use bevy::{
    picking::{events::PointerClick, hover::Hovered, pointer::PointerButton},
    prelude::*,
    ui_widgets::Activate,
};

use super::{
    list::{ListFilter, ListSystems, variants_badge},
    making::{RecipePicks, how_many, needs_by_hand, plan_outcome, range, requests},
    outcome::Have,
    page::{Looking, Page, PageSystems},
    screen::InventoryScreen,
};
use crate::{
    hotbar_ui::BOTTOM,
    machine_screen::shift,
    net::{FromServer, ToServer},
    session::GameState,
    ui::{
        Bar, ItemSlot, OwnTooltip, PointerTravel, Prominent, Tooltip, UiTheme, bar, button,
        button_node, item_slot, scroll_panel, set_prominent,
    },
};
use defaria_core::{
    content::{Content, ItemOutput, ItemState, Recipe},
    crafting::{self, CraftView, Craftable, MAX_REQUEST, craftable_items},
    inventory::{Inventory, model::is_unique},
    net::{ClientMessage, ServerMessage},
    network::TICKS_PER_SECOND,
    player::LocalPlayer,
    recipe_knowledge::Known,
};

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
            .init_resource::<ShowRecipes>()
            .register_type::<RecipeGrid>()
            .register_type::<RecipeCounts>()
            .register_type::<ShowButton>()
            .register_type::<RecipeEntry>()
            .register_type::<QueueRow>()
            .register_type::<QueueSlot>()
            .add_observer(click_recipe)
            .add_observer(click_queue)
            .add_observer(choose_shown)
            .add_systems(Startup, spawn_hud)
            .add_systems(OnEnter(GameState::Playing), (clear_queue, clear_known))
            .add_systems(
                Update,
                (
                    (take_queue, take_known).before(ListSystems),
                    refresh_recipes.in_set(ListSystems),
                    (describe_recipes, label_show_buttons).after(ListSystems),
                    // After the screen spawns (`ListSystems` comes after
                    // it), so it opens showing the queue.
                    (show_queue, fill_queue)
                        .chain()
                        .after(take_queue)
                        .after(ListSystems),
                    (show_time_left, show_hud)
                        .after(take_queue)
                        .after(ListSystems),
                    // A page closes by itself once what it's of is gone.
                    show_queue_section.after(take_queue).after(PageSystems),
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
#[require(ListFilter, Hovered, RecipeCounts)]
pub struct RecipeGrid {
    /// Whether the tiles it shows aren't those it would lay out now: held
    /// while the pointer is over it, laid out afresh once it leaves.
    pub stale: bool,
}

/// How many of the recipes that match the search the player can make, and
/// how many there are.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[reflect(Component)]
pub struct RecipeCounts {
    pub can_make: usize,
    pub all: usize,
}

/// Which recipes the grid shows, as the player last chose.
#[derive(Resource, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShowRecipes {
    CanMake,
    #[default]
    All,
}

/// A button over the grid that chooses which recipes it shows.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct ShowButton(pub ShowRecipes);

/// One hand recipe in the grid, by its id. Its [`ItemSlot`] shows what it
/// makes, faded if the player can't.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct RecipeEntry {
    pub recipe: String,
    /// How many recipes make it by hand, this one included.
    pub ways: usize,
    /// How many distinct states the player knows how to make, before search.
    pub variants: usize,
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

/// The queue's section, which an open page has the room of while there's
/// nothing in it.
#[derive(Component, Debug, Clone, Copy)]
struct QueueSection;

fn show_queue_section(
    page: Res<Page>,
    queue: Res<CraftQueue>,
    mut sections: Query<(Ref<QueueSection>, &mut Node)>,
) {
    for (section, mut node) in &mut sections {
        if page.is_changed() || queue.is_changed() || section.is_added() {
            node.display = match page.at != Looking::Nothing && queue.0.is_empty() {
                true => Display::None,
                false => Display::Flex,
            };
        }
    }
}

/// The line saying the queue is empty.
#[derive(Component, Debug, Clone, Copy)]
struct QueueHint;

/// The words beside the queue: time left or weight to free.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct TimeLeft;

/// The queue's first job beside the hotbar, while the screen is closed.
#[derive(Component, Debug, Clone, Copy)]
struct CraftingHud;

/// The job slots the queue's row shows; more are counted after them.
pub const QUEUE_SHOWN: usize = 5;
/// How wide each [`ShowButton`] is, so they don't move as what they say
/// changes.
const SHOW_WIDTHS: [(ShowRecipes, f32); 2] =
    [(ShowRecipes::CanMake, 112.0), (ShowRecipes::All, 72.0)];
/// Between the search box and those buttons.
const SHOW_GAP: f32 = 8.0;

/// Height of a queued job's progress bar, and from its slot to it.
const PROGRESS_HEIGHT: f32 = 6.0;
const PROGRESS_GAP: f32 = 1.0;
/// Between the queue and the line over it.
const QUEUE_GAP: f32 = 2.0;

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

/// What the search box over the recipes leaves for the buttons beside it.
pub fn show_buttons_width() -> f32 {
    SHOW_WIDTHS.iter().map(|(_, width)| width + SHOW_GAP).sum()
}

/// The buttons that choose which recipes show, in the search box's row.
pub fn show_buttons(row: &mut ChildSpawnerCommands, theme: &UiTheme) {
    for (shows, width) in SHOW_WIDTHS {
        row.spawn((ShowButton(shows), button(theme, "")))
            .insert(Node {
                width: px(width),
                margin: UiRect::left(px(SHOW_GAP)),
                padding: UiRect::ZERO,
                ..button_node(theme)
            });
    }
}

/// Everything made by hand, which is the inventory screen's list in survival.
pub fn crafting_section(panel: &mut ChildSpawnerCommands, theme: &UiTheme, columns: usize) {
    let (slot, gap) = (theme.slot_size, theme.slot_gap);
    scroll_panel(
        panel,
        theme,
        Node {
            width: px(columns as f32 * (slot + gap) - gap),
            height: percent(100),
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
}

/// The queue, at the bottom of the right half whether the list or a page is
/// over it.
pub fn queue_section(panel: &mut ChildSpawnerCommands, theme: &UiTheme) {
    let (slot, gap) = (theme.slot_size, theme.slot_gap);
    // Close together, for what's over it to have the room.
    panel
        .spawn((
            QueueSection,
            Node {
                flex_direction: FlexDirection::Column,
                flex_shrink: 0.0,
                row_gap: px(QUEUE_GAP),
                ..default()
            },
        ))
        .with_children(|panel| {
            panel.spawn(super::screen::rule(theme));
            panel
                .spawn(Node {
                    height: px(slot + PROGRESS_GAP + PROGRESS_HEIGHT),
                    flex_shrink: 0.0,
                    column_gap: px(12),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        Name::new("Crafting queue"),
                        QueueRow,
                        Node {
                            column_gap: px(gap),
                            align_items: AlignItems::FlexStart,
                            ..default()
                        },
                    ))
                    .with_children(|queue| {
                        queue.spawn((
                            QueueHint,
                            Text::new("Nothing being made."),
                            theme.text_font(),
                            TextColor(theme.text_dim),
                        ));
                    });
                    row.spawn((
                        TimeLeft,
                        Text::default(),
                        TextLayout::justify(Justify::Right),
                        theme.text_font(),
                        TextColor(theme.text_dim),
                    ));
                });
        });
}

/// Each known way to make this exact state. Repairs never make a new item.
pub fn hand_ways<'a>(content: &'a Content, recipe: &'a Recipe, known: Known) -> Vec<&'a Recipe> {
    if recipe.makes().is_none() {
        return vec![recipe];
    }
    content
        .hand_recipes()
        .filter(|way| known.allows(&way.id) && way.makes_same(recipe))
        .collect()
}

/// One tile per item definition and one per repair, in category and item
/// order. Search narrows the states before choosing a representative. Its
/// fade is of every way to make that state, and whether it can be made of
/// any state that matches.
fn shown_recipes(
    content: &Content,
    filter: &ListFilter,
    inventory: &Inventory,
    have: &Have,
    known: Known,
    picked: &RecipePicks,
) -> Vec<(RecipeEntry, ItemSlot, bool)> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for recipe in content.hand_recipes().filter(|r| known.allows(&r.id)) {
        if recipe.repair.is_some() && crafting::repairs_left(content, inventory, recipe) == 0 {
            continue;
        }
        let Some(state) = crafting::shown_item(content, inventory, recipe) else {
            continue;
        };
        let Some(item) = content.item_of(state) else {
            continue;
        };
        let repair = recipe.repair.as_ref().map(|_| &recipe.id);
        let key = (
            item.category.unwrap_or(usize::MAX),
            item.first_state,
            repair,
        );
        groups.entry(key).or_default().push((recipe, state));
    }
    let repairs = filter.0.for_repairs();
    groups
        .into_iter()
        .filter_map(|((_, kind, repair), group)| {
            let query = if repair.is_some() {
                &repairs
            } else {
                &filter.0
            };
            let preferred = picked.for_item(kind);
            let variants = group
                .iter()
                .map(|&(_, state)| state)
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            let matches: Vec<_> = group
                .iter()
                .filter(|(_, state)| query.matches_recipe(content, *state))
                .map(|&(recipe, state)| {
                    let craftable =
                        status(content, inventory, have, recipe, known) != Craftable::No;
                    (recipe, state, craftable)
                })
                .collect();
            let can_make = matches.iter().any(|(.., can)| *can);
            let &(recipe, item, _) = (matches.iter())
                .min_by_key(|(recipe, _, can)| (Some(recipe.id.as_str()) != preferred, !can))?;
            // By any way there is, as its page makes it.
            let craftable = (matches.iter()).any(|(_, state, can)| *state == item && *can);
            let entry = RecipeEntry {
                recipe: recipe.id.clone(),
                ways: group.iter().filter(|(_, state)| *state == item).count(),
                variants,
            };
            let given = recipe.item_outputs().next();
            let slot = ItemSlot {
                item: Some(item),
                count: given.map_or(1, |output| output.min.max(1)),
                faded: !craftable,
                durability: crafting::most_worn(content, inventory, recipe)
                    .and_then(|stack| defaria_core::durability::durability(content, stack)),
                ..default()
            };
            Some((entry, slot, can_make))
        })
        .collect()
}

/// Whether the player can make `recipe`: as [`crafting::craftable`], and
/// for a repair, only with a worn tool for it to mend.
fn status(
    content: &Content,
    inventory: &Inventory,
    have: &Have,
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
    shows: Res<ShowRecipes>,
    picked: Res<RecipePicks>,
    mut grids: Query<(
        Entity,
        &mut RecipeGrid,
        &mut RecipeCounts,
        Ref<ListFilter>,
        &Hovered,
        Option<&Children>,
    )>,
    mut entries: Query<(&mut RecipeEntry, &mut ItemSlot)>,
) {
    let Some(inventory) = player else {
        return;
    };
    for (grid, mut state, mut counts, filter, hovered, children) in &mut grids {
        let children: Vec<Entity> = children.map(|c| c.to_vec()).unwrap_or_default();
        // Anywhere over it, its tiles or the gaps between them.
        let hovered = hovered.get();
        let fresh =
            filter.is_changed() || content.is_changed() || known.is_changed() || shows.is_changed();
        let settle = state.stale && !hovered;
        if !fresh && !settle && !inventory.is_changed() && !picked.is_changed() {
            continue;
        }
        let have = craftable_items(&inventory);
        let known = known.known();
        let mut wanted = shown_recipes(&content, &filter, &inventory, &have, known, &picked);
        let can_make = wanted.iter().filter(|(.., can_make)| *can_make).count();
        counts.set_if_neq(RecipeCounts {
            can_make,
            all: wanted.len(),
        });
        wanted.retain(|(.., can_make)| *shows == ShowRecipes::All || *can_make);
        let same = children.len() == wanted.len()
            && children.iter().zip(&wanted).all(|(&child, (entry, ..))| {
                (entries.get(child)).is_ok_and(|(there, _)| {
                    there.recipe == entry.recipe && there.variants == entry.variants
                })
            });
        if same {
            for (&child, (entry, slot, _)) in children.iter().zip(wanted) {
                if let Ok((mut there, mut shown)) = entries.get_mut(child) {
                    there.set_if_neq(entry);
                    shown.set_if_neq(slot);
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
                    let mut ways = hand_ways(&content, recipe, known).into_iter();
                    ways.all(|way| status(&content, &inventory, &have, way, known) == Craftable::No)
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
                    Text::new(if counts.all > 0 {
                        "Nothing you can make from what you carry."
                    } else {
                        "No recipes match."
                    }),
                    theme.text_font(),
                    TextColor(theme.text_dim),
                ));
            }
            for (entry, slot, _) in wanted {
                let multiple = entry.variants > 1;
                let mut tile = grid.spawn((
                    Name::new("Recipe"),
                    entry,
                    OwnTooltip,
                    item_slot(&theme, slot),
                ));
                if multiple {
                    tile.with_child(variants_badge(&theme, "+"));
                }
            }
        });
    }
}

/// Seconds, for people: tenths under ten.
pub fn seconds(ticks: u32) -> String {
    let seconds = ticks as f32 / TICKS_PER_SECOND as f32;
    if seconds < 10.0 {
        let text = format!("{seconds:.1}");
        format!("{} s", text.trim_end_matches(".0"))
    } else {
        format!("{} s", seconds.round())
    }
}

/// What `recipe` makes, or mends, in a line.
pub fn made_text(content: &Content, recipe: &Recipe, shown: Option<ItemState>) -> String {
    let mut made: Vec<String> = recipe
        .item_outputs()
        .map(|output| output_text(content, output))
        .collect();
    if let Some(repair) = &recipe.repair {
        made.push(repair_text(content, shown, repair.share));
    }
    made.join(", ")
}

/// What hovering a recipe says: what it makes and in how long, how many
/// the player can make or what's missing, and what a click does. The rest
/// is its page's to say.
pub fn describe(content: &Content, inventory: &Inventory, recipe: &Recipe, known: Known) -> String {
    let have = craftable_items(inventory);
    let shown = crafting::shown_item(content, inventory, recipe);
    let made = made_text(content, recipe, shown);
    let mut lines = vec![format!("{made} ({})", seconds(recipe.ticks))];
    let all = plan_outcome(content, inventory, recipe, known, &default(), MAX_REQUEST);
    let most = all.crafts();
    if most == 0 {
        lines.push(if crafting::repairs_left(content, inventory, recipe) == 0 {
            "Nothing of yours to repair".to_owned()
        } else {
            let missing: Vec<String> = needs_by_hand(content, &have, recipe, known)
                .iter()
                .filter(|needed| !needed.enough() && !needed.made_first)
                .map(|needed| format!("{} {}", needed.count - needed.held, needed.name))
                .collect();
            format!("Missing {}", missing.join(", "))
        });
        lines.push("Click to see what it takes".to_owned());
        return lines.join("\n");
    }
    // As the page says it: how many there'd be, not how many times it's made.
    let of = |batch| shown.map_or_else(String::new, |item| how_many(content, recipe, batch, item));
    let does = match recipe.repair {
        Some(_) => "repair",
        None => "make",
    };
    lines.push(format!("Can {does} {}", of(&all)));
    let few = all.first(CRAFT_BATCH);
    let all = match unique_output(content, recipe) && most > UNIQUE_BATCH {
        true => UNIQUE_BATCH.to_string(),
        false => "all".to_owned(),
    };
    lines.push("Click to see what it takes".to_owned());
    lines.push(format!("Right click: {does} {}, Shift: {all}", of(&few)));
    lines.join("\n")
}

/// How a repair reads: what it `mends`, and by how much.
pub(super) fn repair_text(content: &Content, mends: Option<ItemState>, share: f32) -> String {
    let name = mends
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
        format!("{} ", range(output.min, output.max))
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
        let mut text = describe(&content, &inventory, recipe, known.known());
        if entry.variants > 1 {
            text.push_str(&format!("\n{} variants", entry.variants));
        }
        if entry.ways > 1 {
            text.push_str(&format!("\n{} ways to make it", entry.ways));
        }
        if tooltip.0 != text {
            tooltip.0 = text;
        }
    }
}

/// Whether what `recipe` makes is unique: each one its own entry in the
/// inventory, so Shift makes at most [`UNIQUE_BATCH`] rather than flooding
/// it.
pub fn unique_output(content: &Content, recipe: &Recipe) -> bool {
    recipe.repair.is_some()
        || recipe
            .item_outputs()
            .next()
            .is_some_and(|output| is_unique(content, output.item))
}

/// How many a click on a recipe crafts: none for a plain one, which opens
/// its page.
fn craft_count(button: PointerButton, shift: bool, unique: bool) -> Option<u32> {
    match (button, shift) {
        (PointerButton::Middle, _) | (PointerButton::Primary, false) => None,
        (_, true) if unique => Some(UNIQUE_BATCH),
        (_, true) => Some(MAX_REQUEST),
        (PointerButton::Secondary, _) => Some(CRAFT_BATCH),
    }
}

fn click_recipe(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    entries: Query<&RecipeEntry>,
    travel: Res<PointerTravel>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    mut page: ResMut<Page>,
    mut picked: ResMut<RecipePicks>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(entry) = entries.get(click.entity) else {
        return;
    };
    if !travel.is_click(click.button) || click.button == PointerButton::Middle {
        return;
    }
    let (Some(recipe), Some(inventory)) = (content.recipe(&entry.recipe), player) else {
        return;
    };
    let unique = unique_output(&content, recipe);
    let Some(count) = craft_count(click.button, shift(&keys), unique) else {
        picked.pick(&content, &entry.recipe);
        page.open(Looking::Making(entry.recipe.clone()));
        return;
    };
    let keep = default();
    let batch = plan_outcome(&content, &inventory, recipe, known.known(), &keep, count);
    for request in requests(&batch, &keep) {
        to_server.write(ToServer(request));
    }
}

/// Pressing a [`ShowButton`] shows its recipes.
fn choose_shown(
    pressed: On<Activate>,
    buttons: Query<&ShowButton>,
    mut shows: ResMut<ShowRecipes>,
) {
    if let Ok(&ShowButton(chosen)) = buttons.get(pressed.entity) {
        shows.set_if_neq(chosen);
    }
}

/// Says on each [`ShowButton`] how many recipes it shows, and fills the
/// one that's on.
fn label_show_buttons(
    mut commands: Commands,
    shows: Res<ShowRecipes>,
    grids: Query<Ref<RecipeCounts>>,
    buttons: Query<(Entity, Ref<ShowButton>, &Children, Has<Prominent>)>,
    mut labels: Query<&mut Text>,
) {
    let Some(counts) = grids.iter().next() else {
        return;
    };
    for (entity, button, children, on) in &buttons {
        if !(counts.is_changed() || shows.is_changed() || button.is_added()) {
            continue;
        }
        let text = match button.0 {
            ShowRecipes::CanMake => format!("Can make {}", counts.can_make),
            ShowRecipes::All => format!("All {}", counts.all),
        };
        for &child in children {
            if let Ok(mut label) = labels.get_mut(child) {
                label.0.clone_from(&text);
            }
        }
        set_prominent(&mut commands, entity, button.0 == *shows, on);
    }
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

/// Round up to a hundredth so even a small shortfall gives the player
/// enough to free. The server has already allowed for float error.
fn waiting_text(weight: f32) -> String {
    let amount = (f64::from(weight) * 100.0).ceil() / 100.0;
    format!("Free {amount} more weight")
}

/// What a queued job's slot says when hovered.
fn describe_job(content: &Content, view: &CraftView, first: bool) -> String {
    let name = |item| content.item_full_name(item).unwrap_or_default();
    // A repair gives nothing new: it says what it mends.
    let mut lines = vec![if view.repair {
        format!("Repairing {}", name(view.item))
    } else if view.count < view.max_count {
        format!(
            "{}-{} {} to come",
            view.count,
            view.max_count,
            name(view.item)
        )
    } else {
        format!("{} {} to come", view.count, name(view.item))
    }];
    if first && let Some(weight) = view.weight_to_free {
        lines.push(format!("{} for the next delivery", waiting_text(weight)));
    } else {
        if first && view.making != view.item {
            lines.push(format!("Making {} first", name(view.making)));
        }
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
            row_gap: px(PROGRESS_GAP),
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
            // A chance-only item has no guaranteed copies. Show its zero
            // so it can't be mistaken for a single guaranteed item.
            dimmed: view.count == 0 && view.max_count > 0,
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
            color: if view.weight_to_free.is_some() {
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

/// How long everything queued has left.
fn show_time_left(queue: Res<CraftQueue>, mut labels: Query<(Ref<TimeLeft>, &mut Text)>) {
    for (label, mut line) in &mut labels {
        if !queue.is_changed() && !label.is_added() {
            continue;
        }
        let text = match queue.0.first() {
            None => String::new(),
            Some(CraftView {
                weight_to_free: Some(weight),
                ..
            }) => waiting_text(*weight),
            Some(_) => {
                let ticks = queue.0.iter().map(|view| view.ticks_left).sum();
                format!("{} left", seconds(ticks))
            }
        };
        line.set_if_neq(Text(text));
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
                padding: UiRect::axes(px(theme.slot_gap * 2.0), px(theme.slot_gap)),
                border_radius: BorderRadius::all(px(theme.panel_radius)),
                ..default()
            },
            BackgroundColor(theme.pod),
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

    fn pick(content: &Content, id: &str) -> RecipePicks {
        let mut pick = RecipePicks::default();
        pick.pick(content, id);
        pick
    }

    /// The tooltip says what a recipe makes, how many the player can make
    /// or what they're missing, and what a click does.
    #[test]
    fn a_recipe_says_whether_it_can_be_made() {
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
            "Stone Pickaxe (Handle: Oak) (1 s)\n\
             Can make 2\n\
             Click to see what it takes\n\
             Right click: make 2, Shift: all"
        );
        // One that mends says so.
        let mend = content.recipe("fixture:repair_pickaxe[rock=fixture:stone]");
        let mut worn = ItemStack::one(pickaxe.makes().unwrap());
        worn.data.wear = 9;
        let mut with_worn = inventory.clone();
        with_worn.add(content, worn);
        let text = describe(content, &with_worn, mend.unwrap(), Known::All);
        assert!(text.contains("\nCan repair 1\n"), "{text}");
        assert!(
            text.ends_with("Right click: repair 1, Shift: all"),
            "{text}"
        );
        let text = describe(content, &Inventory::new(), pickaxe, Known::All);
        assert_eq!(
            text,
            "Stone Pickaxe (Handle: Oak) (1 s)\n\
             Missing 3 Stone, 2 Oak Stick\n\
             Click to see what it takes"
        );
        // The sticks can be made, so they aren't missing.
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(log, 30));
        let text = describe(content, &inventory, pickaxe, Known::All);
        assert_eq!(text.lines().nth(1), Some("Missing 3 Stone"));
        // They don't stack, so Shift makes only so many.
        inventory.add(content, ItemStack::new(stone, 90));
        let text = describe(content, &inventory, pickaxe, Known::All);
        let clicks = text.lines().last().unwrap();
        assert!(clicks.ends_with(", Shift: 10"), "{clicks}");
    }

    /// The tooltip says each output's count range and chance.
    #[test]
    fn a_recipe_says_its_chances() {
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
    }

    /// A tile defaults to the first matching state the player can make,
    /// or the first match, faded, if none.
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
                &default(),
            )
            .into_iter()
            .filter(|(entry, ..)| entry.recipe.starts_with("fixture:rock_pickaxe"))
            .map(|(entry, slot, _)| (entry.recipe, slot.faded))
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
        assert_eq!(both.len(), 1, "{both:?}");
        assert!(both.iter().all(|(_, faded)| !faded));
        // Searching for sticks shows only sticks.
        let filter = ListFilter(crate::inventory_screen::search::ItemQuery::parse("stick"));
        let shown = shown_recipes(
            content,
            &filter,
            &Inventory::new(),
            &Default::default(),
            Known::All,
            &default(),
        );
        assert!(!shown.is_empty());
        assert!(
            shown
                .iter()
                .all(|(entry, ..)| entry.recipe.starts_with("fixture:sticks"))
        );
    }

    #[test]
    fn search_overrides_the_remembered_state_and_counts_only_its_matches() {
        use super::super::search::ItemQuery;
        let content = fixture();
        let oak = "fixture:planks[wood=fixture:oak]";
        let spruce = "fixture:planks[wood=fixture:spruce]";
        let ids = [oak.to_owned(), spruce.to_owned()].into();
        let log = content
            .item("fixture:log")
            .unwrap()
            .state(&[("wood", "fixture:oak")])
            .unwrap();
        let have = [(log, 1)].into();
        let mut picks = RecipePicks::default();
        picks.pick(content, oak);
        picks.pick(content, "fixture:sticks[wood=fixture:oak]");
        let tile = |query, picks: &RecipePicks| {
            let filter = ListFilter(ItemQuery::parse(query));
            let mut tiles = shown_recipes(
                content,
                &filter,
                &Inventory::new(),
                &have,
                Known::Only(&ids),
                picks,
            );
            assert_eq!(tiles.len(), 1);
            let (entry, slot, can) = tiles.pop().unwrap();
            assert_eq!((entry.variants, entry.ways), (2, 1));
            (entry.recipe, slot.faded, can)
        };
        assert_eq!(tile("planks", &picks), (oak.into(), false, true));
        assert_eq!(tile("spruce planks", &picks), (spruce.into(), true, false));
        picks.pick(content, spruce);
        picks.pick(content, "fixture:sticks[wood=fixture:oak]");
        assert_eq!(tile("", &picks), (spruce.into(), true, true));
    }

    #[test]
    fn learning_another_state_adds_a_marker_but_another_way_does_not() {
        let mut app = App::new();
        let oak = "fixture:planks[wood=fixture:oak]".to_owned();
        let split = "fixture:split_planks[wood=fixture:oak]".to_owned();
        let spruce = "fixture:planks[wood=fixture:spruce]".to_owned();
        let mut known = std::collections::BTreeSet::from([oak.clone()]);
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .init_resource::<ShowRecipes>()
            .init_resource::<RecipePicks>()
            .add_systems(Update, refresh_recipes);
        app.world_mut().spawn((LocalPlayer, Inventory::new()));
        app.world_mut().spawn(RecipeGrid::default());
        for (learn, markers) in [(oak.clone(), 0), (split, 0), (spruce, 1)] {
            known.insert(learn);
            app.insert_resource(KnownByServer(Some(known.clone())));
            app.update();
            assert_eq!(tiles(&mut app), [(oak.clone(), true)]);
            let world = app.world_mut();
            assert_eq!(
                world
                    .query::<&Text>()
                    .iter(world)
                    .filter(|text| text.0 == "+")
                    .count(),
                markers
            );
        }
    }

    /// An item two recipes make is one tile: for the one picked, or else one
    /// that can be made. A search and what's known narrow both.
    #[test]
    fn an_item_with_two_recipes_is_one_tile() {
        let content = defaria_core::testing::test_content(&[
            (
                "recipes/a.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }, { item: "fixture:glass" }],
                     outputs: [{ item: "fixture:bucket" }], time: 1 }"#,
            ),
            (
                "recipes/b.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }, { item: "fixture:lamp" }],
                     outputs: [{ item: "fixture:bucket", count: 5 }], time: 1 }"#,
            ),
        ]);
        let both: std::collections::BTreeSet<String> =
            ["test:a", "test:b"].map(str::to_owned).into();
        let item = |id| content.default_item(id).unwrap();
        let mut lamps = Inventory::new();
        lamps.add(&content, ItemStack::new(item("fixture:stone"), 1));
        lamps.add(&content, ItemStack::new(item("fixture:lamp"), 1));
        let tiles =
            |inventory: &Inventory, picked: Option<&str>| -> Vec<(String, usize, u32, bool)> {
                let have = craftable_items(inventory);
                let filter = ListFilter::default();
                let known = Known::Only(&both);
                (shown_recipes(
                    &content,
                    &filter,
                    inventory,
                    &have,
                    known,
                    &picked.map(|id| pick(&content, id)).unwrap_or_default(),
                )
                .into_iter())
                .map(|(entry, slot, _)| (entry.recipe, entry.ways, slot.count, slot.faded))
                .collect()
            };
        let nothing = Inventory::new();
        assert_eq!(tiles(&nothing, None), [("test:a".to_owned(), 2, 1, true)]);
        let made = [("test:b".to_owned(), 2, 5, false)];
        assert_eq!(tiles(&lamps, None), made);
        assert_eq!(
            tiles(&nothing, Some("test:b")),
            [("test:b".to_owned(), 2, 5, true)]
        );
        // Of the way that's picked there's none, but of the other there is.
        assert_eq!(
            tiles(&lamps, Some("test:a")),
            [("test:a".to_owned(), 2, 1, false)]
        );

        let recipe = content.recipe("test:a").unwrap();
        let ways = hand_ways(&content, recipe, Known::Only(&both));
        let names = super::super::making::way_names(&content, &ways);
        assert_eq!(names, ["Glass", "Lamp"], "what they don't share");
        let one = ["test:a".to_owned()].into();
        assert_eq!(hand_ways(&content, recipe, Known::Only(&one)).len(), 1);
    }

    /// An item stays among what can be made while any way to make it can
    /// be, whichever's picked.
    #[test]
    fn an_item_can_be_made_if_any_way_can() {
        let content = defaria_core::testing::test_content(&[
            (
                "recipes/a.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:glass" }],
                     outputs: [{ item: "fixture:bucket" }], time: 1 }"#,
            ),
            (
                "recipes/b.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:lamp" }],
                     outputs: [{ item: "fixture:bucket" }], time: 1 }"#,
            ),
        ]);
        let mut inventory = Inventory::new();
        let lamp = content.default_item("fixture:lamp").unwrap();
        inventory.add(&content, ItemStack::new(lamp, 1));
        let both: std::collections::BTreeSet<String> =
            ["test:a", "test:b"].map(str::to_owned).into();
        // Whichever its tile is for, it says it can be made.
        for (recipe, inventory, can) in [
            ("test:a", &inventory, true),
            ("test:b", &inventory, true),
            ("test:a", &Inventory::new(), false),
        ] {
            let recipe = content.recipe(recipe).unwrap();
            let says = describe(&content, inventory, recipe, Known::Only(&both));
            assert_eq!(says.contains("Can make 1\n"), can, "{says}");
        }
        let (first, other) = (pick(&content, "test:b"), pick(&content, "test:a"));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content)
            .init_resource::<UiTheme>()
            .insert_resource(KnownByServer(Some(both)))
            .insert_resource(ShowRecipes::CanMake)
            .insert_resource(first)
            .add_systems(Update, refresh_recipes);
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let grid = app.world_mut().spawn(RecipeGrid::default()).id();
        app.update();
        assert_eq!(tiles(&mut app), [("test:b".to_owned(), false)]);
        app.insert_resource(other);
        app.update();
        // There's nothing for that way, but its page makes it all the same.
        assert_eq!(tiles(&mut app), [("test:a".to_owned(), false)]);
        let counts = |app: &App| *app.world().get::<RecipeCounts>(grid).unwrap();
        assert_eq!((counts(&app).can_make, counts(&app).all), (1, 1));
        app.world_mut().entity_mut(player).insert(Inventory::new());
        app.update();
        assert!(tiles(&mut app).is_empty(), "nothing to make it from");
        assert_eq!((counts(&app).can_make, counts(&app).all), (0, 1));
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
                &default(),
            )
            .into_iter()
            .filter(|(entry, ..)| entry.recipe.starts_with("fixture:repair_pickaxe"))
            .map(|(_, slot, _)| (slot.item, slot.faded))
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
        let (_, slot, _) = shown_recipes(
            content,
            &ListFilter::default(),
            &inventory,
            &have,
            Known::All,
            &default(),
        )
        .into_iter()
        .find(|(entry, ..)| entry.recipe.starts_with("fixture:repair_pickaxe"))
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
        assert!(text.contains("Can repair 1\n"), "{text}");
    }

    /// Repairs are each a tile of their own, and never a way to make the
    /// tool.
    #[test]
    fn repairs_are_not_ways_to_make_a_tool() {
        let content = fixture();
        let mut inventory = Inventory::new();
        for rock in ["fixture:stone", "fixture:granite"] {
            let pickaxe = content.item("fixture:pickaxe").unwrap();
            let pickaxe = pickaxe.state(&[("head", rock), ("handle", "fixture:birch")]);
            let mut worn = ItemStack::one(pickaxe.unwrap());
            worn.data.wear = 40;
            inventory.add(content, worn);
            let stone = content.item("fixture:stone").unwrap();
            let stone = stone.state(&[("rock", rock)]).unwrap();
            inventory.add(content, ItemStack::new(stone, 1));
        }
        let have = craftable_items(&inventory);
        let filter = ListFilter::default();
        let shown = shown_recipes(content, &filter, &inventory, &have, Known::All, &default());
        let repairs: Vec<usize> = (shown.iter())
            .filter(|(entry, ..)| entry.recipe.starts_with("fixture:repair_pickaxe"))
            .map(|(entry, ..)| entry.ways)
            .collect();
        assert_eq!(repairs, [1, 1], "one for each worn pickaxe");

        let ids = |id: &str| -> Vec<String> {
            let recipe = content.recipe(id).unwrap();
            (hand_ways(content, recipe, Known::All).iter())
                .map(|way| way.id.clone())
                .collect()
        };
        let make = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:birch]";
        assert_eq!(ids(make), [make]);
        let mend = "fixture:repair_pickaxe[rock=fixture:stone]";
        assert_eq!(ids(mend), [mend]);

        let matching = |query| {
            let filter = ListFilter(super::super::search::ItemQuery::parse(query));
            shown_recipes(content, &filter, &inventory, &have, Known::All, &default())
                .into_iter()
                .map(|(entry, ..)| entry.recipe)
                .collect::<Vec<_>>()
        };
        assert_eq!(matching("repair").len(), 2);
        assert_eq!(matching("birch RePaIrS stone"), [mend]);
        assert_eq!(matching("repair material:stone"), [mend]);
        assert!(matching("repair category:missing").is_empty());
    }

    /// The way that's picked is the one its tile is for, whatever else its
    /// template can make.
    #[test]
    fn a_picked_way_keeps_its_tile() {
        let recipe = |takes: &str| {
            format!(
                r##"{{ tags: "hand", materials: {{ wood: "#wood" }},
                      inputs: [{{ item: "fixture:{takes}", when: {{ wood: "{{wood}}" }} }}],
                      outputs: [{{ item: "fixture:stick", properties: {{ wood: "{{wood}}" }} }}],
                      time: 1 }}"##
            )
        };
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &recipe("log")),
            ("recipes/b.json5", &recipe("planks")),
        ]);
        let known: std::collections::BTreeSet<String> = (content.recipes.iter())
            .map(|recipe| recipe.id.clone())
            .filter(|id| id.starts_with("test:"))
            .collect();
        let known = Known::Only(&known);
        let mut inventory = Inventory::new();
        for (item, wood) in [("log", "oak"), ("planks", "birch")] {
            let item = content.item(&format!("fixture:{item}")).unwrap();
            let item = item.state(&[("wood", &format!("fixture:{wood}"))]);
            inventory.add(&content, ItemStack::new(item.unwrap(), 1));
        }
        let have = craftable_items(&inventory);
        for picked in ["test:a[wood=fixture:oak]", "test:b[wood=fixture:oak]"] {
            let ways = hand_ways(&content, content.recipe(picked).unwrap(), known);
            assert_eq!(ways.len(), 2, "two buttons");
            let filter = ListFilter::default();
            let shown = shown_recipes(
                &content,
                &filter,
                &inventory,
                &have,
                known,
                &pick(&content, picked),
            );
            let tile = shown.iter().find(|(entry, ..)| entry.recipe == picked);
            assert_eq!(tile.map(|(entry, ..)| entry.ways), Some(2));
        }
        // Nor does it lose it when it can't be made at all, and what else
        // its templates make can.
        let mut birch = Inventory::new();
        for item in ["log", "planks"] {
            let item = content.item(&format!("fixture:{item}")).unwrap();
            let item = item.state(&[("wood", "fixture:birch")]).unwrap();
            birch.add(&content, ItemStack::new(item, 1));
        }
        let have = craftable_items(&birch);
        let picked = "test:b[wood=fixture:oak]";
        let filter = ListFilter::default();
        let shown = shown_recipes(
            &content,
            &filter,
            &birch,
            &have,
            known,
            &pick(&content, picked),
        );
        let tiles: Vec<(&str, usize, bool)> = (shown.iter())
            .map(|(entry, _, can_make)| (entry.recipe.as_str(), entry.ways, *can_make))
            .collect();
        assert_eq!(
            tiles,
            [(picked, 2, true)],
            "birch keeps the group craftable"
        );
        assert!(shown[0].1.faded, "the chosen oak way itself is unavailable");
        assert!(shown[0].0.variants > 1);
        let recipe = content.recipe(picked).unwrap();
        assert_eq!(hand_ways(&content, recipe, known).len(), 2);
    }

    /// A tile stays as what it's of becomes something the player can make.
    #[test]
    fn tiles_stay_as_what_can_be_made_changes() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/a.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:glass" }],
                 outputs: [{ item: "fixture:bucket" }], time: 1 }"#,
        )]);
        let glass = content.default_item("fixture:glass").unwrap();
        let mut some = Inventory::new();
        some.add(&content, ItemStack::new(glass, 1));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content)
            .init_resource::<UiTheme>()
            .insert_resource(KnownByServer(Some(["test:a".to_owned()].into())))
            .insert_resource(ShowRecipes::All)
            .init_resource::<RecipePicks>()
            .add_systems(Update, refresh_recipes);
        let player = app.world_mut().spawn((LocalPlayer, Inventory::new())).id();
        let grid = app.world_mut().spawn(RecipeGrid::default()).id();
        app.update();
        let tile = |app: &App| app.world().get::<Children>(grid).unwrap()[0];
        let before = tile(&app);
        assert_eq!(tiles(&mut app), [("test:a".to_owned(), true)]);
        app.world_mut().entity_mut(player).insert(some);
        app.update();
        assert_eq!(tiles(&mut app), [("test:a".to_owned(), false)]);
        assert_eq!(tile(&app), before, "the same tile");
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
                &default(),
            )
            .into_iter()
            .map(|(entry, ..)| entry.recipe)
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
            .init_resource::<ShowRecipes>()
            .init_resource::<RecipePicks>()
            .add_systems(Update, refresh_recipes);
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let grid = app.world_mut().spawn(RecipeGrid::default()).id();
        app.update();
        let planks = |wood: &str| format!("fixture:planks[wood=fixture:{wood}]");
        let before = tiles(&mut app);
        assert!(before.contains(&(planks("oak"), false)), "{before:?}");
        assert!(!before.contains(&(planks("spruce"), false)));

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

        // Off it, the same item now defaults to spruce.
        app.world_mut().entity_mut(grid).insert(Hovered(false));
        app.update();
        let after = tiles(&mut app);
        assert!(after.contains(&(planks("spruce"), false)));
        assert!(
            !after.iter().any(|(id, _)| *id == planks("oak")),
            "{after:?}"
        );
        assert!(!app.world().get::<RecipeGrid>(grid).unwrap().stale);
    }

    fn view(id: u32, item: ItemState) -> CraftView {
        CraftView {
            id,
            item,
            count: 1,
            max_count: 1,
            making: item,
            ticks: 5,
            total: 10,
            ticks_left: 25,
            weight_to_free: None,
            repair: false,
        }
    }

    #[test]
    fn a_chance_only_output_shows_zero_on_both_rows() {
        use crate::ui::slot::{SlotBadge, SlotPlugin};

        let stone = fixture().default_item("fixture:stone").unwrap();
        let mut job = view(0, stone);
        job.count = 0;
        job.max_count = 2;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SlotPlugin))
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .insert_resource(CraftQueue(vec![job]))
            .add_systems(Update, (show_queue, fill_queue).chain());
        app.world_mut().spawn(QueueRow);
        app.world_mut().spawn((QueueRow, Pickable::IGNORE));
        app.update();
        app.update();
        let world = app.world_mut();
        let mut badges = world.query_filtered::<&Children, With<SlotBadge>>();
        let counts: Vec<_> = badges
            .iter(world)
            .map(|children| world.get::<Text>(children[0]).unwrap().0.as_str())
            .collect();
        assert_eq!(counts, ["0", "0"]);
    }

    /// The screen's queue row shows each job; the hotbar's copy (not to be
    /// clicked) only the first and how many more, clear of the hotbar. The
    /// heading says how long they've left, or that the first waits for
    /// room.
    #[test]
    fn the_queue_shows_its_jobs() {
        let stone = fixture().default_item("fixture:stone").unwrap();
        let name = fixture().item_full_name(stone).unwrap();
        assert!(
            describe_job(fixture(), &view(0, stone), true)
                .starts_with(&format!("1 {name} to come"))
        );
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .insert_resource(CraftQueue((0..3).map(|id| view(id, stone)).collect()))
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
        app.world_mut().resource_mut::<CraftQueue>().0[0].weight_to_free = Some(1.2495);
        app.update();
        assert_eq!(
            app.world().get::<Text>(label).unwrap().0,
            "Free 1.25 more weight"
        );
    }

    #[test]
    fn small_shortfalls_never_read_as_zero_or_round_down() {
        assert_eq!(waiting_text(0.0001), "Free 0.01 more weight");
        assert_eq!(waiting_text(0.124), "Free 0.13 more weight");
    }

    #[test]
    fn seconds_read_well() {
        assert_eq!(seconds(10), "0.5 s");
        assert_eq!(seconds(20), "1 s");
        assert_eq!(seconds(240), "12 s");
    }

    #[test]
    fn clicks_open_a_page_or_craft_several() {
        use PointerButton::*;
        // A plain click opens its page.
        assert_eq!(craft_count(Primary, false, false), None);
        assert_eq!(craft_count(Secondary, false, false), Some(CRAFT_BATCH));
        assert_eq!(craft_count(Primary, true, false), Some(MAX_REQUEST));
        // Unique items, each its own entry: a handful.
        assert_eq!(craft_count(Primary, true, true), Some(UNIQUE_BATCH));
        assert_eq!(craft_count(Middle, false, false), None);
    }

    /// Showing only what can be made leaves out the faded recipes, and the
    /// counts stay those of both.
    #[test]
    fn the_grid_can_show_only_what_can_be_made() {
        let content = fixture();
        let stone = content.default_item("fixture:stone").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(stone, 9));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .init_resource::<UiTheme>()
            .init_resource::<KnownByServer>()
            .init_resource::<ShowRecipes>()
            .init_resource::<RecipePicks>()
            .add_systems(Update, refresh_recipes);
        app.world_mut().spawn((LocalPlayer, inventory));
        let grid = app.world_mut().spawn(RecipeGrid::default()).id();
        app.update();
        let all = tiles(&mut app);
        let can: Vec<_> = all.iter().filter(|(_, faded)| !faded).cloned().collect();
        assert!(!can.is_empty() && can.len() < all.len(), "{all:?}");
        let counts = RecipeCounts {
            can_make: can.len(),
            all: all.len(),
        };
        assert_eq!(app.world().get::<RecipeCounts>(grid), Some(&counts));

        app.insert_resource(ShowRecipes::CanMake);
        app.update();
        assert_eq!(tiles(&mut app), can);
        assert_eq!(app.world().get::<RecipeCounts>(grid), Some(&counts));
    }

    /// An open page has the queue's room only while nothing's in it.
    #[test]
    fn the_queue_makes_room_only_while_its_empty() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Page>()
            .init_resource::<CraftQueue>()
            .add_systems(Update, show_queue_section);
        let section = app.world_mut().spawn((QueueSection, Node::default())).id();
        let stone = fixture().default_item("fixture:stone").unwrap();
        for (at, jobs, shows) in [
            (Looking::Nothing, vec![], true),
            (Looking::Making(String::new()), vec![], false),
            (Looking::Making(String::new()), vec![view(1, stone)], true),
        ] {
            app.world_mut().resource_mut::<Page>().open(at.clone());
            app.insert_resource(CraftQueue(jobs));
            app.update();
            let shown = app.world().get::<Node>(section).unwrap().display;
            assert_eq!(shown == Display::Flex, shows, "{at:?}");
        }
    }

    /// Under the pointer too, a tile only fades once no way is left.
    #[test]
    fn a_hovered_tile_fades_once_no_way_is_left() {
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:{takes}" }}],
                      outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
            )
        };
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &recipe("bluebell")),
            ("recipes/b.json5", &recipe("lamp")),
            (
                "recipes/c.json5",
                &recipe("glass").replace("bucket", "wrench"),
            ),
        ]);
        let item = |id: &str| content.default_item(&format!("fixture:{id}")).unwrap();
        let both = ["test:a", "test:b", "test:c"].map(str::to_owned).into();
        let mut inventory = Inventory::new();
        for id in ["bluebell", "lamp", "glass"] {
            inventory.add(&content, ItemStack::new(item(id), 1));
        }
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .init_resource::<UiTheme>()
            .insert_resource(KnownByServer(Some(both)))
            // So what's shown changes, and is held.
            .insert_resource(ShowRecipes::CanMake)
            .init_resource::<RecipePicks>()
            .add_systems(Update, refresh_recipes);
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let grid = app.world_mut().spawn(RecipeGrid::default()).id();
        app.update();
        app.world_mut().entity_mut(grid).insert(Hovered(true));
        let bucket = |app: &mut App| {
            let all = tiles(app);
            all.into_iter().find(|(id, _)| id == "test:a").unwrap().1
        };
        for (gone, faded) in [("glass", false), ("bluebell", false), ("lamp", true)] {
            let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
            inventory.remove(item(gone), 1);
            app.update();
            assert_eq!(bucket(&mut app), faded, "without {gone}");
        }
    }
}
