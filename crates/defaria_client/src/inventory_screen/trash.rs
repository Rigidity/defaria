//! Trash: destroying the picked item, on purpose. **Trash** in the picked
//! item's row opens a small panel over the inventory that says what would
//! go, and only a button there destroys anything:
//!
//! - It's about exactly the copies picked, and as many as there were when
//!   it opened, which its buttons say. More arriving since are kept, and
//!   if there are fewer (or they've changed) it closes: what it says is
//!   no longer so.
//! - **Keep** stands out, Escape does the same, and closing the inventory
//!   closes it too. None of them asks the server for anything.
//! - The panel opens away from the button that opened it, so clicking that
//!   twice confirms nothing.
//!
//! The server does the destroying (`defaria_server::inventory::trash`).

use bevy::{picking::events::PointerClick, prelude::*, ui_widgets::Activate};

use super::{
    carried::{PickedItem, amount_text, full_name, picked_stack},
    list::{ListSource, Owner, entry_slot},
    screen::InventoryScreen,
};
use crate::{
    frame::{button_row, dim_label, panel},
    net::ToServer,
    ui::{
        OverOtherScreens, Prominent, UiScreen, UiTheme, button, fluid_name, format_fluid,
        item_slot, screen::CloseScreens,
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
            .add_systems(Update, close_once_untrue.in_set(CloseScreens));
    }
}

/// The panel asking whether to trash these, on its root: despawning it
/// closes it. It's a child of the inventory screen, and goes with it.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
#[require(UiScreen, OverOtherScreens)]
pub struct TrashPrompt(pub ItemStack);

/// A button of the panel that trashes this many.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct TrashCount(pub u32);

/// The button in the picked item's row that opens the panel.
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
    // One at a time: the button may have the keyboard still.
    let (Some(inventory), Some(screen), true) = (player, screen, prompts.is_empty()) else {
        return;
    };
    if let Some(stack) = picked_stack(&picked, &inventory) {
        commands.entity(*screen).with_children(|screen| {
            spawn_prompt(screen, &content, &theme, stack);
        });
    }
}

fn spawn_prompt(
    screen: &mut ChildSpawnerCommands,
    content: &Content,
    theme: &UiTheme,
    stack: &ItemStack,
) {
    let root = Node {
        position_type: PositionType::Absolute,
        width: percent(100),
        height: percent(100),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    };
    let mut root = screen.spawn((
        Name::new("Trash prompt"),
        TrashPrompt(stack.clone()),
        root,
        // Over the inventory and the hotbar, which can't be clicked now.
        GlobalZIndex(1),
        BackgroundColor(theme.backdrop),
    ));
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
            panel.spawn((
                Text::new("What you trash is gone for good."),
                theme.text_font(),
                TextColor(theme.missing),
            ));
            button_row(panel, |row| {
                row.spawn((Name::new("Keep"), Prominent, button(theme, "Keep")))
                    .observe(keep);
                let counts = Node {
                    column_gap: px(8),
                    ..default()
                };
                row.spawn(counts).with_children(|row| {
                    for count in counts_to_trash(stack.count) {
                        let label = match count {
                            _ if stack.count == 1 => "Trash it".to_owned(),
                            _ if count == stack.count => format!("Trash all {count}"),
                            _ => format!("Trash {count}"),
                        };
                        row.spawn((TrashCount(count), button(theme, label)))
                            .observe(trash);
                    }
                });
            });
        });
    });
}

/// How many of `count` the panel offers to trash: one, half and all, each
/// once.
fn counts_to_trash(count: u32) -> Vec<u32> {
    let mut counts = vec![1, half(count), count];
    counts.dedup();
    counts
}

/// What goes with `stack` that its name doesn't say, a line each.
fn also_lost(content: &Content, stack: &ItemStack) -> Vec<String> {
    // Every field, so whatever items come to hold (other items, say) has
    // to be told of here too.
    let ItemData {
        fluid,
        // Its slot shows these.
        wear: _,
        table: _,
        missing,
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
    prompt: Single<(Entity, &TrashPrompt)>,
    mut to_server: MessageWriter<ToServer>,
) {
    // The left button only (Bevy's buttons take any).
    let (Ok(&TrashCount(count)), PointerButton::Primary) =
        (buttons.get(click.entity), click.button)
    else {
        return;
    };
    let (entity, TrashPrompt(stack)) = *prompt;
    let stack = stack.clone();
    to_server.write(ToServer(ClientMessage::Trash(ItemStack { count, ..stack })));
    commands.entity(entity).try_despawn();
}

/// Closes the panel, trashing nothing.
fn keep(
    click: On<PointerClick>,
    mut commands: Commands,
    prompt: Single<Entity, With<TrashPrompt>>,
) {
    if click.button == PointerButton::Primary {
        commands.entity(*prompt).try_despawn();
    }
}

/// Closes the panel once the player hasn't all it says: some were used, or
/// what sets them apart changed.
fn close_once_untrue(
    mut commands: Commands,
    prompts: Query<(Entity, &TrashPrompt)>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
) {
    for (entity, TrashPrompt(stack)) in &prompts {
        let has = (player.as_ref()).map_or(0, |inventory| inventory.count_kind(stack));
        if has < stack.count {
            commands.entity(entity).try_despawn();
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

    /// It stays open as more arrive, and closes once there are fewer than
    /// it says or they aren't the same.
    #[test]
    fn it_closes_once_what_it_says_isnt_so() {
        let content = fixture();
        let bucket = content.default_item("fixture:bucket").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::new(bucket, 2));
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TrashPlugin));
        let player = app.world_mut().spawn((LocalPlayer, inventory)).id();
        let open = |app: &mut App| {
            app.update();
            let mut prompts = app.world_mut().query::<&TrashPrompt>();
            prompts.iter(app.world()).count() == 1
        };
        let prompt = TrashPrompt(ItemStack::new(bucket, 2));
        app.world_mut().spawn(prompt.clone());
        assert!(open(&mut app));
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

        app.world_mut().spawn(TrashPrompt(ItemStack::one(bucket)));
        assert!(open(&mut app));
        carried(&mut app, &|inventory| {
            let water = ItemData::holding("fixture:water", 500);
            assert!(inventory.replace_data(content, &ItemStack::one(bucket), water));
        });
        assert!(!open(&mut app));
    }
}
