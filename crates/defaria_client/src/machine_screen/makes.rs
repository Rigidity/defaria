//! What a recipe machine makes, on its screen: a row for each thing, of
//! the recipes the player knows, with what goes in, what comes out, and
//! how many times over they carry enough for it.
//!
//! - **Clicking** a row puts in what one of it takes, **Shift** what all
//!   they have enough for takes, and **right click** half of that.
//! - The one it's making now is marked, and those the player has nothing
//!   for are dim. What there's enough for as the screen opens is first,
//!   and rows keep their order from then, so none moves as it's clicked.
//! - Recipes for the same item (an ingot, of dust or of a chunk of ore)
//!   are one row that says what each takes, and puts in what one that's
//!   already in the machine takes, or else what the player has the most for.
//! - The list scrolls to what the machine makes as it starts on it.

use std::collections::BTreeMap;

use bevy::{
    picking::{events::PointerClick, hover::Hovered, pointer::PointerButton},
    prelude::*,
};

use super::{MachineScreen, format_energy, shift};
use crate::{
    inventory_screen::{
        crafting::{KnownByServer, output_text},
        gesture::amount_of,
        list::ListSystems,
        recipe_details::needs,
    },
    net::ToServer,
    recipe_book::book_known,
    ui::{
        ItemIcon, PointerTravel, Tooltip, UiTheme, UiWidgetSystems, fluid_name, format_fluid,
        scroll::ShowChild, scroll_panel,
    },
};
use defaria_core::{
    content::{BlockState, Content, ItemState, Machine, Recipe, RecipeInput, RecipeOutput},
    crafting::craftable_items,
    game_mode::GameMode,
    inventory::Inventory,
    machine::Slots,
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
            .add_systems(
                Update,
                (list_makes, show_enough, scroll_to_the_running)
                    .chain()
                    .after(super::open_machine_screen)
                    .after(ListSystems),
            )
            .add_systems(PostUpdate, style_rows.in_set(UiWidgetSystems));
    }
}

const ROW_HEIGHT: f32 = 32.0;
const ROW_GAP: f32 = 4.0;
const ICON: f32 = 24.0;
/// The least the list is squeezed to by the machine's parts over it.
const LEAST_HEIGHT: f32 = 3.0 * (ROW_HEIGHT + ROW_GAP);

/// The list; its children are [`MakesRow`]s.
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
pub struct MakesList {
    /// The machine, in any of its states.
    machine: BlockState,
}

/// One thing the machine makes, by the recipes that make it.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
#[require(Hovered, Tooltip)]
pub struct MakesRow {
    pub recipes: Vec<String>,
    /// How many times over the player carries what it takes.
    pub enough: u32,
}

/// The icon of an input, by its index, of one of the row's ways: the
/// recipe file `way`, an index into [`by_file`]'s.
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

/// The heading and the list, taking what room is left in `half`.
pub fn makes_section(half: &mut ChildSpawnerCommands, theme: &UiTheme, machine: BlockState) {
    half.spawn(Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        flex_basis: px(0),
        min_height: px(LEAST_HEIGHT),
        row_gap: px(8),
        ..default()
    })
    .with_children(|section| {
        section.spawn((
            Text::new("What it makes"),
            theme.title_font(),
            TextColor(theme.text),
        ));
        let list = Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            height: percent(100),
            row_gap: px(ROW_GAP),
            ..default()
        };
        let extra = (Name::new("What it makes"), MakesList { machine });
        scroll_panel(section, theme, list, ROW_HEIGHT + ROW_GAP, extra, |_| {});
    });
}

/// The rows for `machine`: the recipes it can run that the player knows,
/// in load order, with those for the same item ([`Recipe::makes`]) together,
/// and of one file's those that give the same.
fn makes<'a>(content: &'a Content, machine: &Machine, known: Known) -> Vec<Vec<&'a Recipe>> {
    let mut rows: Vec<Vec<&Recipe>> = Vec::new();
    let Some(spec) = &machine.recipes else {
        return rows;
    };
    for recipe in content.recipes_of(&spec.tags) {
        if !known.allows(&recipe.id) || !content.can_run(machine, recipe) {
            continue;
        }
        let same = rows.iter_mut().find(|row| match recipe.makes() {
            Some(item) => row[0].makes() == Some(item),
            None => row[0].template() == recipe.template() && row[0].outputs == recipe.outputs,
        });
        match same {
            Some(row) => row.push(recipe),
            None => rows.push(vec![recipe]),
        }
    }
    rows
}

/// How many times over `have` is enough for `recipe`'s items; none for one
/// that takes no items.
fn enough(content: &Content, have: &BTreeMap<ItemState, u32>, recipe: &Recipe) -> u32 {
    let needs = needs(content, have, recipe, false);
    if needs.iter().any(|needed| needed.keep && !needed.enough()) {
        return 0;
    }
    (needs.iter().filter(|needed| !needed.keep))
        .map(|needed| needed.held / needed.count.max(1))
        .min()
        .unwrap_or(0)
}

/// Of a row's `recipes`, the one to put in for, and how many times over
/// there's enough: one that takes what's already in the machine (`there`),
/// or there's no room for another's; then the one there's the most for, the
/// first of several.
fn best<'a>(
    content: &'a Content,
    have: &BTreeMap<ItemState, u32>,
    there: &[ItemState],
    recipes: &[String],
) -> Option<(&'a Recipe, u32)> {
    let goes_on = |recipe: &Recipe| {
        (recipe.inputs.iter()).any(|input| match input {
            RecipeInput::Item { items, keep, .. } => {
                !keep && items.iter().any(|item| there.contains(item))
            }
            _ => false,
        })
    };
    (recipes.iter().rev())
        .filter_map(|id| content.recipe(id))
        .map(|recipe| (recipe, enough(content, have, recipe)))
        .max_by_key(|&(recipe, enough)| (enough > 0, goes_on(recipe), enough))
}

/// The row's recipes by the file they're from, in order: its ways.
fn by_file(recipes: &[String]) -> Vec<Vec<String>> {
    let file = |id: &String| id.split('[').next().unwrap_or_default().to_owned();
    let mut files: Vec<Vec<String>> = Vec::new();
    for id in recipes {
        match files.iter_mut().find(|way| file(&way[0]) == file(id)) {
            Some(way) => way.push(id.clone()),
            None => files.push(vec![id.clone()]),
        }
    }
    files
}

/// The items in the machine's slots, once each.
fn items_in(slots: &Slots) -> Vec<ItemState> {
    let stacks = (slots.0.iter()).flat_map(|group| group.slots.iter().flatten());
    let mut items: Vec<ItemState> = stacks.map(|stack| stack.item).collect();
    items.sort();
    items.dedup();
    items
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

/// Fills new lists, and again when what the player knows changes.
fn list_makes(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    player: Option<Single<(&Inventory, Option<Ref<GameMode>>), With<LocalPlayer>>>,
    lists: Query<(Entity, Ref<MakesList>)>,
) {
    let Some((inventory, mode)) = player.map(Single::into_inner) else {
        return;
    };
    let mode_changed = mode.as_ref().is_some_and(|mode| mode.is_changed());
    let changed = known.is_changed() || content.is_changed() || mode_changed;
    for (entity, list) in &lists {
        if !(list.is_added() || changed) {
            continue;
        }
        let known = book_known(&known, mode.as_deref());
        let have = craftable_items(inventory);
        let Some(machine) = content.machine(list.machine) else {
            continue;
        };
        let mut rows = makes(&content, machine, known);
        rows.sort_by_key(|row| !row.iter().any(|recipe| enough(&content, &have, recipe) > 0));
        commands
            .entity(entity)
            .despawn_related::<Children>()
            .with_children(|list| {
                if rows.is_empty() {
                    list.spawn((
                        Text::new("Nothing you know of yet."),
                        theme.text_font(),
                        TextColor(theme.text_dim),
                    ));
                }
                for recipes in rows {
                    makes_row(list, &theme, &content, &recipes, machine.burns.is_some());
                }
            });
    }
}

fn makes_row(
    list: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    content: &Content,
    recipes: &[&Recipe],
    burns: bool,
) {
    let recipe = recipes[0];
    let words = |text: String| {
        (
            Text::new(text),
            theme.text_font(),
            TextColor(theme.text_dim),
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
    list.spawn((
        MakesRow {
            recipes: recipes.iter().map(|recipe| recipe.id.clone()).collect(),
            enough: 0,
        },
        Node {
            height: px(ROW_HEIGHT),
            flex_shrink: 0.0,
            column_gap: px(8),
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(px(10)),
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::all(px(theme.row_radius)),
            ..default()
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
    ))
    .with_children(|row| {
        let ids: Vec<String> = recipes.iter().map(|recipe| recipe.id.clone()).collect();
        let ways = by_file(&ids);
        for (way, ids) in ways.iter().take(WAYS_SHOWN).enumerate() {
            let Some(recipe) = content.recipe(&ids[0]) else {
                continue;
            };
            if way > 0 {
                row.spawn(words("or".to_owned()));
            }
            let needs = needs(content, &BTreeMap::new(), recipe, false);
            for (input, needed) in needs.iter().enumerate() {
                if needed.count > 1 {
                    row.spawn(words(needed.count.to_string()));
                }
                row.spawn((InputIcon { way, input }, icon(needed.icon)));
            }
            for input in &recipe.inputs {
                if let RecipeInput::Fluid { fluid, amount } = input {
                    let name = fluid_name(content, fluid);
                    row.spawn(words(format!("{} {name}", format_fluid(*amount))));
                }
            }
        }
        if ways.len() > WAYS_SHOWN {
            row.spawn(words(format!("or {} more", ways.len() - WAYS_SHOWN)));
        }
        // Any fuel does for the rest, so it goes without saying.
        if burns && recipes.iter().all(|recipe| recipe.min_heat > 0) {
            row.spawn(words("and hot fuel".to_owned()));
        }
        row.spawn(words("makes".to_owned()));
        if let Some(output) = recipe.item_outputs().next() {
            row.spawn(icon(Some(output.item)));
        }
        row.spawn((MadeText, words(gives_text(content, recipe))));
        row.spawn((
            EnoughText,
            words(String::new()),
            Node {
                margin: UiRect::left(auto()),
                ..default()
            },
        ));
    });
}

/// Keeps what each row says of what the player carries up to date.
fn show_enough(
    content: Res<Content>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    mut rows: Query<(&mut MakesRow, &mut Tooltip, &Children)>,
    mut icons: Query<(&InputIcon, &mut ItemIcon)>,
    mut texts: Query<&mut Text, (With<EnoughText>, Without<MadeText>)>,
    mut names: Query<&mut Text, With<MadeText>>,
    mut there: Local<Vec<ItemState>>,
) {
    let Some(inventory) = player else {
        return;
    };
    let new = rows.iter_mut().any(|(row, ..)| row.is_added());
    let slots = screen.and_then(|screen| machines.get(screen.machine).ok());
    let now = slots.map(items_in).unwrap_or_default();
    if !(new || inventory.is_changed() || *there != now) {
        return;
    }
    *there = now;
    let have = craftable_items(&inventory);
    for (mut row, mut tooltip, children) in &mut rows {
        let Some((recipe, enough)) = best(&content, &have, &there, &row.recipes) else {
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
        let ways = by_file(&row.recipes);
        // With several ways, which one it's for.
        let what = if ways.len() > 1 {
            let taken = needs(&content, &have, recipe, false);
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
        let shown: Vec<Vec<Option<ItemState>>> = (ways.iter().take(WAYS_SHOWN))
            .map(|way| {
                let of_way = best(&content, &have, &there, way);
                let needs = of_way.map(|(recipe, _)| needs(&content, &have, recipe, false));
                (needs.iter().flatten()).map(|needed| needed.icon).collect()
            })
            .collect();
        for &child in children {
            if let Ok((at, mut icon)) = icons.get_mut(child) {
                let item = (shown.get(at.way)).and_then(|way| *way.get(at.input)?);
                icon.set_if_neq(ItemIcon(item));
            }
            // Its ways may not give as many.
            if let Ok(mut name) = names.get_mut(child) {
                name.set_if_neq(Text(gives_text(&content, recipe)));
            }
            if let Ok(mut there) = texts.get_mut(child) {
                there.set_if_neq(Text(text.clone()));
            }
        }
    }
}

/// Scrolls the list to what the machine's making, as it starts on it (or as
/// the list opens or is filled again): from then on it's the player's to
/// scroll.
fn scroll_to_the_running(
    mut commands: Commands,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&RecipeProgress>,
    rows: Query<(Entity, &MakesRow, &ChildOf)>,
    mut last: Local<Option<Entity>>,
) {
    let progress = screen.and_then(|screen| machines.get(screen.machine).ok());
    // Nothing, between one and the next of the same, isn't another.
    let Some(recipe) = progress.and_then(|progress| progress.recipe.as_ref()) else {
        return;
    };
    let running = rows.iter().find(|(_, row, _)| row.recipes.contains(recipe));
    if let Some((row, _, list)) = running
        && *last != Some(row)
    {
        *last = Some(row);
        commands.entity(list.parent()).insert(ShowChild(row));
    }
}

/// Marks the row the machine's making, and the one the pointer's on.
fn style_rows(
    theme: Res<UiTheme>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&RecipeProgress>,
    mut rows: Query<(
        &MakesRow,
        &Hovered,
        &Children,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
    mut names: Query<&mut TextColor, With<MadeText>>,
) {
    let progress = screen.and_then(|screen| machines.get(screen.machine).ok());
    let running = progress.and_then(|progress| progress.recipe.as_ref());
    for (row, hovered, children, mut fill, mut edge) in &mut rows {
        let running = running.is_some_and(|recipe| row.recipes.contains(recipe));
        let (background, border) = if running {
            (theme.slot_selected_fill, theme.slot_selected)
        } else if hovered.get() && row.enough > 0 {
            (theme.button_hovered, theme.slot_hovered)
        } else {
            (Color::NONE, Color::NONE)
        };
        fill.set_if_neq(BackgroundColor(background));
        edge.set_if_neq(BorderColor::all(border));
        let color = if running || row.enough > 0 {
            theme.text
        } else {
            theme.text_dim
        };
        for &child in children {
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
            if left > 0 && items.contains(&stack.item) {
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

fn put_in_what_it_takes(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    travel: Res<PointerTravel>,
    content: Res<Content>,
    rows: Query<&MakesRow>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    mut to_server: MessageWriter<ToServer>,
) {
    let (Ok(row), Some(inventory), Some(screen)) = (rows.get(click.entity), player, screen) else {
        return;
    };
    if click.button == PointerButton::Middle || !travel.is_click(click.button) {
        return;
    }
    let have = craftable_items(&inventory);
    let slots = machines.get(screen.machine).ok();
    let in_machine = slots.map(items_in).unwrap_or_default();
    let Some((recipe, enough)) = best(&content, &have, &in_machine, &row.recipes) else {
        return;
    };
    if enough == 0 {
        return;
    }
    let times = amount_of(enough, click.button, shift(&keys));
    let there = |item| in_machine.contains(&item);
    for transfer in ingredients(&inventory, recipe, times, there) {
        to_server.write(ToServer(ClientMessage::Transfer(transfer)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{inventory::ItemStack, testing::test_content};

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
        let char = rows.iter().find(|row| row.len() > 1).unwrap();
        let ids: Vec<String> = char.iter().map(|recipe| recipe.id.clone()).collect();

        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(log(&content, "fixture:oak"), 3));
        inventory.add(&content, ItemStack::new(log(&content, "fixture:birch"), 9));
        let have = craftable_items(&inventory);
        let (recipe, enough) = best(&content, &have, &[], &ids).unwrap();
        assert!(recipe.id.contains("birch"), "{}", recipe.id);
        assert_eq!(enough, 4);
        // With nothing for any of them, the first.
        let (recipe, enough) = best(&content, &Default::default(), &[], &ids).unwrap();
        assert_eq!((&recipe.id, enough), (&ids[0], 0));

        let none = Default::default();
        assert!(makes(&content, kiln, Known::Only(&none)).is_empty());
    }

    /// Recipes for the same item are one row whatever their files: it puts
    /// in what goes on with what's in the machine, or else what there's
    /// the most for.
    #[test]
    fn two_recipes_for_an_item_are_one_row() {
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
                     outputs: [{ item: "fixture:glass", count: 3 }], time: 1 }"#,
            ),
        ]);
        let kiln = content.default_state("test:kiln").unwrap();
        let rows = makes(&content, content.machine(kiln).unwrap(), Known::All);
        assert_eq!(rows.len(), 1);
        let ids: Vec<String> = rows[0].iter().map(|recipe| recipe.id.clone()).collect();
        assert_eq!(by_file(&ids), [["test:a"], ["test:b"]]);

        let item = |id| content.default_item(id).unwrap();
        let (stone, lamp) = (item("fixture:stone"), item("fixture:lamp"));
        let put_in = |have: &[(ItemState, u32)], there: &[ItemState]| {
            let have = have.iter().copied().collect();
            let (recipe, enough) = best(&content, &have, there, &ids).unwrap();
            (recipe.id.clone(), enough)
        };
        let both = [(stone, 5), (lamp, 4)];
        assert_eq!(put_in(&both, &[]), ("test:a".to_owned(), 5));
        assert_eq!(put_in(&both, &[lamp]), ("test:b".to_owned(), 2));
        // With none left of what's in there, the other.
        assert_eq!(put_in(&[(stone, 5)], &[lamp]), ("test:a".to_owned(), 5));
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
}
