use super::{
    draw::{page, page_foot},
    view::Foot,
    *,
};
use crate::{inventory_screen::trash, ui::scroll::ScrollsFor};
use bevy::ui::InteractionDisabled;
use defaria_core::{content::fixture, crafting::MAX_JOBS, tool_parts};

const STICKS: &str = "fixture:sticks[wood=fixture:oak]";
const PLANKS: &str = "fixture:planks[wood=fixture:oak]";

fn making(id: &str) -> Looking {
    Looking::Making(id.to_owned())
}

fn state(id: &str, values: &[(&str, &str)]) -> ItemState {
    fixture().item(id).unwrap().state(values).unwrap()
}

fn oak(id: &str) -> ItemState {
    state(id, &[("wood", "fixture:oak")])
}

fn holding(stacks: impl IntoIterator<Item = ItemStack>) -> Inventory {
    let mut inventory = Inventory::new();
    for stack in stacks {
        inventory.add(fixture(), stack);
    }
    inventory
}

/// An app with the page on a screen, and a player who has `inventory`.
fn app(inventory: Inventory, mode: GameMode) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(fixture().clone())
        .init_resource::<UiTheme>()
        .init_resource::<KnownByServer>()
        .init_resource::<PickedItem>()
        .add_message::<ToServer>()
        .add_plugins(PagePlugin);
    let player = (app.world_mut())
        .spawn((LocalPlayer, mode, ToolHeats::default(), inventory))
        .id();
    let theme = UiTheme::default();
    let mut commands = app.world_mut().commands();
    commands.spawn((Pane::List, Node::default(), Visibility::default()));
    (commands.spawn(Node::default())).with_children(|half| {
        let mut parts = None;
        (half.spawn((Pane::Page, Node::default(), Visibility::Hidden)))
            .with_children(|pane| parts = Some(page(pane, &theme)));
        page_foot(half, parts.unwrap());
    });
    app.update();
    (app, player)
}

fn open(app: &mut App, at: Looking) {
    app.world_mut().resource_mut::<Page>().open(at);
    app.update();
}

fn pick(app: &mut App, stack: ItemStack) {
    app.insert_resource(PickedItem(Some(stack)));
    open(app, Looking::Carried);
}

fn pick_recipe(app: &mut App, id: &str) {
    (app.world_mut().resource_mut::<RecipePicks>()).pick(fixture(), id);
    open(app, making(id));
}

fn at(app: &App) -> (Looking, Tab) {
    let page = app.world().resource::<Page>();
    (page.at.clone(), page.tab)
}

fn view(app: &mut App) -> PageView {
    let world = app.world_mut();
    let mut shown = world.query::<&Shown>();
    shown.single(world).unwrap().0.clone().unwrap()
}

/// Every act there is to click that `is` one wanted.
fn acts(app: &mut App, is: impl Fn(&Act) -> bool) -> Vec<(Entity, Act)> {
    let world = app.world_mut();
    let mut acts = world.query::<(Entity, &Act)>();
    (acts.iter(world))
        .filter(|(_, act)| is(act))
        .map(|(entity, act)| (entity, act.clone()))
        .collect()
}

/// Clicks the first act that `is` the one wanted.
fn click(app: &mut App, is: impl Fn(&Act) -> bool) -> Act {
    let (entity, act) = (acts(app, is).into_iter().next()).expect("something to click");
    app.world_mut().trigger(Activate { entity });
    app.update();
    act
}

fn sent(app: &mut App) -> Vec<ClientMessage> {
    let mut sent = app.world_mut().resource_mut::<Messages<ToServer>>();
    sent.drain().map(|ToServer(message)| message).collect()
}

fn shown_panes(app: &mut App) -> Vec<Pane> {
    let world = app.world_mut();
    let mut panes = world.query::<(&Pane, &Visibility, &Node)>();
    (panes.iter(world))
        .filter(|(_, visibility, node)| {
            **visibility != Visibility::Hidden && node.display != Display::None
        })
        .map(|(pane, ..)| *pane)
        .collect()
}

/// A part that fits is only looked at when it's clicked: the numbers are of
/// the tool with it, what changes first. Fitting it is another click, after
/// which the tool is still what's shown.
#[test]
fn a_part_is_looked_at_before_its_fitted() {
    let metal = |id: &str, metal: &str| ItemStack::one(state(id, &[("metal", metal)]));
    let saw = [("chain", "fixture:iron"), ("body", "fixture:iron")];
    let saw = ItemStack::one(state("fixture:chainsaw", &saw));
    let inventory = holding([saw, metal("fixture:saw_chain", "fixture:copper")]);
    let tool = inventory.entries()[0].clone();
    let (mut app, player) = app(inventory, GameMode::Survival);
    pick(&mut app, tool.clone());
    let looks = |act: &Act| matches!(act, Act::Preview(_));
    let fits = |act: &Act| matches!(act, Act::Change(PartsChange::Swap { .. }));
    assert_eq!(
        acts(&mut app, fits),
        [],
        "nothing to fit before it's looked at"
    );
    assert!(
        view(&mut app)
            .numbers
            .unwrap()
            .rows
            .iter()
            .all(|row| row.was.is_none())
    );

    let Act::Preview(asks) = click(&mut app, looks) else {
        unreachable!();
    };
    assert_eq!(sent(&mut app), [], "looking changes nothing");
    let rows = view(&mut app).numbers.unwrap().rows;
    let changed: Vec<bool> = rows.iter().map(|row| row.was.is_some()).collect();
    let first_same = changed.iter().position(|changed| !changed).unwrap();
    assert!(
        first_same > 0 && !changed[first_same..].contains(&true),
        "{rows:#?}"
    );

    assert!(!trash::guards(app.world_mut()).contains(&false));
    click(&mut app, fits);
    assert_eq!(sent(&mut app), [ClientMessage::ChangeParts(asks.clone())]);
    // What came off is there now, wherever a second click is.
    assert!(trash::guards(app.world_mut()).contains(&false));
    assert_eq!(acts(&mut app, fits), []);
    // As the server does it.
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    let after = tool_parts::change(fixture(), &inventory, None, &asks).unwrap();
    *inventory = after;
    app.update();
    assert_eq!(at(&app), (Looking::Carried, Tab::About));
    assert_ne!(view(&mut app).slot.item, Some(tool.item));

    // Hot, there's nothing to click, nor to fit that was looked at, and it's
    // said why.
    click(&mut app, looks);
    assert!(matches!(view(&mut app).foot, Foot::Fit { .. }));
    let hot = view(&mut app).slot.item.unwrap();
    let mut heats = ToolHeats::default();
    heats.add(fixture(), hot, 0.5);
    app.world_mut().entity_mut(player).insert(heats);
    app.update();
    assert_eq!(acts(&mut app, looks), []);
    assert!(matches!(
        view(&mut app).foot,
        Foot::Carried {
            says: Some(_),
            apart: None,
            ..
        }
    ));

    // Once it's gone there's the list again.
    assert_eq!(shown_panes(&mut app), [Pane::Foot, Pane::Page]);
    *app.world_mut().get_mut::<Inventory>(player).unwrap() = Inventory::new();
    app.update();
    app.update();
    assert_eq!(at(&app), (Looking::Nothing, Tab::About));
    assert_eq!(shown_panes(&mut app), [Pane::List]);
}

/// A loose part that's fitted leaves the tool it's on to be looked at.
#[test]
fn a_loose_part_leads_to_the_tool_its_fitted_to() {
    let metal = |id: &str, metal: &str| ItemStack::one(state(id, &[("metal", metal)]));
    let saw = [("chain", "fixture:iron"), ("body", "fixture:iron")];
    let saw = ItemStack::one(state("fixture:chainsaw", &saw));
    let inventory = holding([saw, metal("fixture:saw_chain", "fixture:copper")]);
    let (tool, part) = (
        inventory.entries()[0].clone(),
        inventory.entries()[1].clone(),
    );
    let (mut app, _) = app(inventory, GameMode::Survival);
    pick(&mut app, part);
    click(&mut app, |act| matches!(act, Act::Preview(_)));
    click(&mut app, |act| matches!(act, Act::Change(_)));
    let picked = app.world().resource::<PickedItem>();
    assert!(picked.is(&tool), "{picked:?}");
}

/// A click on what's in a recipe goes to its page: to make it, if it's made
/// by hand, or what they carry of it, or just what it's like. Back comes
/// back the same way, tab and all, and then to the list.
#[test]
fn recipes_lead_from_one_thing_to_another_and_back() {
    let planks = ItemStack::new(oak("fixture:planks"), 9);
    let log = ItemStack::new(oak("fixture:log"), 2);
    let (mut app, _) = app(holding([planks.clone(), log.clone()]), GameMode::Survival);
    pick(&mut app, planks.clone());
    let used = (view(&mut app).tabs.iter())
        .any(|(tab, name)| *tab == Tab::Used && name.starts_with("Used in "));
    assert!(used);
    click(&mut app, |act| *act == Act::Tab(Tab::Used));
    let stick = oak("fixture:stick");
    click(&mut app, |act| *act == Act::See(stick));
    assert_eq!(at(&app), (making(STICKS), Tab::About));
    assert_eq!(view(&mut app).slot.item, Some(stick));
    click(&mut app, |act| *act == Act::Tab(Tab::Made));
    // Planks are made by hand of logs, which aren't made of anything.
    click(&mut app, |act| *act == Act::See(planks.item));
    click(&mut app, |act| *act == Act::Tab(Tab::Made));
    click(&mut app, |act| *act == Act::See(log.item));
    assert_eq!(at(&app), (Looking::Carried, Tab::About));
    let mut places = Vec::new();
    for _ in 0..4 {
        click(&mut app, |act| *act == Act::Back);
        let item = match at(&app).0 {
            Looking::Nothing => None,
            _ => view(&mut app).slot.item,
        };
        places.push((at(&app), item));
    }
    assert_eq!(
        places,
        [
            ((making(PLANKS), Tab::Made), Some(planks.item)),
            ((making(STICKS), Tab::Made), Some(stick)),
            ((Looking::Carried, Tab::Used), Some(planks.item)),
            ((Looking::Nothing, Tab::About), None),
        ]
    );
}

/// Without any of it, and no way to make it by hand, there's still what it's
/// like. In creative everything is the catalog's.
#[test]
fn whats_neither_carried_nor_made_by_hand_has_a_page() {
    let glass = fixture().default_item("fixture:glass").unwrap();
    for (mode, leads_to) in [
        (GameMode::Survival, Looking::Item(glass)),
        (GameMode::Creative, Looking::Catalog(glass)),
    ] {
        let sand = state(
            "fixture:soil",
            &[("soil", "fixture:sand"), ("turf", "none")],
        );
        let (mut app, _) = app(holding([ItemStack::new(sand, 3)]), mode);
        pick(&mut app, ItemStack::new(sand, 3));
        click(&mut app, |act| *act == Act::Tab(Tab::Used));
        click(&mut app, |act| *act == Act::See(glass));
        assert_eq!(at(&app).0, leads_to);
        assert_eq!(view(&mut app).slot.item, Some(glass));
        let takes = acts(&mut app, |act| matches!(act, Act::Take(_)));
        assert_eq!(takes.is_empty(), !mode.is_creative());
    }
}

/// In survival the tabs have only what the player knows; in creative,
/// everything.
#[test]
fn survival_shows_only_known_recipes() {
    let log = ItemStack::new(oak("fixture:log"), 2);
    let planks = "fixture:planks[wood=fixture:oak]".to_owned();
    let tabs = |mode, known: &[&String]| {
        let (mut app, _) = app(holding([log.clone()]), mode);
        let known = known.iter().map(|id| (*id).clone()).collect();
        app.insert_resource(KnownByServer(Some(known)));
        pick(&mut app, log.clone());
        let tabs = view(&mut app).tabs;
        (tabs.into_iter())
            .find(|(tab, _)| *tab == Tab::Used)
            .map(|(_, name)| name)
    };
    assert_eq!(tabs(GameMode::Survival, &[]), None);
    let one = Some("Used in 1".to_owned());
    assert_eq!(tabs(GameMode::Survival, &[&planks]), one);
    let all = tabs(GameMode::Creative, &[&planks]);
    assert!(all.is_some() && all != one, "{all:?}");
}

/// The page waits for a button that's held down on it, and the steps never
/// ask for fewer than one.
#[test]
fn how_many_goes_by_steps() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, _) = app(holding([planks]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    let amount = |app: &mut App| match view(app).foot {
        Foot::Make { amount, most, .. } => (amount, most),
        foot => panic!("{foot:?}"),
    };
    assert_eq!(amount(&mut app), (1, 3));
    click(&mut app, |act| *act == Act::Amount(1));
    assert_eq!(amount(&mut app), (2, 3));
    let stuck = |app: &mut App| {
        let (more, _) = acts(app, |act| *act == Act::Amount(1))[0];
        app.world().entity(more).contains::<InteractionDisabled>()
    };
    assert!(!stuck(&mut app));
    click(&mut app, |act| *act == Act::AmountTo(3));
    assert_eq!(amount(&mut app), (3, 3));
    assert!(stuck(&mut app), "there aren't any more to make");
    click(&mut app, |act| *act == Act::Amount(-1));
    assert_eq!(amount(&mut app), (2, 3));
    click(&mut app, |act| matches!(act, Act::Make(_)));
    let asks = ClientMessage::Craft {
        recipe: STICKS.to_owned(),
        count: 2,
        keep: vec![],
    };
    assert_eq!(sent(&mut app), [asks]);
}

/// What's drawn stays while a button on it is held down, or it couldn't
/// click, and catches up once it's let go.
#[test]
fn a_held_button_stays() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, player) = app(holding([planks.clone()]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    let (make, _) = acts(&mut app, |act| matches!(act, Act::Make(_))).remove(0);
    let mut state = PointerState::default();
    let key = (
        bevy::picking::pointer::PointerId::Mouse,
        bevy::picking::pointer::PointerButton::Primary,
    );
    let hit = bevy::picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None);
    let now = bevy::platform::time::Instant::now();
    let location = bevy::picking::pointer::Location {
        target: bevy::camera::NormalizedRenderTarget::None {
            width: 1,
            height: 1,
        },
        position: Vec2::ZERO,
    };
    (state.pointer_buttons.entry(key).or_default().pressing).insert(make, (location, now, hit));
    app.insert_resource(state);
    app.world_mut().entity_mut(make).insert(Pressed);
    let take = |app: &mut App| {
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.remove(planks.item, 2);
        app.update();
    };
    take(&mut app);
    assert!(app.world().get_entity(make).is_ok());
    app.insert_resource(PointerState::default());
    app.update();
    assert!(app.world().get_entity(make).is_err());
    assert!(matches!(view(&mut app).foot, Foot::Make { most: 2, .. }));
}

fn make(app: &App) -> MakeChoice {
    app.world().resource::<Page>().make.clone()
}

/// How many to make and what to keep are of one page: what it leads to
/// starts afresh, Back has them again, and so does opening it from the list
/// start afresh.
#[test]
fn how_many_and_what_to_keep_are_a_pages_own() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let log = ItemStack::new(oak("fixture:log"), 2);
    let (mut app, _) = app(holding([planks.clone(), log]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    click(&mut app, |act| *act == Act::Amount(1));
    click(&mut app, |act| *act == Act::Keep(planks.item));
    let chosen = make(&app);
    assert_eq!((chosen.amount, chosen.keep.len()), (2, 1));
    click(&mut app, |act| *act == Act::Tab(Tab::Made));
    click(&mut app, |act| *act == Act::See(planks.item));
    assert_eq!(at(&app), (making(PLANKS), Tab::About));
    assert_eq!(make(&app), MakeChoice::default());
    click(&mut app, |act| *act == Act::Back);
    assert_eq!(at(&app), (making(STICKS), Tab::Made));
    assert_eq!(make(&app).keep, chosen.keep);
    pick_recipe(&mut app, STICKS);
    assert_eq!((make(&app).amount, make(&app).keep.len()), (1, 0));
}

/// Nothing of one world's page is there in the next, whose items may have
/// other numbers.
#[test]
fn another_world_starts_with_no_page() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, _) = app(holding([planks.clone()]), GameMode::Survival);
    (app.world_mut().resource_mut::<CatalogPicks>()).pick(fixture(), planks.item);
    pick_recipe(&mut app, STICKS);
    click(&mut app, |act| *act == Act::Keep(planks.item));
    app.world_mut().run_schedule(OnEnter(GameState::Playing));
    let world = app.world();
    assert_eq!(*world.resource::<Page>(), Page::default());
    assert_eq!(*world.resource::<RecipePicks>(), RecipePicks::default());
    assert_eq!(*world.resource::<CatalogPicks>(), CatalogPicks::default());
}

/// A change that was only looked at isn't there any more once the page is
/// left, by Back or for another.
#[test]
fn a_preview_goes_with_its_page() {
    let metal = |id: &str, metal: &str| ItemStack::one(state(id, &[("metal", metal)]));
    let saw = [("chain", "fixture:iron"), ("body", "fixture:iron")];
    let saw = ItemStack::one(state("fixture:chainsaw", &saw));
    let inventory = holding([saw, metal("fixture:saw_chain", "fixture:copper")]);
    let (tool, part) = (
        inventory.entries()[0].clone(),
        inventory.entries()[1].clone(),
    );
    let (mut app, _) = app(inventory, GameMode::Survival);
    let fits = |app: &mut App| matches!(view(app).foot, Foot::Fit { .. });
    for leaves in [None, Some(part)] {
        pick(&mut app, tool.clone());
        assert!(!fits(&mut app));
        click(&mut app, |act| matches!(act, Act::Preview(_)));
        assert!(fits(&mut app));
        match leaves {
            None => drop(click(&mut app, |act| *act == Act::Back)),
            Some(part) => pick(&mut app, part),
        }
        pick(&mut app, tool.clone());
        assert!(!fits(&mut app), "it's as it is");
    }
}

/// Back scrolls a page to where it was, and when what a page is of is gone,
/// so does that.
#[test]
fn a_page_is_come_back_to_as_it_was_left() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let log = ItemStack::new(oak("fixture:log"), 2);
    let (mut app, player) = app(holding([planks.clone(), log.clone()]), GameMode::Survival);
    let scrolled = |app: &mut App, to: Option<f32>| {
        let world = app.world_mut();
        let mut pages = world.query_filtered::<&mut ScrollPosition, With<PageNodes>>();
        let mut scroll = pages.single_mut(world).unwrap();
        if let Some(to) = to {
            scroll.y = to;
        }
        scroll.y
    };
    for gone in [false, true] {
        pick_recipe(&mut app, PLANKS);
        click(&mut app, |act| *act == Act::Tab(Tab::Made));
        scrolled(&mut app, Some(40.0));
        click(&mut app, |act| *act == Act::See(log.item));
        assert_eq!(at(&app), (Looking::Carried, Tab::About));
        assert_eq!(scrolled(&mut app, None), 0.0);
        if gone {
            let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
            inventory.remove(log.item, 2);
            app.update();
            app.update();
        } else {
            click(&mut app, |act| *act == Act::Back);
        }
        assert_eq!(at(&app), (making(PLANKS), Tab::Made), "gone: {gone}");
        assert_eq!(scrolled(&mut app, None), 40.0);
    }
}

/// A recipe's own button opens the page it's made on, by it.
#[test]
fn a_recipe_leads_to_where_its_made() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, _) = app(holding([planks.clone()]), GameMode::Survival);
    pick(&mut app, planks);
    click(&mut app, |act| *act == Act::Tab(Tab::Used));
    click(
        &mut app,
        |act| matches!(act, Act::SeeMaking(id) if id == STICKS),
    );
    assert_eq!(at(&app), (making(STICKS), Tab::About));
}

/// All of a file's recipes show once they're asked for, and one again.
#[test]
fn recipes_alike_show_and_hide() {
    let stone = fixture().default_item("fixture:stone").unwrap();
    let (mut app, _) = app(holding([ItemStack::new(stone, 3)]), GameMode::Survival);
    pick(&mut app, ItemStack::new(stone, 3));
    click(&mut app, |act| *act == Act::Tab(Tab::Used));
    let count = |app: &mut App| view(app).recipes.len();
    let one = count(&mut app);
    let whole = click(&mut app, |act| matches!(act, Act::Whole(_)));
    assert!(count(&mut app) > one);
    click(&mut app, |act| *act == whole);
    assert_eq!(count(&mut app), one);
}

/// With Shift the steps are of ten.
#[test]
fn shift_steps_by_ten() {
    let planks = ItemStack::new(oak("fixture:planks"), 99);
    let (mut app, _) = app(holding([planks]), GameMode::Survival);
    app.init_resource::<ButtonInput<KeyCode>>();
    pick_recipe(&mut app, STICKS);
    click(&mut app, |act| *act == Act::Amount(1));
    assert_eq!(make(&app).amount, 2);
    (app.world_mut().resource_mut::<ButtonInput<KeyCode>>()).press(KeyCode::ShiftLeft);
    click(&mut app, |act| *act == Act::Amount(1));
    assert_eq!(make(&app).amount, 12);
    click(&mut app, |act| *act == Act::Amount(-1));
    assert_eq!(make(&app).amount, 2);
}

/// No more is kept than the server takes, or it would make nothing.
#[test]
fn only_so_much_is_kept() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, _) = app(holding([planks.clone()]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    let mut page = app.world_mut().resource_mut::<Page>();
    (page.make.keep).extend((0..MAX_KEEP as u32).map(|n| ItemState(n + 90_000)));
    app.update();
    click(&mut app, |act| *act == Act::Keep(planks.item));
    assert_eq!(make(&app).keep.len(), MAX_KEEP);
}

/// Nothing's made in creative, so there's no page to make it on.
#[test]
fn creative_has_no_page_to_make_things_on() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, _) = app(holding([planks]), GameMode::Creative);
    pick_recipe(&mut app, STICKS);
    app.update();
    assert_eq!(at(&app).0, Looking::Nothing);
}

/// With no room for more jobs there's nothing to click, and it's said why.
#[test]
fn a_full_queue_says_so() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, _) = app(holding([planks.clone()]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    let job = defaria_core::crafting::CraftView {
        id: 0,
        item: planks.item,
        count: 1,
        max_count: 1,
        making: planks.item,
        ticks: 0,
        total: 1,
        ticks_left: 1,
        weight_to_free: None,
        repair: false,
    };
    for (jobs, full) in [(MAX_JOBS, true), (MAX_JOBS - 1, false)] {
        app.insert_resource(CraftQueue(vec![job.clone(); jobs]));
        app.update();
        let Foot::Make { make, says, .. } = view(&mut app).foot else {
            panic!("it's made here");
        };
        assert_eq!(make.is_none(), full);
        assert_eq!(says == "The queue is full.", full, "{says}");
    }
}

/// The wheel scrolls the page from over its name and its buttons too.
#[test]
fn the_whole_page_scrolls() {
    let (mut app, _) = app(Inventory::new(), GameMode::Survival);
    let world = app.world_mut();
    let mut bodies = world.query_filtered::<Entity, With<PageNodes>>();
    let body = bodies.single(world).unwrap();
    let mut over = world.query::<(&Name, &ScrollsFor)>();
    let mut over: Vec<&str> = (over.iter(world))
        .filter(|(_, scrolls)| scrolls.0 == body)
        .map(|(name, _)| name.as_str())
        .collect();
    over.sort();
    assert_eq!(over, ["Page foot", "Page head"]);
}
