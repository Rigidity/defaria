//! The recipe picked on the inventory screen, under the grid of them
//! (`crafting`): what it makes and in how long, each thing it takes with
//! whether the player has enough, and buttons to make one, five or all
//! they can.
//!
//! When the player knows other recipes for the same item, a button for each
//! picks it, named by what sets it apart ([`WayButton`]): there's one torch,
//! made with leaves or with charcoal. Those that can't be made now are dim.
//!
//! It's the same height whatever's picked, so nothing around it moves; a
//! recipe that takes more than fits scrolls. The pick is remembered while
//! the screen is closed ([`PickedRecipe`]).

use std::collections::BTreeMap;

use bevy::{
    picking::events::PointerState,
    prelude::*,
    ui::{InteractionDisabled, Pressed},
    ui_widgets::Activate,
};

use super::{
    crafting::{
        CRAFT_BATCH, KnownByServer, UNIQUE_BATCH, can_make, hand_ways, made_text, most, seconds,
        unique_output,
    },
    list::ListSystems,
};
use crate::{
    frame::dim_label,
    net::ToServer,
    session::GameState,
    ui::format::format_weight,
    ui::{
        Faded, ItemIcon, Prominent, Tooltip, UiButton, UiTheme, button, button_node,
        screen::CloseScreens, scroll_panel, set_prominent,
    },
};
use defaria_core::{
    content::{Content, ItemState, Recipe, RecipeInput},
    crafting::{self, MAX_REQUEST, craftable_items, input_name},
    inventory::Inventory,
    net::ClientMessage,
    player::LocalPlayer,
    recipe_knowledge::Known,
};

pub struct RecipeDetailsPlugin;

impl Plugin for RecipeDetailsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PickedRecipe>()
            .init_resource::<LastWorn>()
            .register_type::<RecipeDetails>()
            .register_type::<MakeButton>()
            .register_type::<MakeVariants>()
            .register_type::<WayButton>()
            .register_type::<VariantButton>()
            .add_observer(make)
            .add_observer(make_variants)
            .add_observer(pick_way)
            .add_systems(OnEnter(GameState::Playing), forget_pick)
            // After the screen spawns, so it opens showing the pick.
            .add_systems(
                Update,
                (show_details, (show_ways, mark_way).chain())
                    .after(ListSystems)
                    .after(CloseScreens),
            );
    }
}

/// How tall the details are: a heading (its description on two lines), three
/// things it takes and the buttons, or, with a line less of heading, two
/// things and the ways to make it.
/// The list of recipes has the rest of the frame, so it's no taller than
/// that takes.
const HEIGHT: f32 = 171.0;
/// Between the heading, what it takes and the rows of buttons.
const PART_GAP: f32 = 3.0;
/// Above and below the words in a button.
const BUTTON_PADDING: f32 = 4.0;
/// The icon of one of them.
const ROW_ICON: f32 = 24.0;

/// The hand recipe the player picked, by its id.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct PickedRecipe {
    pub current: Option<String>,
    /// Last chosen state and way for each item in this world.
    by_item: BTreeMap<u32, String>,
}

impl PickedRecipe {
    pub(super) fn pick(&mut self, content: &Content, id: &str) {
        self.current = Some(id.to_owned());
        if let Some(item) = content
            .recipe(id)
            .and_then(Recipe::makes)
            .and_then(|state| content.item_of(state))
        {
            self.by_item.insert(item.first_state, id.to_owned());
        }
    }

    pub(super) fn for_item(&self, first_state: u32) -> Option<&str> {
        self.by_item
            .get(&first_state)
            .or(self.current.as_ref())
            .map(String::as_str)
    }
}

/// The copy the details last showed a repair of while it was worn, by its
/// number (`ItemData::copy`), and the repair's id. Once it's mended they
/// still show it, rather than another the repair covers that never was worn.
#[derive(Resource, Debug, Clone, Default)]
struct LastWorn(Option<(String, u64)>);

impl LastWorn {
    /// What to show `recipe` as: what it makes, or what it mends or, with
    /// nothing worn left, last did, while the player has it.
    fn shown(
        &mut self,
        content: &Content,
        inventory: &Inventory,
        recipe: &Recipe,
    ) -> Option<ItemState> {
        if let Some(worn) = crafting::most_worn(content, inventory, recipe) {
            self.0 = worn.data.copy.map(|copy| (recipe.id.clone(), copy));
            return Some(worn.item);
        }
        let last = self.0.as_ref().filter(|(id, _)| *id == recipe.id);
        last.and_then(|&(_, copy)| Some(inventory.copy(copy)?.item))
            // (Its head may have been changed since.)
            .filter(|item| (recipe.repair.iter()).any(|repair| repair.items.contains(item)))
            .or_else(|| crafting::shown_item(content, inventory, recipe))
    }
}

#[derive(Component)]
struct DetailsScroll;

/// The details' node.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct RecipeDetails;

/// What of the details is spawned again when it changes, and what it
/// shows now (`None` within for nothing picked).
#[derive(Component, Debug, Clone, Default, PartialEq)]
struct DetailsBody(Option<Option<Details>>);

/// The row of the ways to make what's picked, gone while there's one, and
/// those it has now: each recipe's id, and what it's called.
#[derive(Component, Debug, Clone, Default, PartialEq)]
struct WayRow(Vec<(String, String)>);

/// A button that picks another recipe for what's picked, by its id.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
pub struct WayButton(pub String);

/// The row of buttons, hidden while nothing's picked.
#[derive(Component, Debug, Clone, Copy)]
struct MakeRow;

/// How many the player can make, at the end of the buttons.
#[derive(Component, Debug, Clone, Copy)]
struct CanMake;

/// A button that makes the picked recipe.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum MakeButton {
    One,
    /// [`CRAFT_BATCH`] of them.
    Few,
    /// As many as the player can, or [`UNIQUE_BATCH`] of a unique item.
    All,
}

impl MakeButton {
    /// How many it asks the server for.
    fn count(self, unique: bool) -> u32 {
        match self {
            Self::One => 1,
            Self::Few => CRAFT_BATCH,
            Self::All if unique => UNIQUE_BATCH,
            Self::All => MAX_REQUEST,
        }
    }

    /// Whether it's any use to someone who can make `most`.
    fn enabled(self, most: u32) -> bool {
        match self {
            Self::One => most >= 1,
            Self::Few => most >= CRAFT_BATCH,
            Self::All => most >= 2,
        }
    }

    fn label(self, details: &Details) -> String {
        let verb = if details.repair { "Repair" } else { "Make" };
        let count = self.count(details.unique);
        match self {
            Self::All if details.most <= count => format!("{verb} all"),
            _ => format!("{verb} {count}"),
        }
    }
}

/// One kind of thing a recipe takes, and how the player stands for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needed {
    /// What it's shown as: the item they have most of, or the first that
    /// would do.
    pub icon: Option<ItemState>,
    pub name: String,
    pub count: u32,
    pub held: u32,
    /// Needed, but not used up.
    pub keep: bool,
    /// Whether what's short is made first, of the rest they carry.
    pub made_first: bool,
}

impl Needed {
    pub fn enough(&self) -> bool {
        self.held >= self.count
    }

    /// How they stand for it, in words.
    pub fn note(&self) -> String {
        let note = if self.enough() {
            format!("have {}", self.held)
        } else if self.made_first && self.held == 0 {
            "made first".to_owned()
        } else if self.made_first {
            format!("have {}, rest made first", self.held)
        } else if self.held == 0 {
            "none".to_owned()
        } else {
            format!("only {}", self.held)
        };
        if self.keep {
            format!("{note}, not used up")
        } else {
            note
        }
    }

    fn color(&self, theme: &UiTheme) -> Color {
        if self.enough() {
            theme.enough
        } else if self.made_first {
            theme.made_first
        } else {
            theme.missing
        }
    }
}

/// What `recipe` takes, for a player with `have` who can make it or not.
/// Inputs that take the same (a drill's bit and body of one metal) are
/// one, or each would seem to be there.
pub fn needs(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    can_make: bool,
) -> Vec<Needed> {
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
    let mut needs = Vec::new();
    for (input, count) in inputs {
        let RecipeInput::Item { items, keep, .. } = input else {
            continue;
        };
        let held = crafting::held(have, input);
        let of = |item: &ItemState| have.get(item).copied().unwrap_or(0);
        // The first of those they have most of.
        let icon = items.iter().rev().max_by_key(|item| of(item)).copied();
        needs.push(Needed {
            icon,
            name: input_name(content, items),
            count,
            held,
            keep: *keep,
            made_first: can_make && held < count,
        });
    }
    needs
}

/// A value always leads to a real, known hand recipe, even if the
/// combinations of an item's properties don't form a complete grid.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
pub struct VariantButton(pub String);

#[derive(Debug, Clone, PartialEq)]
struct Choice {
    recipe: String,
    name: String,
    swatch: Option<Color>,
    selected: bool,
    craftable: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct VariantRow {
    label: String,
    choices: Vec<Choice>,
}

fn variants(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    picked: &Recipe,
    known: Known,
) -> Vec<VariantRow> {
    let Some(current) = picked.makes().and_then(|s| content.item_state(s)) else {
        return Vec::new();
    };
    let item = &content.items[current.item];
    if item.state_count == 1 {
        return Vec::new();
    }
    let states: Vec<_> = content
        .hand_recipes()
        .filter(|r| known.allows(&r.id))
        .filter_map(|recipe| {
            let info = content.item_state(recipe.makes()?)?;
            if info.item != current.item {
                return None;
            }
            let can =
                crafting::craftable_known(content, have, recipe, known) != crafting::Craftable::No;
            Some((recipe, &info.values, can))
        })
        .collect();
    let mut rows = Vec::new();
    for (i, property) in item.properties.iter().enumerate() {
        let mut choices = Vec::new();
        for value in &property.values {
            // Keep all other values if possible. For sparse recipes favour
            // keeping the earlier rows, so every state can be reached by
            // setting the rows from top to bottom. Break ties by availability.
            let target = states
                .iter()
                .filter(|(_, values, _)| values[i].1 == *value)
                .min_by_key(|(_, values, can)| {
                    let same = values.iter().zip(&current.values);
                    let prefix = same.clone().take_while(|(a, b)| a == b).count();
                    let changes = same.filter(|(a, b)| a != b).count();
                    (std::cmp::Reverse(prefix), changes, !can)
                });
            let Some(&(recipe, _, craftable)) = target else {
                continue;
            };
            let swatch = content
                .materials
                .get(value)
                .filter(|_| property.materials)
                .map(|m| Color::from(m.palette.color(m.palette.0.len() / 2)));
            choices.push(Choice {
                recipe: if current.values[i].1 == *value {
                    picked
                } else {
                    recipe
                }
                .id
                .clone(),
                name: property
                    .display_value(value, content)
                    .unwrap_or_else(|| "None".to_owned()),
                swatch,
                selected: current.values[i].1 == *value,
                craftable,
            });
        }
        if choices.len() > 1 {
            rows.push(VariantRow {
                label: property.display_name(),
                choices,
            });
        }
    }
    rows
}

fn variant_row(panel: &mut ChildSpawnerCommands, theme: &UiTheme, row: &VariantRow) {
    panel
        .spawn(Node {
            column_gap: px(3),
            row_gap: px(3),
            flex_shrink: 0.0,
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|line| {
            line.spawn(dim_label(theme, row.label.clone()));
            for choice in &row.choices {
                let mut option = line.spawn((
                    VariantButton(choice.recipe.clone()),
                    Tooltip(choice.name.clone()),
                    UiButton,
                    BackgroundColor(theme.button),
                    BorderColor::all(theme.button_edge),
                    Node {
                        min_width: px(ROW_ICON),
                        min_height: px(ROW_ICON),
                        padding: UiRect::horizontal(px(if choice.swatch.is_some() {
                            0
                        } else {
                            5
                        })),
                        ..button_node(theme)
                    },
                ));
                if choice.selected {
                    option.insert(Prominent);
                }
                if !choice.craftable {
                    option.insert(Faded);
                }
                if let Some(color) = choice.swatch {
                    option.with_child((
                        Node {
                            width: px(16),
                            height: px(16),
                            border_radius: BorderRadius::MAX,
                            ..default()
                        },
                        BackgroundColor(if choice.craftable {
                            color
                        } else {
                            color.mix(&theme.button, 0.6)
                        }),
                        Pickable::IGNORE,
                    ));
                } else {
                    option.with_child((
                        Text::new(&choice.name),
                        theme.text_font(),
                        TextColor(theme.text),
                        Pickable::IGNORE,
                    ));
                }
            }
        });
}

/// One request per ingredient state keeps each recipe's own by-products
/// and random rolls. Only combine direct conversions within one template.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
struct MakeVariants(Vec<(String, u32)>);

fn single_input(recipe: &Recipe) -> Option<ItemState> {
    let [
        RecipeInput::Item {
            items,
            count: 1,
            keep: false,
        },
    ] = recipe.inputs.as_slice()
    else {
        return None;
    };
    let [item] = items.as_slice() else {
        return None;
    };
    Some(*item)
}

fn batch_variants(
    content: &Content,
    have: &BTreeMap<ItemState, u32>,
    recipe: &Recipe,
    ways: &[&Recipe],
) -> Option<MakeVariants> {
    if unique_output(content, recipe) || !ways.iter().any(|way| way.id == recipe.id) {
        return None;
    }
    let kind = content.item_state(single_input(recipe)?)?.item;
    let mut remaining = MAX_REQUEST;
    let mut batch = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for way in ways {
        if way.file != recipe.file {
            continue;
        }
        let input = single_input(way)?;
        if content.item_state(input)?.item != kind || !seen.insert(input) {
            return None;
        }
        let count = have.get(&input).copied().unwrap_or(0).min(remaining);
        if count > 0 {
            batch.push((way.id.clone(), count));
            remaining -= count;
        }
    }
    (batch.len() > 1).then_some(MakeVariants(batch))
}

fn make_variants(
    pressed: On<Activate>,
    buttons: Query<&MakeVariants>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(batch) = buttons.get(pressed.entity) else {
        return;
    };
    for (recipe, count) in &batch.0 {
        to_server.write(ToServer(ClientMessage::Craft {
            recipe: recipe.clone(),
            count: *count,
        }));
    }
}

/// What the details say of a recipe.
#[derive(Debug, Clone, PartialEq)]
struct Details {
    icon: Option<ItemState>,
    makes: String,
    about: Option<String>,
    time: String,
    weight: Option<String>,
    variants: Vec<VariantRow>,
    needs: Vec<Needed>,
    batch: Option<MakeVariants>,
    multiple_ways: bool,
    other_way_ready: bool,
    most: u32,
    unique: bool,
    repair: bool,
    /// Whether it's a repair with nothing worn left to mend.
    mended: bool,
}

impl Details {
    /// Those of `recipe`, shown as `icon`.
    fn of(
        content: &Content,
        inventory: &Inventory,
        recipe: &Recipe,
        icon: Option<ItemState>,
        known: Known,
    ) -> Self {
        let have = craftable_items(inventory);
        let most = most(content, inventory, &have, recipe, known);
        let ways = hand_ways(content, recipe, known);
        Self {
            icon,
            makes: made_text(content, recipe, icon),
            about: icon.and_then(|item| content.item_about(item)),
            time: seconds(recipe.ticks),
            weight: weight_text(content, recipe, icon),
            variants: variants(content, &have, recipe, known),
            batch: batch_variants(content, &have, recipe, &ways),
            needs: needs(content, &have, recipe, most > 0),
            multiple_ways: ways.len() > 1,
            other_way_ready: most == 0
                && ways
                    .iter()
                    .any(|way| way.id != recipe.id && can_make(content, inventory, way, known)),
            most,
            unique: unique_output(content, recipe),
            repair: recipe.repair.is_some(),
            mended: recipe.repair.is_some()
                && crafting::repairs_left(content, inventory, recipe) == 0,
        }
    }

    fn can_make(&self) -> String {
        match self.most {
            0 if self.mended => "nothing left to mend".to_owned(),
            0 if self.other_way_ready => "other way ready".to_owned(),
            0 => "can't make it yet".to_owned(),
            most if most >= MAX_REQUEST => format!("enough for {MAX_REQUEST}+"),
            most => format!("enough for {most}"),
        }
    }
}

/// What `item`, which `recipe` is shown as, weighs, or the most it could
/// give together if there's something else besides: that's the room it
/// needs.
fn weight_text(content: &Content, recipe: &Recipe, item: Option<ItemState>) -> Option<String> {
    let of = |item| content.item_state(item).map(|info| info.weight);
    if recipe
        .item_outputs()
        .any(|output| Some(output.item) != item)
    {
        let all: f32 = (recipe.item_outputs())
            .filter_map(|output| Some(of(output.item)? * output.max as f32))
            .sum();
        return Some(format!("weighs {} in all", format_weight(all)));
    }
    Some(format!("weighs {}", format_weight(of(item?)?)))
}

/// What the list of things it takes leaves for a scrollbar, which the rest
/// leaves too, so their right edges line up.
fn beside_scrollbar(theme: &UiTheme) -> UiRect {
    UiRect::right(px(theme.scrollbar_gap + theme.scrollbar_width))
}

/// A button's node, a little lower than most.
fn low_button(theme: &UiTheme) -> Node {
    Node {
        padding: UiRect::axes(px(theme.button_padding), px(BUTTON_PADDING)),
        ..button_node(theme)
    }
}

/// The details, to go under the grid.
pub fn recipe_details(panel: &mut ChildSpawnerCommands, theme: &UiTheme) {
    let column = || Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(PART_GAP),
        ..default()
    };
    panel
        .spawn((
            Name::new("Recipe details"),
            RecipeDetails,
            Node {
                height: px(HEIGHT),
                flex_shrink: 0.0,
                ..column()
            },
        ))
        .with_children(|details| {
            // Keep Make in reach even for many properties or recipe ways.
            let list = Node {
                flex_grow: 1.0,
                min_width: px(0),
                height: percent(100),
                ..column()
            };
            scroll_panel(details, theme, list, ROW_ICON, DetailsScroll, |list| {
                list.spawn((
                    DetailsBody::default(),
                    Node {
                        row_gap: px(1),
                        flex_shrink: 0.0,
                        ..column()
                    },
                ));
                list.spawn((
                    Name::new("Ways to make it"),
                    WayRow::default(),
                    Node {
                        display: Display::None,
                        column_gap: px(8),
                        flex_wrap: FlexWrap::Wrap,
                        row_gap: px(4),
                        align_items: AlignItems::Center,
                        flex_shrink: 0.0,
                        ..default()
                    },
                ));
            });
            details
                .spawn((
                    MakeRow,
                    Node {
                        column_gap: px(8),
                        align_items: AlignItems::Center,
                        padding: beside_scrollbar(theme),
                        ..default()
                    },
                    Visibility::Hidden,
                ))
                .with_children(|row| {
                    row.spawn((MakeButton::One, Prominent, button(theme, "Make 1")))
                        .insert(low_button(theme));
                    row.spawn((MakeButton::Few, button(theme, "Make 5")))
                        .insert(low_button(theme));
                    row.spawn((MakeButton::All, button(theme, "Make all")))
                        .insert(low_button(theme));
                    row.spawn((
                        CanMake,
                        Text::default(),
                        theme.text_font(),
                        TextColor(theme.text_dim),
                        Node {
                            margin: UiRect::left(auto()),
                            ..default()
                        },
                    ));
                });
        });
}

/// The heading and the list of what the recipe takes.
fn body(panel: &mut ChildSpawnerCommands, theme: &UiTheme, details: &Details) {
    let dim = |text: String| {
        (
            Text::new(text),
            theme.text_font(),
            TextColor(theme.text_dim),
        )
    };
    panel
        .spawn(Node {
            column_gap: px(12),
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|heading| {
            heading.spawn((
                ItemIcon(details.icon),
                Node {
                    width: px(theme.icon_size),
                    height: px(theme.icon_size),
                    margin: UiRect::left(px(4)),
                    ..default()
                },
            ));
            let words = Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                flex_basis: px(0),
                ..default()
            };
            heading.spawn(words).with_children(|words| {
                let mut title = words.spawn((
                    Text::new(&details.makes),
                    theme.title_font(),
                    TextColor(theme.text),
                ));
                if let Some(about) = &details.about {
                    // Leave room for ingredients and the buttons to switch ways.
                    if details.variants.len() > 1 || details.multiple_ways {
                        title.insert(Tooltip(about.clone()));
                    } else {
                        words.spawn(dim(about.clone()));
                    }
                }
            });
            let numbers = Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd,
                ..default()
            };
            heading.spawn(numbers).with_children(|numbers| {
                numbers.spawn(dim(details.time.clone()));
                if let Some(weight) = &details.weight {
                    numbers.spawn(dim(weight.clone()));
                }
            });
        });
    for row in &details.variants {
        variant_row(panel, theme, row);
    }
    panel
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|list| {
            for needed in &details.needs {
                let size = if details.variants.is_empty() {
                    ROW_ICON
                } else {
                    20.0
                };
                list.spawn(needed_row(theme, needed, size));
            }
            if let Some(batch) = &details.batch {
                let total: u32 = batch.0.iter().map(|(_, count)| count).sum();
                list.spawn((
                    batch.clone(),
                    button(theme, format!("Make all variants ({total} crafts)")),
                    Tooltip("Use the different ingredients you carry for this same result. Each variant queues separately.".to_owned()),
                )).insert(Node { align_self: AlignSelf::FlexStart, ..low_button(theme) });
            }
        });
}

fn needed_row(theme: &UiTheme, needed: &Needed, size: f32) -> impl Bundle {
    let text = |text: String, color: Color| (Text::new(text), theme.text_font(), TextColor(color));
    (
        Node {
            column_gap: px(8),
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        },
        children![
            (
                ItemIcon(needed.icon),
                Node {
                    width: px(size),
                    height: px(size),
                    margin: UiRect::left(px(8)),
                    ..default()
                },
            ),
            (
                text(needed.count.to_string(), theme.text),
                Node {
                    width: px(24),
                    justify_content: JustifyContent::FlexEnd,
                    ..default()
                },
                TextLayout::justify(Justify::Right),
            ),
            (
                text(needed.name.clone(), theme.text),
                Node {
                    flex_grow: 1.0,
                    ..default()
                },
            ),
            text(needed.note(), needed.color(theme)),
        ],
    )
}

/// A new world's recipes are its own.
fn forget_pick(mut picked: ResMut<PickedRecipe>, mut last_worn: ResMut<LastWorn>) {
    picked.set_if_neq(PickedRecipe::default());
    *last_worn = default();
}

/// Keeps the details in step with the pick, what the player carries and
/// what they know. The buttons stay as they are but for their words, so
/// one held down while something's finished still clicks.
fn show_details(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    picked: Res<PickedRecipe>,
    mut last_worn: ResMut<LastWorn>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    mut bodies: Query<(Entity, &mut DetailsBody)>,
    mut scroll: Query<&mut ScrollPosition, With<DetailsScroll>>,
    pressed: Query<
        (Entity, Has<WayButton>),
        (
            With<Pressed>,
            Or<(With<VariantButton>, With<WayButton>, With<MakeVariants>)>,
        ),
    >,
    pointers: Option<Res<PointerState>>,
    mut pending: Local<bool>,
    mut rows: Query<&mut Visibility, With<MakeRow>>,
    buttons: Query<(Entity, &MakeButton, &Children, Has<InteractionDisabled>)>,
    mut can_make: Query<&mut Text, With<CanMake>>,
    mut labels: Query<&mut Text, Without<CanMake>>,
) {
    let Some(inventory) = player else {
        return;
    };
    // Scrolling a choice away without moving the pointer can leave its
    // Pressed marker behind. The pointer itself always ends the press.
    let mut held = false;
    for (entity, way) in &pressed {
        if pointers.as_ref().is_some_and(|state| {
            state
                .pointer_buttons
                .values()
                .any(|button| button.pressing.contains_key(&entity))
        }) {
            // Ways live outside the details body.
            held |= !way;
        } else {
            commands.entity(entity).remove::<Pressed>();
        }
    }
    let new = bodies.iter().any(|(_, body)| body.0.is_none());
    let changed =
        picked.is_changed() || inventory.is_changed() || known.is_changed() || content.is_changed();
    if bodies.is_empty() || !(new || changed || *pending) {
        return;
    }
    // Keep a held button alive through a pickup or queued craft so it
    // can still click. A new selection must always match the Make buttons.
    *pending = held && !picked.is_changed();
    if *pending {
        return;
    }
    let details = (picked.current.as_ref())
        .filter(|id| known.known().allows(id))
        .and_then(|id| content.recipe(id))
        .map(|recipe| {
            let icon = last_worn.shown(&content, &inventory, recipe);
            Details::of(&content, &inventory, recipe, icon, known.known())
        });
    for (entity, mut shown) in &mut bodies {
        if shown.0.as_ref() == Some(&details) {
            continue;
        }
        // A different item starts at its heading. Changing a property
        // within it keeps that row under the pointer.
        let kind = |d: &Details| {
            d.icon
                .and_then(|state| content.item_state(state))
                .map(|info| info.item)
        };
        if shown.0.as_ref().and_then(Option::as_ref).and_then(kind)
            != details.as_ref().and_then(kind)
        {
            for mut position in &mut scroll {
                *position = default();
            }
        }
        shown.0 = Some(details.clone());
        commands
            .entity(entity)
            .despawn_related::<Children>()
            .with_children(|panel| match &details {
                Some(details) => body(panel, &theme, details),
                None => {
                    panel.spawn((
                        Text::new("Click a recipe to see what it takes."),
                        theme.text_font(),
                        TextColor(theme.text_dim),
                    ));
                }
            });
    }
    for mut visibility in &mut rows {
        visibility.set_if_neq(if details.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    let Some(details) = details else {
        return;
    };
    let write = |text: &mut Mut<Text>, words: String| {
        if text.0 != words {
            text.0 = words;
        }
    };
    for (entity, button, children, disabled) in &buttons {
        for &child in children {
            if let Ok(mut label) = labels.get_mut(child) {
                write(&mut label, button.label(&details));
            }
        }
        match (button.enabled(details.most), disabled) {
            (true, true) => {
                commands.entity(entity).remove::<InteractionDisabled>();
            }
            (false, false) => {
                commands.entity(entity).insert(InteractionDisabled);
            }
            _ => {}
        }
    }
    for mut text in &mut can_make {
        write(&mut text, details.can_make());
    }
}

/// What each of several recipes for the same item is called: something
/// only it takes, or else all it takes that they don't all; then, if that
/// doesn't tell it from the others, how many it gives, or its number.
pub fn way_names(content: &Content, ways: &[&Recipe]) -> Vec<String> {
    let taken: Vec<Vec<&Vec<ItemState>>> = (ways.iter())
        .map(|way| {
            (way.inputs.iter())
                .filter_map(|input| match input {
                    RecipeInput::Item { items, .. } => Some(items),
                    RecipeInput::Fluid { .. } | RecipeInput::Energy(_) => None,
                })
                .collect()
        })
        .collect();
    let takers = |items: &Vec<ItemState>| taken.iter().filter(|way| way.contains(&items)).count();
    let by_what_it_takes: Vec<String> = (taken.iter())
        .map(|way| {
            let own = way.iter().find(|items| takers(items) == 1);
            let own = own.map(|items| input_name(content, items));
            own.unwrap_or_else(|| {
                let some = way.iter().filter(|items| takers(items) < ways.len());
                let names: Vec<String> = some.map(|items| input_name(content, items)).collect();
                names.join(" and ")
            })
        })
        .collect();
    let given = |way: &Recipe| way.item_outputs().next().map(|output| output.max);
    (ways.iter().zip(&by_what_it_takes).enumerate())
        .map(|(n, (way, name))| {
            if !name.is_empty()
                && by_what_it_takes
                    .iter()
                    .filter(|other| *other == name)
                    .count()
                    == 1
            {
                return name.clone();
            }
            let alike = ways.iter().filter(|other| given(other) == given(way));
            match given(way) {
                Some(count) if alike.count() == 1 => format!("{count} at once"),
                _ => format!("Way {}", n + 1),
            }
        })
        .collect()
}

/// Keeps the ways to make what's picked in step: the buttons are spawned
/// again only when there are others, so one held down still clicks.
fn show_ways(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    picked: Res<PickedRecipe>,
    player: Option<Single<Ref<Inventory>, With<LocalPlayer>>>,
    mut rows: Query<(Entity, &mut WayRow, &mut Node)>,
    buttons: Query<(Entity, &WayButton, Has<Faded>)>,
) {
    let Some(inventory) = player else {
        return;
    };
    let changed =
        picked.is_changed() || inventory.is_changed() || known.is_changed() || content.is_changed();
    for (entity, mut row, mut node) in &mut rows {
        if !(changed || row.is_added()) {
            continue;
        }
        let recipe = (picked.current.as_ref())
            .filter(|id| known.known().allows(id))
            .and_then(|id| content.recipe(id));
        let ways = recipe.map_or_else(Vec::new, |recipe| {
            hand_ways(&content, recipe, known.known())
        });
        let wanted: Vec<(String, String)> = if ways.len() > 1 {
            let names = way_names(&content, &ways);
            let ids = ways.iter().map(|way| way.id.clone());
            ids.zip(names).collect()
        } else {
            Vec::new()
        };
        // Those that can't be made now are dim.
        let faded = |id: &str| {
            (content.recipe(id))
                .is_some_and(|way| !can_make(&content, &inventory, way, known.known()))
        };
        if row.0 == wanted {
            for (button, WayButton(id), was) in &buttons {
                match (faded(id), was) {
                    (true, false) => {
                        commands.entity(button).insert(Faded);
                    }
                    (false, true) => {
                        commands.entity(button).remove::<Faded>();
                    }
                    _ => {}
                }
            }
            continue;
        }
        node.display = if wanted.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
        commands
            .entity(entity)
            .despawn_related::<Children>()
            .with_children(|row| {
                // Give the choices the full row, even with the batch button above.
                for (id, name) in &wanted {
                    let mut way = row.spawn((WayButton(id.clone()), button(&theme, name.clone())));
                    way.insert(Node {
                        padding: UiRect::horizontal(px(theme.button_padding)),
                        ..button_node(&theme)
                    });
                    if faded(id) {
                        way.insert(Faded);
                    }
                }
            });
        row.0 = wanted;
    }
}

/// Fills the button of the way that's picked.
fn mark_way(
    mut commands: Commands,
    picked: Res<PickedRecipe>,
    buttons: Query<(Entity, &WayButton, Has<Prominent>)>,
) {
    for (button, WayButton(id), prominent) in &buttons {
        let on = picked.current.as_ref() == Some(id);
        set_prominent(&mut commands, button, on, prominent);
    }
}

fn pick_way(
    pressed: On<Activate>,
    buttons: Query<&WayButton>,
    variants: Query<&VariantButton>,
    content: Res<Content>,
    mut picked: ResMut<PickedRecipe>,
) {
    let id = buttons
        .get(pressed.entity)
        .map(|way| &way.0)
        .or_else(|_| variants.get(pressed.entity).map(|variant| &variant.0));
    if let Ok(id) = id
        && picked.current.as_ref() != Some(id)
    {
        picked.pick(&content, id);
    }
}

/// A button asks the server for the picked recipe.
fn make(
    pressed: On<Activate>,
    buttons: Query<&MakeButton>,
    content: Res<Content>,
    picked: Res<PickedRecipe>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(button) = buttons.get(pressed.entity) else {
        return;
    };
    let Some(recipe) = picked.current.as_ref().and_then(|id| content.recipe(id)) else {
        return;
    };
    to_server.write(ToServer(ClientMessage::Craft {
        recipe: recipe.id.clone(),
        count: button.count(unique_output(&content, recipe)),
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{UiScreen, screen::ScreenPlugin};
    use defaria_core::{content::fixture, inventory::ItemStack};

    const PICKAXE: &str = "fixture:rock_pickaxe[rock=fixture:stone,wood=fixture:oak]";

    fn carrying(logs: u32, stone: u32) -> Inventory {
        let content = fixture();
        let log = content.item("fixture:log").unwrap();
        let log = log.state(&[("wood", "fixture:oak")]).unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(log, logs));
        let item = content.default_item("fixture:stone").unwrap();
        inventory.add(content, ItemStack::new(item, stone));
        inventory
    }

    fn pickaxe(inventory: &Inventory) -> Details {
        let content = fixture();
        let recipe = content.recipe(PICKAXE).unwrap();
        let icon = crafting::shown_item(content, inventory, recipe);
        Details::of(content, inventory, recipe, icon, Known::All)
    }

    #[test]
    fn make_variants_queues_each_known_stack_with_its_own_byproduct() {
        let content = defaria_core::testing::test_content(&[
            (
                "recipes/split.json5",
                r##"{
                tags:"hand", materials:{ wood:"#wood" },
                inputs:[{item:"fixture:log", when:{wood:"{wood}"}}],
                outputs:[{item:"fixture:glass", count:[1,2]},
                         {item:"fixture:planks", properties:{wood:"{wood}"}}], time:1
            }"##,
            ),
            (
                "recipes/other.json5",
                r#"{tags:"hand", inputs:[{item:"fixture:stone"}],
                outputs:[{item:"fixture:glass"}], time:1}"#,
            ),
        ]);
        let mut inventory = Inventory::new();
        let id = |wood: &str| format!("test:split[wood=fixture:{wood}]");
        let recipe = content.recipe(&id("oak")).unwrap();
        for (wood, count) in [("oak", 2), ("birch", 3), ("spruce", 4)] {
            let item = single_input(content.recipe(&id(wood)).unwrap()).unwrap();
            inventory.add(&content, ItemStack::new(item, count));
        }
        inventory.add(
            &content,
            ItemStack::new(content.default_item("fixture:stone").unwrap(), 7),
        );
        let have = craftable_items(&inventory);
        let one = [id("oak")].into();
        let ways = hand_ways(&content, recipe, Known::Only(&one));
        assert!(batch_variants(&content, &have, recipe, &ways).is_none());
        let known = [id("oak"), id("birch"), "test:other".to_owned()].into();
        let details = Details::of(
            &content,
            &inventory,
            recipe,
            recipe.makes(),
            Known::Only(&known),
        );
        assert_eq!(details.most, 2);
        let mut app = App::new();
        app.add_message::<ToServer>().add_observer(make_variants);
        let theme = UiTheme::default();
        app.world_mut()
            .commands()
            .spawn(Node::default())
            .with_children(|panel| body(panel, &theme, &details));
        app.world_mut().flush();
        let world = app.world_mut();
        let entity = world
            .query_filtered::<Entity, With<MakeVariants>>()
            .single(world)
            .unwrap();
        world.trigger(Activate { entity });
        assert_eq!(world.resource::<Messages<ToServer>>().len(), 2);
        let sent: BTreeMap<_, _> = world
            .resource_mut::<Messages<ToServer>>()
            .drain()
            .map(|ToServer(msg)| {
                let ClientMessage::Craft { recipe, count } = msg else {
                    panic!()
                };
                (recipe, count)
            })
            .collect();
        assert_eq!(sent, [(id("oak"), 2), (id("birch"), 3)].into());

        let plenty = have.keys().map(|&item| (item, MAX_REQUEST - 1)).collect();
        let ways = hand_ways(&content, recipe, Known::Only(&known));
        let batch = batch_variants(&content, &plenty, recipe, &ways).unwrap();
        assert_eq!(batch.0.len(), 2);
        assert_eq!(batch.0.iter().map(|(_, n)| n).sum::<u32>(), MAX_REQUEST);
    }

    #[test]
    fn sparse_mod_choices_use_known_combinations_and_property_labels() {
        let content = defaria_core::testing::test_content(&[
            (
                "items/part.json5",
                r#"{ name: "Part", texture: "fixture:machine_side",
               properties: { cut: {name:"Profile", values:["flat","round","square"]},
                             size:["small","large"], finish:["matte","gloss"] } }"#,
            ),
            (
                "recipes/a.json5",
                r#"{tags:"hand",inputs:[{item:"fixture:glass"}],
               outputs:[{item:"part"}], time:1}"#,
            ),
            (
                "recipes/b.json5",
                r#"{tags:"hand",inputs:[{item:"fixture:glass"}],
               outputs:[{item:"part",properties:{cut:"round",size:"large"}}], time:1}"#,
            ),
            (
                "recipes/c.json5",
                r#"{tags:"hand",inputs:[{item:"fixture:glass"}],
               outputs:[{item:"part",properties:{cut:"square"}}], time:1}"#,
            ),
            (
                "recipes/d.json5",
                r#"{tags:"hand",inputs:[{item:"fixture:glass"}],
               outputs:[{item:"part",properties:{finish:"gloss",size:"large"}}], time:1}"#,
            ),
        ]);
        let ids = ["test:a".to_owned(), "test:b".to_owned()].into();
        let rows = variants(
            &content,
            &default(),
            content.recipe("test:a").unwrap(),
            Known::Only(&ids),
        );
        assert_eq!(rows.len(), 2, "constant finish omitted");
        assert_eq!(rows[0].label, "Profile");
        assert_eq!(rows[1].label, "Size");
        for row in rows {
            assert_eq!(row.choices.len(), 2, "unknown combinations omitted");
            assert!(row.choices[0].selected);
            let choice = &row.choices[1];
            assert_eq!(choice.recipe, "test:b", "moves both values together");
            assert!(!choice.craftable);
            assert!(choice.swatch.is_none());
        }
        // Two ways to get a large part, both changing two properties.
        // Keep the first row (profile) and adjust the finish instead.
        let rows = variants(
            &content,
            &default(),
            content.recipe("test:a").unwrap(),
            Known::All,
        );
        let size = rows.iter().find(|row| row.label == "Size").unwrap();
        assert_eq!(size.choices[1].recipe, "test:d");
        let query = super::super::search::ItemQuery::parse("round part");
        for id in ["test:a", "test:b", "test:c", "test:d"] {
            let item = content.recipe(id).unwrap().makes().unwrap();
            assert_eq!(query.matches_recipe(&content, item), id == "test:b");
        }
    }

    #[test]
    fn choosing_one_material_keeps_the_other_and_fades_what_is_missing() {
        let content = fixture();
        let have = craftable_items(&carrying(3, 7));
        let rows = variants(content, &have, content.recipe(PICKAXE).unwrap(), Known::All);
        assert_eq!(rows.len(), 2);
        for row in &rows {
            assert!(row.choices.iter().all(|choice| choice.swatch.is_some()));
            assert!(
                row.choices
                    .iter()
                    .any(|choice| choice.selected && choice.craftable)
            );
        }
        let granite = rows
            .iter()
            .flat_map(|row| &row.choices)
            .find(|c| c.name == "Granite")
            .unwrap();
        assert!(!granite.craftable);
        assert_eq!(
            granite.recipe,
            "fixture:rock_pickaxe[rock=fixture:granite,wood=fixture:oak]"
        );
    }

    /// Each thing a recipe takes says whether there's enough, whether the
    /// rest is made first, or that it's missing.
    #[test]
    fn what_a_recipe_takes_says_how_you_stand() {
        let notes = |details: &Details| -> Vec<(u32, String, String)> {
            (details.needs.iter())
                .map(|needed| (needed.count, needed.name.clone(), needed.note()))
                .collect()
        };
        let can = pickaxe(&carrying(3, 7));
        assert_eq!(
            notes(&can),
            [
                (3, "Stone".into(), "have 7".into()),
                (2, "Oak Stick".into(), "made first".into()),
            ]
        );
        assert_eq!(can.most, 2);
        assert_eq!(can.can_make(), "enough for 2");
        let cant = pickaxe(&carrying(0, 1));
        assert_eq!(
            notes(&cant),
            [
                (3, "Stone".into(), "only 1".into()),
                (2, "Oak Stick".into(), "none".into()),
            ]
        );
        assert_eq!(cant.can_make(), "can't make it yet");
    }

    /// Once the last worn thing a repair mends is whole, it says so of that
    /// one, not of another it covers that never was worn, though it's the
    /// first they carry; also when the screen's opened again. Without it,
    /// it's one they do carry.
    #[test]
    fn a_repair_done_says_theres_nothing_left() {
        let content = fixture();
        let pickaxe = content.item("fixture:pickaxe").unwrap();
        let of = |wood, wear| {
            let state = [("head", "fixture:stone"), ("handle", wood)];
            let mut stack = ItemStack::one(pickaxe.state(&state).unwrap());
            stack.data.wear = wear;
            stack
        };
        let (oak, birch) = ("fixture:oak", "fixture:birch");
        let mut inventory = Inventory::new();
        inventory.add(content, of(oak, 0));
        inventory.add(content, of(birch, 9));
        let copy = inventory.entries()[1].data.copy.unwrap();
        let id = "fixture:repair_pickaxe[rock=fixture:stone]";

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .insert_resource(PickedRecipe {
                current: Some(id.into()),
                ..default()
            })
            .init_resource::<UiTheme>()
            .init_resource::<KnownByServer>()
            .init_resource::<LastWorn>()
            .add_systems(Update, show_details);
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let theme = UiTheme::default();
        let open = |app: &mut App| {
            let mut commands = app.world_mut().commands();
            let mut screen = commands.spawn(Node::default());
            screen.with_children(|panel| recipe_details(panel, &theme));
            screen.id()
        };
        let says = |app: &mut App, wood: &str, can: &str| {
            app.update();
            let world = app.world_mut();
            let mut texts = world.query::<&Text>();
            let said: Vec<&str> = texts.iter(world).map(|text| text.0.as_str()).collect();
            let mends = format!("Repairs Stone Pickaxe (Handle: {wood}) by 50%");
            for words in [mends.as_str(), can] {
                assert!(said.contains(&words), "{words}: {said:?}");
            }
        };
        let screen = open(&mut app);
        says(&mut app, "Birch", "can't make it yet");
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.copy_mut(copy).unwrap().data.wear = 0;
        let first = crafting::shown_item(content, &inventory, content.recipe(id).unwrap());
        assert_eq!(first, Some(of(oak, 0).item));
        says(&mut app, "Birch", "nothing left to mend");
        app.world_mut().despawn(screen);
        open(&mut app);
        says(&mut app, "Birch", "nothing left to mend");

        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        assert!(inventory.remove_copy(copy));
        says(&mut app, "Oak", "nothing left to mend");
        app.world_mut().run_system_cached(forget_pick).unwrap();
        assert!(app.world().resource::<LastWorn>().0.is_none());
    }

    /// A recipe that gives something else besides says what it all weighs,
    /// and any other what one of its item does.
    #[test]
    fn a_by_product_counts_in_the_weight() {
        let content = defaria_core::testing::test_content(&[
            (
                "recipes/both.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:moss" }],
                     outputs: [{ item: "fixture:glass" }, { item: "fixture:stone", count: [1, 2] }], time: 1 }"#,
            ),
            (
                "recipes/one.json5",
                r#"{ tags: "hand", inputs: [{ item: "fixture:moss" }],
                     outputs: [{ item: "fixture:stone", count: 2 }], time: 1 }"#,
            ),
        ]);
        let weight = |id: &str| {
            let item = content.default_item(id).unwrap();
            content.item_state(item).unwrap().weight
        };
        let shown = |id: &str| {
            let recipe = content.recipe(id).unwrap();
            let icon = recipe.item_outputs().next().map(|output| output.item);
            Details::of(&content, &Inventory::new(), recipe, icon, Known::All).weight
        };
        let (glass, stone) = (weight("fixture:glass"), weight("fixture:stone"));
        let all = format_weight(glass + 2.0 * stone);
        assert_eq!(shown("test:both"), Some(format!("weighs {all} in all")));
        let one = format_weight(stone);
        assert_eq!(shown("test:one"), Some(format!("weighs {one}")));
    }

    /// Three ways that share what they take in pairs are still told apart.
    #[test]
    fn three_ways_have_three_names() {
        let recipe = |a: &str, b: &str| {
            format!(
                r#"{{ tags: "hand", inputs: [{{ item: "fixture:{a}" }}, {{ item: "fixture:{b}" }}],
                      outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
            )
        };
        let (a, b, c) = (
            recipe("glass", "stone"),
            recipe("glass", "lamp"),
            recipe("stone", "lamp"),
        );
        let content = defaria_core::testing::test_content(&[
            ("recipes/a.json5", &a),
            ("recipes/b.json5", &b),
            ("recipes/c.json5", &c),
        ]);
        let ways = ["test:a", "test:b", "test:c"].map(|id| content.recipe(id).unwrap());
        let names = way_names(&content, &ways);
        assert_eq!(
            names,
            [
                "Glass and Stone or similar",
                "Glass and Lamp",
                "Stone or similar and Lamp"
            ]
        );
    }

    /// Ways that take the same are told apart by how many they give, or
    /// numbered.
    #[test]
    fn ways_that_take_the_same_are_still_told_apart() {
        let content = fixture();
        let recipe = |id| content.recipe(id).unwrap();
        let saw = recipe("fixture:planks[wood=fixture:oak]");
        let split = recipe("fixture:split_planks[wood=fixture:oak]");
        assert_eq!(
            way_names(content, &[saw, split]),
            ["4 at once", "6 at once"]
        );
        assert_eq!(way_names(content, &[saw, saw]), ["Way 1", "Way 2"]);
    }

    /// Two inputs of the same thing are one, so that having enough for
    /// either but not both doesn't look like enough.
    #[test]
    fn a_recipe_adds_up_what_it_takes_twice() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/twice.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:stone", count: 3 }, { item: "fixture:stone", count: 5 }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let mut inventory = Inventory::new();
        let stone = content.default_item("fixture:stone").unwrap();
        inventory.add(&content, ItemStack::new(stone, 6));
        let have = craftable_items(&inventory);
        let needs = needs(
            &content,
            &have,
            content.recipe("test:twice").unwrap(),
            false,
        );
        assert_eq!(needs.len(), 1);
        assert_eq!((needs[0].count, needs[0].held), (8, 6));
        assert_eq!(needs[0].icon, Some(stone));
        assert!(!needs[0].enough());
    }

    /// What a recipe needs but doesn't use up says so.
    #[test]
    fn a_recipe_says_what_it_keeps() {
        let content = defaria_core::testing::test_content(&[(
            "recipes/carve.json5",
            r#"{ tags: "hand",
                 inputs: [{ item: "fixture:knife", keep: true }],
                 outputs: [{ item: "fixture:glass" }], time: 1 }"#,
        )]);
        let carve = content.recipe("test:carve").unwrap();
        let needs = needs(&content, &Default::default(), carve, false);
        assert_eq!(needs[0].note(), "none, not used up");
    }

    /// The buttons are off when the player can't make that many, and the
    /// last makes a handful of an item that's each its own entry.
    #[test]
    fn the_buttons_make_one_five_or_all() {
        use MakeButton::*;
        let on = |most| [One, Few, All].map(|button| button.enabled(most));
        assert_eq!(on(0), [false, false, false]);
        assert_eq!(on(1), [true, false, false]);
        assert_eq!(on(2), [true, false, true]);
        assert_eq!(on(5), [true, true, true]);
        let few = pickaxe(&carrying(3, 7));
        let labels = |details: &Details| [One, Few, All].map(|button| button.label(details));
        assert_eq!(labels(&few), ["Make 1", "Make 5", "Make all"]);
        let many = pickaxe(&carrying(30, 90));
        assert_eq!(labels(&many), ["Make 1", "Make 5", "Make 10"]);
        assert_eq!(All.count(true), UNIQUE_BATCH);
        assert_eq!(All.count(false), MAX_REQUEST);
    }

    /// Picking a recipe fills the details and turns on the buttons that
    /// are any use; with nothing picked they're hidden.
    #[test]
    fn the_details_follow_the_pick() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .init_resource::<KnownByServer>()
            .init_resource::<LastWorn>()
            .init_resource::<PickedRecipe>()
            .add_systems(Update, show_details);
        app.world_mut().spawn((LocalPlayer, carrying(3, 7)));
        let theme = UiTheme::default();
        app.world_mut()
            .commands()
            .spawn(Node::default())
            .with_children(|panel| recipe_details(panel, &theme));
        app.update();
        let row = |app: &mut App| {
            let mut rows = app
                .world_mut()
                .query_filtered::<&Visibility, With<MakeRow>>();
            *rows.single(app.world()).unwrap()
        };
        assert_eq!(row(&mut app), Visibility::Hidden);

        app.world_mut().resource_mut::<PickedRecipe>().current = Some(PICKAXE.into());
        app.update();
        assert_eq!(row(&mut app), Visibility::Inherited);
        let world = app.world_mut();
        let mut buttons = world.query::<(&MakeButton, Has<InteractionDisabled>)>();
        for (button, disabled) in buttons.iter(world) {
            assert_eq!(disabled, *button == MakeButton::Few, "{button:?}");
        }
        let mut texts = world.query::<&Text>();
        let said: Vec<&str> = texts.iter(world).map(|text| text.0.as_str()).collect();
        for words in ["Stone Pickaxe (Handle: Oak)", "have 7", "made first"] {
            assert!(said.contains(&words), "{words}: {said:?}");
        }

        // Scrolling the button out from under the pointer can leave it
        // marked Pressed even after release. Clearing the pick must still
        // hide Make and reset the scroll for the next item.
        world.init_resource::<PointerState>();
        let mut variants = world.query_filtered::<Entity, With<VariantButton>>();
        let choice = variants.iter(world).next().unwrap();
        world.entity_mut(choice).insert(Pressed);
        let way = world.spawn((WayButton(PICKAXE.into()), Pressed)).id();
        let batch = world.spawn((MakeVariants(vec![]), Pressed)).id();
        let mut scroll = world.query_filtered::<&mut ScrollPosition, With<DetailsScroll>>();
        scroll.single_mut(world).unwrap().0.y = 32.0;
        world.resource_mut::<PickedRecipe>().current = None;
        app.update();
        assert_eq!(row(&mut app), Visibility::Hidden);
        assert_eq!(scroll.single(app.world()).unwrap().0.y, 0.0);
        assert!(app.world().get::<Pressed>(way).is_none());
        assert!(app.world().get::<Pressed>(batch).is_none());
    }

    /// The screen can close in the frame the pick or what's carried
    /// changes: the details aren't filled then.
    #[test]
    fn closing_as_the_pick_changes_is_fine() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .init_resource::<KnownByServer>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_plugins((ScreenPlugin, RecipeDetailsPlugin));
        app.world_mut().spawn((LocalPlayer, carrying(3, 7)));
        let theme = UiTheme::default();
        (app.world_mut()
            .commands()
            .spawn((UiScreen, Node::default())))
        .with_children(|panel| recipe_details(panel, &theme));
        app.update();
        let open = |app: &mut App| {
            let mut bodies = app.world_mut().query::<&DetailsBody>();
            bodies.iter(app.world()).count()
        };
        assert_eq!(open(&mut app), 1);

        app.world_mut().resource_mut::<PickedRecipe>().current = Some(PICKAXE.into());
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Escape);
        app.update();
        assert_eq!(open(&mut app), 0);
    }
}
