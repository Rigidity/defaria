//! The hotbar on screen (see `hotbar`), and picking its active slot.
//!
//! - The hotbar keys (1–9 unless rebound) pick the active slot, in game
//!   or in a screen (unless a text field has the keyboard).
//! - The mouse wheel steps through the slots while playing: away from you
//!   is the slot to the left, toward you the one to the right, wrapping.
//! - Each slot has the key that picks it on it.
//! - On its left are the player's stats ([`StatsPod`], which `stats_hud`
//!   fills), and on its right what's in hand and how much of what they can
//!   carry they do ([`HandPod`]).
//! - With a screen open, clicking a slot makes it active and right clicking
//!   clears it. Items are dragged onto slots from the inventory screen, and
//!   slots dragged onto each other (see `inventory_screen::gesture`).

use bevy::{
    input::mouse::{AccumulatedMouseScroll, MouseScrollUnit},
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
    window::PrimaryWindow,
};

use crate::{
    input::actions::Actions,
    readouts::show_line,
    session::GameState,
    ui::bar::DOT,
    ui::format::format_weight,
    ui::slot::{hotbar_fluid, item_slot_hanging, slot_badge, slot_number},
    ui::{Bar, ItemSlot, PointerTravel, UiTheme, line_bar, playing, typing},
};
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    hotbar::{ActiveSlot, HOTBAR_SLOTS, Hotbar, step_slot},
    inventory::Inventory,
    player::LocalPlayer,
    settings::Action,
};

/// Wheel movement in logical pixels (from a touchpad) that counts as one
/// notch.
const PIXELS_PER_STEP: f32 = 40.0;

pub struct HotbarUiPlugin;

impl Plugin for HotbarUiPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(click_slot)
            .add_systems(Startup, spawn_hotbar)
            .add_systems(
                Update,
                (
                    (
                        select_with_keys.run_if(not(typing)),
                        cycle_with_wheel.run_if(playing),
                    )
                        .in_set(HotbarInput),
                    (show_hotbar, show_keys, show_hand).after(HotbarInput),
                    hide_out_of_play,
                ),
            );
    }
}

/// The systems that change the active slot.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HotbarInput;

pub fn select_with_keys(
    actions: Actions,
    mut active: Option<Single<&mut ActiveSlot, With<LocalPlayer>>>,
) {
    if let Some(index) = Action::HOTBAR
        .iter()
        .position(|&action| actions.just_pressed(action))
        && let Some(active) = &mut active
    {
        active.set_if_neq(ActiveSlot(index));
    }
}

fn cycle_with_wheel(
    wheel: Res<AccumulatedMouseScroll>,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    active: Option<Single<&mut ActiveSlot, With<LocalPlayer>>>,
    // Wheel movement not yet a whole step, in steps.
    mut partial: Local<f32>,
) {
    let Some(mut active) = active else {
        return;
    };
    if wheel.delta.y == 0.0 {
        return;
    }
    let notches = match wheel.unit {
        MouseScrollUnit::Line => wheel.delta.y,
        // Touchpads report physical pixels.
        MouseScrollUnit::Pixel => {
            let scale = window.map_or(1.0, |window| window.scale_factor());
            wheel.delta.y / scale / PIXELS_PER_STEP
        }
    };
    *partial += notches;
    let whole = partial.trunc();
    *partial -= whole;
    if whole != 0.0 {
        // Turning away from you (positive) moves left.
        active.0 = step_slot(active.0, -whole as i32);
    }
}

/// One slot of the hotbar on screen: the local player's hotbar slot
/// `index`.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct HotbarSlot(pub usize);

/// The key that picks a slot, on a badge across from the moon.
#[derive(Component, Debug, Clone, Copy)]
struct SlotKey(usize);

/// From the bottom of the window to the hotbar, in logical pixels.
pub const BOTTOM: f32 = 12.0;
/// Between two slots, joined by a line, and between the hotbar and the pods
/// beside it.
const SLOT_GAP: f32 = 8.0;
const POD_GAP: f32 = 20.0;
/// How far a slot's key and count hang past its corners, half way to the next
/// slot, so they cover little of its icon.
const BADGE_OUT: f32 = SLOT_GAP / 2.0;
/// How wide a pod beside the hotbar is at least, and the line of a number
/// in one.
const POD_WIDTH: f32 = 240.0;
const POD_LINE: f32 = 96.0;

/// How much of the bottom of the window the hotbar takes up, in logical
/// pixels, so screens can leave it uncovered.
pub fn hotbar_height(theme: &UiTheme) -> f32 {
    BOTTOM + theme.slot_size
}

/// The pod left of the hotbar, for the player's stats (`stats_hud`), which
/// fills it a [`pod_line`] at a time and hides it when there are none to
/// show. More than two grow it upward.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct StatsPod;

/// The pod right of the hotbar: the name of what's in hand, and in survival
/// how much the player carries.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct HandPod;

/// What a [`HandPod`] says.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum HandText {
    Name,
    Load,
}

/// The [`HandPod`]'s line of how much the player carries, and its bar.
#[derive(Component, Debug, Clone, Copy)]
struct LoadLine;
#[derive(Component, Debug, Clone, Copy)]
struct LoadBar;

/// A pod beside the hotbar, as tall as it, hidden.
fn pod(theme: &UiTheme) -> impl Bundle {
    (
        Node {
            min_width: px(POD_WIDTH),
            min_height: px(theme.slot_size),
            padding: UiRect::axes(px(16), px(4)),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            row_gap: px(2),
            border_radius: BorderRadius::all(px(theme.slot_size / 2.0)),
            display: Display::None,
            ..default()
        },
        BackgroundColor(theme.pod),
        Pickable::IGNORE,
    )
}

/// A line of a pod: a name, `bar`, and a number, which are `named`, `barred`
/// and `numbered` besides.
pub fn pod_line(
    line: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    name: &str,
    bar: Bar,
    (named, barred, numbered): (impl Bundle, impl Bundle, impl Bundle),
) {
    let text = |text: &str| {
        (
            Text::new(text),
            TextLayout::no_wrap(),
            theme.text_font(),
            TextColor(theme.text),
            Pickable::IGNORE,
        )
    };
    line.spawn((named, text(name)));
    line.spawn((
        Node {
            // The dot reaches past either end of its line.
            margin: UiRect::horizontal(px(DOT)),
            ..default()
        },
        Pickable::IGNORE,
        children![(barred, line_bar(theme, bar, px(POD_LINE)), Pickable::IGNORE)],
    ));
    line.spawn((
        Node {
            min_width: px(34),
            justify_content: JustifyContent::FlexEnd,
            ..default()
        },
        Pickable::IGNORE,
        children![(numbered, text(""))],
    ));
}

/// The row a [`pod_line`] goes in: its name on the left, the rest on the
/// right, under the other lines'.
pub fn pod_row() -> Node {
    Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::SpaceBetween,
        ..default()
    }
}

/// The hotbar's root node.
#[derive(Component, Debug, Clone, Copy)]
pub struct HotbarRoot;

/// The hotbar shows only while playing a world, not in the menus.
fn hide_out_of_play(
    state: Option<Res<State<GameState>>>,
    mut roots: Query<&mut Visibility, With<HotbarRoot>>,
) {
    let wanted = match state.map(|state| *state.get()) {
        Some(GameState::Menu) => Visibility::Hidden,
        _ => Visibility::Inherited,
    };
    for mut visibility in &mut roots {
        visibility.set_if_neq(wanted);
    }
}

fn spawn_hotbar(mut commands: Commands, theme: Res<UiTheme>) {
    // As wide as each other, so the hotbar's in the middle between them.
    let side = |justify_content| {
        (
            Node {
                flex_basis: px(0),
                flex_grow: 1.0,
                justify_content,
                align_items: AlignItems::FlexEnd,
                ..default()
            },
            Pickable::IGNORE,
        )
    };
    commands
        .spawn((
            Name::new("Hotbar"),
            HotbarRoot,
            Node {
                position_type: PositionType::Absolute,
                bottom: px(BOTTOM),
                width: percent(100),
                align_items: AlignItems::FlexEnd,
                column_gap: px(POD_GAP),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|root| {
            root.spawn(side(JustifyContent::FlexEnd))
                .with_child((StatsPod, pod(&theme)));
            root.spawn((
                Node {
                    align_items: AlignItems::Center,
                    ..default()
                },
                // A drag let go between two slots isn't thrown.
                crate::inventory_screen::gesture::ThrowsOutside,
            ))
            .with_children(|bar| {
                for index in 0..HOTBAR_SLOTS {
                    if index > 0 {
                        bar.spawn((
                            Node {
                                width: px(SLOT_GAP),
                                height: px(theme.slot_border),
                                ..default()
                            },
                            BackgroundColor(theme.slot_edge),
                        ));
                    }
                    // Slots are see-through, for a panel's sake: over the
                    // world they have something dark behind them.
                    bar.spawn((
                        Node {
                            border_radius: BorderRadius::MAX,
                            ..default()
                        },
                        BackgroundColor(theme.pod),
                    ))
                    .with_children(|back| {
                        let slot = item_slot_hanging(&theme, ItemSlot::default(), BADGE_OUT);
                        back.spawn((HotbarSlot(index), slot))
                            .with_child(slot_key(&theme, index));
                    });
                }
            });
            root.spawn(side(JustifyContent::FlexStart))
                .with_children(|side| {
                    side.spawn((HandPod, pod(&theme)))
                        .with_children(|pod| fill_hand_pod(pod, &theme));
                });
        });
}

fn slot_key(theme: &UiTheme, index: usize) -> impl Bundle {
    let at = UiRect {
        left: px(-theme.slot_border - BADGE_OUT),
        top: px(-theme.slot_border - BADGE_OUT),
        ..UiRect::all(auto())
    };
    slot_badge(theme, at, SlotKey(index), "", theme.text_dim)
}

fn fill_hand_pod(pod: &mut ChildSpawnerCommands, theme: &UiTheme) {
    pod.spawn((
        HandText::Name,
        Text::default(),
        TextLayout::no_wrap(),
        theme.title_font(),
        TextColor(theme.text),
        Pickable::IGNORE,
    ));
    pod.spawn((LoadLine, pod_row(), Pickable::IGNORE))
        .with_children(|line| {
            let empty = Bar {
                fraction: 0.0,
                color: theme.text,
                vertical: false,
            };
            pod_line(line, theme, "Load", empty, ((), LoadBar, HandText::Load));
        });
}

/// Left click makes the slot active; right click clears it. On the click,
/// not the press, and not at the end of a drag, so dragging a slot doesn't
/// do either.
fn click_slot(
    click: On<PointerClick>,
    travel: Res<PointerTravel>,
    slots: Query<&HotbarSlot>,
    player: Option<Single<(&mut Hotbar, &mut ActiveSlot), With<LocalPlayer>>>,
) {
    let (Ok(&HotbarSlot(index)), Some(player)) = (slots.get(click.entity), player) else {
        return;
    };
    if !travel.is_click(click.button) {
        return;
    }
    let (mut hotbar, mut active) = player.into_inner();
    if click.button == PointerButton::Primary {
        active.set_if_neq(ActiveSlot(index));
    } else if click.button == PointerButton::Secondary {
        hotbar.assign(index, None);
    }
}

/// Each slot's item, how many the player has (dimmed at none), and which
/// is active.
fn show_hotbar(
    player: Option<
        Single<
            (
                Ref<Hotbar>,
                Ref<Inventory>,
                Ref<ActiveSlot>,
                Option<Ref<GameMode>>,
            ),
            With<LocalPlayer>,
        >,
    >,
    mut slots: Query<(&HotbarSlot, &mut ItemSlot)>,
    content: Res<Content>,
) {
    let Some(player) = player else {
        return;
    };
    let (hotbar, inventory, active, mode) = player.into_inner();
    // In creative (the default) there's always more: nothing dims.
    let creative = mode.as_ref().is_none_or(|mode| mode.is_creative());
    let changed = hotbar.is_changed()
        || inventory.is_changed()
        || active.is_changed()
        || mode.is_some_and(|mode| mode.is_changed());
    for (&HotbarSlot(index), mut slot) in &mut slots {
        if !changed && !slot.is_added() {
            continue;
        }
        let item = hotbar.0[index];
        let count = hotbar.count(index, &inventory);
        let in_hand = hotbar.held(ActiveSlot(index), &inventory);
        slot.set_if_neq(ItemSlot {
            item,
            count,
            selected: index == active.0,
            dimmed: item.is_some() && count == 0 && !creative,
            faded: false,
            refuses: false,
            packed: in_hand.and_then(|stack| stack.data.packed.clone()),
            missing: None,
            note: None,
            explained: false,
            slot_limit: None,
            fluid: item.and_then(|item| hotbar_fluid(&content, &inventory, item)),
            // The copy in hand's.
            durability: in_hand
                .and_then(|stack| defaria_core::durability::durability(&content, stack)),
            number: in_hand.and_then(|stack| slot_number(&content, stack)),
        });
    }
}

/// Each slot has the key that picks it, where that's short enough to fit.
fn show_keys(actions: Actions, mut keys: Query<(&SlotKey, &mut Text)>) {
    for (&SlotKey(index), mut text) in &mut keys {
        let mut label = actions.binding(Action::HOTBAR[index]).label();
        if label.chars().count() > 1 {
            label.clear();
        }
        if text.0 != label {
            text.0 = label;
        }
    }
}

/// What's in hand, and how much the player carries of what they can.
fn show_hand(
    player: Option<Single<(&Hotbar, &ActiveSlot, &Inventory), With<LocalPlayer>>>,
    content: Res<Content>,
    mut pods: Query<&mut Node, With<HandPod>>,
    mut lines: Query<&mut Node, (With<LoadLine>, Without<HandPod>)>,
    mut bars: Query<&mut Bar, With<LoadBar>>,
    mut texts: Query<(&HandText, &mut Text)>,
) {
    let (name, load) = match player {
        Some(player) => {
            let (hotbar, active, inventory) = player.into_inner();
            let name = (hotbar.item(*active)).and_then(|item| content.item_name(item));
            let load = (inventory.max_weight).map(|max| (inventory.weight(&content), max));
            (name.unwrap_or_default(), load)
        }
        None => ("", None),
    };
    for mut pod in &mut pods {
        show_line(&mut pod, !name.is_empty() || load.is_some());
    }
    for mut line in &mut lines {
        show_line(&mut line, load.is_some());
    }
    let (weight, max) = load.unwrap_or((0.0, 1.0));
    for mut bar in &mut bars {
        let fraction = weight / max;
        if bar.fraction != fraction {
            bar.fraction = fraction;
        }
    }
    for (which, mut text) in &mut texts {
        let said = match which {
            HandText::Name => name.to_owned(),
            HandText::Load => format_weight(weight),
        };
        if text.0 != said {
            text.0 = said;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::PlayerSettings;
    use bevy::time::TimeUpdateStrategy;
    use defaria_core::{
        content::fixture,
        inventory::{ItemStack, player::new_player},
        settings::Binding,
    };
    use std::time::Duration;

    /// The hotbar, with a local player who's a new player.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .init_resource::<UiTheme>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_plugins((defaria_core::hotbar::HotbarPlugin, HotbarUiPlugin));
        let (inventory, hotbar) = new_player(fixture());
        app.world_mut()
            // In survival, where a slot whose item ran out dims.
            .spawn((
                LocalPlayer,
                inventory,
                hotbar,
                ActiveSlot::default(),
                GameMode::Survival,
            ));
        app.update();
        app
    }

    fn player(app: &mut App) -> (Inventory, ActiveSlot) {
        let mut players = app
            .world_mut()
            .query_filtered::<(&Inventory, &ActiveSlot), With<LocalPlayer>>();
        let (inventory, active) = players.single(app.world()).unwrap();
        (inventory.clone(), *active)
    }

    fn player_mut(app: &mut App) -> (Mut<'_, Inventory>, Mut<'_, Hotbar>) {
        let mut players = app
            .world_mut()
            .query_filtered::<(&mut Inventory, &mut Hotbar), With<LocalPlayer>>();
        players.single_mut(app.world_mut()).unwrap()
    }

    fn set_active(app: &mut App, slot: usize) {
        let mut players = app
            .world_mut()
            .query_filtered::<&mut ActiveSlot, With<LocalPlayer>>();
        players.single_mut(app.world_mut()).unwrap().0 = slot;
    }

    fn active(app: &mut App) -> usize {
        player(app).1.0
    }

    const STARTING_COUNT_FOR_TESTS: u32 = defaria_core::testing::KIT_COUNT;

    fn turn(app: &mut App, unit: MouseScrollUnit, y: f32) {
        app.insert_resource(AccumulatedMouseScroll {
            unit,
            delta: Vec2::new(0.0, y),
        });
        app.update();
        app.insert_resource(AccumulatedMouseScroll::default());
    }

    #[test]
    fn number_keys_pick_the_slot() {
        let mut app = app();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Digit7);
        app.update();
        assert_eq!(active(&mut app), 6);
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release_all();
        keys.clear();
        keys.press(KeyCode::Digit1);
        app.update();
        assert_eq!(active(&mut app), 0);
    }

    #[test]
    fn the_wheel_steps_through_the_slots_and_wraps() {
        let mut app = app();
        turn(&mut app, MouseScrollUnit::Line, -1.0);
        assert_eq!(active(&mut app), 1);
        turn(&mut app, MouseScrollUnit::Line, 3.0);
        assert_eq!(active(&mut app), 7);
        // A touchpad's pixels add up to whole steps.
        for _ in 0..3 {
            turn(&mut app, MouseScrollUnit::Pixel, -15.0);
        }
        assert_eq!(active(&mut app), 8);
        turn(&mut app, MouseScrollUnit::Line, -1.0);
        assert_eq!(active(&mut app), 0);
    }

    #[test]
    fn the_slots_show_the_hotbar_and_the_active_slot() {
        let mut app = app();
        let content = fixture();
        let (dirt, lamp) = (
            defaria_core::content::dirt_item(),
            content.default_item("fixture:lamp").unwrap(),
        );
        {
            let (mut inventory, mut hotbar) = player_mut(&mut app);
            // Dirt moves to slot 5, from slot 2.
            hotbar.assign(4, Some(dirt));
            inventory.add(content, ItemStack::new(dirt, 7));
            // The lamps run out.
            inventory.remove(lamp, STARTING_COUNT_FOR_TESTS);
        }
        set_active(&mut app, 4);
        app.update();
        let mut slots = app.world_mut().query::<(&HotbarSlot, &ItemSlot)>();
        let shown: Vec<_> = slots
            .iter(app.world())
            .filter(|(slot, _)| [0, 1, 4, 7].contains(&slot.0))
            .map(|(slot, item)| (slot.0, item.clone()))
            .collect();
        assert!(shown.contains(&(
            4,
            ItemSlot {
                item: Some(dirt),
                count: STARTING_COUNT_FOR_TESTS + 7,
                selected: true,
                dimmed: false,
                faded: false,
                refuses: false,
                packed: None,
                missing: None,
                note: None,
                explained: false,
                slot_limit: None,
                fluid: None,
                durability: None,
                number: None,
            }
        )));
        let stone = content.default_item("fixture:stone").unwrap();
        assert!(shown.contains(&(
            0,
            ItemSlot {
                item: Some(stone),
                count: STARTING_COUNT_FOR_TESTS,
                selected: false,
                dimmed: false,
                faded: false,
                refuses: false,
                packed: None,
                missing: None,
                note: None,
                explained: false,
                slot_limit: None,
                fluid: None,
                durability: None,
                number: None,
            }
        )));
        // Each kind is in one slot at most: slot 2 lost the dirt.
        assert!(shown.contains(&(1, ItemSlot::default())));
        // Out of lamps: still there, dimmed at 0.
        assert!(shown.contains(&(
            7,
            ItemSlot {
                item: Some(lamp),
                count: 0,
                selected: false,
                dimmed: true,
                faded: false,
                refuses: false,
                packed: None,
                missing: None,
                note: None,
                explained: false,
                slot_limit: None,
                fluid: None,
                durability: None,
                number: None,
            }
        )));
    }

    /// Two entities carry different hotbars; the hotbar shows the local
    /// player's, and the number keys pick the local player's slot.
    #[test]
    fn the_hotbar_is_the_local_players() {
        let mut app = app();
        let lamp = fixture().default_item("fixture:lamp").unwrap();
        let mut other = Hotbar::default();
        other.assign(0, Some(lamp));
        let mob = app
            .world_mut()
            .spawn((Inventory::new(), other, ActiveSlot(3)))
            .id();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Digit2);
        app.update();
        assert_eq!(active(&mut app), 1);
        assert_eq!(app.world().get::<ActiveSlot>(mob), Some(&ActiveSlot(3)));
        let mut slots = app.world_mut().query::<(&HotbarSlot, &ItemSlot)>();
        let first = slots
            .iter(app.world())
            .find(|(slot, _)| slot.0 == 0)
            .unwrap()
            .1
            .item;
        assert_eq!(first, fixture().default_item("fixture:stone"));
    }

    /// The pod says what's in hand, and in survival how much is carried of
    /// what can be; with nothing to say, it's gone.
    #[test]
    fn the_pod_says_whats_in_hand_and_the_load() {
        let mut app = app();
        let said = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let shows = |node: &Node| node.display != Display::None;
            let pod = (world.query_filtered::<&Node, With<HandPod>>()).single(world);
            let pod = shows(pod.unwrap());
            let line = (world.query_filtered::<&Node, With<LoadLine>>()).single(world);
            let line = shows(line.unwrap());
            let bar = (world.query_filtered::<&Bar, With<LoadBar>>()).single(world);
            let bar = bar.unwrap().fraction;
            let mut texts = world.query::<(&HandText, &Text)>();
            let text = |which| {
                let (_, text) = (texts.iter(world)).find(|(at, _)| **at == which).unwrap();
                text.0.clone()
            };
            let texts = [HandText::Name, HandText::Load].map(text);
            (pod, texts, line.then_some(bar))
        };
        set_active(&mut app, 5);
        let (pod, [name, _], load) = said(&mut app);
        assert!(pod);
        assert_eq!((name.as_str(), load), ("Oak Log", None));

        let content = fixture();
        let (mut inventory, mut hotbar) = player_mut(&mut app);
        let weight = inventory.weight(content);
        inventory.max_weight = Some(weight * 4.0);
        hotbar.assign(5, None);
        let (pod, [name, load], bar) = said(&mut app);
        assert!(pod);
        assert_eq!((name.as_str(), load), ("", format_weight(weight)));
        assert!((bar.unwrap() - 0.25).abs() < 1e-6);

        player_mut(&mut app).0.max_weight = None;
        assert!(!said(&mut app).0);
    }

    /// Each slot has the key bound to it, unless its name's too long to fit.
    #[test]
    fn the_slots_say_their_keys() {
        let mut app = app();
        let keys = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let mut keys: Vec<_> = (world.query::<(&SlotKey, &Text)>().iter(world))
                .map(|(key, text)| (key.0, text.0.clone()))
                .collect();
            keys.sort();
            keys.into_iter().map(|(_, key)| key).collect::<Vec<_>>()
        };
        assert_eq!(keys(&mut app).concat(), "123456789");
        let mut settings = PlayerSettings::default();
        let bindings = &mut settings.0.bindings;
        bindings.set(Action::HOTBAR[0], Binding::Key(KeyCode::KeyZ));
        bindings.set(Action::HOTBAR[1], Binding::Mouse(MouseButton::Back));
        app.insert_resource(settings);
        assert_eq!(keys(&mut app)[..3], ["Z", "", "3"]);
    }

    /// Touchpad pixels are physical: on a window at scale 2, a step takes
    /// twice as many of them.
    #[test]
    fn touchpad_steps_are_in_logical_pixels() {
        let mut app = app();
        let mut resolution = bevy::window::WindowResolution::default();
        resolution.set_scale_factor_override(Some(2.0));
        app.world_mut().spawn((
            Window {
                resolution,
                ..default()
            },
            PrimaryWindow,
        ));
        turn(&mut app, MouseScrollUnit::Pixel, -PIXELS_PER_STEP);
        assert_eq!(active(&mut app), 0);
        turn(&mut app, MouseScrollUnit::Pixel, -PIXELS_PER_STEP);
        assert_eq!(active(&mut app), 1);
    }

    #[test]
    fn step_slot_wraps_both_ways() {
        assert_eq!(step_slot(0, -1), 8);
        assert_eq!(step_slot(8, 1), 0);
        assert_eq!(step_slot(3, 20), 5);
    }
}
