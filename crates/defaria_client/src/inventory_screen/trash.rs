//! Trash: destroying the picked item, on purpose. **Trash** at the
//! bottom of a carried item's page opens a small panel over the inventory that says what would
//! go, and only a button there destroys anything:
//!
//! - It's about exactly the copies picked, and as many as there were when
//!   it opened, which its buttons say. More arriving since are kept, and
//!   if there are fewer (or they've changed) it closes: what it says is
//!   no longer so. The server holds to the same.
//! - Of something with things in it (a crate that was taken up), it lists
//!   all of them, those in containers inside it and their fluids too.
//! - **Keep** stands out, Escape does the same, and closing the inventory
//!   closes it too. None of them asks the server for anything.
//! - Clicking twice does no more than once. The panel opens away from the
//!   button that opened it, and what was under it can't be clicked at once
//!   when it closes ([`SecondClick`]), by itself too, just as the player
//!   clicks.
//!
//! The server does the destroying (`defaria_server::inventory::trash`).

use bevy::{picking::events::PointerClick, prelude::*, ui_widgets::Activate};

use super::{
    carried::{PickedItem, amount_text, full_name, picked_stack},
    list::{ListSource, Owner, entry_slot},
    screen::InventoryScreen,
};
use crate::{
    frame::{button_row, dim_label, panel, panel_root},
    net::ToServer,
    ui::{
        DRAG_DISTANCE, OverOtherScreens, Prominent, UiPointer, UiScreen, UiTheme, button,
        contents_lines, fluid_name, format_fluid, item_slot, screen::CloseScreens,
        scroll::ScrollsFor, scroll_panel,
    },
};
use defaria_core::{
    content::Content,
    inventory::{Inventory, ItemStack, model::ItemData, transfer::half},
    net::ClientMessage,
    player::LocalPlayer,
};

pub struct TrashPlugin;

impl Plugin for TrashPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<TrashPrompt>()
            .register_type::<TrashCount>()
            .register_type::<SecondClick>()
            .add_systems(
                Update,
                (close_once_untrue, let_clicks_through).in_set(CloseScreens),
            );
    }
}

/// How tall the list of what's in an item gets before it scrolls.
const INSIDE_HEIGHT: f32 = 200.0;

/// How long after the first click a second one is still part of a double
/// click, in seconds.
pub(super) const DOUBLE_CLICK: f32 = 0.5;

/// The panel asking whether to trash these, on its root: despawning it
/// closes it. It's a child of the inventory screen, and goes with it.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
#[require(UiScreen, OverOtherScreens)]
pub struct TrashPrompt {
    pub stack: ItemStack,
    /// How many of its kind the player had as it opened: as many as the
    /// stack.
    pub of: u32,
}

/// A button of the panel that trashes this many.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct TrashCount(pub u32);

/// Over the whole inventory, unseen, once the panel has closed, or over the
/// page once one has opened or a tool's parts were changed (`page`), for as long as a second click may
/// follow the first, or one meant for what was there still be on its way.
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
pub struct SecondClick {
    timer: Timer,
    /// Only while the pointer stays where it was: moved, it's for something
    /// else.
    still: bool,
    at: Option<Vec2>,
}

/// The button on a carried item's page that opens the panel.
pub fn trash_button(theme: &UiTheme) -> impl Bundle {
    (Name::new("Trash"), button(theme, "Trash"))
}

/// Opens the panel, about all there are of the picked item.
pub fn ask_to_trash(
    _: On<Activate>,
    mut commands: Commands,
    content: Res<Content>,
    theme: Res<UiTheme>,
    picked: Res<PickedItem>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    screen: Option<Single<Entity, With<InventoryScreen>>>,
    prompts: Query<(), With<TrashPrompt>>,
) {
    // One at a time: its buttons are about the only one there is.
    let (Some(inventory), Some(screen), true) = (player, screen, prompts.is_empty()) else {
        return;
    };
    if let Some(stack) = picked_stack(&picked, &inventory) {
        let of = inventory.count_unchanged(stack);
        commands.entity(*screen).with_children(|screen| {
            spawn_prompt(screen, &content, &theme, stack, of);
        });
    }
}

fn spawn_prompt(
    screen: &mut ChildSpawnerCommands,
    content: &Content,
    theme: &UiTheme,
    stack: &ItemStack,
    of: u32,
) {
    let prompt = TrashPrompt {
        stack: stack.clone(),
        of,
    };
    let mut root = screen.spawn((Name::new("Trash prompt"), prompt, panel_root(theme)));
    root.with_children(|root| {
        panel(root, theme, "Trash", auto(), |panel| {
            let about = Node {
                column_gap: px(12),
                align_items: AlignItems::Center,
                ..default()
            };
            panel.spawn(about).with_children(|about| {
                let mine = ListSource::Inventory(Owner::LocalPlayer);
                about.spawn(item_slot(theme, entry_slot(content, mine, stack)));
                let words = Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    ..default()
                };
                about.spawn(words).with_children(|words| {
                    words.spawn((
                        Text::new(full_name(content, stack)),
                        theme.title_font(),
                        TextColor(theme.text),
                    ));
                    words.spawn(dim_label(theme, amount_text(content, stack)));
                });
            });
            for line in also_lost(content, stack) {
                panel.spawn((Text::new(line), theme.text_font(), TextColor(theme.text)));
            }
            let inside = also_inside(content, stack);
            if !inside.is_empty() {
                let list = Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    max_height: px(INSIDE_HEIGHT),
                    row_gap: px(2),
                    ..default()
                };
                let name = Name::new("What's inside");
                scroll_panel(panel, theme, list, 48.0, name, |list| {
                    for line in inside {
                        let text = (Text::new(line), theme.text_font(), TextColor(theme.text));
                        list.spawn((
                            text,
                            Node {
                                flex_shrink: 0.0,
                                ..default()
                            },
                        ));
                    }
                });
            }
            panel.spawn((
                Text::new("What you trash is gone for good."),
                theme.text_font(),
                TextColor(theme.missing),
            ));
            button_row(panel, |row| {
                row.spawn((Name::new("Keep"), Prominent, button(theme, "Keep")))
                    .observe(keep);
                // Huge counts, as creative allows, take a second line.
                let counts = Node {
                    flex_wrap: FlexWrap::Wrap,
                    justify_content: JustifyContent::FlexEnd,
                    column_gap: px(8),
                    row_gap: px(8),
                    ..default()
                };
                row.spawn(counts).with_children(|row| {
                    for count in counts_to_trash(stack.count) {
                        let label = trash_label(stack, count);
                        row.spawn((TrashCount(count), button(theme, label)))
                            .observe(trash);
                    }
                });
            });
        });
    });
}

/// What the button that trashes `count` of `stack` says.
fn trash_label(stack: &ItemStack, count: u32) -> String {
    let about = stack.data.packed.as_ref().map(|packed| &packed.about);
    if about.is_some_and(|about| !about.is_only_sides()) {
        "Trash it and all in it".to_owned()
    } else if stack.count == 1 {
        "Trash it".to_owned()
    } else if count == stack.count {
        format!("Trash all {count}")
    } else {
        format!("Trash {count}")
    }
}

/// How many of `count` the panel offers to trash: one, half and all, each
/// once.
fn counts_to_trash(count: u32) -> Vec<u32> {
    let mut counts = vec![1, half(count), count];
    counts.dedup();
    counts
}

/// Everything in `stack` that goes with it, a line each, if it has
/// something packed in it.
pub fn also_inside(content: &Content, stack: &ItemStack) -> Vec<String> {
    (stack.data.packed.as_ref()).map_or_else(Vec::new, |packed| {
        contents_lines(content, &packed.about, usize::MAX)
    })
}

/// What goes with `stack` that its name doesn't say, a line each.
fn also_lost(content: &Content, stack: &ItemStack) -> Vec<String> {
    // Every field, so whatever items come to hold (other items, say) has
    // to be told of here too.
    let ItemData {
        fluid,
        // Its slot shows how worn it is.
        wear: _,
        // A script's own: what it means only its mod knows. The slot shows
        // the part of it that's the item's `bar`, if it has one.
        table: _,
        // Listed by itself: see `also_inside`.
        packed: _,
        missing,
        // Only which copy it is.
        copy: _,
    } = &stack.data;
    let each = if stack.count == 1 { "it" } else { "each" };
    let fluid = fluid.as_ref().map(|held| {
        let name = fluid_name(content, &held.fluid);
        format!(
            "The {} of {name} in {each} goes too.",
            format_fluid(held.amount)
        )
    });
    let missing = missing
        .as_ref()
        .map(|_| "Its mod isn't loaded. It would work again with it.".to_owned());
    fluid.into_iter().chain(missing).collect()
}

/// Asks the server to trash as many as the button says, and closes the
/// panel.
fn trash(
    click: On<PointerClick>,
    mut commands: Commands,
    buttons: Query<&TrashCount>,
    prompt: Single<(Entity, &TrashPrompt, &ChildOf)>,
    mut to_server: MessageWriter<ToServer>,
) {
    // The left button only (Bevy's buttons take any).
    let (Ok(&TrashCount(count)), PointerButton::Primary) =
        (buttons.get(click.entity), click.button)
    else {
        return;
    };
    let (entity, prompt, screen) = *prompt;
    let stack = ItemStack {
        count,
        ..prompt.stack.clone()
    };
    let of = prompt.of;
    to_server.write(ToServer(ClientMessage::Trash { stack, of }));
    close(&mut commands, entity, screen);
}

/// Closes the panel, trashing nothing.
fn keep(
    click: On<PointerClick>,
    mut commands: Commands,
    prompt: Single<(Entity, &ChildOf), With<TrashPrompt>>,
) {
    if click.button == PointerButton::Primary {
        let (entity, screen) = *prompt;
        close(&mut commands, entity, screen);
    }
}

/// Closes the panel on `screen`, and has a click meant for it, or a second
/// one, do nothing.
fn close(commands: &mut Commands, prompt: Entity, screen: &ChildOf) {
    commands.entity(prompt).try_despawn();
    ignore_second_click(commands, screen.parent(), false, None);
}

/// Has a second click on the inventory `screen`, or one still on its way, do
/// nothing: what it was meant for has changed under it. With `still`, moving
/// the pointer away lets it through at once, as a page that opened has things
/// to click elsewhere. The wheel scrolls `scrolls` all the same.
pub(super) fn ignore_second_click(
    commands: &mut Commands,
    screen: Entity,
    still: bool,
    scrolls: Option<Entity>,
) {
    let over = Node {
        position_type: PositionType::Absolute,
        width: percent(100),
        height: percent(100),
        ..default()
    };
    let timer = Timer::from_seconds(DOUBLE_CLICK, TimerMode::Once);
    // Over the hotbar too, as the panel was.
    let guard = SecondClick {
        timer,
        still,
        at: None,
    };
    let guard = (guard, over, GlobalZIndex(1));
    // The screen may have closed too: a player who dies has nothing left,
    // and gets the death screen.
    commands
        .entity(screen)
        .queue_silenced(move |mut screen: EntityWorldMut| {
            screen.with_children(|screen| {
                let mut guard = screen.spawn(guard);
                if let Some(scrolls) = scrolls {
                    guard.insert(ScrollsFor(scrolls));
                }
            });
        });
}

/// Whether each guard there is goes as the pointer moves, for the tests of
/// what puts them there.
#[cfg(test)]
pub(super) fn guards(world: &mut World) -> Vec<bool> {
    let mut guards = world.query::<&SecondClick>();
    guards.iter(world).map(|guard| guard.still).collect()
}

fn let_clicks_through(
    time: Res<Time>,
    mut commands: Commands,
    pointer: UiPointer,
    mut guards: Query<(Entity, &mut SecondClick)>,
) {
    let now = pointer.position();
    for (entity, mut guard) in &mut guards {
        let from = guard.at.or(now);
        guard.at = from;
        // Before the pointer's first there, no click of its opened anything.
        let moved = (from.zip(now)).is_none_or(|(from, now)| from.distance(now) > DRAG_DISTANCE);
        if guard.timer.tick(time.delta()).is_finished() || (guard.still && moved) {
            commands.entity(entity).try_despawn();
        }
    }
}

/// Closes the panel once the player hasn't all it's about: some were used,
/// or what sets them apart changed.
fn close_once_untrue(
    mut commands: Commands,
    prompts: Query<(Entity, &TrashPrompt, &ChildOf)>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
) {
    for (entity, prompt, screen) in &prompts {
        let has = (player.as_ref()).map_or(0, |inventory| inventory.count_unchanged(&prompt.stack));
        if has < prompt.of {
            close(&mut commands, entity, screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::{ItemState, fixture};

    #[test]
    fn it_offers_one_half_and_all() {
        assert_eq!(counts_to_trash(1), [1]);
        assert_eq!(counts_to_trash(2), [1, 2]);
        assert_eq!(counts_to_trash(3), [1, 2, 3]);
        assert_eq!(counts_to_trash(21), [1, 11, 21]);
    }

    /// The button says that what's in it goes too, unless that's nothing but
    /// how its sides are set.
    #[test]
    fn it_says_whether_theres_something_in_it() {
        use defaria_core::{inventory::packed::About, testing::crate_of};
        let content = fixture();
        let item = |id: &str| content.default_item(id).unwrap();
        let stone = ItemStack::new(item("fixture:stone"), 3);
        assert_eq!(trash_label(&stone, 1), "Trash 1");
        assert_eq!(trash_label(&stone, 3), "Trash all 3");
        assert_eq!(trash_label(&ItemStack::one(stone.item), 1), "Trash it");
        let full = crate_of(content, &[stone]);
        assert_eq!(trash_label(&full, 1), "Trash it and all in it");
        let sides = About {
            sides: true,
            ..About::default()
        };
        let own = About {
            own: true,
            ..sides.clone()
        };
        for (about, label) in [(sides, "Trash it"), (own, "Trash it and all in it")] {
            let mut crate_ = full.clone();
            let packed = crate_.data.packed.as_mut().unwrap();
            std::sync::Arc::make_mut(packed).about = about;
            assert_eq!(trash_label(&crate_, 1), label);
        }
    }

    /// What a bucket holds is said, and that an item no mod defines could
    /// come back; plain items have nothing more to say.
    #[test]
    fn it_says_what_goes_too() {
        let content = fixture();
        let bucket = content.default_item("fixture:bucket").unwrap();
        let mut full = ItemStack {
            item: bucket,
            data: ItemData::holding("fixture:water", 500),
            count: 1,
        };
        assert_eq!(
            also_lost(content, &full),
            ["The 500 L of Water in it goes too."]
        );
        full.count = 3;
        assert_eq!(
            also_lost(content, &full),
            ["The 500 L of Water in each goes too."]
        );
        assert!(also_lost(content, &ItemStack::one(bucket)).is_empty());
        let mut missing = ItemStack::one(ItemState::MISSING);
        missing.data.missing = Some("gone:gem".into());
        assert_eq!(also_lost(content, &missing).len(), 1);
    }

    /// All that's in a crate is listed, with what's in the crates in it and
    /// the water in a bucket there.
    #[test]
    fn it_lists_everything_inside() {
        use defaria_core::testing::crate_of;
        let content = fixture();
        let item = |id: &str| content.default_item(id).unwrap();
        let mut water = ItemStack::one(item("fixture:bucket"));
        water.data = ItemData::holding("fixture:water", 500);
        let inner = crate_of(content, &[ItemStack::new(item("fixture:glass"), 3), water]);
        let outer = crate_of(content, &[inner, ItemStack::new(item("fixture:stone"), 7)]);
        let lines = also_inside(content, &outer);
        assert!(lines[0].starts_with("Holds 12 items"), "{lines:?}");
        for line in [
            "  7 Stone",
            "  3 Glass",
            "  1 Crate",
            "  1 Bucket",
            "  500 L of Water",
        ] {
            assert!(lines.iter().any(|said| said == line), "{line}: {lines:?}");
        }
        assert!(also_lost(content, &outer).is_empty());
        let plain = ItemStack::one(item("fixture:crate"));
        assert!(also_inside(content, &plain).is_empty());
    }

    /// It stays open as more arrive, and closes once there are fewer than
    /// it says or they aren't the same. A click meant for it then does
    /// nothing.
    #[test]
    fn it_closes_once_what_it_says_isnt_so() {
        let content = fixture();
        let bucket = content.default_item("fixture:bucket").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(bucket, 2));
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TrashPlugin));
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let screen = app.world_mut().spawn_empty().id();
        let guards = |app: &mut App| {
            let mut guards = app.world_mut().query::<(&SecondClick, &ChildOf)>();
            let guards = guards.iter(app.world());
            guards.filter(|(_, on)| on.parent() == screen).count()
        };
        let open = |app: &mut App| {
            app.update();
            let mut prompts = app.world_mut().query::<&TrashPrompt>();
            prompts.iter(app.world()).count() == 1
        };
        let prompt = |count| TrashPrompt {
            stack: ItemStack::new(bucket, count),
            of: count,
        };
        app.world_mut().spawn((prompt(2), ChildOf(screen)));
        assert!(open(&mut app));
        assert_eq!(guards(&mut app), 0);
        let carried = |app: &mut App, change: &dyn Fn(&mut Inventory)| {
            change(&mut app.world_mut().get_mut::<Inventory>(player).unwrap());
        };
        carried(&mut app, &|inventory| {
            inventory.add(content, ItemStack::one(bucket));
        });
        assert!(open(&mut app));
        carried(&mut app, &|inventory| {
            assert!(inventory.remove(bucket, 2));
        });
        assert!(!open(&mut app));
        assert_eq!(guards(&mut app), 1);

        app.world_mut().spawn((prompt(1), ChildOf(screen)));
        assert!(open(&mut app));
        carried(&mut app, &|inventory| {
            let water = ItemData::holding("fixture:water", 500);
            assert!(inventory.replace_data(content, &ItemStack::one(bucket), water));
        });
        assert!(!open(&mut app));
    }

    /// The inventory screen can go in the same frame as the panel closes,
    /// as when the player dies.
    #[test]
    fn it_closes_with_the_screen_gone() {
        let mut world = World::new();
        let screen = world.spawn_empty().id();
        let prompt = world.spawn(ChildOf(screen)).id();
        let mut commands = world.commands();
        commands.entity(screen).despawn();
        close(&mut commands, prompt, &ChildOf(screen));
        world.flush();
        assert!(world.get_entity(prompt).is_err());
        assert_eq!(world.query::<&SecondClick>().iter(&world).count(), 0);
    }
}
