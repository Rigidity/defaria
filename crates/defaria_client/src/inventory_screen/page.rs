//! The page that opens over the inventory screen's list (what there is to
//! make, or the creative catalog) once something's picked: all there is to
//! know and do about that one thing. **Back** goes to the list again, as it
//! was left.
//!
//! - Something carried (`carrying`): its parts and what fits in their place,
//!   and buttons to wear, drop and trash it.
//! - Something to make (`making`): what it uses and gives, and how many.
//! - Something from the creative catalog (`catalog`): buttons to take some.
//! - Anything else come to from a recipe: what it's like ([`item_page`]).
//!
//! Each has [`Tab`]s for the recipes that make it and those that take it
//! (`lookup`), where a click on anything opens that thing's page, and Back
//! comes back.
//!
//! Each of those works out a [`PageView`], which is only data, and this draws
//! it. What a click on a part of it does is an [`Act`] on that part, made
//! with the view, so it does just what the page said.
//!
//! The page is drawn again when its view changes, though never while the
//! button under the pointer is held down, or it couldn't click.

use std::collections::{BTreeMap, BTreeSet};

use bevy::{
    picking::events::PointerState,
    prelude::*,
    ui::{InteractionDisabled, Pressed},
    ui_widgets::Activate,
};

use super::{
    attributes::{Change, Numbers, numbers},
    carried::{ItemButton, ItemUse, PickedItem},
    carrying::{Preview, carried_page},
    catalog::{CatalogPicks, catalog_page},
    crafting::KnownByServer,
    list::{ListEntry, ListSource, ListSystems, Owner},
    lookup::{Lookup, made_by_hand},
    making::{MakeChoice, PickedRecipe, making_page},
    screen::rule,
    trash::{ask_to_trash, ignore_second_click, trash_button},
    worn::WearButton,
};
use crate::{
    machine_screen::shift,
    net::ToServer,
    recipe_book::book_known,
    session::GameState,
    ui::{
        Faded, ItemIcon, ItemSlot, PickRow, Prominent, Tooltip, UiButton, UiTheme, button,
        button_node, format::format_weight, item_slot, pick_row, screen::CloseScreens,
        scroll_panel,
    },
};
use defaria_core::{
    content::{Content, ItemState},
    crafting::MAX_KEEP,
    game_mode::GameMode,
    inventory::{Inventory, ItemStack},
    net::{ClientMessage, Transfer},
    player::LocalPlayer,
    tool_heat::ToolHeats,
    tool_parts::PartsChange,
};

pub struct PagePlugin;

impl Plugin for PagePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Page>()
            .init_resource::<PickedRecipe>()
            .init_resource::<MakeChoice>()
            .init_resource::<Preview>()
            .init_resource::<CatalogPicks>()
            .register_type::<PageNodes>()
            .register_type::<Pane>()
            .add_observer(act)
            .add_systems(OnEnter(GameState::Playing), forget)
            // After the screen spawns, so it opens showing the pick.
            .add_systems(
                Update,
                (show_page, show_pane)
                    .chain()
                    .in_set(PageSystems)
                    .after(ListSystems)
                    .after(CloseScreens),
            );
    }
}

/// Keeps the page in step with what's picked.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PageSystems;

/// The icon of something in one of its rows.
const ROW_ICON: f32 = 24.0;
/// How big a fluid's colour is, and a variant's icon.
const SWATCH: f32 = 14.0;
const CHOICE_ICON: f32 = 20.0;
/// Between the parts of the page, and between the rows of one.
const PART_GAP: f32 = 10.0;
const ROW_GAP: f32 = 2.0;
/// How many more or fewer a click with Shift makes.
const BIG_STEP: u32 = 10;

/// What the page is of: which list it was picked in, each of which remembers
/// its own pick ([`PickedItem`], [`PickedRecipe`], [`CatalogPicks`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Looking {
    /// Nothing: the list shows.
    #[default]
    Nothing,
    Carried,
    Making,
    Catalog,
    /// Something the player has none of and can't make by hand, come to from
    /// a recipe.
    Item(ItemState),
}

/// What the page says of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    /// What it's like, and what can be done with it.
    #[default]
    About,
    /// The recipes that make it.
    Made,
    /// Those that take it.
    Used,
    /// Those a machine it is makes.
    Runs,
}

/// The page that's open, if any is.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub at: Looking,
    pub tab: Tab,
    /// The recipe files every one of whose recipes shows, not just one.
    whole: BTreeSet<String>,
    /// Where Back goes, the last first.
    back: Vec<Place>,
}

/// A page that was open: what was picked then.
#[derive(Debug, Clone, PartialEq)]
struct Place {
    at: Looking,
    tab: Tab,
    item: PickedItem,
    recipe: Option<String>,
    catalog: Option<ItemState>,
}

impl Page {
    /// Opens the page of what was just picked in `at`'s list. Back goes to
    /// the list.
    pub fn open(&mut self, at: Looking) {
        *self = Self { at, ..default() };
    }

    /// Goes back to the list.
    pub fn close(&mut self) {
        *self = default();
    }
}

/// The list, and the page that opens over it, of which one shows.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum Pane {
    List,
    Page,
}

/// The nodes a page fills.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct PageNodes {
    head: Entity,
    foot: Entity,
}

/// What a page shows now: `None` before it's first drawn.
#[derive(Component, Debug, Clone, Default, PartialEq)]
struct Shown(Option<PageView>);

/// What a click on part of the page does.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(bevy::ui_widgets::Button)]
pub enum Act {
    /// Goes back to the page before, or the list.
    Back,
    Tab(Tab),
    /// Opens the page of something in a recipe.
    See(ItemState),
    /// Opens the page that makes something, by this hand recipe.
    SeeMaking(String),
    /// Shows every recipe of this file, or just one again.
    Whole(String),
    /// Goes to another variant of what's to be made, or another way to make
    /// it, by its recipe.
    Recipe(String),
    /// Goes to another variant of what's picked in the catalog.
    Catalog(ItemState),
    /// Leaves an ingredient alone, or uses it after all.
    Keep(ItemState),
    /// This many more to make, or fewer.
    Amount(i32),
    /// As many as can be made.
    AmountAll,
    /// Makes this many by each of these recipes, leaving what's in `keep`.
    Make {
        by: Vec<(String, u32)>,
        keep: Vec<ItemState>,
    },
    /// Shows what a change to a tool's parts would do, or stops.
    Preview(PartsChange),
    /// Makes it.
    Change(PartsChange),
    /// Takes this many from the catalog.
    Take(ItemStack),
}

/// How words are to be taken, which is their colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Dim,
    Good,
    Partly,
    Bad,
}

impl Tone {
    fn color(self, theme: &UiTheme) -> Color {
        match self {
            Self::Plain => theme.text,
            Self::Dim => theme.text_dim,
            Self::Good => theme.enough,
            Self::Partly => theme.made_first,
            Self::Bad => theme.missing,
        }
    }
}

/// All a page says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageView {
    /// The tabs there are, by what each says, and which is open.
    pub tabs: Vec<(Tab, String)>,
    pub tab: Tab,
    /// What it's of.
    pub slot: ItemSlot,
    /// In the catalog, the entry its slot is, to be taken and dragged.
    pub entry: Option<ListEntry>,
    pub name: String,
    pub line: String,
    pub about: Option<String>,
    pub choices: Vec<ChoiceRow>,
    pub numbers: Option<Numbers>,
    pub sections: Vec<Section>,
    /// The sections go side by side, not one under another.
    pub beside: bool,
    pub recipes: Vec<RecipeView>,
    pub foot: Foot,
}

/// One thing that varies, and what it can be.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceRow {
    pub label: String,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub act: Act,
    pub name: String,
    /// What it leads to.
    pub icon: Option<ItemState>,
    pub selected: bool,
    /// Whether it can be made now: it's faded otherwise.
    pub able: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Section {
    pub title: String,
    /// Beside the title, of which of its slots is picked.
    pub says: String,
    pub rows: Vec<Row>,
    /// Things to choose from, in a row.
    pub slots: Vec<SlotView>,
}

/// One of a [`Section`]'s slots, that can be clicked if it does something.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotView {
    pub slot: ItemSlot,
    pub act: Option<Act>,
    /// After it.
    pub says: String,
}

/// A line of a [`Section`], that can be clicked if it does something.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub icon: Option<ItemState>,
    /// How many, before its name.
    pub count: Option<String>,
    pub name: String,
    pub dim: bool,
    pub note: String,
    pub tone: Tone,
    pub act: Option<Act>,
    pub picked: bool,
    pub tooltip: Option<String>,
}

/// One way to make a recipe, in a tab.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecipeView {
    /// Who makes it: "By hand", or the machines' names.
    pub who: String,
    pub time: String,
    pub takes: Vec<Cell>,
    pub gives: Vec<Cell>,
    /// Opens the page that makes it, if it's made by hand.
    pub make: Option<Act>,
    /// How many more there are like it, and what shows them.
    pub more: Option<(String, Act)>,
}

/// Something a recipe takes or gives.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cell {
    /// An item, which a click opens the page of.
    pub slot: Option<(ItemSlot, Act)>,
    /// A fluid's colour.
    pub swatch: Option<Color>,
    /// What an icon and a whole number can't say.
    pub text: String,
}

/// What can be done with it, at the bottom of the page.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Foot {
    #[default]
    Nothing,
    Make {
        /// What the button says, such as "Make 4": how many it gives.
        label: String,
        /// How many times it's made.
        amount: u32,
        /// The most there can be, now.
        most: u32,
        /// `None` while it can't be made.
        make: Option<Act>,
        /// Why it can't, or how long it takes.
        says: String,
    },
    Carried {
        /// How many there are.
        count: u32,
        /// Takes it apart.
        apart: Option<Act>,
        /// Why its parts can't be changed.
        says: Option<String>,
    },
    /// For a change to a tool's parts that's only looked at: what its
    /// button says and does, and what else comes of it.
    Fit {
        label: String,
        act: Act,
        says: String,
    },
    /// From the catalog, each of these many.
    Take(Vec<ItemStack>),
}

/// The page, empty till it's filled, to fill a pane.
pub fn page(pane: &mut ChildSpawnerCommands, theme: &UiTheme) {
    let column = Node {
        flex_direction: FlexDirection::Column,
        ..default()
    };
    let head = Node {
        flex_shrink: 0.0,
        column_gap: px(6),
        align_items: AlignItems::Center,
        ..default()
    };
    let head = pane.spawn((Name::new("Page head"), head)).id();
    let list = Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        min_width: px(0),
        height: percent(100),
        row_gap: px(PART_GAP),
        ..column.clone()
    };
    let body = scroll_panel(pane, theme, list, ROW_ICON, Name::new("Page"), |_| {});
    let foot = Node {
        flex_shrink: 0.0,
        row_gap: px(8),
        ..column
    };
    let foot = pane.spawn((Name::new("Page foot"), foot)).id();
    pane.commands()
        .entity(body)
        .insert((PageNodes { head, foot }, Shown::default()));
}

/// Shows the list, or the page over it.
fn show_pane(page: Res<Page>, mut panes: Query<(Ref<Pane>, &mut Visibility)>) {
    for (pane, mut visibility) in &mut panes {
        if !(page.is_changed() || pane.is_added()) {
            continue;
        }
        let shown = (*pane == Pane::Page) == (page.at != Looking::Nothing);
        visibility.set_if_neq(match shown {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
    }
}

/// The page of something there's nothing to do with: what it's like.
fn item_page(content: &Content, inventory: &Inventory, item: ItemState) -> Option<PageView> {
    let info = content.item_state(item)?;
    Some(PageView {
        slot: ItemSlot::item(item),
        name: content.item_full_name(item).unwrap_or_default(),
        line: has_line(inventory, item, info.weight),
        about: content.item_about(item),
        numbers: numbers(content, inventory, &ItemStack::one(item)),
        ..default()
    })
}

/// How many the player has of something, and what one weighs.
pub fn has_line(inventory: &Inventory, item: ItemState, weight: f32) -> String {
    let (count, weight) = (inventory.count(item), format_weight(weight));
    format!("You have {count}, one weighs {weight}")
}

/// What a new world has is its own.
fn forget(
    mut page: ResMut<Page>,
    mut recipe: ResMut<PickedRecipe>,
    mut make: ResMut<MakeChoice>,
    mut preview: ResMut<Preview>,
    mut catalog: ResMut<CatalogPicks>,
) {
    page.close();
    *recipe = default();
    *make = default();
    *preview = default();
    *catalog = default();
}

/// Keeps the page in step with what's picked and what the player carries.
fn show_page(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    mut page: ResMut<Page>,
    item: Res<PickedItem>,
    recipe: Res<PickedRecipe>,
    mut make: ResMut<MakeChoice>,
    mut preview: ResMut<Preview>,
    catalog: Res<CatalogPicks>,
    player: Option<
        Single<
            (
                Ref<Inventory>,
                Option<Ref<ToolHeats>>,
                Option<Ref<GameMode>>,
            ),
            With<LocalPlayer>,
        >,
    >,
    mut pages: Query<(Entity, &PageNodes, &mut Shown, &mut ScrollPosition)>,
    pressed: Query<Entity, With<Pressed>>,
    pointers: Option<Res<PointerState>>,
    parents: Query<&ChildOf>,
    mut pending: Local<bool>,
) {
    let Some((inventory, heats, mode)) = player.map(|player| player.into_inner()) else {
        return;
    };
    let picks = page.is_changed()
        || item.is_changed()
        || recipe.is_changed()
        || make.is_changed()
        || preview.is_changed()
        || catalog.is_changed();
    let changed = picks
        || content.is_changed()
        || known.is_changed()
        || inventory.is_changed()
        || heats.as_ref().is_some_and(|heats| heats.is_changed())
        || mode.as_ref().is_some_and(|mode| mode.is_changed());
    for (entity, nodes, mut shown, mut scroll) in &mut pages {
        // A button held down stays to be let go of, unless what it's about
        // isn't what's picked any more.
        let mut held = false;
        for button in &pressed {
            let here = (parents.iter_ancestors(button))
                .any(|node| [entity, nodes.head, nodes.foot].contains(&node));
            let holding = (pointers.iter())
                .flat_map(|state| state.pointer_buttons.values())
                .any(|state| state.pressing.contains_key(&button));
            held |= here && holding;
            // Scrolled from under the pointer, it was never let go of.
            if here && !holding {
                commands.entity(button).remove::<Pressed>();
            }
        }
        if !(changed || *pending || shown.0.is_none()) {
            continue;
        }
        *pending = held && !picks;
        if *pending {
            continue;
        }
        let creative = mode.as_ref().is_some_and(|mode| mode.is_creative());
        let heats = heats.as_deref();
        let knows = book_known(&known, mode.as_deref());
        let view = match page.at {
            Looking::Carried => carried_page(&content, &inventory, heats, &item, &mut preview),
            Looking::Making if !creative => {
                making_page(&content, &inventory, knows, &recipe, &mut make)
            }
            Looking::Catalog if creative => catalog_page(&content, &inventory, &catalog),
            Looking::Item(item) => item_page(&content, &inventory, item),
            _ => None,
        };
        let Some(mut view) = view else {
            // What it was of is gone.
            if page.at != Looking::Nothing {
                page.close();
            }
            continue;
        };
        let of = view.slot.item;
        if let Some(item) = of {
            let lookup = Lookup::of(&content, knows, item);
            view.tabs = lookup.tabs(&content, page.at == Looking::Making);
            if view.tabs.iter().any(|(tab, _)| *tab == page.tab) {
                view.tab = page.tab;
            }
            if view.tab != Tab::About {
                let recipes = lookup.views(&content, &inventory, view.tab, &page.whole, creative);
                // What it's like is on the tab before.
                view = PageView {
                    tabs: view.tabs,
                    tab: view.tab,
                    slot: view.slot,
                    entry: view.entry,
                    name: view.name,
                    line: view.line,
                    recipes,
                    ..default()
                };
            }
        }
        if shown.0.as_ref() == Some(&view) {
            continue;
        }
        // Something else starts at its top. Another variant of the same
        // keeps what's under the pointer there.
        let kind = |view: &PageView| {
            let info = view.slot.item.and_then(|item| content.item_state(item));
            (info.map(|info| info.item), view.tab)
        };
        if shown.0.as_ref().map(kind) != Some(kind(&view)) {
            *scroll = default();
        }
        (commands.entity(nodes.head).despawn_related::<Children>())
            .with_children(|head| fill_head(head, &theme, &view));
        (commands.entity(entity).despawn_related::<Children>())
            .with_children(|body| fill_body(body, &theme, &view));
        (commands.entity(nodes.foot).despawn_related::<Children>())
            .with_children(|foot| fill_foot(foot, &theme, &view.foot));
        shown.0 = Some(view);
    }
}

/// The way back, and the tabs at the other end.
fn fill_head(head: &mut ChildSpawnerCommands, theme: &UiTheme, view: &PageView) {
    head.spawn((Act::Back, button(theme, "Back"))).insert(Node {
        margin: UiRect::right(auto()),
        ..button_node(theme)
    });
    // One by itself leads nowhere.
    if view.tabs.len() < 2 {
        return;
    }
    for (tab, name) in &view.tabs {
        let mut button = head.spawn((Act::Tab(*tab), button(theme, name.as_str())));
        if *tab == view.tab {
            button.insert(Prominent);
        }
    }
}

fn words(theme: &UiTheme, text: impl Into<String>, color: Color) -> impl Bundle {
    (
        Text::new(text),
        theme.text_font(),
        TextColor(color),
        Pickable::IGNORE,
    )
}

fn fill_body(body: &mut ChildSpawnerCommands, theme: &UiTheme, view: &PageView) {
    let column = |gap: f32| Node {
        flex_direction: FlexDirection::Column,
        flex_shrink: 0.0,
        row_gap: px(gap),
        ..default()
    };
    body.spawn(Node {
        column_gap: px(10),
        align_items: AlignItems::Center,
        flex_shrink: 0.0,
        ..default()
    })
    .with_children(|head| {
        let mut shown = head.spawn(item_slot(
            theme,
            ItemSlot {
                explained: true,
                ..view.slot.clone()
            },
        ));
        (shown.entry::<Node>()).and_modify(|mut node| node.flex_shrink = 0.0);
        if let Some(entry) = &view.entry {
            shown.insert(entry.clone());
        }
        let title = Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            min_width: px(0),
            ..column(2.0)
        };
        head.spawn(title).with_children(|title| {
            title.spawn((
                Text::new(&view.name),
                theme.title_font(),
                TextColor(theme.text),
            ));
            title.spawn(words(theme, &view.line, theme.text_dim));
        });
    });
    for row in &view.choices {
        choice_row(body, theme, row);
    }
    let section = |parent: &mut ChildSpawnerCommands, node: Node, section: &Section| {
        parent.spawn(node).with_children(|all| {
            section_title(all, theme, &section.title, &section.says);
            for row in &section.rows {
                section_row(all, theme, row);
            }
            if !section.slots.is_empty() {
                section_slots(all, theme, &section.slots);
            }
        });
    };
    if view.beside {
        let line = Node {
            column_gap: px(PART_GAP),
            flex_shrink: 0.0,
            ..default()
        };
        body.spawn(line).with_children(|line| {
            for shown in &view.sections {
                let half = Node {
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    min_width: px(0),
                    ..column(ROW_GAP)
                };
                section(line, half, shown);
            }
        });
    } else {
        for shown in &view.sections {
            section(body, column(ROW_GAP), shown);
        }
    }
    for (index, recipe) in view.recipes.iter().enumerate() {
        if index > 0 {
            body.spawn(rule(theme));
        }
        body.spawn(column(4.0))
            .with_children(|whole| recipe_view(whole, theme, recipe));
    }
    if let Some(numbers) = &view.numbers {
        body.spawn(column(1.0)).with_children(|all| {
            section_title(all, theme, &numbers.title, "");
            for row in &numbers.rows {
                number_row(all, theme, row);
            }
        });
    }
    if let Some(about) = &view.about {
        body.spawn((
            words(theme, about, theme.text_dim),
            Node {
                flex_shrink: 0.0,
                ..default()
            },
        ));
    }
}

fn section_title(parent: &mut ChildSpawnerCommands, theme: &UiTheme, title: &str, says: &str) {
    let line = Node {
        column_gap: px(8),
        margin: UiRect::bottom(px(2)),
        ..default()
    };
    parent.spawn(line).with_children(|line| {
        line.spawn((
            Text::new(title),
            theme.title_font(),
            TextColor(theme.text),
            TextLayout::no_wrap(),
        ));
        if !says.is_empty() {
            line.spawn((
                words(theme, says, theme.text_dim),
                Node {
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    ..default()
                },
            ));
        }
    });
}

fn section_slots(parent: &mut ChildSpawnerCommands, theme: &UiTheme, slots: &[SlotView]) {
    let line = Node {
        flex_wrap: FlexWrap::Wrap,
        align_items: AlignItems::Center,
        column_gap: px(theme.slot_gap),
        row_gap: px(theme.slot_gap),
        ..default()
    };
    parent.spawn(line).with_children(|line| {
        for view in slots {
            let mut shown = line.spawn(item_slot(theme, view.slot.clone()));
            if let Some(act) = &view.act {
                shown.insert(act.clone());
            }
            if !view.says.is_empty() {
                line.spawn((
                    words(theme, &view.says, theme.text_dim),
                    TextLayout::no_wrap(),
                    Node {
                        margin: UiRect::horizontal(px(8)),
                        ..default()
                    },
                ));
            }
        }
    });
}

/// A way to make something: who does it and how long it takes, over what
/// goes in and what comes of it.
fn recipe_view(whole: &mut ChildSpawnerCommands, theme: &UiTheme, recipe: &RecipeView) {
    let line = Node {
        column_gap: px(6),
        row_gap: px(4),
        align_items: AlignItems::Center,
        ..default()
    };
    whole.spawn(line.clone()).with_children(|line| {
        line.spawn((
            Text::new(&recipe.who),
            theme.title_font(),
            TextColor(theme.text),
            Node {
                flex_shrink: 1.0,
                ..default()
            },
        ));
        line.spawn((
            words(theme, &recipe.time, theme.text_dim),
            TextLayout::no_wrap(),
            Node {
                margin: UiRect::right(auto()),
                ..default()
            },
        ));
        if let Some(make) = &recipe.make {
            line.spawn((make.clone(), button(theme, "Make")));
        }
    });
    let wrapped = Node {
        flex_wrap: FlexWrap::Wrap,
        ..line.clone()
    };
    whole.spawn(wrapped).with_children(|line| {
        for taken in &recipe.takes {
            cell(line, theme, taken);
        }
        line.spawn((
            words(theme, "makes", theme.text_dim),
            Node {
                margin: UiRect::horizontal(px(4)),
                ..default()
            },
        ));
        for given in &recipe.gives {
            cell(line, theme, given);
        }
    });
    if let Some((more, act)) = &recipe.more {
        whole
            .spawn(line)
            .with_child((act.clone(), button(theme, more.as_str())));
    }
}

fn cell(line: &mut ChildSpawnerCommands, theme: &UiTheme, cell: &Cell) {
    if let Some((slot, act)) = &cell.slot {
        let mut shown = line.spawn((act.clone(), item_slot(theme, slot.clone())));
        (shown.entry::<Node>()).and_modify(|mut node| node.flex_shrink = 0.0);
    }
    if let Some(color) = cell.swatch {
        line.spawn((
            Node {
                width: px(SWATCH),
                height: px(SWATCH),
                border_radius: BorderRadius::MAX,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(color),
            Pickable::IGNORE,
        ));
    }
    if !cell.text.is_empty() {
        line.spawn(words(theme, &cell.text, theme.text));
    }
}

fn icon(item: Option<ItemState>, size: f32) -> impl Bundle {
    (
        ItemIcon(item),
        Node {
            width: px(size),
            height: px(size),
            flex_shrink: 0.0,
            ..default()
        },
        Pickable::IGNORE,
    )
}

/// What varies, with every value it can have by its name, and what it is
/// then.
fn choice_row(body: &mut ChildSpawnerCommands, theme: &UiTheme, row: &ChoiceRow) {
    body.spawn(Node {
        column_gap: px(4),
        row_gap: px(4),
        flex_shrink: 0.0,
        flex_wrap: FlexWrap::Wrap,
        align_items: AlignItems::Center,
        ..default()
    })
    .with_children(|line| {
        line.spawn((
            words(theme, &row.label, theme.text),
            Node {
                width: percent(100),
                ..default()
            },
        ));
        for choice in &row.choices {
            let mut option = line.spawn((
                choice.act.clone(),
                UiButton,
                BackgroundColor(theme.button),
                BorderColor::all(theme.button_edge),
                Node {
                    column_gap: px(5),
                    padding: UiRect::axes(px(8), px(2)),
                    ..button_node(theme)
                },
            ));
            if choice.selected {
                option.insert(Prominent);
            }
            if !choice.able {
                option.insert(Faded);
            }
            option.with_children(|option| {
                if choice.icon.is_some() {
                    option.spawn(icon(choice.icon, CHOICE_ICON));
                }
                option.spawn((
                    words(theme, &choice.name, theme.text),
                    TextLayout::no_wrap(),
                ));
            });
        }
    });
}

/// An attribute, what it was if it changes, and what it is, in the colour of
/// how that's for the player. The words say it too, not the colour alone.
fn number_row(
    parent: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    row: &super::attributes::Compared,
) {
    let color = match row.change {
        Change::Better => theme.enough,
        Change::Worse => theme.missing,
        Change::Same => theme.text,
    };
    parent
        .spawn(Node {
            column_gap: px(6),
            justify_content: JustifyContent::FlexEnd,
            ..default()
        })
        .with_children(|line| {
            line.spawn((
                words(theme, &row.now.name, theme.text_dim),
                TextLayout::no_wrap(),
                Node {
                    margin: UiRect::right(auto()),
                    ..default()
                },
            ));
            if let Some(was) = &row.was {
                let was = format!("{was} to");
                line.spawn((words(theme, was, theme.text_dim), TextLayout::no_wrap()));
            }
            line.spawn((words(theme, &row.now.text, color), TextLayout::no_wrap()));
        });
}

fn section_row(parent: &mut ChildSpawnerCommands, theme: &UiTheme, row: &Row) {
    let mut line = parent.spawn(pick_row(theme));
    match &row.act {
        Some(act) => {
            line.insert((act.clone(), PickRow { picked: row.picked }));
        }
        // Nothing happens on a click, so it doesn't light up.
        None => {
            line.remove::<PickRow>();
        }
    }
    if let Some(tooltip) = &row.tooltip {
        line.insert(Tooltip(tooltip.clone()));
    }
    line.entry::<Node>().and_modify(|mut node| {
        node.padding = UiRect::axes(px(6), px(2));
        node.column_gap = px(8);
    });
    line.with_children(|line| {
        if row.icon.is_some() {
            line.spawn(icon(row.icon, ROW_ICON));
        }
        // The note goes under the name where there's no room beside it.
        let about = Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            min_width: px(0),
            flex_wrap: FlexWrap::Wrap,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: px(8),
            ..default()
        };
        line.spawn((about, Pickable::IGNORE)).with_children(|line| {
            let name = match &row.count {
                Some(count) => format!("{count} {}", row.name),
                None => row.name.clone(),
            };
            let color = if row.dim { theme.text_dim } else { theme.text };
            line.spawn(words(theme, name, color));
            if !row.note.is_empty() {
                line.spawn(words(theme, &row.note, row.tone.color(theme)));
            }
        });
    });
}

fn fill_foot(foot: &mut ChildSpawnerCommands, theme: &UiTheme, shows: &Foot) {
    let line = || Node {
        column_gap: px(6),
        align_items: AlignItems::Center,
        ..default()
    };
    let end = || Node {
        margin: UiRect::left(auto()),
        ..button_node(theme)
    };
    if *shows != Foot::Nothing {
        foot.spawn(rule(theme));
    }
    match shows {
        Foot::Nothing => {}
        Foot::Make {
            label,
            amount,
            most,
            make,
            says,
        } => {
            foot.spawn(words(theme, says, theme.text_dim));
            foot.spawn(line()).with_children(|line| {
                let mut step = |act: Act, label: &str, on: bool| {
                    let mut step = line.spawn((act, button(theme, label)));
                    step.insert(Tooltip(match label {
                        "All" => "As many as you can".to_owned(),
                        _ => format!("Shift: {BIG_STEP}"),
                    }));
                    if !on {
                        step.insert(InteractionDisabled);
                    }
                };
                step(Act::Amount(-1), "-", *amount > 1);
                step(Act::Amount(1), "+", amount < most);
                step(Act::AmountAll, "All", amount < most);
                let mut go = line.spawn((Prominent, button(theme, label.as_str())));
                go.insert(end());
                match make {
                    Some(make) => go.insert(make.clone()),
                    None => go.remove::<Prominent>().insert(InteractionDisabled),
                };
            });
        }
        Foot::Fit { label, act, says } => {
            foot.spawn(line()).with_children(|line| {
                line.spawn((
                    words(theme, says, theme.text_dim),
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0),
                        ..default()
                    },
                ));
                line.spawn((act.clone(), Prominent, button(theme, label.as_str())));
            });
        }
        Foot::Carried { count, apart, says } => {
            if let Some(says) = says {
                foot.spawn(words(theme, says, theme.text_dim));
            }
            foot.spawn(line()).with_children(|line| {
                // First, where the way to use it is looked for.
                line.spawn((WearButton, button(theme, "Wear")))
                    .insert(Node {
                        display: Display::None,
                        ..button_node(theme)
                    });
                let does = ItemUse::Drop;
                let drops: &[(bool, &str)] = match count {
                    1 => &[(false, "Drop")],
                    _ => &[(false, "Drop 1"), (true, "Drop all")],
                };
                for &(all, label) in drops {
                    line.spawn((ItemButton { does, all }, button(theme, label)));
                }
                if let Some(apart) = apart {
                    line.spawn((apart.clone(), button(theme, "Take apart")));
                }
                // At the other end, so it isn't clicked by mistake for these.
                line.spawn(trash_button(theme))
                    .insert(end())
                    .observe(ask_to_trash);
            });
        }
        Foot::Take(stacks) => {
            foot.spawn(line()).with_children(|line| {
                for (index, stack) in stacks.iter().enumerate() {
                    let label = format!("Take {}", stack.count);
                    let mut take = line.spawn((Act::Take(stack.clone()), button(theme, label)));
                    if index == 0 {
                        take.insert(Prominent);
                    }
                }
            });
        }
    }
}

/// Does what was clicked.
fn act(
    pressed: On<Activate>,
    mut commands: Commands,
    acts: Query<&Act>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    player: Option<Single<(&Inventory, Option<&GameMode>), With<LocalPlayer>>>,
    panes: Query<(Entity, &Pane)>,
    mut page: ResMut<Page>,
    mut item: ResMut<PickedItem>,
    mut recipe: ResMut<PickedRecipe>,
    mut make: ResMut<MakeChoice>,
    mut preview: ResMut<Preview>,
    mut catalog: ResMut<CatalogPicks>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(act) = acts.get(pressed.entity) else {
        return;
    };
    let here = Place {
        at: page.at,
        tab: page.tab,
        item: item.clone(),
        recipe: recipe.current.clone(),
        catalog: catalog.current,
    };
    match act {
        Act::Back => match page.back.pop() {
            Some(place) => {
                (page.at, page.tab) = (place.at, place.tab);
                item.set_if_neq(place.item);
                recipe.current = place.recipe;
                catalog.current = place.catalog;
            }
            None => page.close(),
        },
        Act::Tab(tab) => page.tab = *tab,
        Act::Whole(file) => {
            if !page.whole.remove(file) {
                page.whole.insert(file.clone());
            }
        }
        Act::See(seen) => {
            let Some((inventory, mode)) = player.map(|player| player.into_inner()) else {
                return;
            };
            let knows = book_known(&known, mode);
            page.back.push(here);
            page.tab = Tab::About;
            page.at = if mode.is_some_and(|mode| mode.is_creative()) {
                catalog.pick(&content, *seen);
                Looking::Catalog
            } else if let Some(way) = made_by_hand(&content, knows, *seen) {
                recipe.pick(&content, &way.id);
                Looking::Making
            } else if let Some(stack) = inventory.entries().iter().find(|s| s.item == *seen) {
                item.0 = Some(stack.clone());
                Looking::Carried
            } else {
                Looking::Item(*seen)
            };
        }
        Act::SeeMaking(id) => {
            page.back.push(here);
            (page.at, page.tab) = (Looking::Making, Tab::About);
            recipe.pick(&content, id);
        }
        Act::Recipe(id) => recipe.pick(&content, id),
        Act::Catalog(item) => catalog.pick(&content, *item),
        Act::Keep(item) => {
            if !make.keep.remove(item) && make.keep.len() < MAX_KEEP {
                make.keep.insert(*item);
            }
        }
        Act::Amount(by) => {
            let big = keys.is_some_and(|keys| shift(&keys));
            let by = if big { by * BIG_STEP as i32 } else { *by };
            make.amount = make.amount.saturating_add_signed(by).max(1);
        }
        Act::AmountAll => make.amount = u32::MAX,
        Act::Make { by, keep } => {
            for (recipe, count) in by {
                to_server.write(ToServer(ClientMessage::Craft {
                    recipe: recipe.clone(),
                    count: *count,
                    keep: keep.clone(),
                }));
            }
        }
        Act::Preview(change) => {
            let looked_at = preview.0.as_ref() == Some(change);
            preview.0 = (!looked_at).then(|| change.clone());
        }
        Act::Change(change) => {
            to_server.write(ToServer(ClientMessage::ChangeParts(change.clone())));
            preview.0 = None;
            // A loose part is on the tool now, so that's what to look at.
            if let PartsChange::Swap { tool, .. } = change
                && let Some(player) = &player
                && let Some(tool) = player.0.copy(*tool)
                && !item.is(tool)
            {
                item.0 = Some(tool.clone());
            }
            // What came off is offered where what was clicked was.
            for (pane, which) in &panes {
                if *which == Pane::Page {
                    ignore_second_click(&mut commands, pane);
                }
            }
        }
        Act::Take(stack) => {
            to_server.write(ToServer(ClientMessage::Transfer(Transfer::Catalog {
                kind: ItemStack {
                    count: 1,
                    ..stack.clone()
                },
                count: stack.count,
                to_player: true,
            })));
        }
    }
}

/// A variant of an item that there's a way to get to.
pub struct Variant<'a> {
    pub act: Act,
    pub item: ItemState,
    /// The values of the item's properties, in their order.
    pub values: &'a [(String, String)],
    pub able: bool,
}

/// What varies among `variants` of the item whose state `of` is, each with
/// the values that lead to one of them, from the one `of` is.
///
/// A value leads to the variant with it that's most like `of`. Where they
/// don't make a full grid, what's kept is the earlier properties' values, so
/// all can be got to by choosing from the top down; then one that's `able`.
pub fn choice_rows(content: &Content, of: ItemState, variants: &[Variant]) -> Vec<ChoiceRow> {
    let Some(current) = content.item_state(of) else {
        return Vec::new();
    };
    let item = &content.items[current.item];
    let mut rows = Vec::new();
    for (i, property) in item.properties.iter().enumerate() {
        let mut choices = Vec::new();
        for value in &property.values {
            let target = (variants.iter())
                .filter(|variant| variant.values[i].1 == *value)
                .min_by_key(|variant| {
                    let same = variant.values.iter().zip(&current.values);
                    let prefix = same.clone().take_while(|(a, b)| a == b).count();
                    let changes = same.filter(|(a, b)| a != b).count();
                    (std::cmp::Reverse(prefix), changes, !variant.able)
                });
            let Some(target) = target else {
                continue;
            };
            choices.push(Choice {
                act: target.act.clone(),
                name: (property.display_value(value, content)).unwrap_or_else(|| "None".to_owned()),
                icon: Some(target.item),
                selected: current.values[i].1 == *value,
                able: target.able,
            });
        }
        if choices.len() > 1 {
            rows.push(ChoiceRow {
                label: property.display_name(),
                choices,
            });
        }
    }
    rows
}

/// The player's own list, whose entries a carried page's slot is like.
pub const OWN: ListSource = ListSource::Inventory(Owner::LocalPlayer);

/// What's remembered of a kind of item, by its first state.
pub type ByKind<T> = BTreeMap<u32, T>;

/// Ingredients to leave alone.
pub type Kept = BTreeSet<ItemState>;

#[cfg(test)]
mod tests;
