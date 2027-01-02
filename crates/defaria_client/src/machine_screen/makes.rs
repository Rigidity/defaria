//! What a recipe machine makes, on its screen: a row for each thing, of
//! the recipes the player knows, with what goes in, what comes out, and
//! how many times over they carry enough for it.
//!
//! - **Clicking** a row puts in what one of it takes, **Shift** what all
//!   they have enough for takes, and **right click** half of that.
//! - The one it's making now is marked, and those the player has nothing
//!   for are dim. What there's enough for as the screen opens is first,
//!   and rows keep their order from then, so none moves as it's clicked.
//! - Recipes with the same yield (an ingot, of dust or of a chunk of ore)
//!   are one row that says what each takes, and puts in what one that's
//!   already in the machine takes, or else what the player has the most for.
//! - The list scrolls to what the machine makes as it starts on it.
//! - On a machine that makes only what it's told (`recipes.choose`), a
//!   click on a row has it make that, and another stops it. The one it
//!   makes is marked, with what it waits for over the list, and there's a
//!   box to search them, since it may be everything there is to make.

use std::{collections::BTreeMap, time::Duration};

use bevy::{
    picking::{events::PointerClick, hover::Hovered, pointer::PointerButton},
    prelude::*,
};

use super::{MachineScreen, shift};
use crate::{
    frame::{RIGHT_COLUMNS, columns_width},
    inventory_screen::{
        crafting::{KnownByServer, output_text},
        gesture::amount_of,
        list::{ListFilter, ListSystems},
        making::needs,
        search::SearchBox,
        second_click::DOUBLE_CLICK,
    },
    net::ToServer,
    recipe_book::book_known,
    ui::format::format_energy,
    ui::{
        ItemIcon, PointerTravel, Tooltip, UiTheme, UiWidgetSystems, fluid_name, format_fluid,
        scroll::ShowChild, scroll_panel, text_field,
    },
};
use defaria_core::{
    content::{BlockState, Content, ItemState, Machine, Recipe, RecipeInput, RecipeOutput},
    crafting::craftable_items,
    game_mode::GameMode,
    inventory::Inventory,
    machine::{MAX_NAMED, Order, Orders, Slots, exchange::into_machine},
    net::{ClientMessage, Transfer},
    player::LocalPlayer,
    recipe::RecipeProgress,
    recipe_knowledge::Known,
};

pub struct MakesPlugin;

impl Plugin for MakesPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<MakesList>()
            .register_type::<MakesRow>()
            .add_observer(put_in_what_it_takes)
            .add_observer(choose_it)
            .add_systems(
                Update,
                (list_makes, show_enough, show_chosen, scroll_to_the_running)
                    .chain()
                    .after(super::open_machine_screen)
                    .after(ListSystems),
            )
            .add_systems(PostUpdate, style_rows.in_set(UiWidgetSystems));
    }
}

const ROW_HEIGHT: f32 = 56.0;
const ROW_GAP: f32 = 4.0;
const ICON: f32 = 24.0;
/// The least the list is squeezed to by the machine's parts over it.
const LEAST_HEIGHT: f32 = 2.0 * (ROW_HEIGHT + ROW_GAP);

/// Seconds without anything to make after which the machine starts afresh:
/// longer than what a tube brings is apart.
const IDLE: f32 = 1.0;

/// The list; its children are [`MakesRow`]s.
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
pub struct MakesList {
    /// The machine, in any of its states.
    machine: BlockState,
    /// Whether the player chooses what it makes.
    choose: bool,
}

/// One thing the machine makes, by the recipes that make it.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
#[require(Hovered, Tooltip)]
pub struct MakesRow {
    /// The recipes, by the file they're from.
    pub ways: Vec<Vec<String>>,
    /// How many times over the player carries what it takes.
    pub enough: u32,
}

impl MakesRow {
    pub fn recipes(&self) -> impl DoubleEndedIterator<Item = &String> {
        self.ways.iter().flatten()
    }
}

/// The icon of an input, by its index, of one of the row's ways, by its.
#[derive(Component, Debug, Clone, Copy)]
struct InputIcon {
    way: usize,
    input: usize,
}

/// The most ways a row shows the inputs of.
const WAYS_SHOWN: usize = 2;

/// The row's words that are dim while there's nothing for it.
#[derive(Component, Debug, Clone, Copy)]
struct MadeText;

/// How many there's enough for, at the row's end.
#[derive(Component, Debug, Clone, Copy)]
struct EnoughText;

/// What a machine that's told what to make says over its list.
#[derive(Component, Debug, Clone, Copy)]
struct ChosenText;

/// The heading and the list, taking what room is left in `half`. `choose`
/// for a machine that makes only what it's told.
pub fn makes_section(
    half: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    machine: BlockState,
    choose: bool,
) {
    half.spawn(Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        flex_basis: px(0),
        min_height: px(LEAST_HEIGHT),
        row_gap: px(8),
        ..default()
    })
    .with_children(|section| {
        let heading = if choose {
            "What to make"
        } else {
            "What it makes"
        };
        section.spawn((
            Text::new(heading),
            theme.title_font(),
            TextColor(theme.text),
        ));
        if choose {
            section.spawn((
                ChosenText,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text_dim),
                Node {
                    // As wide as the list, so a long one takes more lines.
                    width: px(columns_width(theme, RIGHT_COLUMNS)),
                    min_height: px(theme.lines(1)),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
            let width = columns_width(theme, RIGHT_COLUMNS);
            section
                .spawn((Name::new(heading), Node::default()))
                .with_child((SearchBox, text_field(theme, width, "Search", 64)));
        }
        let list = Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            height: percent(100),
            row_gap: px(ROW_GAP),
            ..default()
        };
        let extra = (
            Name::new("What it makes"),
            MakesList { machine, choose },
            ListFilter::default(),
        );
        scroll_panel(section, theme, list, ROW_HEIGHT + ROW_GAP, extra, |_| {});
    });
}

/// The rows for `machine`: the recipes it can run that the player knows,
/// in load order, with those giving the same primary yield together,
/// by the file they're from, and of one file's those that give the same.
fn makes<'a>(content: &'a Content, machine: &Machine, known: Known) -> Vec<Vec<Vec<&'a Recipe>>> {
    let is_way = |way: &Recipe, recipe: &Recipe| {
        way.template() == recipe.template() && way.outputs == recipe.outputs
    };
    let mut rows: Vec<Vec<Vec<&Recipe>>> = Vec::new();
    let Some(spec) = &machine.recipes else {
        return rows;
    };
    for recipe in content.recipes_of(&spec.tags) {
        if !known.allows(&recipe.id) || !content.can_run(machine, recipe) {
            continue;
        }
        let same = rows.iter_mut().find(|row| {
            let first = row[0][0];
            // After the machine takes its inputs, a different way can
            // become the best match. The row must still quote this yield.
            (recipe.makes_same(first)
                && recipe.item_outputs().next() == first.item_outputs().next())
                || is_way(first, recipe)
        });
        let Some(row) = same else {
            rows.push(vec![vec![recipe]]);
            continue;
        };
        match (row.iter_mut()).find(|way| is_way(way[0], recipe)) {
            Some(way) => way.push(recipe),
            None => row.push(vec![recipe]),
        }
    }
    rows
}

/// How many times over `have` is enough for `recipe`'s items; none for one
/// that takes no items.
fn enough(content: &Content, have: &BTreeMap<ItemState, u32>, recipe: &Recipe) -> u32 {
    let needs = needs(content, have, recipe);
    if needs.iter().any(|needed| needed.keep && !needed.enough()) {
        return 0;
    }
    (needs.iter().filter(|needed| !needed.keep))
        .map(|needed| needed.held / needed.count.max(1))
        .min()
        .unwrap_or(0)
}

/// Of `recipes`, the one to put in for, and how many times over there's
/// enough: the one that takes most of what's already put in the machine
/// (`there`), or there's no room for another's; then the one there's the
/// most for, the first of several.
fn best<'a, 'b>(
    content: &'a Content,
    have: &BTreeMap<ItemState, u32>,
    there: &[ItemState],
    recipes: impl DoubleEndedIterator<Item = &'b String>,
) -> Option<(&'a Recipe, u32)> {
    let already_in = |recipe: &Recipe| {
        let inputs = recipe.inputs.iter().filter(|input| {
            !matches!(input, RecipeInput::Item { keep: true, .. })
                && there.iter().any(|&item| input.takes(item))
        });
        inputs.count()
    };
    (recipes.rev())
        .filter_map(|id| content.recipe(id))
        .map(|recipe| (recipe, enough(content, have, recipe)))
        .max_by_key(|&(recipe, enough)| (enough > 0, already_in(recipe), enough))
}

/// The items put in the machine for its recipes, once each: not its fuel,
/// nor what it's made.
fn put_in(machine: &Machine, slots: &Slots) -> Vec<ItemState> {
    let inputs = machine.recipes.iter().flat_map(|spec| &spec.input_slots);
    let groups = inputs.filter_map(|&group| slots.0.get(group));
    let stacks = groups.flat_map(|group| group.slots.iter().flatten());
    let mut items: Vec<ItemState> = stacks.map(|stack| stack.item).collect();
    items.sort();
    items.dedup();
    items
}

/// [`put_in`] the machine on the screen.
fn in_machine(
    content: &Content,
    screen: &MachineScreen,
    machines: &Query<&Slots>,
) -> Vec<ItemState> {
    let slots = machines.get(screen.machine).ok();
    let machine = content.machine(screen.state);
    (machine.zip(slots)).map_or_else(Vec::new, |(machine, slots)| put_in(machine, slots))
}

/// What a recipe gives, in words.
fn gives_text(content: &Content, recipe: &Recipe) -> String {
    let gives: Vec<String> = (recipe.outputs.iter())
        .map(|output| match output {
            RecipeOutput::Item(output) => output_text(content, output),
            RecipeOutput::Fluid { fluid, amount } => {
                format!("{} {}", format_fluid(*amount), fluid_name(content, fluid))
            }
            RecipeOutput::Energy(joules) => format_energy(*joules),
        })
        .collect();
    gives.join(", ")
}

/// Fills new lists, and again when what the player knows changes: what was
/// there stays in its order then, and what's new comes after.
fn list_makes(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    player: Option<Single<(&Inventory, Option<Ref<GameMode>>), With<LocalPlayer>>>,
    lists: Query<(Entity, Ref<MakesList>, Ref<ListFilter>, Option<&Children>)>,
    shown: Query<&MakesRow>,
) {
    let Some((inventory, mode)) = player.map(Single::into_inner) else {
        return;
    };
    let mode_changed = mode.as_ref().is_some_and(|mode| mode.is_changed());
    let changed = known.is_changed() || content.is_changed() || mode_changed;
    for (entity, list, filter, children) in &lists {
        if !(list.is_added() || changed || filter.is_changed()) {
            continue;
        }
        let known = book_known(&known, mode.as_deref());
        let have = craftable_items(inventory);
        let Some(machine) = content.machine(list.machine) else {
            continue;
        };
        let mut rows = makes(&content, machine, known);
        let (none_known, choose) = (rows.is_empty(), list.choose);
        rows.retain(|row| {
            filter.0.is_empty()
                || (row.iter().flatten())
                    .flat_map(|recipe| recipe.item_outputs())
                    .any(|output| filter.0.matches_recipe(&content, output.item))
        });
        let before: Vec<&MakesRow> = (children.into_iter().flatten())
            .filter_map(|&row| shown.get(row).ok())
            .collect();
        rows.sort_by_cached_key(|row| {
            // Narrowed down and back, a long list stays in one order.
            if list.choose {
                return (0, false);
            }
            let mut recipes = row.iter().flatten();
            let place = (before.iter()).position(|was| {
                was.recipes()
                    .any(|id| row.iter().flatten().any(|r| r.id == *id))
            });
            let enough = recipes.any(|recipe| enough(&content, &have, recipe) > 0);
            (place.unwrap_or(before.len()), !enough)
        });
        commands
            .entity(entity)
            .despawn_related::<Children>()
            .with_children(|list| {
                if rows.is_empty() {
                    let text = match none_known {
                        true if choose => "Pick up what something's made of to learn to make it.",
                        true => "Nothing you know of yet.",
                        false => "Nothing matches.",
                    };
                    list.spawn((
                        Text::new(text),
                        theme.text_font(),
                        TextColor(theme.text_dim),
                    ));
                }
                for ways in rows {
                    makes_row(list, &theme, &content, &ways, machine.burns.is_some());
                }
            });
    }
}

/// A row: what's made and how many there's enough for, over what it's from.
fn makes_row(
    list: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    content: &Content,
    ways: &[Vec<&Recipe>],
    burns: bool,
) {
    let words = |text: String| {
        (
            Text::new(text),
            theme.text_font(),
            TextColor(theme.text_dim),
            TextLayout::no_wrap(),
            Pickable::IGNORE,
        )
    };
    let icon = |item: Option<ItemState>| {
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
    };
    let line = |indent: f32| {
        (
            Node {
                height: px(ICON),
                margin: UiRect::left(px(indent)),
                column_gap: px(8),
                align_items: AlignItems::Center,
                ..default()
            },
            Pickable::IGNORE,
        )
    };
    let made = ways[0][0];
    let ids = |way: &Vec<&Recipe>| way.iter().map(|recipe| recipe.id.clone()).collect();
    list.spawn((
        MakesRow {
            ways: ways.iter().map(ids).collect(),
            enough: 0,
        },
        Node {
            height: px(ROW_HEIGHT),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            row_gap: px(2),
            padding: UiRect::horizontal(px(10)),
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::all(px(theme.row_radius)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
    ))
    .with_children(|row| {
        row.spawn(line(0.0)).with_children(|line| {
            let item = made.item_outputs().next().map(|output| output.item);
            if item.is_some() {
                line.spawn(icon(item));
            }
            line.spawn((MadeText, words(gives_text(content, made))));
            line.spawn((
                EnoughText,
                words(String::new()),
                Node {
                    margin: UiRect::left(auto()),
                    ..default()
                },
            ));
        });
        row.spawn(line(ICON + 8.0)).with_children(|line| {
            // Any fuel does for the rest, so it goes without saying.
            let hot = |way: &Vec<&Recipe>| burns && way[0].min_heat > 0;
            let all_hot = ways.iter().all(hot);
            line.spawn(words("from".to_owned()));
            for (way, recipes) in ways.iter().take(WAYS_SHOWN).enumerate() {
                if way > 0 {
                    line.spawn(words("or".to_owned()));
                }
                let needs = needs(content, &BTreeMap::new(), recipes[0]);
                for (input, needed) in needs.iter().enumerate() {
                    if needed.count > 1 {
                        line.spawn(words(needed.count.to_string()));
                    }
                    line.spawn((InputIcon { way, input }, icon(needed.icon)));
                }
                for input in &recipes[0].inputs {
                    if let RecipeInput::Fluid { fluid, amount } = input {
                        let name = fluid_name(content, fluid);
                        line.spawn(words(format!("{} {name}", format_fluid(*amount))));
                    }
                }
                if hot(recipes) && !all_hot {
                    line.spawn(words("with hot fuel".to_owned()));
                }
            }
            if ways.len() > WAYS_SHOWN {
                line.spawn(words(format!("or {} more", ways.len() - WAYS_SHOWN)));
            }
            if all_hot {
                line.spawn(words("with hot fuel".to_owned()));
            }
        });
    });
}

/// Keeps what each row says of what the player carries up to date.
fn show_enough(
    content: Res<Content>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    mut rows: Query<(Entity, &mut MakesRow, &mut Tooltip)>,
    children: Query<&Children>,
    mut icons: Query<(&InputIcon, &mut ItemIcon)>,
    mut texts: Query<&mut Text, (With<EnoughText>, Without<MadeText>)>,
    mut names: Query<&mut Text, With<MadeText>>,
    mut there: Local<Vec<ItemState>>,
    lists: Query<&MakesList>,
) {
    // Made from what tubes bring, not what the player carries.
    if lists.iter().any(|list| list.choose) {
        return;
    }
    let Some(inventory) = player else {
        return;
    };
    let new = rows.iter_mut().any(|(_, row, _)| row.is_added());
    let now = screen.map_or_else(Vec::new, |screen| in_machine(&content, &screen, &machines));
    if !(new || inventory.is_changed() || *there != now) {
        return;
    }
    *there = now;
    let have = craftable_items(&inventory);
    for (entity, mut row, mut tooltip) in &mut rows {
        let Some((recipe, enough)) = best(&content, &have, &there, row.recipes()) else {
            continue;
        };
        if row.enough != enough {
            row.enough = enough;
        }
        let text = if enough > 0 {
            format!("enough for {enough}")
        } else {
            String::new()
        };
        // With several ways, which one it's for.
        let what = if row.ways.len() > 1 {
            let taken = needs(&content, &have, recipe);
            let taken = taken.iter().filter(|needed| !needed.keep);
            let names: Vec<String> = taken.map(|needed| needed.name.clone()).collect();
            format!("{} ", names.join(" and "))
        } else {
            String::new()
        };
        let tip = if enough > 0 {
            format!("Click: put in {what}for 1, Shift: for all")
        } else {
            String::new()
        };
        if tooltip.0 != tip {
            tooltip.0 = tip;
        }
        // Each way shows what the player has most of, of what it takes.
        let shown: Vec<Vec<Option<ItemState>>> = (row.ways.iter().take(WAYS_SHOWN))
            .map(|way| {
                let of_way = best(&content, &have, &there, way.iter());
                let needs = of_way.map(|(recipe, _)| needs(&content, &have, recipe));
                (needs.iter().flatten()).map(|needed| needed.icon).collect()
            })
            .collect();
        for child in children.iter_descendants(entity) {
            if let Ok((at, mut icon)) = icons.get_mut(child) {
                let item = (shown.get(at.way)).and_then(|way| *way.get(at.input)?);
                icon.set_if_neq(ItemIcon(item));
            }
            // Other ways can have different byproducts.
            if let Ok(mut name) = names.get_mut(child) {
                name.set_if_neq(Text(gives_text(&content, recipe)));
            }
            if let Ok(mut there) = texts.get_mut(child) {
                there.set_if_neq(Text(text.clone()));
            }
        }
    }
}

/// Scrolls the list to what the machine's making, as it starts on it or as
/// the list opens: from then on it's the player's to
/// scroll, through the next of the same, until it's been [`IDLE`].
fn scroll_to_the_running(
    mut commands: Commands,
    time: Res<Time>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<(Option<&RecipeProgress>, Option<&Orders>)>,
    rows: Query<(Entity, &MakesRow, &ChildOf)>,
    mut last: Local<Option<(Entity, String)>>,
    mut idle: Local<f32>,
) {
    let machine = screen.and_then(|screen| machines.get(screen.machine).ok());
    let on = machine.and_then(|(progress, orders)| match chosen(orders) {
        Some(chosen) => Some(chosen),
        None => progress?.recipe.as_ref(),
    });
    let Some(recipe) = on else {
        *idle += time.delta_secs();
        if *idle > IDLE {
            *last = None;
        }
        return;
    };
    *idle = 0.0;
    let running = rows
        .iter()
        .find(|(_, row, _)| row.recipes().any(|id| id == recipe));
    let Some((entity, row, list)) = running else {
        return;
    };
    // By the recipe, as the rows are others once the list is filled again.
    let same = (last.as_ref()).is_some_and(|(shown_in, before)| {
        *shown_in == list.parent() && row.recipes().any(|id| id == before)
    });
    if !same {
        *last = Some((list.parent(), recipe.clone()));
        commands.entity(list.parent()).insert(ShowChild(entity));
    }
}

/// Marks the row the machine's making, and the one the pointer's on.
fn style_rows(
    theme: Res<UiTheme>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<(Option<&RecipeProgress>, Option<&Orders>)>,
    lists: Query<&MakesList>,
    mut rows: Query<(
        &MakesRow,
        &Hovered,
        Entity,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
    children: Query<&Children>,
    mut names: Query<&mut TextColor, With<MadeText>>,
) {
    let machine = screen.and_then(|screen| machines.get(screen.machine).ok());
    let choose = lists.iter().any(|list| list.choose);
    let running = machine.and_then(|(progress, orders)| match choose {
        true => chosen(orders),
        false => progress?.recipe.as_ref(),
    });
    for (row, hovered, entity, mut fill, mut edge) in &mut rows {
        let running = running.is_some_and(|recipe| row.recipes().any(|id| id == recipe));
        let (background, border) = if running {
            (theme.slot_selected_fill, theme.slot_selected)
        } else if hovered.get() && (choose || row.enough > 0) {
            (theme.button_hovered, theme.slot_hovered)
        } else {
            (Color::NONE, Color::NONE)
        };
        fill.set_if_neq(BackgroundColor(background));
        edge.set_if_neq(BorderColor::all(border));
        let color = if running || choose || row.enough > 0 {
            theme.text
        } else {
            theme.text_dim
        };
        for child in children.iter_descendants(entity) {
            if let Ok(mut name) = names.get_mut(child) {
                name.set_if_neq(TextColor(color));
            }
        }
    }
}

/// What to put in for `recipe`, `times` over, from what `inventory` holds:
/// of each item input, stacks that would do, in order. What it keeps goes
/// in once, unless `there` already.
fn ingredients(
    inventory: &Inventory,
    recipe: &Recipe,
    times: u32,
    there: impl Fn(ItemState) -> bool,
) -> Vec<Transfer> {
    let mut put = Vec::new();
    for input in &recipe.inputs {
        let RecipeInput::Item { items, count, keep } = input else {
            continue;
        };
        if *keep && items.iter().any(|&item| there(item)) {
            continue;
        }
        let mut left = if *keep { *count } else { count * times };
        for stack in inventory.entries() {
            if left > 0 && items.contains(&stack.item) && stack.is_plain() {
                let count = left.min(stack.count);
                left -= count;
                put.push(Transfer::IntoMachine {
                    kind: stack.clone(),
                    count,
                    first: None,
                });
            }
        }
    }
    put
}

/// Check a click against the same transfers the server will make. A
/// large stack can otherwise spill into the last slot and leave no room
/// for the next ingredient. Only probe smaller batches when necessary.
fn fitting_ingredients(
    content: &Content,
    machine: &Machine,
    slots: &Slots,
    inventory: &Inventory,
    recipe: &Recipe,
    times: u32,
    there: impl Fn(ItemState) -> bool,
) -> Vec<Transfer> {
    let batch = |n| ingredients(inventory, recipe, n, &there);
    let fits = |put: &[Transfer]| {
        let mut pack = inventory.clone();
        let mut target = slots.clone();
        put.iter().all(|transfer| {
            let Transfer::IntoMachine { kind, count, .. } = transfer else {
                return false;
            };
            into_machine(content, &mut pack, &mut target, machine, kind, *count) == *count
        })
    };
    let all = batch(times);
    if all.len() <= 1 || fits(&all) {
        return all;
    }
    let (mut low, mut high) = (0, times);
    while high - low > 1 {
        let mid = u32::midpoint(low, high);
        if fits(&batch(mid)) {
            low = mid;
        } else {
            high = mid;
        }
    }
    if low == 0 { Vec::new() } else { batch(low) }
}

/// The recipe a machine's told to make: the first of several that make it.
fn chosen(orders: Option<&Orders>) -> Option<&String> {
    orders?.make.first()
}

/// A click on a row of a machine that's told what to make: make that, or
/// nothing if that's what it makes. The second click of a double click on it
/// does nothing, so it doesn't undo the first.
fn choose_it(
    click: On<PointerClick>,
    time: Res<Time>,
    mut last: Local<Option<(MakesRow, Duration)>>,
    travel: Res<PointerTravel>,
    rows: Query<(&MakesRow, &ChildOf)>,
    lists: Query<&MakesList>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Orders>,
    mut to_server: MessageWriter<ToServer>,
) {
    let (Ok((row, list)), Some(screen)) = (rows.get(click.entity), screen) else {
        return;
    };
    let choose = lists.get(list.parent()).is_ok_and(|list| list.choose);
    if !choose || click.button != PointerButton::Primary || !travel.is_click(click.button) {
        return;
    }
    let second = last.as_ref().is_some_and(|(clicked, at)| {
        clicked.ways == row.ways && (time.elapsed() - *at).as_secs_f32() < DOUBLE_CLICK
    });
    *last = Some((row.clone(), time.elapsed()));
    if second {
        return;
    }
    let now = chosen(machines.get(screen.machine).ok());
    let make = match now.is_some_and(|now| row.recipes().any(|id| id == now)) {
        true => Vec::new(),
        false => row.recipes().take(MAX_NAMED).cloned().collect(),
    };
    to_server.write(ToServer(ClientMessage::Order {
        pos: screen.pos,
        order: Order::Make(make),
    }));
}

/// Says what the machine's told to make and what it waits for, and on each
/// row what a click does.
fn show_chosen(
    content: Res<Content>,
    theme: Res<UiTheme>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<(&Orders, &Slots, Option<&RecipeProgress>)>,
    lists: Query<(&MakesList, &ListFilter)>,
    mut lines: Query<(&mut Text, &mut TextColor), With<ChosenText>>,
    mut rows: Query<(&MakesRow, &mut Tooltip)>,
) {
    let Some((_, filter)) = lists.iter().find(|(list, _)| list.choose) else {
        return;
    };
    let Some(screen) = screen else {
        return;
    };
    let (Some(machine), Ok((orders, slots, progress))) =
        (content.machine(screen.state), machines.get(screen.machine))
    else {
        return;
    };
    let name = |item| content.item_name(item).unwrap_or_default().to_owned();
    let makes = (orders.recipes(&content, machine)).find_map(|recipe| recipe.makes());
    let running = progress.is_some_and(|progress| progress.recipe.is_some());
    let (says, color) = match makes {
        // The list says how to learn to.
        None if rows.is_empty() && filter.0.is_empty() => {
            ("Nothing to make yet".to_owned(), theme.text_dim)
        }
        None => ("Pick something for it to make".to_owned(), theme.made_first),
        Some(item) => {
            let lacks = orders.lacks(&content, machine, slots);
            if running || lacks.is_empty() {
                (format!("Makes {}", name(item)), theme.text)
            } else {
                let lacks: Vec<String> = (lacks.iter())
                    .map(|&(item, count)| format!("{count} {}", name(item)))
                    .collect();
                let text = format!("Waiting for {}", lacks.join(", "));
                (text, theme.made_first)
            }
        }
    };
    for (mut line, mut was) in &mut lines {
        line.set_if_neq(Text(says.clone()));
        was.set_if_neq(TextColor(color));
    }
    let chosen = chosen(Some(orders));
    for (row, mut tooltip) in &mut rows {
        let tip = match chosen.is_some_and(|chosen| row.recipes().any(|id| id == chosen)) {
            true => "Click: stop making this",
            false => "Click: make this",
        };
        tooltip.set_if_neq(Tooltip(tip.to_owned()));
    }
}

fn put_in_what_it_takes(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    travel: Res<PointerTravel>,
    content: Res<Content>,
    rows: Query<&MakesRow>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    lists: Query<&MakesList>,
    mut to_server: MessageWriter<ToServer>,
) {
    if lists.iter().any(|list| list.choose) {
        return;
    }
    let (Ok(row), Some(inventory), Some(screen)) = (rows.get(click.entity), player, screen) else {
        return;
    };
    if click.button == PointerButton::Middle || !travel.is_click(click.button) {
        return;
    }
    let have = craftable_items(&inventory);
    let in_machine = in_machine(&content, &screen, &machines);
    let Some((recipe, enough)) = best(&content, &have, &in_machine, row.recipes()) else {
        return;
    };
    if enough == 0 {
        return;
    }
    let times = amount_of(enough, click.button, shift(&keys));
    let there = |item| in_machine.contains(&item);
    let (Some(machine), Ok(slots)) = (content.machine(screen.state), machines.get(screen.machine))
    else {
        return;
    };
    for transfer in fitting_ingredients(&content, machine, slots, &inventory, recipe, times, there)
    {
        to_server.write(ToServer(ClientMessage::Transfer(transfer)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{inventory::ItemStack, machine::SlotGroup, testing::test_content};

    fn content() -> Content {
        test_content(&[
            (
                "blocks/kiln.json5",
                r#"{ name: "Kiln", model: "fixture:cube", textures: { all: "fixture:glass" },
                     machine: { slots: { input: 2, output: 1 }, recipes: "testing" } }"#,
            ),
            (
                "recipes/melt.json5",
                r#"{ tags: "testing",
                     inputs: [{ item: "fixture:stone" }, { energy: 100 }],
                     outputs: [{ item: "fixture:glass" }], time: 1 }"#,
            ),
            (
                "recipes/char.json5",
                r##"{ tags: "testing", materials: { wood: "#wood" },
                     inputs: [{ item: "fixture:log", when: { wood: "{wood}" }, count: 2 }],
                     outputs: [{ item: "fixture:glass" }], time: 1 }"##,
            ),
            (
                "recipes/carve.json5",
                r#"{ tags: "testing",
                     inputs: [{ item: "fixture:knife", keep: true }, { item: "fixture:stone", count: 3 }],
                     outputs: [{ item: "fixture:lamp" }], time: 1 }"#,
            ),
        ])
    }

    fn log(content: &Content, wood: &str) -> ItemState {
        let log = content.item("fixture:log").unwrap();
        log.state(&[("wood", wood)]).unwrap()
    }

    fn ids(row: &[Vec<&Recipe>]) -> Vec<String> {
        (row.iter().flatten())
            .map(|recipe| recipe.id.clone())
            .collect()
    }

    /// Combinations of one recipe that give the same are one row, for the
    /// one there's the most for. What the player doesn't know is left out,
    /// and what the machine can't run: the kiln has no energy to melt with.
    #[test]
    fn what_gives_the_same_is_one_row() {
        let content = content();
        let kiln = content.default_state("test:kiln").unwrap();
        let kiln = content.machine(kiln).unwrap();
        let rows = makes(&content, kiln, Known::All);
        assert_eq!(rows.len(), 2);
        let ids = ids(rows.iter().find(|row| row[0].len() > 1).unwrap());

        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(log(&content, "fixture:oak"), 3));
        inventory.add(&content, ItemStack::new(log(&content, "fixture:birch"), 9));
        let have = craftable_items(&inventory);
        let (recipe, enough) = best(&content, &have, &[], ids.iter()).unwrap();
        assert!(recipe.id.contains("birch"), "{}", recipe.id);
        assert_eq!(enough, 4);
        // With nothing for any of them, the first.
        let (recipe, enough) = best(&content, &Default::default(), &[], ids.iter()).unwrap();
        assert_eq!((&recipe.id, enough), (&ids[0], 0));

        // Its fuel, or what it's made, isn't what goes on.
        let (oak, birch) = (log(&content, "fixture:oak"), log(&content, "fixture:birch"));
        let have = [(oak, 2), (birch, 40)].into_iter().collect();
        let group = |name: &str| SlotGroup {
            name: name.into(),
            slots: vec![None],
            size: 100,
            ..default()
        };
        let mut slots = Slots(vec![group("input"), group("output")]);
        let pick = |slots: &Slots| {
            let (recipe, _) = best(&content, &have, &put_in(kiln, slots), ids.iter()).unwrap();
            recipe.id.clone()
        };
        slots.group_mut("output").unwrap().slots[0] = Some(ItemStack::new(oak, 5));
        assert!(pick(&slots).contains("birch"));
        slots.group_mut("input").unwrap().slots[0] = Some(ItemStack::new(oak, 5));
        assert!(pick(&slots).contains("oak"));

        let none = Default::default();
        assert!(makes(&content, kiln, Known::Only(&none)).is_empty());
    }

    /// Recipes for the same yield are one row whatever their files: it puts
    /// in what goes on with what's in the machine, or else what there's
    /// the most for.
    #[test]
    fn only_matching_yields_share_a_row() {
        let content = test_content(&[
            (
                "blocks/kiln.json5",
                r#"{ name: "Kiln", model: "fixture:cube", textures: { all: "fixture:glass" },
                     machine: { slots: { input: 1, output: 1 }, recipes: "testing" } }"#,
            ),
            (
                "recipes/a.json5",
                r#"{ tags: "testing", inputs: [{ item: "fixture:stone" }],
                     outputs: [{ item: "fixture:glass" }], time: 1 }"#,
            ),
            (
                "recipes/b.json5",
                r#"{ tags: "testing", inputs: [{ item: "fixture:lamp", count: 2 }],
                     outputs: [{ item: "fixture:glass" }], time: 1 }"#,
            ),
            (
                "recipes/c.json5",
                r#"{ tags: "testing", inputs: [{ item: "fixture:log" }],
                     outputs: [{ item: "fixture:glass", count: 3 }], time: 1 }"#,
            ),
        ]);
        let kiln = content.default_state("test:kiln").unwrap();
        let rows = makes(&content, content.machine(kiln).unwrap(), Known::All);
        assert_eq!(rows.len(), 2);
        assert_eq!(ids(&rows[1]), ["test:c"]);
        assert_eq!(rows[0].len(), 2, "two ways");
        let ids = ids(&rows[0]);
        assert_eq!(ids, ["test:a", "test:b"]);

        let item = |id| content.default_item(id).unwrap();
        let (stone, lamp) = (item("fixture:stone"), item("fixture:lamp"));
        let put_in = |have: &[(ItemState, u32)], there: &[ItemState]| {
            let have = have.iter().copied().collect();
            let (recipe, enough) = best(&content, &have, there, ids.iter()).unwrap();
            (recipe.id.clone(), enough)
        };
        let both = [(stone, 5), (lamp, 4)];
        assert_eq!(put_in(&both, &[]), ("test:a".to_owned(), 5));
        assert_eq!(put_in(&both, &[lamp]), ("test:b".to_owned(), 2));
        // With none left of what's in there, the other.
        assert_eq!(put_in(&[(stone, 5)], &[lamp]), ("test:a".to_owned(), 5));
    }

    /// What two ways share doesn't make both what's going on.
    #[test]
    fn a_shared_ingredient_does_not_pick_the_other_way() {
        let recipe = |takes: &str| {
            format!(
                r#"{{ tags: "testing",
                      inputs: [{{ item: "fixture:stone" }}, {{ item: "fixture:{takes}" }}],
                      outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
            )
        };
        let content = test_content(&[
            ("recipes/a.json5", &recipe("glass")),
            ("recipes/b.json5", &recipe("lamp")),
        ]);
        let item = |id| content.default_item(id).unwrap();
        let (stone, lamp) = (item("fixture:stone"), item("fixture:lamp"));
        let have = [(stone, 10), (item("fixture:glass"), 9), (lamp, 4)];
        let have = have.into_iter().collect();
        let ids = ["test:a".to_owned(), "test:b".to_owned()];
        let (recipe, _) = best(&content, &have, &[stone, lamp], ids.iter()).unwrap();
        assert_eq!(recipe.id, "test:b");
    }

    /// Combinations that give something else besides are ways of their own.
    #[test]
    fn combinations_with_other_byproducts_are_other_ways() {
        let content = test_content(&[
            (
                "blocks/kiln.json5",
                r#"{ name: "Kiln", model: "fixture:cube", textures: { all: "fixture:glass" },
                     machine: { slots: { input: 1, output: 2 }, recipes: "testing" } }"#,
            ),
            (
                "recipes/crush.json5",
                r##"{ tags: "testing", materials: { ore: "#ore" },
                     inputs: [{ item: "fixture:stone", when: { ore: "{ore}" } }],
                     outputs: [{ item: "fixture:glass" },
                               { item: "fixture:ingot", properties: { metal: "{ore}" } }],
                     time: 1 }"##,
            ),
        ]);
        let combinations = (content.recipes.iter())
            .filter(|recipe| recipe.id.starts_with("test:crush"))
            .count();
        assert!(combinations > 1);
        let kiln = content.default_state("test:kiln").unwrap();
        let rows = makes(&content, content.machine(kiln).unwrap(), Known::All);
        assert_eq!(rows.len(), 1, "one item");
        assert_eq!(rows[0].len(), combinations);
    }

    /// A row says what each way takes, which of them want hot fuel, and how
    /// many more ways there are than it has room for.
    #[test]
    fn a_row_says_what_each_way_takes() {
        let recipe = |takes: &str, more: &str| {
            format!(
                r#"{{ tags: "testing",
                      inputs: [{{ item: "fixture:{takes}", count: 2 }}, {{ energy: 100 }}],
                      outputs: [{{ item: "fixture:glass" }}], time: 1{more} }}"#
            )
        };
        let content = test_content(&[
            ("recipes/a.json5", &recipe("stone", "")),
            ("recipes/b.json5", &recipe("lamp", ", min_heat: 1")),
            ("recipes/c.json5", &recipe("bucket", "")),
        ]);
        let says = |ids: &[&str], burns: bool| -> Vec<String> {
            let ways: Vec<Vec<&Recipe>> = (ids.iter())
                .map(|id| vec![content.recipe(id).unwrap()])
                .collect();
            let theme = UiTheme::default();
            let mut world = World::new();
            let list = (world.commands().spawn_empty())
                .with_children(|list| makes_row(list, &theme, &content, &ways, burns))
                .id();
            world.flush();
            let children = |of: Entity| world.get::<Children>(of).unwrap().to_vec();
            let line = children(children(list)[0])[1];
            (children(line).into_iter())
                .filter_map(|child| world.get::<Text>(child).map(|text| text.0.clone()))
                .collect()
        };
        assert_eq!(says(&["test:b"], true), ["from", "2", "with hot fuel"]);
        assert_eq!(says(&["test:b"], false), ["from", "2"], "it burns nothing");
        assert_eq!(
            says(&["test:b", "test:a"], true),
            ["from", "2", "with hot fuel", "or", "2"]
        );
        assert_eq!(
            says(&["test:a", "test:b", "test:c"], true),
            ["from", "2", "or", "2", "with hot fuel", "or 1 more"]
        );
    }

    /// The list scrolls once for each thing the machine starts on, and not
    /// again for the next of the same, unless it's been idle.
    #[test]
    fn it_scrolls_as_the_machine_starts_on_something() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(200),
            ))
            .add_systems(Update, scroll_to_the_running);
        let world = app.world_mut();
        let machine = world.spawn(RecipeProgress::default()).id();
        world.spawn(MachineScreen {
            machine,
            pos: IVec3::ZERO,
            state: defaria_core::content::block("stone"),
        });
        let list = world.spawn_empty().id();
        let [a, b] = ["a", "b"].map(|id| {
            let row = MakesRow {
                ways: vec![vec![id.to_owned()]],
                enough: 0,
            };
            world.spawn((row, ChildOf(list))).id()
        });
        let mut runs = |recipe: Option<&str>, frames: u32| {
            let mut progress = app.world_mut().get_mut::<RecipeProgress>(machine).unwrap();
            progress.recipe = recipe.map(str::to_owned);
            for _ in 0..frames {
                app.update();
            }
            let shown = app.world_mut().entity_mut(list).take::<ShowChild>();
            shown.map(|show| show.0)
        };
        assert_eq!(runs(None, 1), None);
        assert_eq!(runs(Some("a"), 1), Some(a));
        assert_eq!(runs(Some("a"), 1), None, "the player's to scroll");
        assert_eq!(runs(None, 2), None);
        assert_eq!(runs(Some("a"), 1), None, "the next of the same");
        assert_eq!(runs(Some("b"), 1), Some(b));
        assert_eq!(runs(None, 10), None);
        assert_eq!(runs(Some("b"), 1), Some(b), "after being idle");
    }

    /// Putting in what it takes takes only what's needed of each stack, and
    /// what's kept only if it isn't in there.
    #[test]
    fn a_row_puts_in_what_it_takes() {
        let content = content();
        let carve = content.recipe("test:carve").unwrap();
        let item = |id| content.default_item(id).unwrap();
        let (knife, stone) = (item("fixture:knife"), item("fixture:stone"));
        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(stone, 10));
        let have = craftable_items(&inventory);
        assert_eq!(enough(&content, &have, carve), 0, "no knife");
        inventory.add(&content, ItemStack::one(knife));
        let have = craftable_items(&inventory);
        assert_eq!(enough(&content, &have, carve), 3);

        let put = |there: bool| -> Vec<(ItemState, u32)> {
            let transfers = ingredients(&inventory, carve, 2, |_| there);
            (transfers.into_iter())
                .map(|transfer| match transfer {
                    Transfer::IntoMachine { kind, count, .. } => (kind.item, count),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert_eq!(put(false), [(knife, 1), (stone, 6)]);
        assert_eq!(put(true), [(stone, 6)]);
    }

    #[test]
    fn a_large_batch_leaves_room_for_the_second_ingredient() {
        use defaria_core::block_entity::BlockEntityPart;
        let content = test_content(&[
            (
                "blocks/kiln.json5",
                r#"{ name: "Kiln", model: "fixture:cube", textures: { all: "fixture:glass" },
                     machine: { slots: { input: 1, feed: 1, output: 1 },
                       recipes: { tags: "testing", inputs: ["input", "feed"], outputs: ["output"] } } }"#,
            ),
            (
                "recipes/combine.json5",
                r#"{ tags: "testing", inputs: [{ item: "fixture:stick", count: 3 }, { item: "fixture:glass" }],
                     outputs: [{ item: "fixture:lamp" }], time: 1 }"#,
            ),
        ]);
        let kiln = content.default_state("test:kiln").unwrap();
        let machine = content.machine(kiln).unwrap();
        let recipe = content.recipe("test:combine").unwrap();
        let mut slots = Slots::new(kiln, &content).unwrap();
        let stick = content.default_item("fixture:stick").unwrap();
        let glass = content.default_item("fixture:glass").unwrap();
        let mut pack = Inventory::new();
        pack.add(&content, ItemStack::new(stick, 102));
        pack.add(&content, ItemStack::new(glass, 34));
        let batch = |pack: &Inventory, slots: &Slots, times| {
            fitting_ingredients(&content, machine, slots, pack, recipe, times, |_| false)
        };
        for transfer in batch(&pack, &slots, 34) {
            let Transfer::IntoMachine { kind, count, .. } = transfer else {
                panic!()
            };
            assert_eq!(
                into_machine(&content, &mut pack, &mut slots, machine, &kind, count),
                count
            );
        }
        assert_eq!((pack.count(stick), pack.count(glass)), (3, 1));
        assert_eq!(slots.group("input").unwrap().total(), 99);
        assert_eq!(slots.group("feed").unwrap().total(), 33);
        assert!(batch(&pack, &slots, 1).is_empty());
    }
}
