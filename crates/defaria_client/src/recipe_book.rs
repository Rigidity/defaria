//! The recipe book: the recipes the player knows (see
//! `defaria_core::recipe_knowledge`), filling in as they learn more.
//!
//! - R opens and closes it, while no other screen is open (Escape closes
//!   it too).
//! - It lists each recipe file the player knows a recipe of, grouped by
//!   who makes it (by hand first, then each machine tag), as what it
//!   gives, what it takes and its time, for the first combination of its
//!   materials they know, with how many more they know. Searching
//!   narrows it to recipes taking or giving a matching item.
//! - It says how many of all the recipe files they know, without listing
//!   the rest.
//! - Recipes learned since the book was last opened are marked new.
//!
//! What's known comes from the server ([`KnownByServer`]); before it says,
//! and in creative, every recipe is in the book.

use std::collections::{BTreeMap, BTreeSet};

use bevy::prelude::*;

use crate::{
    input::actions::Actions,
    inventory_screen::{
        crafting::{KnownByServer, output_text},
        list::ListFilter,
        search::{ItemQuery, SearchBox},
    },
    session::GameState,
    ui::{
        ItemSlot, OwnTooltip, Tooltip, UiScreen, UiTheme, fluid::format_fluid, item_slot,
        scroll_panel, text_field::text_field, typing,
    },
};
use defaria_core::{
    content::{
        BlockState, Content, HAND, ItemState, MachineRecipes, Recipe, RecipeInput, RecipeOutput,
    },
    crafting::input_name,
    game_mode::GameMode,
    network::TICKS_PER_SECOND,
    player::LocalPlayer,
    recipe_knowledge::Known,
    settings::Action,
};

/// How wide the book's panel is, in logical pixels.
const BOOK_WIDTH: f32 = 620.0;
/// How tall its list is, in logical pixels.
const LIST_HEIGHT: f32 = 400.0;

pub struct RecipeBookPlugin;

impl Plugin for RecipeBookPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BookSeen>()
            .register_type::<RecipeBook>()
            .register_type::<BookRow>()
            .add_systems(OnEnter(GameState::Playing), forget_seen)
            .add_systems(
                Update,
                (first_seen, toggle_book.run_if(not(typing)), fill_book).chain(),
            );
    }
}

/// The recipes the book has shown, so those learned since are marked new:
/// `None` in a new world until the server first says what's known, which
/// is all seen (nothing the player already knew is news).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct BookSeen(pub Option<BTreeSet<String>>);

/// The book's root; despawning it closes it.
#[derive(Component, Reflect, Debug, Clone, Default)]
#[reflect(Component)]
#[require(UiScreen)]
pub struct RecipeBook {
    /// The recipes new since it was last opened, as it opened.
    pub new: BTreeSet<String>,
}

/// Where the book lists its recipes; its [`ListFilter`] is the search.
#[derive(Component, Debug, Clone, Copy)]
struct BookList;

/// The line saying how many recipes are known.
#[derive(Component, Debug, Clone, Copy)]
struct BookCount;

/// A recipe's row in the book: its recipe's id, whether it's new, and
/// how many more combinations of its file are known.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
pub struct BookRow {
    pub recipe: String,
    pub new: bool,
    pub more: usize,
}

fn forget_seen(mut seen: ResMut<BookSeen>) {
    seen.set_if_neq(BookSeen::default());
}

/// What the player knows when the server first says is all seen.
fn first_seen(known: Res<KnownByServer>, mut seen: ResMut<BookSeen>) {
    if seen.0.is_none()
        && let Some(known) = &known.0
    {
        seen.0 = Some(known.clone());
    }
}

/// Which recipes are in the book: all in creative, or before the server
/// says; otherwise those known.
pub fn book_known<'a>(known: &'a KnownByServer, mode: Option<&GameMode>) -> Known<'a> {
    if mode.is_some_and(|mode| mode.is_creative()) {
        Known::All
    } else {
        known.known()
    }
}

fn toggle_book(
    mut commands: Commands,
    actions: Actions,
    open: Query<Entity, With<RecipeBook>>,
    screens: Query<(), With<UiScreen>>,
    theme: Res<UiTheme>,
    known: Res<KnownByServer>,
    mut seen: ResMut<BookSeen>,
) {
    if !actions.just_pressed(Action::RecipeBook) {
        return;
    }
    if let Some(book) = open.iter().next() {
        // Escape may close it this frame too.
        commands.entity(book).try_despawn();
        return;
    }
    if !screens.is_empty() {
        return;
    }
    // What's new follows what the server says is known, whatever the
    // book shows (all of it in creative, or before the server says).
    let new = match (&known.0, &seen.0) {
        (Some(known), Some(before)) => known.difference(before).cloned().collect(),
        _ => BTreeSet::new(),
    };
    if let Some(known) = &known.0 {
        seen.0 = Some(known.clone());
    }
    spawn_book(&mut commands, &theme, RecipeBook { new });
}

fn spawn_book(commands: &mut Commands, theme: &UiTheme, book: RecipeBook) {
    commands
        .spawn((
            Name::new("Recipe book"),
            book,
            DespawnOnExit(GameState::Playing),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(theme.backdrop),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(8),
                    padding: UiRect::all(px(theme.panel_padding)),
                    border: UiRect::all(px(theme.panel_edge)),
                    border_radius: BorderRadius::all(px(theme.panel_radius)),
                    width: px(BOOK_WIDTH),
                    ..default()
                },
                BackgroundColor(theme.panel),
                BorderColor::all(theme.panel_border),
            ))
            .with_children(|panel| {
                panel.spawn((
                    Node {
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    children![
                        (
                            Text::new("Recipe book"),
                            theme.title_font(),
                            TextColor(theme.text)
                        ),
                        (
                            BookCount,
                            Text::default(),
                            theme.text_font(),
                            TextColor(theme.text_dim),
                        ),
                    ],
                ));
                panel.spawn((
                    SearchBox,
                    text_field(
                        theme,
                        BOOK_WIDTH - 2.0 * theme.panel_padding,
                        "Search: words, category:, material:",
                        64,
                    ),
                ));
                scroll_panel(
                    panel,
                    theme,
                    Node {
                        width: px(BOOK_WIDTH - 2.0 * theme.panel_padding - 20.0),
                        height: px(LIST_HEIGHT),
                        flex_direction: FlexDirection::Column,
                        row_gap: px(4),
                        ..default()
                    },
                    theme.slot_size,
                    (BookList, ListFilter::default(), Name::new("Recipe list")),
                    |_| {},
                );
            });
        });
}

/// One row of the book: a recipe file's first known combination, how
/// many more of its combinations are known, and whether any is new.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry<'a> {
    pub recipe: &'a Recipe,
    pub more: usize,
    pub new: bool,
}

/// What the book lists: groups by who makes the recipes (`hand` first,
/// then other tags by name), each the recipe files known, in load order,
/// that take or give an item matching `query`. And how many recipe files
/// are known, of how many.
pub fn book<'a>(
    content: &'a Content,
    known: Known,
    new: &dyn Fn(&str) -> bool,
    query: &ItemQuery,
) -> (Vec<(String, Vec<Entry<'a>>)>, usize, usize) {
    let mut files: Vec<(&str, Vec<&Recipe>)> = Vec::new();
    for recipe in &content.recipes {
        match files
            .iter_mut()
            .find(|(file, _)| *file == recipe.template())
        {
            Some((_, recipes)) => recipes.push(recipe),
            None => files.push((recipe.template(), vec![recipe])),
        }
    }
    let total = files.len();
    let mut groups: BTreeMap<(bool, String), Vec<Entry>> = BTreeMap::new();
    let mut known_files = 0;
    for (_, recipes) in &files {
        let mine: Vec<&Recipe> = (recipes.iter().copied())
            .filter(|recipe| known.allows(&recipe.id))
            .collect();
        if mine.is_empty() {
            continue;
        }
        known_files += 1;
        let matching: Vec<&Recipe> = (mine.iter().copied())
            .filter(|recipe| {
                query.is_empty() || items_of(recipe).any(|item| query.matches(content, item))
            })
            .collect();
        let Some(&shown) = matching.first() else {
            continue;
        };
        let entry = Entry {
            recipe: shown,
            more: mine.len() - 1,
            new: mine.iter().any(|recipe| new(&recipe.id)),
        };
        for tag in &shown.tags {
            // Hand first, then the rest by name.
            let key = (tag != HAND, tag.clone());
            groups.entry(key).or_default().push(entry.clone());
        }
    }
    let groups = groups
        .into_iter()
        .map(|((_, tag), entries)| (tag, entries))
        .collect();
    (groups, known_files, total)
}

/// What a group of recipes is called: "By hand", or its tag made a
/// heading ("Smelting").
pub fn group_name(tag: &str) -> String {
    if tag == HAND {
        return "By hand".to_owned();
    }
    let words = tag.replace('_', " ");
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Every item a recipe takes, gives or mends.
fn items_of(recipe: &Recipe) -> impl Iterator<Item = ItemState> + '_ {
    let inputs = recipe.inputs.iter().flat_map(|input| match input {
        RecipeInput::Item { items, .. } => items.as_slice(),
        _ => &[],
    });
    let repaired = recipe.repair.iter().flat_map(|repair| &repair.items);
    (recipe.item_outputs().map(|output| output.item))
        .chain(inputs.copied())
        .chain(repaired.copied())
}

/// What a recipe's row says beside its slots: what it makes (or mends),
/// from what, and how long it takes.
fn row_text(
    content: &Content,
    recipe: &Recipe,
    machine: Option<(&MachineRecipes, bool)>,
) -> String {
    let fuel = machine.is_some_and(|(_, fuel)| fuel);
    let mut made: Vec<String> = Vec::new();
    for output in &recipe.outputs {
        match output {
            RecipeOutput::Item(output) => made.push(output_text(content, output)),
            RecipeOutput::Fluid { fluid, amount } => made.push(format!(
                "{} {}",
                format_fluid(*amount),
                crate::ui::fluid::fluid_name(content, fluid)
            )),
            RecipeOutput::Energy(_) if fuel => made.push("stored heat".to_owned()),
            RecipeOutput::Energy(joules) => made.push(format!("{} J", joules)),
        }
    }
    if let Some(repair) = &recipe.repair {
        let name = (repair.items.first())
            .and_then(|&item| content.item_name(item))
            .unwrap_or_default();
        made.push(format!("Repairs {name}"));
    }
    let mut takes: Vec<String> = Vec::new();
    for input in &recipe.inputs {
        match input {
            RecipeInput::Item { items, count, keep } => {
                let kept = if *keep { ", kept" } else { "" };
                takes.push(format!("{count} {}{kept}", input_name(content, items)));
            }
            RecipeInput::Fluid { fluid, amount } => takes.push(format!(
                "{} {}",
                format_fluid(*amount),
                crate::ui::fluid::fluid_name(content, fluid)
            )),
            RecipeInput::Energy(_) => {}
        }
    }
    let cost = machine.map_or_else(|| recipe.uses(), |(spec, _)| spec.uses(recipe));
    if cost > 0 {
        takes.push(if fuel {
            if recipe.min_heat > 0 {
                "hot fuel"
            } else {
                "burning fuel"
            }
            .to_owned()
        } else {
            format!("{cost} J")
        });
    }
    let seconds = machine.map_or(recipe.ticks, |(spec, _)| spec.ticks(recipe)) as f32
        / TICKS_PER_SECOND as f32;
    format!(
        "{} from {} ({} s)",
        made.join(", "),
        takes.join(", "),
        format!("{seconds:.1}").trim_end_matches(".0")
    )
}

/// Fills the book's list, and keeps it in step with what's known and the
/// search.
fn fill_book(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    seen: Res<BookSeen>,
    mode: Option<Single<&GameMode, With<LocalPlayer>>>,
    books: Query<&RecipeBook>,
    lists: Query<(Entity, Ref<ListFilter>, Option<&Children>), With<BookList>>,
    mut counts: Query<&mut Text, With<BookCount>>,
) {
    let Ok(open) = books.single() else {
        return;
    };
    let shown = book_known(&known, mode.as_deref().copied());
    for (list, filter, children) in &lists {
        if !filter.is_changed() && !known.is_changed() && !content.is_changed() {
            continue;
        }
        // New since it opened, or learned while it's open.
        let learned = |id: &str| {
            let known = known.0.as_ref().is_some_and(|known| known.contains(id));
            known && seen.0.as_ref().is_some_and(|seen| !seen.contains(id))
        };
        let new = |id: &str| open.new.contains(id) || learned(id);
        let (groups, known_files, total) = book(&content, shown, &new, &filter.0);
        for mut count in &mut counts {
            count.0 = format!("{known_files} of {total} known");
        }
        for &child in children.into_iter().flatten() {
            commands.entity(child).despawn();
        }
        commands.entity(list).with_children(|list| {
            if groups.is_empty() {
                list.spawn((
                    Text::new("No recipes match."),
                    theme.text_font(),
                    TextColor(theme.text_dim),
                ));
            }
            for (tag, entries) in groups {
                list.spawn((
                    Text::new(group_name(&tag)),
                    theme.title_font(),
                    TextColor(theme.text),
                    Node {
                        margin: UiRect::top(px(6)),
                        ..default()
                    },
                ));
                for entry in entries {
                    for text in descriptions(&content, entry.recipe, &tag) {
                        list.spawn(book_row(&theme, &entry, text));
                    }
                }
            }
        });
    }
}

/// A shared recipe can have a fuel cost in one machine and an
/// electrical cost in another. Give each its own row and tooltip.
fn descriptions(content: &Content, recipe: &Recipe, tag: &str) -> Vec<String> {
    let mut machines = Vec::new();
    if recipe.uses() > 0 || recipe.generates() > 0 {
        for block in &content.blocks {
            let Some((state, machine, spec)) = (0..block.state_count).find_map(|offset| {
                let state = BlockState(block.first_state + offset);
                let machine = content.machine(state)?;
                let spec = machine.recipes.as_ref()?;
                (spec.tags.iter().any(|t| t == tag) && content.can_run(machine, recipe))
                    .then_some((state, machine, spec))
            }) else {
                continue;
            };
            machines.push((
                crate::machine_screen::machine_name(content, state),
                spec,
                crate::machine_screen::fuel_only(content, machine),
            ));
        }
    }
    if !machines.iter().any(|(_, _, fuel)| *fuel) {
        return vec![row_text(content, recipe, None)];
    }
    machines
        .into_iter()
        .map(|(name, spec, fuel)| {
            format!("{name} · {}", row_text(content, recipe, Some((spec, fuel))))
        })
        .collect()
}

/// A recipe's row: the slot of what it makes, then what it says.
fn book_row(theme: &UiTheme, entry: &Entry, mut text: String) -> impl Bundle {
    let recipe = entry.recipe;
    let item = recipe
        .item_outputs()
        .next()
        .map(|output| (output.item, output.min.max(1)))
        .or_else(|| (recipe.repair.as_ref()?.items.first()).map(|&item| (item, 1)));
    let slot = ItemSlot {
        item: item.map(|(item, _)| item),
        count: item.map_or(0, |(_, count)| count),
        ..default()
    };
    if entry.more > 0 {
        text.push_str(&format!(", and {} more like it", entry.more));
    }
    let new = if entry.new { "New " } else { "" };
    (
        Name::new(format!("Recipe {}", recipe.id)),
        BookRow {
            recipe: recipe.id.clone(),
            new: entry.new,
            more: entry.more,
        },
        Node {
            column_gap: px(8),
            align_items: AlignItems::Center,
            ..default()
        },
        children![
            (item_slot(theme, slot), OwnTooltip, Tooltip(text.clone())),
            (
                Text::new(format!("{new}{text}")),
                theme.text_font(),
                TextColor(if entry.new {
                    theme.slot_selected
                } else {
                    theme.text
                }),
                Node {
                    max_width: px(BOOK_WIDTH - 120.0),
                    ..default()
                },
            )
        ],
    )
}

#[cfg(test)]
mod tests;
