use super::{
    draw::{page, page_foot},
    *,
};
use crate::{
    inventory_screen::{attributes::Change, list::ListEntry, second_click},
    ui::{button::Prominent, scroll::ScrollsFor},
};
use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy, ui::InteractionDisabled};
use defaria_core::{content::fixture, crafting::MAX_JOBS, tool_parts, worn::max_weight};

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

/// The panes that show, in the order they're declared in.
fn shown_panes(app: &mut App) -> Vec<Pane> {
    let world = app.world_mut();
    let mut panes = world.query::<(&Pane, &Visibility, &Node)>();
    let mut shown: Vec<Pane> = (panes.iter(world))
        .filter(|(_, visibility, node)| {
            **visibility != Visibility::Hidden && node.display != Display::None
        })
        .map(|(pane, ..)| *pane)
        .collect();
    shown.sort_by_key(|pane| *pane as u8);
    shown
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
    let Foot::Fit { says, .. } = view(&mut app).foot else {
        panic!("it can be fitted");
    };
    assert_eq!(says, "The Iron Saw Chain on it goes to your pack.");
    let rows = view(&mut app).numbers.unwrap().rows;
    let changed: Vec<bool> = rows.iter().map(|row| row.was.is_some()).collect();
    let first_same = changed.iter().position(|changed| !changed).unwrap();
    assert!(
        first_same > 0 && !changed[first_same..].contains(&true),
        "{rows:#?}"
    );

    // What guards there are go as the pointer moves: see
    // `only_back_is_clicked_twice`.
    assert!(!second_click::guards(app.world_mut()).contains(&false));
    click(&mut app, fits);
    assert_eq!(sent(&mut app), [ClientMessage::ChangeParts(asks.clone())]);
    // What came off is there now, wherever a second click is.
    assert!(second_click::guards(app.world_mut()).contains(&false));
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
    // Once it's cool it can all be done again.
    (app.world_mut().entity_mut(player)).insert(ToolHeats::default());
    app.update();
    assert_ne!(acts(&mut app, looks), []);
    assert!(matches!(
        view(&mut app).foot,
        Foot::Carried {
            says: None,
            apart: Some(_),
            ..
        }
    ));

    // Once it's gone there's the list again.
    assert_eq!(shown_panes(&mut app), [Pane::Page, Pane::Foot]);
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

/// A tool that's put together is what's looked at once it's there, though
/// there's another like it.
#[test]
fn whats_put_together_is_looked_at() {
    let iron = [("metal", "fixture:iron")];
    let saw = [("chain", "fixture:iron"), ("body", "fixture:iron")];
    let saw = ItemStack::one(state("fixture:chainsaw", &saw));
    let [chain, body] =
        ["fixture:saw_chain", "fixture:chainsaw_body"].map(|id| ItemStack::one(state(id, &iron)));
    let inventory = holding([saw, chain, body]);
    let (had, chain) = (
        inventory.entries()[0].clone(),
        inventory.entries()[1].clone(),
    );
    let (mut app, player) = app(inventory, GameMode::Survival);
    pick(&mut app, chain);
    let together = |act: &Act| matches!(act, Act::Preview(PartsChange::Assemble { .. }));
    click(&mut app, together);
    let Act::Change(asks) = click(&mut app, |act| matches!(act, Act::Change(_))) else {
        unreachable!();
    };
    app.update();
    // As the server does it.
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    *inventory = tool_parts::change(fixture(), &inventory, None, &asks).unwrap();
    app.update();
    assert_eq!(at(&app), (Looking::Carried, Tab::About));
    let view = view(&mut app);
    assert_eq!(view.slot.item, Some(had.item));
    assert_ne!(view.entry.unwrap().stack.data.copy, had.data.copy);

    // Taken apart, it's the part that wears, not another like it.
    let chain = ItemStack::one(state("fixture:saw_chain", &iron));
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    inventory.add(fixture(), chain.clone());
    app.update();
    let apart = |act: &Act| matches!(act, Act::Change(PartsChange::TakeApart { .. }));
    let Act::Change(asks) = click(&mut app, apart) else {
        unreachable!();
    };
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    let others: Vec<_> = (inventory.entries().iter()).map(|s| s.data.copy).collect();
    *inventory = tool_parts::change(fixture(), &inventory, None, &asks).unwrap();
    app.update();
    let view = self::view(&mut app);
    assert_eq!(view.slot.item, Some(chain.item));
    assert!(!others.contains(&view.entry.unwrap().stack.data.copy));
    assert_eq!(at(&app), (Looking::Carried, Tab::About));
}

/// What comes of a change that was asked for isn't waited for once the player
/// has clicked something else.
#[test]
fn whats_put_together_isnt_waited_for_past_another_click() {
    let iron = [("metal", "fixture:iron")];
    let [chain, body] =
        ["fixture:saw_chain", "fixture:chainsaw_body"].map(|id| ItemStack::one(state(id, &iron)));
    let inventory = holding([chain, body]);
    let chain = inventory.entries()[0].clone();
    let (mut app, player) = app(inventory, GameMode::Survival);
    pick(&mut app, chain.clone());
    let together = |act: &Act| matches!(act, Act::Preview(PartsChange::Assemble { .. }));
    click(&mut app, together);
    click(&mut app, |act| matches!(act, Act::Change(_)));
    click(&mut app, |act| *act == Act::Tab(Tab::Used));
    let saw = [("chain", "fixture:iron"), ("body", "fixture:iron")];
    let saw = ItemStack::one(state("fixture:chainsaw", &saw));
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    inventory.add(fixture(), saw);
    app.update();
    assert!(app.world().resource::<PickedItem>().is(&chain));
    assert_eq!(at(&app), (Looking::Carried, Tab::Used));
}

/// Back goes to the very copy that was open, not to another just like it.
#[test]
fn back_goes_to_the_same_copy() {
    let pickaxe = [("head", "fixture:stone"), ("handle", "fixture:oak")];
    let pickaxe = ItemStack::one(state("fixture:pickaxe", &pickaxe));
    let inventory = holding([pickaxe.clone(), pickaxe]);
    let [first, second] = [0, 1].map(|at| inventory.entries()[at].clone());
    let (mut app, _) = app(inventory, GameMode::Survival);
    pick(&mut app, first.clone());
    click(&mut app, |act| *act == Act::Tab(Tab::Made));
    click(&mut app, |act| matches!(act, Act::See(_)));
    let was = app.world().resource::<PickedItem>().clone();
    let mut page = app.world_mut().resource_mut::<Page>();
    page.open_carried(&was, Vec2::ZERO);
    app.insert_resource(PickedItem(Some(second.clone())));
    app.update();
    let copy = |app: &mut App| view(app).entry.map(|entry| entry.stack.data.copy);
    assert_eq!(copy(&mut app), Some(second.data.copy));
    click(&mut app, |act| *act == Act::Back);
    click(&mut app, |act| *act == Act::Back);
    assert_eq!(at(&app), (Looking::Carried, Tab::Made));
    assert_eq!(copy(&mut app), Some(first.data.copy));
}

/// The second click of a double click on **Repair** doesn't mend something
/// else with what's left.
#[test]
fn a_double_click_on_repair_mends_nothing_else() {
    let pickaxe = |wood: &str, wear| {
        let state = state(
            "fixture:pickaxe",
            &[("head", "fixture:stone"), ("handle", wood)],
        );
        let mut stack = ItemStack::one(state);
        stack.data.wear = wear;
        stack
    };
    let stone = ItemStack::new(fixture().default_item("fixture:stone").unwrap(), 9);
    let worn = [pickaxe("fixture:oak", 90), pickaxe("fixture:birch", 20)];
    let (mut app, _) = app(holding(worn.into_iter().chain([stone])), GameMode::Survival);
    pick_recipe(&mut app, "fixture:repair_pickaxe[rock=fixture:stone]");
    let oak = view(&mut app).slot.item.unwrap();
    let guards = second_click::guards(app.world_mut()).len();
    click(&mut app, |act| matches!(act, Act::Make(_)));
    let job = defaria_core::crafting::CraftView {
        id: 0,
        item: oak,
        count: 1,
        max_count: 1,
        making: oak,
        ticks: 0,
        total: 1,
        ticks_left: 1,
        weight_to_free: None,
        repair: true,
    };
    app.insert_resource(CraftQueue(vec![job]));
    app.update();
    assert_ne!(view(&mut app).slot.item, Some(oak));
    assert_eq!(second_click::guards(app.world_mut()).len(), guards + 1);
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

/// An ingredient the player doesn't know how to make opens what there is of it
/// in the pack, or a page about it if there's none.
#[test]
fn an_ingredient_that_cant_be_made_yet_has_a_page() {
    let planks = oak("fixture:planks");
    for (had, known, leads_to) in [
        (0, vec![STICKS], Looking::Item(planks)),
        (3, vec![STICKS], Looking::Carried),
        (3, vec![STICKS, PLANKS], making(PLANKS)),
    ] {
        let stacks = (had > 0).then(|| ItemStack::new(planks, had));
        let (mut app, _) = app(holding(stacks), GameMode::Survival);
        let known = known.iter().map(|&id| id.to_owned()).collect();
        app.insert_resource(KnownByServer(Some(known)));
        pick_recipe(&mut app, STICKS);
        // From a recipe tab, where clicking one opens it.
        click(&mut app, |act| *act == Act::Tab(Tab::Made));
        click(&mut app, |act| *act == Act::See(planks));
        assert_eq!(at(&app).0, leads_to);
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
    // One recipe, by hand and in an assembler.
    let one = Some("Used in 2".to_owned());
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
    // Which of fewer, more and all there's no point to.
    let stuck = |app: &mut App| {
        [Act::Amount(-1), Act::Amount(1), Act::AmountTo(3)].map(|wanted| {
            let (button, _) = acts(app, |act| *act == wanted)[0];
            app.world().entity(button).contains::<InteractionDisabled>()
        })
    };
    assert_eq!(amount(&mut app), (1, 3));
    assert_eq!(stuck(&mut app), [true, false, false]);
    click(&mut app, |act| *act == Act::Amount(1));
    assert_eq!(amount(&mut app), (2, 3));
    assert_eq!(stuck(&mut app), [false; 3]);
    click(&mut app, |act| *act == Act::AmountTo(3));
    assert_eq!(amount(&mut app), (3, 3));
    assert_eq!(stuck(&mut app), [false, true, true]);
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

/// Has the mouse hold its button down on `entity`.
fn hold(app: &mut App, entity: Entity) {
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
    (state.pointer_buttons.entry(key).or_default().pressing).insert(entity, (location, now, hit));
    app.insert_resource(state);
}

/// What's drawn stays while a button on it is held down, or it couldn't
/// click, and catches up once it's let go.
#[test]
fn a_held_button_stays() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, player) = app(holding([planks.clone()]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    let (make, _) = acts(&mut app, |act| matches!(act, Act::Make(_))).remove(0);
    hold(&mut app, make);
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

/// So does the slot of something from the catalog, which is no button: a right
/// click takes some, though more arrive as it's made.
#[test]
fn a_held_slot_stays() {
    let planks = oak("fixture:planks");
    let (mut app, player) = app(holding([]), GameMode::Creative);
    open(&mut app, Looking::Catalog(planks));
    let slot = |app: &mut App| {
        let world = app.world_mut();
        let mut slots = world.query_filtered::<Entity, With<ListEntry>>();
        slots.single(world).unwrap()
    };
    let held = slot(&mut app);
    hold(&mut app, held);
    *app.world_mut().get_mut::<Inventory>(player).unwrap() = holding([ItemStack::one(planks)]);
    app.update();
    assert_eq!(slot(&mut app), held);
    app.insert_resource(PointerState::default());
    app.update();
    assert_ne!(slot(&mut app), held);
    assert!(view(&mut app).line.starts_with("You have 1"));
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
    // Another click has it used after all.
    let keeps = |act: &Act| *act == Act::Keep(planks.item);
    click(&mut app, keeps);
    assert!(make(&app).keep.is_empty());
    let asks = acts(&mut app, |act| matches!(act, Act::Make(_)));
    let asks = asks.into_iter().map(|(_, act)| act).collect::<Vec<_>>();
    assert!(
        matches!(&asks[..], [Act::Make(asks)] if matches!(&asks[..], [ClientMessage::Craft { keep, .. }] if keep.is_empty())),
        "{asks:?}"
    );
    click(&mut app, keeps);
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
    let guards = second_click::guards(app.world_mut()).len();
    let whole = click(&mut app, |act| matches!(act, Act::Whole(_)));
    assert!(count(&mut app) > one);
    assert_eq!(second_click::guards(app.world_mut()).len(), guards + 1);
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
        // Amber is for what can be clicked.
        let world = app.world_mut();
        let foot = world.query::<&PageNodes>().single(world).unwrap().foot;
        let mut prominent = world.query_filtered::<Entity, With<Prominent>>();
        let prominent: Vec<Entity> = prominent.iter(world).collect();
        let mut parents = world.query::<&ChildOf>();
        let parents = parents.query(world);
        let mut in_foot = (prominent.iter())
            .filter(|&&button| parents.iter_ancestors(button).any(|node| node == foot));
        assert_eq!(in_foot.next().is_none(), full);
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

/// Of two just alike, the page is of the one that's picked, and a part looked
/// at is the one that was clicked.
#[test]
fn two_just_alike_are_told_apart() {
    let chain = || ItemStack::one(state("fixture:saw_chain", &[("metal", "fixture:copper")]));
    let saw = [("chain", "fixture:iron"), ("body", "fixture:iron")];
    let saw = ItemStack::one(state("fixture:chainsaw", &saw));
    let inventory = holding([saw, chain(), chain()]);
    let [saw, one, other] = [0, 1, 2].map(|index| inventory.entries()[index].clone());
    assert!(one == other && !one.identical(&other));
    let (mut app, _) = app(inventory, GameMode::Survival);
    let drops = |app: &mut App| -> Vec<Option<u64>> {
        let drops = acts(app, |act| matches!(act, Act::Drop(_)));
        (drops.into_iter())
            .map(|(_, act)| match act {
                Act::Drop(stack) => stack.data.copy,
                _ => unreachable!(),
            })
            .collect()
    };
    for stack in [&one, &other, &one] {
        pick(&mut app, stack.clone());
        assert_eq!(drops(&mut app), [stack.data.copy]);
    }

    pick(&mut app, saw);
    let spares = |act: &Act| matches!(act, Act::Preview(_));
    // Once one's looked at, the one on it is the first to click.
    for index in [0, 2] {
        let (entity, looked_at) = acts(&mut app, spares)[index].clone();
        app.world_mut().trigger(Activate { entity });
        app.update();
        let Foot::Fit { act, .. } = view(&mut app).foot else {
            panic!("the other one isn't looked at");
        };
        let (Act::Preview(looked_at), Act::Change(fits)) = (looked_at, act) else {
            unreachable!();
        };
        assert!(looked_at == fits);
        let slots = view(&mut app).sections[0].slots.clone();
        let picked = slots.iter().filter(|slot| slot.slot.selected).count();
        assert_eq!(picked, 1);
    }
}

/// What's picked from a list starts at its top, the same as last time or not.
#[test]
fn a_page_opens_at_its_top() {
    let planks = ItemStack::new(oak("fixture:planks"), 9);
    let (mut app, _) = app(holding([planks.clone()]), GameMode::Survival);
    pick(&mut app, planks.clone());
    let scrolled = |app: &mut App| {
        let world = app.world_mut();
        let mut body = world.query_filtered::<&mut ScrollPosition, With<PageNodes>>();
        let mut body = body.single_mut(world).unwrap();
        std::mem::replace(&mut body.0, Vec2::new(0.0, 40.0))
    };
    scrolled(&mut app);
    click(&mut app, |act| *act == Act::Back);
    pick(&mut app, planks);
    assert_eq!(scrolled(&mut app), Vec2::ZERO);
}

/// How many are wanted is remembered while there isn't enough, but fewer or
/// more go on from how many it says. What's under the pointer once something's
/// kept isn't clicked by the same double click.
#[test]
fn fewer_for_now_is_still_as_many_wanted() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, player) = app(holding([planks]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    let amount = |app: &mut App| match view(app).foot {
        Foot::Make { amount, .. } => amount,
        foot => panic!("{foot:?}"),
    };
    let have = |app: &mut App, count| {
        let inventory = holding([ItemStack::new(oak("fixture:planks"), count)]);
        *app.world_mut().get_mut::<Inventory>(player).unwrap() = inventory;
        app.update();
    };
    click(&mut app, |act| *act == Act::AmountTo(3));
    have(&mut app, 4);
    assert_eq!(amount(&mut app), 2);
    have(&mut app, 7);
    assert_eq!(amount(&mut app), 3);
    have(&mut app, 4);
    click(&mut app, |act| *act == Act::Amount(-1));
    assert_eq!(amount(&mut app), 1);

    let guards = second_click::guards(app.world_mut()).len();
    click(&mut app, |act| matches!(act, Act::Keep(_)));
    assert_eq!(second_click::guards(app.world_mut()).len(), guards + 1);
}

/// Something carried that's picked while a page is open goes over it, and
/// another over that takes its place, so Back is to where the player was.
#[test]
fn whats_picked_in_the_pack_goes_over_the_page() {
    let planks = ItemStack::new(oak("fixture:planks"), 9);
    let log = ItemStack::new(oak("fixture:log"), 2);
    let (mut app, _) = app(holding([planks.clone(), log.clone()]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    click(&mut app, |act| *act == Act::Tab(Tab::Used));
    for stack in [planks, log.clone(), log] {
        app.world_mut()
            .run_system_once(
                move |mut page: ResMut<Page>, mut item: ResMut<PickedItem>| {
                    page.open_carried(&item, Vec2::new(0.0, 30.0));
                    item.0 = Some(stack.clone());
                },
            )
            .unwrap();
        app.update();
        assert_eq!(at(&app), (Looking::Carried, Tab::About));
    }
    click(&mut app, |act| *act == Act::Back);
    assert_eq!(at(&app), (making(STICKS), Tab::Used));
    let world = app.world_mut();
    let mut body = world.query_filtered::<&ScrollPosition, With<PageNodes>>();
    assert_eq!(body.single(world).unwrap().0, Vec2::new(0.0, 30.0));
    // Nor does a double click on it click what's in the list.
    let before = second_click::guards(app.world_mut()).len();
    click(&mut app, |act| *act == Act::Back);
    assert_eq!(at(&app), (Looking::Nothing, Tab::About));
    assert_eq!(second_click::guards(app.world_mut()).len(), before + 1);
}

/// What a carried tool is like is by itself, whatever else they carry. What's
/// made of two just alike is told apart by which.
#[test]
fn a_tool_is_by_itself_and_its_parts_told_apart() {
    let pickaxe = |head| {
        let values = [("head", head), ("handle", "fixture:oak")];
        ItemStack::one(state("fixture:pickaxe", &values))
    };
    let (stone, iron) = (pickaxe("fixture:stone"), pickaxe("fixture:iron"));
    let metal = |id: &str, metal: &str| ItemStack::one(state(id, &[("metal", metal)]));
    let chain = || metal("fixture:saw_chain", "fixture:copper");
    let body = metal("fixture:chainsaw_body", "fixture:iron");
    let inventory = holding([stone.clone(), iron, chain(), chain(), body.clone()]);
    let of = |item| {
        let mut all = inventory.entries().iter();
        all.find(|stack| stack.item == item).unwrap().clone()
    };
    let (stone, body) = (of(stone.item), of(body.item));
    let (mut app, _) = app(inventory, GameMode::Survival);
    pick(&mut app, stone);
    let numbers = view(&mut app).numbers.unwrap();
    assert_eq!(numbers.title, "What it's like");
    assert!(numbers.rows.iter().all(|row| row.was.is_none()));

    pick(&mut app, body);
    click(&mut app, |act| {
        matches!(act, Act::Preview(PartsChange::Assemble { .. }))
    });
    let sections = view(&mut app).sections;
    let slots = sections.iter().flat_map(|section| &section.slots);
    let picked: Vec<bool> = slots.map(|slot| slot.slot.selected).collect();
    assert_eq!(picked, [true, false]);
}

/// An open page follows what the player learns and the mode they're in.
#[test]
fn a_page_follows_what_changes_around_it() {
    let log = ItemStack::new(oak("fixture:log"), 2);
    let (mut app, player) = app(holding([log.clone()]), GameMode::Survival);
    app.insert_resource(KnownByServer(Some(default())));
    pick(&mut app, log);
    let tabs = |app: &mut App| view(app).tabs.len();
    assert_eq!(tabs(&mut app), 1);
    app.insert_resource(KnownByServer(Some([PLANKS.to_owned()].into())));
    app.update();
    assert_eq!(tabs(&mut app), 2);
    app.insert_resource(KnownByServer(Some(default())));
    app.update();
    app.world_mut()
        .entity_mut(player)
        .insert(GameMode::Creative);
    app.update();
    assert_eq!(tabs(&mut app), 2);
}

/// A tab whose recipes have all gone leaves what it's of on the page.
#[test]
fn a_tab_with_nothing_left_in_it_closes() {
    let log = ItemStack::new(oak("fixture:log"), 2);
    let (mut app, _) = app(holding([log.clone()]), GameMode::Survival);
    app.insert_resource(KnownByServer(Some([PLANKS.to_owned()].into())));
    pick(&mut app, log);
    click(&mut app, |act| *act == Act::Tab(Tab::Used));
    // By hand, and in an assembler.
    assert_eq!(view(&mut app).recipes.len(), 2);
    app.insert_resource(KnownByServer(Some(default())));
    app.update();
    assert_eq!(at(&app), (Looking::Carried, Tab::About));
    assert!(matches!(view(&mut app).foot, Foot::Carried { .. }));
}

/// Some of what's carried is dropped, one or all.
#[test]
fn one_or_all_are_dropped() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, _) = app(holding([planks.clone()]), GameMode::Survival);
    pick(&mut app, planks.clone());
    let drops = acts(&mut app, |act| matches!(act, Act::Drop(_)));
    for ((entity, _), count) in drops.iter().zip([1, 7]) {
        app.world_mut().trigger(Activate { entity: *entity });
        let asks = ClientMessage::Drop(ItemStack {
            count,
            ..planks.clone()
        });
        assert_eq!(sent(&mut app), [asks]);
    }
    assert_eq!(drops.len(), 2);
}

/// What's clicked after Make isn't its second click, whatever it changes.
#[test]
fn a_click_on_something_else_isnt_makes_second() {
    let planks = ItemStack::new(oak("fixture:planks"), 7);
    let (mut app, _) = app(holding([planks]), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    let before = second_click::guards(app.world_mut()).len();
    click(&mut app, |act| matches!(act, Act::Make(_)));
    click(&mut app, |act| *act == Act::Amount(1));
    app.update();
    assert_eq!(second_click::guards(app.world_mut()).len(), before);
}

/// The second click of a double click on Make doesn't use what the first
/// wouldn't have; as long as it's more of the same, or it's too late to be one,
/// it makes more.
#[test]
fn a_double_click_on_make_uses_nothing_else() {
    let planks = |count| ItemStack::new(oak("fixture:planks"), count);
    let log = ItemStack::new(oak("fixture:log"), 1);
    let soon = Duration::from_millis(100);
    for (left, later, guarded) in [
        (vec![planks(7), log.clone()], soon, false),
        (vec![log.clone()], soon, true),
        (vec![log.clone()], Duration::from_millis(200), false),
    ] {
        let before = holding([planks(2), log.clone()]);
        let (mut app, player) = app(before, GameMode::Survival);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(later));
        pick_recipe(&mut app, STICKS);
        let before = second_click::guards(app.world_mut()).len();
        click(&mut app, |act| matches!(act, Act::Make(_)));
        app.update();
        app.update();
        // As the server does it.
        *app.world_mut().get_mut::<Inventory>(player).unwrap() = holding(left);
        app.update();
        let guards = second_click::guards(app.world_mut()).len();
        assert_eq!(guards > before, guarded);
    }
}

/// What would take the place of something that's worn is beside that, with
/// what'd be lost.
#[test]
fn whats_to_be_worn_is_beside_whats_worn() {
    let pack = ItemStack::one(state("fixture:pack", &[]));
    let flight = ItemStack::one(state("fixture:flight_pack", &[]));
    let (mut app, player) = app(holding([flight.clone()]), GameMode::Survival);
    app.world_mut().entity_mut(player).insert(Worn::default());
    pick(&mut app, flight);
    assert_ne!(
        view(&mut app).numbers.unwrap().title,
        "Beside the Pack you're wearing"
    );
    // Put on while the page is open.
    let worn = Worn([("back".to_owned(), pack)].into());
    app.world_mut().entity_mut(player).insert(worn);
    app.update();
    let numbers = view(&mut app).numbers.unwrap();
    assert_eq!(numbers.title, "Beside the Pack you're wearing");
    let carry = numbers.rows.iter().find(|row| row.now.name == "Carry more");
    let carry = carry.unwrap();
    assert_eq!(
        (carry.was.as_deref(), &*carry.now.text),
        (Some("+100"), "none")
    );
    // In the colour of how that is for the player.
    let theme = UiTheme::default();
    let world = app.world_mut();
    let mut texts = world.query::<(&Text, &TextColor)>();
    for row in &numbers.rows {
        let color = match row.change {
            Change::Better => theme.enough,
            Change::Worse => theme.missing,
            Change::Same => theme.text,
        };
        let drawn = (texts.iter(world)).any(|(text, is)| text.0 == row.now.text && is.0 == color);
        assert!(drawn, "{row:?}");
    }
    for change in [Change::Better, Change::Worse] {
        assert!(numbers.rows.iter().any(|row| row.change == change));
    }
}

/// What can't be put on says why, and its button does nothing.
#[test]
fn what_cant_be_worn_isnt_offered() {
    let content = fixture();
    let pack = ItemStack::one(state("fixture:pack", &[]));
    let flight = ItemStack::one(state("fixture:flight_pack", &[]));
    let stone = content.default_item("fixture:stone").unwrap();
    let most = max_weight(content, &Worn::default());
    let stones = (most / content.item_state(stone).unwrap().weight) as u32 + 1;
    for (count, able) in [(1, true), (stones, false)] {
        let inventory = holding([flight.clone(), ItemStack::new(stone, count)]);
        let (mut app, player) = app(inventory, GameMode::Survival);
        let worn = Worn([("back".to_owned(), pack.clone())].into());
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        // More than that only with the pack that would come off.
        inventory.max_weight = Some(max_weight(content, &worn));
        app.world_mut().entity_mut(player).insert(worn);
        pick(&mut app, flight.clone());
        let (wear, _) = acts(&mut app, |act| matches!(act, Act::Wear(_))).remove(0);
        let disabled = app.world().entity(wear).contains::<InteractionDisabled>();
        assert_eq!(disabled, !able, "{count} stones");
    }
}

/// What's in something is listed on its page.
#[test]
fn a_page_says_whats_inside() {
    let content = fixture();
    let glass = ItemStack::new(content.default_item("fixture:glass").unwrap(), 3);
    let full = defaria_core::testing::crate_of(content, &[glass]);
    let (mut app, _) = app(holding([full.clone()]), GameMode::Survival);
    pick(&mut app, full);
    let inside = view(&mut app).inside;
    assert!(inside.iter().any(|line| line == "  3 Glass"), "{inside:?}");
}

/// Another variant keeps the page where it's scrolled to, so that the next
/// one is still under the pointer.
#[test]
fn another_variant_keeps_the_page_where_it_is() {
    let birch = state("fixture:planks", &[("wood", "fixture:birch")]);
    let planks = [oak("fixture:planks"), birch].map(|item| ItemStack::new(item, 9));
    let (mut app, _) = app(holding(planks), GameMode::Survival);
    pick_recipe(&mut app, STICKS);
    let scroll = |app: &mut App| {
        let world = app.world_mut();
        let mut body = world.query_filtered::<&mut ScrollPosition, With<PageNodes>>();
        let mut body = body.single_mut(world).unwrap();
        std::mem::replace(&mut body.0, Vec2::new(0.0, 40.0))
    };
    scroll(&mut app);
    click(
        &mut app,
        |act| matches!(act, Act::Recipe(id) if id.contains("birch")),
    );
    assert_ne!(view(&mut app).slot.item, Some(oak("fixture:stick")));
    assert_eq!(scroll(&mut app), Vec2::new(0.0, 40.0));
}

/// Recipes that were all shown still are, once Back leads to them again.
#[test]
fn back_leads_to_all_of_them_shown() {
    let stone = fixture().default_item("fixture:stone").unwrap();
    let (mut app, _) = app(holding([ItemStack::new(stone, 3)]), GameMode::Survival);
    pick(&mut app, ItemStack::new(stone, 3));
    click(&mut app, |act| *act == Act::Tab(Tab::Used));
    click(&mut app, |act| matches!(act, Act::Whole(_)));
    let all = view(&mut app).recipes.len();
    click(
        &mut app,
        |act| matches!(act, Act::See(item) if *item != stone),
    );
    click(&mut app, |act| *act == Act::Back);
    assert_eq!(view(&mut app).recipes.len(), all);
}

/// What a recipe leads to in creative is what the catalog's tile shows then.
#[test]
fn the_catalog_shows_what_a_recipe_led_to() {
    let birch = [("wood", "fixture:birch")];
    let log = ItemStack::one(state("fixture:log", &birch));
    let (mut app, _) = app(holding([log.clone()]), GameMode::Creative);
    pick(&mut app, log);
    click(&mut app, |act| *act == Act::Tab(Tab::Used));
    let planks = state("fixture:planks", &birch);
    click(&mut app, |act| *act == Act::See(planks));
    let tile = [oak("fixture:planks"), planks].map(ItemStack::one);
    let picks = app.world().resource::<CatalogPicks>();
    assert_eq!(picks.shown(fixture(), &tile).unwrap().item, planks);
}

/// A second click is ignored on a page that just opened, which the wheel
/// scrolls all the same, and on a part that's looked at, but not on **Back**,
/// for going back twice.
#[test]
fn only_back_is_clicked_twice() {
    let metal = |id: &str, metal: &str| ItemStack::one(state(id, &[("metal", metal)]));
    let saw = [("chain", "fixture:iron"), ("body", "fixture:iron")];
    let saw = ItemStack::one(state("fixture:chainsaw", &saw));
    let inventory = holding([saw, metal("fixture:saw_chain", "fixture:copper")]);
    let saw = inventory.entries()[0].clone();
    let (mut app, _) = app(inventory, GameMode::Creative);
    let new_guards = |app: &mut App| {
        let world = app.world_mut();
        let mut body = world.query_filtered::<Entity, With<PageNodes>>();
        let body = body.single(world).unwrap();
        let mut guards =
            world.query_filtered::<(Entity, &ScrollsFor), With<second_click::SecondClick>>();
        let found: Vec<(Entity, bool)> = (guards.iter(world))
            .map(|(guard, scrolls)| (guard, scrolls.0 == body))
            .collect();
        for (guard, _) in &found {
            world.despawn(*guard);
        }
        found.iter().map(|(_, page)| *page).collect::<Vec<_>>()
    };
    new_guards(&mut app);
    pick(&mut app, saw);
    assert_eq!(new_guards(&mut app), [true]);
    click(&mut app, |act| matches!(act, Act::Preview(_)));
    assert_eq!(new_guards(&mut app), [true]);
    click(&mut app, |act| *act == Act::Tab(Tab::Made));
    click(&mut app, |act| matches!(act, Act::See(_)));
    assert_eq!(new_guards(&mut app), [true]);
    click(&mut app, |act| *act == Act::Back);
    assert_eq!(at(&app).0, Looking::Carried);
    assert!(new_guards(&mut app).is_empty());
}
