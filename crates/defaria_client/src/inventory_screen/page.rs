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
//! Each of those works out a [`PageView`](view::PageView), which is only data
//! (`view`), and `draw` draws it. What a click on a part of it does is an
//! [`Act`] on that part, made with the view, so it does just what the page
//! said.
//!
//! The page is drawn again when its view changes, though never while the
//! button under the pointer is held down, or it couldn't click.

use std::collections::BTreeSet;

use bevy::{picking::events::PointerState, prelude::*, ui::Pressed, ui_widgets::Activate};

use super::{
    attributes::numbers,
    carried::PickedItem,
    carrying::carried_page,
    catalog::{CatalogPicks, catalog_page},
    crafting::{CraftQueue, KnownByServer},
    list::ListSystems,
    lookup::{Lookup, made_by_hand},
    making::{MakeChoice, PickedRecipe, making_page},
    trash::ignore_second_click,
};
use crate::{
    machine_screen::shift,
    net::ToServer,
    recipe_book::book_known,
    session::GameState,
    ui::{ItemSlot, UiTheme, screen::CloseScreens},
};
use defaria_core::{
    content::{Content, ItemState},
    crafting::{MAX_JOBS, MAX_KEEP},
    game_mode::GameMode,
    inventory::{Inventory, ItemStack},
    net::{ClientMessage, Transfer},
    player::LocalPlayer,
    tool_heat::ToolHeats,
    tool_parts::PartsChange,
};

pub mod draw;
pub mod view;

use draw::{BIG_STEP, PageNodes, Shown, draw};
use view::{Act, PageView, has_line};

pub struct PagePlugin;

impl Plugin for PagePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Page>()
            .init_resource::<PickedRecipe>()
            .init_resource::<CatalogPicks>()
            .init_resource::<CraftQueue>()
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
    /// How many to make and what of, of something to make.
    pub make: MakeChoice,
    /// The change to the parts of something carried that the player's
    /// looking at, which isn't made yet.
    pub preview: Option<PartsChange>,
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
    make: MakeChoice,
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

    /// Goes on to another page, from which Back leads to `here`.
    fn go(&mut self, at: Looking, here: Place) {
        self.back.push(here);
        *self = Self {
            at,
            back: std::mem::take(&mut self.back),
            whole: std::mem::take(&mut self.whole),
            ..default()
        };
    }
}

/// The list, and the page that opens over it, of which one shows.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum Pane {
    List,
    Page,
}

/// Shows the list, or the page over it. The second click of a double click
/// on what opened a page does nothing to what the page has there.
fn show_pane(
    mut commands: Commands,
    page: Res<Page>,
    mut panes: Query<(Entity, Ref<Pane>, &mut Visibility)>,
    mut last: Local<(Looking, usize)>,
) {
    let now = (page.at, page.back.len());
    let opened = now.0 != Looking::Nothing && now != *last && now.1 >= last.1;
    *last = now;
    for (entity, pane, mut visibility) in &mut panes {
        if opened && *pane == Pane::Page {
            ignore_second_click(&mut commands, entity, true);
        }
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

/// What a new world has is its own.
fn forget(
    mut page: ResMut<Page>,
    mut recipe: ResMut<PickedRecipe>,
    mut catalog: ResMut<CatalogPicks>,
) {
    page.close();
    *recipe = default();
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
    catalog: Res<CatalogPicks>,
    queue: Res<CraftQueue>,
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
    mut had_room: Local<usize>,
) {
    let Some((inventory, heats, mode)) = player.map(|player| player.into_inner()) else {
        return;
    };
    let picks =
        page.is_changed() || item.is_changed() || recipe.is_changed() || catalog.is_changed();
    // The jobs in the queue get on all the time, but that's all that counts.
    let room = MAX_JOBS.saturating_sub(queue.0.len());
    let room_changed = std::mem::replace(&mut *had_room, room) != room;
    // A tool cools for a while, which only its own page shows.
    let cooling = heats.as_ref().is_some_and(|heats| heats.is_changed());
    let changed = picks
        || content.is_changed()
        || known.is_changed()
        || inventory.is_changed()
        || (page.at == Looking::Making && room_changed)
        || (page.at == Looking::Carried && cooling)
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
        // What these leave out of it is only what can't be any more.
        let open = page.bypass_change_detection();
        let view = match open.at {
            Looking::Carried => carried_page(&content, &inventory, heats, &item, &mut open.preview),
            Looking::Making if !creative => {
                let about = open.tab == Tab::About;
                let make = &mut open.make;
                making_page(&content, &inventory, knows, &recipe, make, room, about)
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
            if !view.tabs.iter().any(|(tab, _)| *tab == page.tab) {
                // Its recipes are gone, so the page is what it was without.
                page.tab = Tab::About;
                *pending = true;
                continue;
            }
            view.tab = page.tab;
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
        draw(&mut commands, &theme, entity, nodes, &view);
        shown.0 = Some(view);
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
        make: page.make.clone(),
    };
    match act {
        Act::Back => match page.back.pop() {
            Some(place) => {
                (page.at, page.tab, page.make) = (place.at, place.tab, place.make);
                page.preview = None;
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
            let at = if mode.is_some_and(|mode| mode.is_creative()) {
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
            page.go(at, here);
        }
        Act::SeeMaking(id) => {
            page.go(Looking::Making, here);
            recipe.pick(&content, id);
        }
        Act::Recipe(id) => recipe.pick(&content, id),
        Act::Catalog(item) => catalog.pick(&content, *item),
        Act::Keep(item) => {
            let keep = &mut page.make.keep;
            if !keep.remove(item) && keep.len() < MAX_KEEP {
                keep.insert(*item);
            }
        }
        Act::Amount(by) => {
            let big = keys.is_some_and(|keys| shift(&keys));
            let by = if big { by * BIG_STEP as i32 } else { *by };
            page.make.amount = page.make.amount.saturating_add_signed(by).max(1);
        }
        Act::AmountTo(amount) => page.make.amount = *amount,
        Act::Make(requests) => {
            to_server.write_batch(requests.iter().cloned().map(ToServer));
        }
        Act::Preview(change) => {
            let looked_at = page.preview.as_ref() == Some(change);
            page.preview = (!looked_at).then(|| change.clone());
        }
        Act::Change(change) => {
            to_server.write(ToServer(ClientMessage::ChangeParts(change.clone())));
            page.preview = None;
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
                    ignore_second_click(&mut commands, pane, false);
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

#[cfg(test)]
mod tests;
