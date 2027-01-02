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
//! said. Only **Trash** is a button of its own, which asks first (`trash`).
//!
//! The page is drawn again when its view changes, though never while the
//! button under the pointer is held down, or it couldn't click.

use std::{collections::BTreeSet, time::Duration};

use bevy::{
    ecs::system::SystemParam, picking::events::PointerState, prelude::*, ui::Pressed,
    ui_widgets::Activate,
};

use super::{
    attributes::numbers,
    carried::PickedItem,
    carrying::carried_page,
    catalog::{CatalogPicks, catalog_page},
    crafting::{CraftQueue, KnownByServer},
    list::ListSystems,
    lookup::{Lookup, made_by_hand},
    making::{MakeChoice, RecipePicks, making_page, queued_repairs},
    second_click::{DOUBLE_CLICK, ignore_second_click},
    worn::put_on,
};
use crate::{
    machine_screen::shift,
    net::ToServer,
    recipe_book::book_known,
    session::GameState,
    ui::{ItemSlot, UiTheme, screen::CloseScreens, scroll::Scrollable},
};
use defaria_core::{
    content::{Content, ItemState},
    crafting::{CraftView, MAX_KEEP},
    game_mode::GameMode,
    inventory::{Inventory, ItemStack},
    net::{ClientMessage, Transfer},
    player::LocalPlayer,
    recipe_knowledge::Known,
    tool_heat::ToolHeats,
    tool_parts::PartsChange,
    worn::Worn,
};

pub mod draw;
pub mod view;

use draw::{BIG_STEP, PageNodes, Shown, draw};
use view::{Act, Foot, PageView, has_line};

pub struct PagePlugin;

impl Plugin for PagePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Page>()
            .init_resource::<RecipePicks>()
            .init_resource::<CatalogPicks>()
            .init_resource::<CraftQueue>()
            .register_type::<PageNodes>()
            .register_type::<Pane>()
            .add_observer(act)
            .add_systems(OnEnter(GameState::Playing), forget)
            // After the screen spawns, so it opens showing the pick.
            .add_systems(
                Update,
                (let_go, look_at_what_came, show_page, show_pane)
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

/// What the page is of, by the list it was picked in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Looking {
    /// Nothing: the list shows.
    #[default]
    Nothing,
    /// The [`PickedItem`], which the machines' menus go by too.
    Carried,
    /// What this hand recipe makes.
    Making(String),
    Catalog(ItemState),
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
    /// How far it's to be scrolled once it's drawn: as it was before, or to
    /// its top.
    scroll: Option<Vec2>,
    /// What **Make** last said it would use, and when it was clicked.
    made: Option<(Uses, Duration)>,
    /// What to look at once the server has changed a tool's parts.
    awaits: Option<Awaited>,
    /// Whether **Back** was clicked to get there, this frame.
    went_back: bool,
}

/// What comes of putting a tool together, or taking one apart.
#[derive(Debug, Clone, PartialEq)]
struct Awaited {
    item: ItemState,
    /// The tool that goes, if one does.
    gone: Option<u64>,
    /// The copies there were already.
    before: BTreeSet<u64>,
}

impl Awaited {
    /// What there is to look at, if it's there.
    fn there<'a>(&self, inventory: &'a Inventory) -> Option<&'a ItemStack> {
        if (self.gone).is_some_and(|gone| inventory.copy(gone).is_some()) {
            return None;
        }
        let new = |stack: &&ItemStack| {
            stack.item == self.item && (stack.data.copy).is_none_or(|c| !self.before.contains(&c))
        };
        inventory.entries().iter().find(new)
    }
}

/// What a page says is made or mended, and how many of each are used up.
type Uses = (Option<ItemState>, Vec<(Option<ItemState>, Option<String>)>);

fn uses(view: &PageView) -> Uses {
    let rows = view.sections.first().map_or(&[][..], |first| &first.rows);
    let rows = rows.iter().map(|row| (row.icon, row.count.clone()));
    (view.slot.item, rows.collect())
}

/// A page that was open: what was picked then.
#[derive(Debug, Clone, PartialEq)]
struct Place {
    at: Looking,
    tab: Tab,
    item: PickedItem,
    make: MakeChoice,
    scroll: Vec2,
}

impl Page {
    /// Opens the page of what was just picked in `at`'s list. Back goes to
    /// the list.
    pub fn open(&mut self, at: Looking) {
        *self = Self {
            at,
            scroll: Some(Vec2::ZERO),
            ..default()
        };
    }

    /// Opens the page of something carried that was just picked. Back goes to
    /// what was open, or if that was carried too, which it takes the place
    /// of, to what was before. `was` is the pick until now, and the page is
    /// `scrolled` so far.
    pub fn open_carried(&mut self, was: &PickedItem, scrolled: Vec2) {
        if matches!(self.at, Looking::Nothing | Looking::Carried) {
            let back = std::mem::take(&mut self.back);
            self.open(Looking::Carried);
            self.back = back;
        } else {
            let here = self.place(was, scrolled);
            self.go(Looking::Carried, here);
        }
    }

    /// What Back comes back to from anywhere else.
    fn place(&self, item: &PickedItem, scroll: Vec2) -> Place {
        Place {
            at: self.at.clone(),
            tab: self.tab,
            item: item.clone(),
            make: self.make.clone(),
            scroll,
        }
    }

    /// Goes back to the list.
    pub fn close(&mut self) {
        *self = default();
    }

    /// Goes back to the page before, as it was, or the list.
    fn go_back(&mut self, item: &mut ResMut<PickedItem>) {
        let Some(place) = self.back.pop() else {
            return self.close();
        };
        *self = Self {
            at: place.at,
            tab: place.tab,
            make: place.make,
            scroll: Some(place.scroll),
            back: std::mem::take(&mut self.back),
            whole: std::mem::take(&mut self.whole),
            ..default()
        };
        item.set_if_neq(place.item);
    }

    /// Goes on to another page, from which Back leads to `here`.
    fn go(&mut self, at: Looking, here: Place) {
        self.back.push(here);
        *self = Self {
            at,
            scroll: Some(Vec2::ZERO),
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
    /// The page's buttons, which aren't in the same place.
    Foot,
}

/// The panes, to have a double click do no more than its first click.
#[derive(SystemParam)]
struct Guard<'w, 's> {
    commands: Commands<'w, 's>,
    panes: Query<'w, 's, (Entity, &'static Pane)>,
    scrolling: Query<'w, 's, Entity, With<Scrollable>>,
    parents: Query<'w, 's, &'static ChildOf>,
}

impl Guard<'_, '_> {
    /// Ignores a second click on them all, and the queue among them, which
    /// what `shows` scrolls under ([`ignore_second_click`]).
    fn ignore_second_click(&mut self, shows: Pane, still: bool) {
        let pane = |which: Pane| {
            let mut panes = self.panes.iter();
            panes.find(|(_, pane)| **pane == which).map(|(at, _)| at)
        };
        let half = pane(Pane::Foot).and_then(|foot| self.parents.get(foot).ok());
        let (Some(half), Some(shown)) = (half, pane(shows)) else {
            return;
        };
        let mut scrolling = self.scrolling.iter();
        let scrolls =
            scrolling.find(|&list| (self.parents.iter_ancestors(list)).any(|up| up == shown));
        ignore_second_click(&mut self.commands, half.parent(), still, scrolls);
    }
}

/// Shows the list, or the page over it. The second click of a double click
/// on what led to either does nothing to what's there now, unless it's on
/// **Back** and there's another page to go back from.
fn show_pane(
    mut page: ResMut<Page>,
    mut guard: Guard,
    mut panes: Query<(Ref<Pane>, &mut Visibility, &mut Node)>,
    mut last: Local<(Looking, usize)>,
) {
    let now = (page.at.clone(), page.back.len());
    let open = now.0 != Looking::Nothing;
    let back = std::mem::take(&mut page.bypass_change_detection().went_back);
    if now != *last && !(back && open) {
        guard.ignore_second_click(if open { Pane::Page } else { Pane::List }, true);
    }
    *last = now;
    for (pane, mut visibility, mut node) in &mut panes {
        if !(page.is_changed() || pane.is_added()) {
            continue;
        }
        let shown = (*pane != Pane::List) == open;
        if *pane == Pane::Foot {
            node.display = match shown {
                true => Display::Flex,
                false => Display::None,
            };
            continue;
        }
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
    mut recipe: ResMut<RecipePicks>,
    mut catalog: ResMut<CatalogPicks>,
) {
    page.close();
    *recipe = default();
    *catalog = default();
}

/// A button that was scrolled from under the pointer while it was pressed was
/// never let go of: it isn't pressed any more.
fn let_go(
    mut commands: Commands,
    pressed: Query<Entity, (With<Pressed>, With<Act>)>,
    pointers: Option<Res<PointerState>>,
) {
    for button in &pressed {
        let holding = (pointers.iter())
            .flat_map(|state| state.pointer_buttons.values())
            .any(|state| state.pressing.contains_key(&button));
        if !holding {
            commands.entity(button).remove::<Pressed>();
        }
    }
}

/// What a page goes by, of the player's.
struct Has<'a> {
    inventory: &'a Inventory,
    worn: Option<&'a Worn>,
    heats: Option<&'a ToolHeats>,
    /// What's picked of what they carry.
    item: &'a PickedItem,
    queue: &'a [CraftView],
    knows: Known<'a>,
    creative: bool,
}

/// What the page that's `open` says, or none if what it's of is gone. What of
/// it can't be any more (a part to look at, a tab with nothing in it now) is
/// taken out of `open`.
fn page_view(content: &Content, has: &Has, open: &mut Page) -> Option<PageView> {
    let &Has {
        inventory,
        knows,
        creative,
        ..
    } = has;
    let about = open.tab == Tab::About;
    let mut view = match &open.at {
        Looking::Carried => {
            let preview = &mut open.preview;
            carried_page(content, inventory, has.worn, has.heats, has.item, preview)
        }
        Looking::Making(id) if !creative => {
            let make = &mut open.make;
            making_page(content, inventory, knows, id, make, has.queue, about)
        }
        Looking::Catalog(item) if creative => catalog_page(content, inventory, *item),
        Looking::Item(item) => item_page(content, inventory, *item),
        Looking::Nothing | Looking::Making(_) | Looking::Catalog(_) => None,
    }?;
    let Some(item) = view.slot.item else {
        return Some(view);
    };
    let lookup = Lookup::of(content, knows, item);
    view.tabs = lookup.tabs(content, matches!(open.at, Looking::Making(_)));
    if about {
        return Some(view);
    }
    if !view.tabs.iter().any(|(tab, _)| *tab == open.tab) {
        // Its recipes are gone, so the page is what it was without.
        open.tab = Tab::About;
        return page_view(content, has, open);
    }
    // What it's like is on the tab before.
    Some(PageView {
        tabs: view.tabs,
        tab: open.tab,
        slot: view.slot,
        entry: view.entry,
        name: view.name,
        line: view.line,
        recipes: lookup.views(content, inventory, open.tab, &open.whole, creative),
        ..default()
    })
}

/// What to look at once `change` is made, if that's something else: the tool
/// that was put together, or the part that wears of one that was taken apart.
fn awaited(content: &Content, inventory: &Inventory, change: &PartsChange) -> Option<Awaited> {
    let (item, gone) = match change {
        PartsChange::Swap { .. } => return None,
        PartsChange::Assemble { item, parts } => {
            let items: Vec<ItemState> = parts.iter().map(|part| part.item).collect();
            (content.assembled(*item, &items)?, None)
        }
        PartsChange::TakeApart { tool } => {
            let item = inventory.copy(*tool)?.item;
            let part = content.wearing_part(item).unwrap_or(0);
            (content.part(item, part)?, Some(*tool))
        }
    };
    let copies = inventory.entries().iter().filter_map(|s| s.data.copy);
    Some(Awaited {
        item,
        gone,
        before: copies.collect(),
    })
}

/// Picks what came of putting a tool together or taking it apart.
fn look_at_what_came(
    mut page: ResMut<Page>,
    mut item: ResMut<PickedItem>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
) {
    let (Some(awaited), Some(inventory)) = (&page.awaits, player) else {
        return;
    };
    if let Some(stack) = awaited.there(&inventory) {
        item.0 = Some(stack.clone());
        page.awaits = None;
    }
}

/// Keeps the page in step with what's picked and what the player carries.
fn show_page(
    mut guard: Guard,
    time: Res<Time>,
    theme: Res<UiTheme>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    mut page: ResMut<Page>,
    mut item: ResMut<PickedItem>,
    queue: Res<CraftQueue>,
    player: Option<
        Single<
            (
                Ref<Inventory>,
                Option<Ref<ToolHeats>>,
                Option<Ref<Worn>>,
                Option<Ref<GameMode>>,
            ),
            With<LocalPlayer>,
        >,
    >,
    mut pages: Query<(Entity, &PageNodes, &mut Shown, &mut ScrollPosition)>,
    pressed: Query<Entity, With<Pressed>>,
    pointers: Option<Res<PointerState>>,
    mut pending: Local<bool>,
    mut queued: Local<(usize, u64)>,
    mut hot: Local<Vec<ItemState>>,
) {
    let Some((inventory, heats, worn, mode)) = player.map(|player| player.into_inner()) else {
        return;
    };
    let picks = page.is_changed() || item.is_changed();
    // The jobs in the queue get on all the time, but that's all that counts.
    let repairs = queued_repairs(&queue.0).map(|(_, count)| u64::from(count));
    let now_queued = (queue.0.len(), repairs.sum());
    let queue_changed = std::mem::replace(&mut *queued, now_queued) != now_queued;
    // Nor does how hot a tool is, only that its parts can't be changed.
    let now_hot: Vec<ItemState> = (heats.iter())
        .flat_map(|heats| heats.0.iter())
        .filter_map(|heat| (!heat.is_cold()).then_some(heat.item))
        .collect();
    let cooled = now_hot != *hot;
    *hot = now_hot;
    let changed = picks
        || content.is_changed()
        || known.is_changed()
        || inventory.is_changed()
        || worn.as_ref().is_some_and(|worn| worn.is_changed())
        || (matches!(page.at, Looking::Making(_)) && queue_changed)
        || (page.at == Looking::Carried && cooled)
        || mode.as_ref().is_some_and(|mode| mode.is_changed());
    for (entity, nodes, mut shown, mut scroll) in &mut pages {
        // A button held down stays to be let go of, as does a slot, which isn't
        // one, unless what it's about isn't what's picked any more.
        let pointed_at = (pointers.iter())
            .flat_map(|state| state.pointer_buttons.values())
            .flat_map(|state| state.pressing.keys().copied());
        let held = (pressed.iter().chain(pointed_at)).any(|pressed| {
            (guard.parents.iter_ancestors(pressed))
                .any(|node| [entity, nodes.head, nodes.foot].contains(&node))
        });
        if !(changed || *pending || shown.0.is_none()) {
            continue;
        }
        *pending = held && !picks;
        if *pending {
            continue;
        }
        // What this leaves out of it is only what can't be any more.
        let open = page.bypass_change_detection();
        let has = Has {
            inventory: &inventory,
            worn: worn.as_deref(),
            heats: heats.as_deref(),
            item: &item,
            queue: &queue.0,
            knows: book_known(&known, mode.as_deref()),
            creative: mode.as_ref().is_some_and(|mode| mode.is_creative()),
        };
        let Some(view) = page_view(&content, &has, open) else {
            // What it was of is gone.
            if page.at != Looking::Nothing {
                page.go_back(&mut item);
                *pending = true;
            }
            continue;
        };
        let was = page.bypass_change_detection().scroll.take();
        if shown.0.as_ref() == Some(&view) {
            if let Some(was) = was {
                scroll.0 = was;
            }
            continue;
        }
        // Another tab starts at its top. Another variant of the same keeps
        // what's under the pointer there.
        let kind = |view: &PageView| {
            let info = view.slot.item.and_then(|item| content.item_state(item));
            (info.map(|info| info.item), view.tab)
        };
        if shown.0.as_ref().map(kind) != Some(kind(&view)) {
            *scroll = default();
        }
        if let Some(was) = was {
            scroll.0 = was;
        }
        // What it would use next isn't what the second click of a double
        // click on Make was meant to.
        let open = page.bypass_change_detection();
        if let Some((made, at)) = &open.made
            && *made != uses(&view)
        {
            if (time.elapsed() - *at).as_secs_f32() < DOUBLE_CLICK {
                guard.ignore_second_click(Pane::Page, true);
            }
            open.made = None;
        }
        draw(&mut guard.commands, &theme, entity, nodes, &view);
        shown.0 = Some(view);
    }
}

/// Does what was clicked.
fn act(
    pressed: On<Activate>,
    acts: Query<&Act>,
    time: Res<Time>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    content: Res<Content>,
    known: Res<KnownByServer>,
    player: Option<Single<(&Inventory, Option<&GameMode>), With<LocalPlayer>>>,
    mut guard: Guard,
    shown: Option<Single<(&ScrollPosition, &Shown), With<PageNodes>>>,
    mut page: ResMut<Page>,
    mut item: ResMut<PickedItem>,
    mut recipe: ResMut<RecipePicks>,
    mut catalog: ResMut<CatalogPicks>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(act) = acts.get(pressed.entity) else {
        return;
    };
    let scrolled = shown.as_ref().map_or(Vec2::ZERO, |shown| shown.0.0);
    let here = page.place(&item, scrolled);
    page.made = None;
    page.awaits = None;
    match act {
        Act::Back => {
            page.go_back(&mut item);
            page.went_back = true;
        }
        Act::Tab(tab) => page.tab = *tab,
        Act::Whole(file) => {
            if !page.whole.remove(file) {
                page.whole.insert(file.clone());
            }
            // The button's elsewhere now, as what's kept is below.
            guard.ignore_second_click(Pane::Page, true);
        }
        Act::See(seen) => {
            let Some((inventory, mode)) = player.map(|player| player.into_inner()) else {
                return;
            };
            let knows = book_known(&known, mode);
            let at = if mode.is_some_and(|mode| mode.is_creative()) {
                catalog.pick(&content, *seen);
                Looking::Catalog(*seen)
            } else if let Some(way) = made_by_hand(&content, knows, *seen) {
                recipe.pick(&content, &way.id);
                Looking::Making(way.id.clone())
            } else if let Some(stack) = inventory.entries().iter().find(|s| s.item == *seen) {
                item.0 = Some(stack.clone());
                Looking::Carried
            } else {
                Looking::Item(*seen)
            };
            page.go(at, here);
        }
        Act::SeeMaking(id) => {
            page.go(Looking::Making(id.clone()), here);
            recipe.pick(&content, id);
        }
        Act::Recipe(id) => {
            page.at = Looking::Making(id.clone());
            recipe.pick(&content, id);
        }
        Act::Catalog(item) => {
            page.at = Looking::Catalog(*item);
            catalog.pick(&content, *item);
        }
        Act::Keep(item) => {
            let keep = &mut page.make.keep;
            if !keep.remove(item) && keep.len() < MAX_KEEP {
                keep.insert(*item);
            }
            // What's used instead takes its place.
            guard.ignore_second_click(Pane::Page, true);
        }
        Act::Amount(by) => {
            let big = keys.is_some_and(|keys| shift(&keys));
            let by = if big { by * BIG_STEP as i32 } else { *by };
            // From what the page says, which may be fewer than were wanted.
            let now = match shown.as_ref().and_then(|shown| shown.1.0.as_ref()) {
                Some(PageView {
                    foot: Foot::Make { amount, .. },
                    ..
                }) => *amount,
                _ => page.make.amount,
            };
            page.make.amount = now.saturating_add_signed(by).max(1);
        }
        Act::AmountTo(amount) => page.make.amount = *amount,
        Act::Make(requests) => {
            to_server.write_batch(requests.iter().cloned().map(ToServer));
            let shown = shown.as_ref().and_then(|shown| shown.1.0.as_ref());
            page.made = shown.map(|shown| (uses(shown), time.elapsed()));
        }
        Act::Preview(change) => {
            let looked_at = page.preview.as_ref() == Some(change);
            page.preview = (!looked_at).then(|| change.clone());
            // The second click of a double click would take it back.
            guard.ignore_second_click(Pane::Page, true);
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
            if let Some(player) = &player {
                page.awaits = awaited(&content, player.0, change);
            }
            // What came off is offered where what was clicked was.
            guard.ignore_second_click(Pane::Page, false);
        }
        Act::Wear(stack) => {
            to_server.write(put_on(stack, None));
        }
        Act::Drop(stack) => {
            to_server.write(ToServer(ClientMessage::Drop(stack.clone())));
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
