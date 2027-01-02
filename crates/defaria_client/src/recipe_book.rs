//! The recipe book: the recipes the player knows (see
//! `defaria_core::recipe_knowledge`), filling in as they learn more.
//!
//! - R opens and closes it, while no other screen is open (Escape closes
//!   it too).
//! - On the left it lists each recipe file the player knows a recipe of,
//!   grouped by who makes it (by hand first, then each machine tag), as
//!   what the first combination of its materials they know gives. Files
//!   of one group that make the same item are one entry.
//!   Searching narrows it to recipes taking or giving a matching item.
//! - On the right is the one picked: each way they know to make the item,
//!   whichever recipe it's by, by hand or in a machine, with what that
//!   takes and how long.
//! - It says how many of all the recipe files they know, without listing
//!   the rest.
//! - Recipes learned since the book was last opened are marked new.
//!
//! What's known comes from the server ([`KnownByServer`]); before it says,
//! and in creative, every recipe is in the book.

use std::collections::{BTreeMap, BTreeSet};

use bevy::{
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};

use crate::machine_screen::{fuel_only, machine_name};
use crate::{
    frame::{FrameTitle, LEFT_COLUMNS, RIGHT_COLUMNS, columns_width, dim_label, frame, frame_root},
    input::actions::Actions,
    inventory_screen::{
        crafting::{KnownByServer, output_text, seconds},
        list::ListFilter,
        making::range,
        screen::rule,
        search::{ItemQuery, SearchBox},
    },
    quest_screen::list_heading,
    session::GameState,
    ui::format::format_energy,
    ui::{
        ItemIcon, Mark, PickRow, UiScreen, UiTheme, fluid_name, format_fluid, mark, pick_row,
        row::{ROW_GAP, ROW_HEIGHT},
        scroll_panel, text_field, typing,
    },
};
use defaria_core::{
    content::{
        BlockState, Content, HAND, ItemOutput, ItemState, MachineRecipes, Recipe, RecipeInput,
        RecipeOutput,
    },
    crafting::input_name,
    game_mode::GameMode,
    player::LocalPlayer,
    recipe_knowledge::Known,
    settings::Action,
};

/// An icon in the book.
const ICON: f32 = 24.0;

pub struct RecipeBookPlugin;

impl Plugin for RecipeBookPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BookSeen>()
            .init_resource::<PickedEntry>()
            .register_type::<RecipeBook>()
            .register_type::<BookRow>()
            .add_systems(OnEnter(GameState::Playing), forget_seen)
            .add_systems(
                Update,
                (
                    first_seen,
                    toggle_book.run_if(not(typing)),
                    fill_book,
                    (mark_the_picked, show_picked),
                )
                    .chain(),
            );
    }
}

/// The recipes the book has shown, so those learned since are marked new:
/// `None` in a new world until the server first says what's known, which
/// is all seen (nothing the player already knew is news).
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct BookSeen(pub Option<BTreeSet<String>>);

/// The recipe picked in the book, by id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct PickedEntry(pub Option<String>);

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

/// Where the recipe picked is shown.
#[derive(Component, Debug, Clone, Copy)]
struct BookDetails;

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
    /// How many recipe files make it, by hand or in this group's machines.
    pub recipes: usize,
}

fn forget_seen(mut seen: ResMut<BookSeen>, mut picked: ResMut<PickedEntry>) {
    seen.set_if_neq(BookSeen::default());
    picked.set_if_neq(PickedEntry::default());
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
    let key = actions.binding(Action::RecipeBook).label();
    spawn_book(&mut commands, &theme, RecipeBook { new }, key);
}

/// Spawns the book: the list on the left (filled by [`fill_book`]), the
/// recipe picked on the right (filled by [`show_picked`]). `key` closes it,
/// as its frame says.
fn spawn_book(commands: &mut Commands, theme: &UiTheme, book: RecipeBook, key: String) {
    let title = FrameTitle {
        name: "Recipes".into(),
        close: key,
        ..default()
    };
    let column = |row_gap| Node {
        flex_direction: FlexDirection::Column,
        height: percent(100),
        row_gap: px(row_gap),
        ..default()
    };
    let scrollbar = theme.scrollbar_gap + theme.scrollbar_width;
    let list = |half: &mut ChildSpawnerCommands| {
        let width = columns_width(theme, LEFT_COLUMNS);
        let hint = "Search: words, category:, material:";
        half.spawn((SearchBox, text_field(theme, width, hint, 64)));
        let node = Node {
            width: px(width - scrollbar),
            ..column(ROW_GAP)
        };
        let extra = (BookList, ListFilter::default(), Name::new("Recipe list"));
        scroll_panel(half, theme, node, ROW_HEIGHT + ROW_GAP, extra, |_| {});
        half.spawn((BookCount, dim_label(theme, "")));
    };
    let details = |half: &mut ChildSpawnerCommands| {
        let node = Node {
            width: px(columns_width(theme, RIGHT_COLUMNS) - scrollbar),
            ..column(8.0)
        };
        let extra = (BookDetails, Name::new("Recipe"));
        scroll_panel(half, theme, node, theme.lines(1) * 2.0, extra, |_| {});
    };
    (commands.spawn((
        Name::new("Recipe book"),
        book,
        DespawnOnExit(GameState::Playing),
        frame_root(theme),
    )))
    .with_children(|root| frame(root, theme, title, (), list, details));
}

/// One row of the book: the first known combination of a recipe file, how
/// many more things its combinations make, and whether any is new. Files
/// whose first makes the same item are one row, and `recipes` is how many
/// of the group's are on its page ([`on_its_page`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry<'a> {
    pub recipe: &'a Recipe,
    pub more: usize,
    pub new: bool,
    pub recipes: usize,
    /// Everything it makes.
    makes: BTreeSet<ItemState>,
}

impl Entry<'_> {
    /// Takes in another file's entry, of the same group.
    fn take_in(&mut self, other: Self) {
        self.makes.extend(other.makes);
        self.more = self.makes.len() - 1;
        self.new |= other.new;
    }
}

/// Recipes by the file they're of, which are alike but for their materials,
/// in the order they're loaded in.
pub fn by_file<'a>(recipes: impl IntoIterator<Item = &'a Recipe>) -> Vec<Vec<&'a Recipe>> {
    let mut files: Vec<Vec<&Recipe>> = Vec::new();
    for recipe in recipes {
        match (files.iter_mut()).find(|file| file[0].template() == recipe.template()) {
            Some(file) => file.push(recipe),
            None => files.push(vec![recipe]),
        }
    }
    files
}

/// What the book lists: groups by who makes the recipes (`hand` first,
/// then other tags by name), each the recipe files known, in load order,
/// that take or give an item or fluid matching `query`. And how many recipe files
/// are known, of how many.
pub fn book<'a>(
    content: &'a Content,
    known: Known,
    new: &dyn Fn(&str) -> bool,
    query: &ItemQuery,
) -> (Vec<(String, Vec<Entry<'a>>)>, usize, usize) {
    let files = by_file(&content.recipes);
    let repair_query = query.for_repairs();
    let total = files.len();
    let mut groups: BTreeMap<(bool, String), Vec<Entry>> = BTreeMap::new();
    let mut known_files = 0;
    for recipes in &files {
        let mine: Vec<&Recipe> = (recipes.iter().copied())
            .filter(|recipe| known.allows(&recipe.id))
            .collect();
        if mine.is_empty() {
            continue;
        }
        known_files += 1;
        let matching: Vec<&Recipe> = (mine.iter().copied())
            .filter(|recipe| {
                query.is_empty()
                    || items_of(recipe).any(|item| query.matches(content, item))
                    || fluids_of(recipe)
                        .any(|id| query.matches_plain_name(&fluid_name(content, id)))
                    || recipe.repair.as_ref().is_some_and(|repair| {
                        repair
                            .items
                            .iter()
                            .any(|&item| repair_query.matches(content, item))
                    })
            })
            .collect();
        let Some(&shown) = matching.first() else {
            continue;
        };
        let makes: BTreeSet<ItemState> = mine.iter().filter_map(|recipe| recipe.makes()).collect();
        let entry = Entry {
            recipe: shown,
            // Of one that makes no item, its combinations.
            more: makes.len().checked_sub(1).unwrap_or(mine.len() - 1),
            new: mine.iter().any(|recipe| new(&recipe.id)),
            recipes: 1,
            makes,
        };
        for tag in &shown.tags {
            // Hand first, then the rest by name.
            let key = (tag != HAND, tag.clone());
            let group = groups.entry(key).or_default();
            // Only one that shows the same: its page has this one's then.
            let same = (group.iter_mut()).find(|there| there.recipe.makes_same(shown));
            match same {
                Some(there) => there.take_in(entry.clone()),
                None => group.push(entry.clone()),
            }
        }
    }
    let groups = (groups.into_iter())
        .map(|((_, tag), mut entries)| {
            for entry in &mut entries {
                let page = on_its_page(content, entry.recipe, known);
                entry.recipes = page.iter().filter(|(way, _)| way.has_tag(&tag)).count();
            }
            (tag, entries)
        })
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

/// Every fluid a recipe takes or gives.
fn fluids_of(recipe: &Recipe) -> impl Iterator<Item = &str> {
    let inputs = recipe.inputs.iter().filter_map(|input| match input {
        RecipeInput::Fluid { fluid, .. } => Some(fluid.as_str()),
        _ => None,
    });
    let outputs = recipe.outputs.iter().filter_map(|output| match output {
        RecipeOutput::Fluid { fluid, .. } => Some(fluid.as_str()),
        _ => None,
    });
    inputs.chain(outputs)
}

/// Every item a recipe takes or gives. Repairs also match their own label.
fn items_of(recipe: &Recipe) -> impl Iterator<Item = ItemState> + '_ {
    let inputs = recipe.inputs.iter().flat_map(|input| match input {
        RecipeInput::Item { items, .. } => items.as_slice(),
        _ => &[],
    });
    (recipe.item_outputs().map(|output| output.item)).chain(inputs.copied())
}

/// What a recipe takes or gives one of, in words and, if it's an item, which
/// it can be.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    /// Every item that it can be: the first is its icon.
    pub items: Vec<ItemState>,
    /// How many of them, where that's all there is to say.
    pub count: Option<u32>,
    /// How many otherwise, as it's said beside one: "1-3", "25%", "1, kept".
    pub note: String,
    /// The fluid it is, by its block's id.
    pub fluid: Option<String>,
}

impl Part {
    fn icon(&self) -> Option<ItemState> {
        self.items.first().copied()
    }
}

/// How many of an output there are, beside its icon, where that's up to
/// chance.
fn output_note(output: &ItemOutput) -> Option<String> {
    let count = range(output.min, output.max);
    let chance = || format!("{}%", (output.chance * 100.0).round());
    match (output.chance < 1.0, output.max > 1) {
        (false, _) => (output.min != output.max).then_some(count),
        (true, false) => Some(chance()),
        (true, true) => Some(format!("{count}, {}", chance())),
    }
}

/// A way to make a recipe: who makes it so, what that takes and gives, and
/// how long it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    /// The machines that make it so, by name; none by hand.
    pub machines: Vec<String>,
    pub gives: Vec<Part>,
    pub takes: Vec<Part>,
    pub time: String,
}

impl Way {
    /// Who makes it so.
    pub fn who(&self) -> String {
        match self.machines.as_slice() {
            [] => "By hand".to_owned(),
            machines => machines.join(", "),
        }
    }
}

/// What a recipe gives, or mends. The energy a machine makes of `fuel` is
/// its own heat.
fn gives(content: &Content, recipe: &Recipe, fuel: bool) -> Vec<Part> {
    let outputs = recipe.outputs.iter().map(|output| match output {
        RecipeOutput::Item(output) => {
            let note = output_note(output);
            Part {
                text: output_text(content, output),
                items: vec![output.item],
                count: note.is_none().then_some(output.max),
                note: note.unwrap_or_default(),
                fluid: None,
            }
        }
        RecipeOutput::Fluid { fluid, amount } => Part {
            text: format!("{} {}", format_fluid(*amount), fluid_name(content, fluid)),
            fluid: Some(fluid.clone()),
            ..default()
        },
        RecipeOutput::Energy(_) if fuel => Part {
            text: "stored heat".to_owned(),
            ..default()
        },
        RecipeOutput::Energy(joules) => Part {
            text: format_energy(*joules),
            ..default()
        },
    });
    let repairs = recipe.repair.iter().map(|repair| {
        let item = repair.items.first();
        let name = item.and_then(|&item| content.item_name(item));
        Part {
            text: format!("Repairs {}", name.unwrap_or_default()),
            items: repair.items.clone(),
            note: format!("mended {}%", (repair.share * 100.0).round()),
            ..default()
        }
    });
    outputs.chain(repairs).collect()
}

/// How `recipe` is made, in a machine by its numbers and whether it's one
/// that burns fuel, or by hand.
fn way(content: &Content, recipe: &Recipe, machine: Option<(&MachineRecipes, bool)>) -> Way {
    let fuel = machine.is_some_and(|(_, fuel)| fuel);
    let mut takes: Vec<Part> = Vec::new();
    for input in &recipe.inputs {
        match input {
            RecipeInput::Item { items, count, keep } => {
                let kept = if *keep { ", not used up" } else { "" };
                takes.push(Part {
                    text: format!("{count} {}{kept}", input_name(content, items)),
                    items: items.clone(),
                    count: (!keep).then_some(*count),
                    note: match *keep {
                        true => format!("{count}, kept"),
                        false => String::new(),
                    },
                    fluid: None,
                });
            }
            RecipeInput::Fluid { fluid, amount } => takes.push(Part {
                text: format!("{} {}", format_fluid(*amount), fluid_name(content, fluid)),
                fluid: Some(fluid.clone()),
                ..default()
            }),
            RecipeInput::Energy(_) => {}
        }
    }
    let cost = machine.map_or_else(|| recipe.uses(), |(spec, _)| spec.uses(recipe));
    if cost > 0 {
        let text = match (fuel, recipe.min_heat > 0) {
            (true, true) => "Hot fuel".to_owned(),
            (true, false) => "Burning fuel".to_owned(),
            (false, _) => format_energy(cost),
        };
        takes.push(Part { text, ..default() });
    }
    Way {
        machines: Vec::new(),
        gives: gives(content, recipe, fuel),
        takes,
        time: seconds(machine.map_or(recipe.ticks, |(spec, _)| spec.ticks(recipe))),
    }
}

/// How the machine in `state` makes `recipe`, if it can.
pub fn way_in(content: &Content, recipe: &Recipe, state: BlockState) -> Option<Way> {
    let machine = content.machine(state)?;
    if !content.can_run(machine, recipe) {
        return None;
    }
    let by = (machine.recipes.as_ref()?, fuel_only(content, machine));
    Some(Way {
        machines: vec![machine_name(content, state)],
        ..way(content, recipe, Some(by))
    })
}

/// Every way to make `recipe`: by hand, then in each machine that can, those
/// it's the same in together.
pub fn ways(content: &Content, recipe: &Recipe) -> Vec<Way> {
    let mut ways: Vec<Way> = Vec::new();
    if recipe.tags.iter().any(|tag| tag == HAND) {
        ways.push(way(content, recipe, None));
    }
    for block in &content.blocks {
        let mut states =
            (0..block.state_count).map(|offset| BlockState(block.first_state + offset));
        let Some(mut way) = states.find_map(|state| way_in(content, recipe, state)) else {
            continue;
        };
        let same = ways.iter_mut().find(|other| {
            !other.machines.is_empty()
                && (&other.gives, &other.takes, &other.time) == (&way.gives, &way.takes, &way.time)
        });
        match same {
            Some(other) => other.machines.append(&mut way.machines),
            None => ways.push(way),
        }
    }
    ways
}

/// The recipes on the page of `recipe`: itself, then the others `known`
/// that make the same item, the first of each file with how many more of
/// it do.
fn on_its_page<'a>(
    content: &'a Content,
    recipe: &'a Recipe,
    known: Known,
) -> Vec<(&'a Recipe, usize)> {
    let mut page = vec![(recipe, 0)];
    let others =
        (content.recipes.iter()).filter(|other| other.id != recipe.id && other.makes_same(recipe));
    for other in others.filter(|other| known.allows(&other.id)) {
        match (page.iter_mut()).find(|(there, _)| there.template() == other.template()) {
            Some((_, more)) => *more += 1,
            None => page.push((other, 0)),
        }
    }
    page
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
    mut picked: ResMut<PickedEntry>,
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
            count.0 = format!("You know {known_files} of {total}");
        }
        // What's picked stays picked while it's listed. As the book opens,
        // the first that's new is.
        let listed = || groups.iter().flat_map(|(_, entries)| entries);
        let first_new = listed().find(|entry| filter.is_added() && entry.new);
        let kept = listed().find(|entry| picked.0.as_ref() == Some(&entry.recipe.id));
        // Or what makes the same, if it's now another's row.
        let was = (picked.0.as_ref()).and_then(|id| content.recipe(id));
        let alike = listed().find(|entry| was.is_some_and(|was| was.makes_same(entry.recipe)));
        let pick = (first_new.or(kept).or(alike)).or(listed().next());
        picked.set_if_neq(PickedEntry(pick.map(|entry| entry.recipe.id.clone())));
        for &child in children.into_iter().flatten() {
            commands.entity(child).despawn();
        }
        commands.entity(list).with_children(|list| {
            if groups.is_empty() {
                list.spawn(dim_label(&theme, "No recipes match."));
            }
            for (n, (tag, entries)) in groups.iter().enumerate() {
                list.spawn(list_heading(&theme, &group_name(tag), n == 0));
                for entry in entries {
                    book_row(list, &theme, &content, entry);
                }
            }
        });
    }
}

/// A recipe's row: what it gives, and how many more like it are known.
fn book_row(list: &mut ChildSpawnerCommands, theme: &UiTheme, content: &Content, entry: &Entry) {
    let recipe = entry.recipe;
    let gives = gives(content, recipe, false);
    // Several recipes may each give another number of it.
    let name = (recipe.makes().filter(|_| entry.recipes > 1))
        .and_then(|item| content.item_full_name(item));
    let text = name.unwrap_or_else(|| {
        let texts: Vec<&str> = gives.iter().map(|part| part.text.as_str()).collect();
        texts.join(", ")
    });
    list.spawn((
        Name::new(format!("Recipe {}", recipe.id)),
        BookRow {
            recipe: recipe.id.clone(),
            new: entry.new,
            more: entry.more,
            recipes: entry.recipes,
        },
        pick_row(theme),
    ))
    .with_children(|row| {
        row.spawn(icon(gives.iter().find_map(Part::icon)));
        row.spawn((
            Text::new(text),
            theme.text_font(),
            TextColor(theme.text),
            Node {
                flex_grow: 1.0,
                flex_basis: px(0),
                ..default()
            },
            Pickable::IGNORE,
        ));
        if entry.recipes > 1 {
            row.spawn(dim_label(theme, format!("{} recipes", entry.recipes)));
        }
        if entry.more > 0 {
            row.spawn(dim_label(theme, format!("+{}", entry.more)));
        }
        if entry.new {
            row.spawn(mark(Mark::New));
        }
    })
    .observe(pick_entry);
}

fn icon(item: Option<ItemState>) -> impl Bundle {
    (
        ItemIcon(item),
        Node {
            width: px(ICON),
            height: px(ICON),
            flex_shrink: 0.0,
            ..default()
        },
        Pickable::IGNORE,
    )
}

/// A click on a row picks its recipe.
fn pick_entry(click: On<PointerClick>, rows: Query<&BookRow>, mut picked: ResMut<PickedEntry>) {
    if click.button == PointerButton::Primary
        && let Ok(row) = rows.get(click.entity)
    {
        picked.set_if_neq(PickedEntry(Some(row.recipe.clone())));
    }
}

fn mark_the_picked(picked: Res<PickedEntry>, mut rows: Query<(Ref<BookRow>, &mut PickRow)>) {
    for (row, mut pick) in &mut rows {
        if picked.is_changed() || row.is_added() {
            let is_picked = picked.0.as_ref() == Some(&row.recipe);
            pick.set_if_neq(PickRow { picked: is_picked });
        }
    }
}

/// Fills the right of the book with the recipe picked, as it opens and
/// whenever another is.
fn show_picked(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    mode: Option<Single<&GameMode, With<LocalPlayer>>>,
    picked: Res<PickedEntry>,
    rows: Query<&BookRow>,
    details: Query<(Entity, Ref<BookDetails>)>,
) {
    for (entity, added) in &details {
        let changed = picked.is_changed() || content.is_changed() || known.is_changed();
        if !(changed || added.is_added()) {
            continue;
        }
        let mut details = commands.entity(entity);
        details.despawn_related::<Children>();
        let Some(recipe) = picked.0.as_ref().and_then(|id| content.recipe(id)) else {
            continue;
        };
        let more = (rows.iter())
            .find(|row| row.recipe == recipe.id)
            .map_or(0, |row| row.more);
        let known = book_known(&known, mode.as_deref().copied());
        let page = on_its_page(&content, recipe, known);
        details.with_children(|details| recipe_page(details, &theme, &content, &page, more));
    }
}

/// What the book says of the first of `recipes`, `more` like which are
/// known, with the others that make the same ([`on_its_page`]).
fn recipe_page(
    page: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    content: &Content,
    recipes: &[(&Recipe, usize)],
    more: usize,
) {
    let recipe = recipes[0].0;
    let ways: Vec<(Way, usize)> = (recipes.iter())
        .flat_map(|&(recipe, more)| {
            ways(content, recipe)
                .into_iter()
                .map(move |way| (way, more))
        })
        .collect();
    let line = || Node {
        column_gap: px(10),
        align_items: AlignItems::Center,
        min_height: px(ICON),
        ..default()
    };
    let part = |page: &mut ChildSpawnerCommands, part: &Part, font: TextFont| {
        page.spawn(line()).with_children(|row| {
            row.spawn(icon(part.icon()));
            row.spawn((
                Text::new(&part.text),
                font,
                TextColor(theme.text),
                Node {
                    flex_basis: px(0),
                    flex_grow: 1.0,
                    ..default()
                },
            ));
        });
    };
    let mut made = gives(content, recipe, false);
    // Where one way gives more of it than another, each says how many.
    if let Some(item) = recipe.makes()
        && ways.iter().any(|(way, _)| way.gives != made)
    {
        made = vec![Part {
            items: vec![item],
            text: content.item_full_name(item).unwrap_or_default(),
            ..default()
        }];
    }
    for given in &made {
        part(page, given, theme.title_font());
    }
    let about = (made.iter().find_map(Part::icon)).and_then(|item| content.item_about(item));
    if let Some(about) = about {
        page.spawn(dim_label(theme, about));
    }
    if more > 0 {
        let kinds = if more == 1 { "kind" } else { "kinds" };
        let text = format!("You know {more} more {kinds}, of other materials");
        page.spawn(dim_label(theme, text));
    }
    for (way, others) in &ways {
        page.spawn(rule(theme));
        page.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            ..line()
        })
        .with_children(|heading| {
            heading.spawn(list_heading(theme, &way.who(), true));
            heading.spawn(dim_label(theme, way.time.clone()));
        });
        for taken in &way.takes {
            part(page, taken, theme.text_font());
        }
        if *others > 0 {
            let text = format!("Or {others} more, of other materials");
            page.spawn(dim_label(theme, text));
        }
        if way.gives != made {
            for given in &way.gives {
                page.spawn(dim_label(theme, format!("Gives {}", given.text)));
            }
        }
    }
}

#[cfg(test)]
mod tests;
