//! Machine screens: using (right clicking) a machine opens a screen laid
//! out from its definition, so every mod's machine gets one without
//! writing UI.
//!
//! - **Opening:** right click on a machine with slots, tanks or recipes
//!   opens its screen, instead of placing the held block against it (its
//!   step of a use, [`UseStep::Screen`]). With Shift held, right click
//!   places as usual.
//!   A machine with only an energy buffer (a lamp, a battery) has nothing
//!   to do on a screen, so blocks place against it as against any other.
//! - **Closing:** E or Escape, as the inventory; and on its own when the
//!   machine's block entity goes, because the machine was broken (or
//!   replaced by another block) or its chunk unloaded.
//! - **Layout:** in the frame every menu opens in ([`crate::frame`]), the
//!   machine on the right: a row of its slot groups (a recipe machine's
//!   inputs, then its progress and status, then its outputs and any other
//!   groups) and a bar per tank in its fluid's color, each named (its
//!   `label`, or its name in title case), then a line of its energy, and
//!   at the bottom what its script says it's doing. On the
//!   left, what the player carries, as the inventory screen shows it,
//!   with what the machine won't take dim. A recipe machine lists what it
//!   makes under its parts ([`makes`]). A
//!   slot group of more than four is a square-ish grid (nine is three by
//!   three). A machine too wide for its half wraps its parts onto more
//!   lines, and they scroll if they're then too tall.
//! - **Live:** slots, bars and status follow the machine every frame
//!   while it's open.
//! - **Moving items:** as in the inventory (see `inventory::gesture`):
//!   left click on an entry of the player's inventory moves one into the
//!   machine's input groups, Shift moves them all, right click half;
//!   dragging from the pack or hotbar moves them all (half with the right
//!   button), into the slot group it's dropped on first, if it's dropped
//!   on a slot (any group but a recipe machine's outputs). The same clicks on a machine's slot move its items to the
//!   player. Moves never make or lose items, and keep to the player's
//!   weight limit and the slots' sizes ([`super::exchange`]). Buttons
//!   take all of a slot group ([`moving`]), and what a recipe takes goes in
//!   with a click on it ([`makes`]).

pub mod makes;
pub mod moving;
pub mod sides;

use bevy::{
    picking::{events::PointerClick, pointer::PointerButton},
    prelude::*,
};

use crate::{
    frame::{FrameTitle, RIGHT_COLUMNS, frame, frame_root},
    input::actions::Actions,
    inventory_screen::{
        carried::{ItemUse, carried},
        crafting::seconds,
        gesture::amount_of as amount,
        list::EntryClicks,
        screen::rule,
    },
    net::{FromServer, ToServer},
    ui::format::{format_energy, format_weights_apart},
    ui::slot::{slot_fluid, slot_number},
    ui::{
        Bar, ItemSlot, NO_FLUID, PointerTravel, Tooltip, UiScreen, UiTheme, bar, bar::DOT,
        fluid_color, fluid_name, format_fluid, item_slot, line_bar, screen::CloseScreens,
        scroll::Scrollable, scroll_panel, typing,
    },
};
use defaria_core::{
    content::{BlockState, Content, Direction, Machine},
    game_mode::item_for_block,
    inventory::{Inventory, ItemStack},
    looked_at::power_role,
    machine::{
        Burning, EnergyBuffer, MachineActive, MachineSpeed, MachineStatus, Slots, Tanks,
        exchange::input_groups,
    },
    net::{ClientMessage, MachineContents, ServerMessage, Transfer},
    network::TICKS_PER_SECOND,
    player::LocalPlayer,
    recipe::{RecipeProgress, RecipeStatus},
    settings::Action,
};

/// Slot groups up to this size are one row; bigger ones are square-ish.
pub const GROUP_ROW: usize = 4;
/// The most slots in a row of a slot group; more wrap.
pub const GROUP_COLUMNS: usize = RIGHT_COLUMNS;
/// The most rows a slot group shows at once (more scroll).
pub const MACHINE_ROWS: f32 = 8.0;
/// How wide a tank's or the fuel's bar is, in logical pixels.
pub const LEVEL_WIDTH: f32 = 24.0;
/// The recipe progress bar, in logical pixels.
pub const PROGRESS_WIDTH: f32 = 112.0;

pub struct MachineScreenPlugin;

impl Plugin for MachineScreenPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<MachineScreen>()
            .register_type::<MachineSlot>()
            .register_type::<TankBar>()
            .register_type::<EnergyBar>()
            .register_type::<ProgressBar>()
            .register_type::<BurnBar>()
            .add_plugins((
                makes::MakesPlugin,
                moving::MovingPlugin,
                sides::SideScreenPlugin,
            ))
            .add_observer(click_machine_slot)
            .add_observer(click_player_entry)
            .add_observer(tell_the_server_it_closed)
            .add_systems(
                Update,
                (
                    // The view a screen opens with is there for its contents.
                    (
                        open_machine_screen,
                        show_machine_contents,
                        close_on_server::<MachineScreen>.in_set(CloseScreens),
                    )
                        .chain(),
                    close_machine_screen
                        .run_if(not(typing))
                        .in_set(CloseScreens),
                    (
                        show_slots,
                        show_tanks,
                        show_energy,
                        show_progress,
                        show_burning,
                        show_script_status,
                    ),
                )
                    .chain(),
            );
    }
}

/// A machine screen's root: the machine it shows. Despawning it closes the
/// screen.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq)]
#[reflect(Component)]
#[require(UiScreen)]
pub struct MachineScreen {
    /// What the server sends of the machine: a [`MachineView`].
    pub machine: Entity,
    pub pos: IVec3,
    /// The machine's state when the screen opened, for its definition
    /// (which a block's states share).
    pub state: BlockState,
}

/// One of the machine's slots on its screen: slot `index` of its slot
/// group `group`, indices into [`Slots`].
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct MachineSlot {
    pub group: usize,
    pub index: usize,
}

/// The bar of the machine's tank with this index into [`Tanks`].
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct TankBar(pub usize);

/// The bar of the machine's energy buffer.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct EnergyBar;

/// The bar of the machine's recipe progress.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct ProgressBar;

/// The bar of the fuel a machine is burning: how much is left.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct BurnBar;

/// The numbers under the fuel's bar: the seconds left.
#[derive(Component, Debug, Clone, Copy)]
pub struct BurnText;

/// The numbers under a tank's bar: what it holds, of how much.
#[derive(Component, Debug, Clone, Copy)]
pub struct TankText(usize);

/// The numbers beside the energy bar.
#[derive(Component, Debug, Clone, Copy)]
pub struct EnergyText;

/// The line under the progress bar saying what the machine is doing.
#[derive(Component, Debug, Clone, Copy)]
pub struct StatusText;

/// The line under the machine's parts saying what its script says it's
/// doing ([`MachineStatus`]).
#[derive(Component, Debug, Clone, Copy)]
pub struct ScriptStatusText;

/// The machine's half of the screen, where the player's items are dropped.
#[derive(Component, Debug, Clone, Copy)]
pub struct MachinePanel;

/// The machine's parts, at the top of its half: they scroll if they don't
/// fit.
#[derive(Component, Debug, Clone, Copy)]
pub struct MachineParts;

/// On the player's inventory list in a machine screen: clicks send its
/// items to the machine.
#[derive(Component, Debug, Clone, Copy)]
pub struct SendsToMachine;

/// The client's copy of the machine whose screen is open: the parts the
/// server sends of it ([`Slots`], [`Tanks`], [`EnergyBuffer`],
/// [`RecipeProgress`], [`MachineActive`], [`Burning`],
/// [`MachineStatus`], [`MachineSpeed`]), as it sends them.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct MachineView;

/// A slow frame can receive several opens before deferred spawns run.
/// Only the last screen is still open on the server.
pub(crate) fn last_open(
    messages: &mut MessageReader<FromServer>,
) -> Option<(IVec3, BlockState, Option<Direction>)> {
    messages
        .read()
        .filter_map(|FromServer(msg)| match msg {
            ServerMessage::OpenScreen { pos, state, side } => Some((*pos, *state, *side)),
            _ => None,
        })
        .last()
}

/// Opens the screen of the machine the server says the local player used
/// (`defaria_server::server` claims the use).
pub fn open_machine_screen(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    open: Query<Entity, With<MachineScreen>>,
    actions: Actions,
) {
    let Some((pos, state, side)) = last_open(&mut messages) else {
        return;
    };
    for screen in &open {
        // Replaced, not closed: the server's sending the new one.
        // Escape may close it this frame too.
        let mut screen = commands.entity(screen);
        screen.try_insert(Replaced).try_despawn();
    }
    if side.is_some() || content.is_launch_control(state) {
        return;
    }
    let view = commands
        .spawn((Name::new("Machine view"), MachineView))
        .id();
    let screen = MachineScreen {
        machine: view,
        pos,
        state,
    };
    let key = actions.binding(Action::Inventory).label();
    spawn_machine_screen(&mut commands, &theme, &content, screen, key);
}

/// Puts what the server sends of the open machine on its view.
pub fn show_machine_contents(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    views: Query<Entity, With<MachineView>>,
) {
    for FromServer(message) in messages.read() {
        let ServerMessage::MachineContents(contents) = message else {
            continue;
        };
        let MachineContents {
            slots,
            tanks,
            energy,
            progress,
            active,
            burning,
            status,
            speed,
        } = contents.clone();
        for view in &views {
            let mut view = commands.entity(view);
            match slots.clone() {
                Some(slots) => view.insert(slots),
                None => view.remove::<Slots>(),
            };
            match tanks.clone() {
                Some(tanks) => view.insert(tanks),
                None => view.remove::<Tanks>(),
            };
            match energy {
                Some(energy) => view.insert(energy),
                None => view.remove::<EnergyBuffer>(),
            };
            match progress.clone() {
                Some(progress) => view.insert(progress),
                None => view.remove::<RecipeProgress>(),
            };
            match active {
                Some(active) => view.insert(active),
                None => view.remove::<MachineActive>(),
            };
            match burning.clone() {
                Some(burning) => view.insert(burning),
                None => view.remove::<Burning>(),
            };
            match status.clone() {
                Some(status) => view.insert(status),
                None => view.remove::<MachineStatus>(),
            };
            match speed {
                Some(speed) => view.insert(speed),
                None => view.remove::<MachineSpeed>(),
            };
        }
    }
}

/// The screen (a machine's, or a ship's) closes when the server says so:
/// what it's of went, or the player did, to another planet. One opened
/// since stays open.
pub fn close_on_server<Screen: Component>(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    screens: Query<Entity, With<Screen>>,
) {
    let close = (messages.read())
        .filter_map(|FromServer(message)| match message {
            ServerMessage::OpenScreen { .. } => Some(false),
            ServerMessage::CloseScreen | ServerMessage::Planet { .. } => Some(true),
            _ => None,
        })
        .last();
    if close == Some(true) {
        for screen in &screens {
            commands.entity(screen).try_despawn();
        }
    }
}

/// The inventory key (E unless rebound) closes the screen, as it does
/// the inventory.
pub fn close_machine_screen(
    mut commands: Commands,
    actions: Actions,
    screens: Query<Entity, With<MachineScreen>>,
) {
    if actions.just_pressed(Action::Inventory) {
        for root in &screens {
            // Escape may close it this frame too.
            commands.entity(root).try_despawn();
        }
    }
}

/// A screen despawned because another machine's (or the same one's
/// again) is opening in its place.
#[derive(Component, Debug, Clone, Copy)]
pub struct Replaced;

/// However the screen closed, its view goes, and unless another took its
/// place, the server stops sending the machine.
fn tell_the_server_it_closed(
    closed: On<Remove<MachineScreen>>,
    mut commands: Commands,
    screens: Query<(&MachineScreen, Has<Replaced>)>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok((screen, replaced)) = screens.get(closed.entity) else {
        return;
    };
    commands.entity(screen.machine).try_despawn();
    if !replaced {
        to_server.write(ToServer(ClientMessage::CloseScreen(screen.pos)));
    }
}

/// What a machine in `state` is called: its item's name, or its block's id.
pub fn machine_name(content: &Content, state: BlockState) -> String {
    item_for_block(content, state)
        .and_then(|item| content.item_name(item))
        .map_or_else(|| content.block_of(state).id.clone(), str::to_owned)
}

/// A named part of the machine's row: its name above `contents`.
pub fn section(
    row: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    name: &str,
    contents: impl FnOnce(&mut ChildSpawnerCommands),
) {
    row.spawn(Node {
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: px(6),
        ..default()
    })
    .with_children(|section| {
        section.spawn((
            Text::new(name),
            theme.text_font(),
            TextColor(theme.text_dim),
        ));
        contents(section);
    });
}

/// The slots of slot group `group`, `count` of them, under its name. A
/// group of more than [`MACHINE_ROWS`] rows scrolls, that many rows tall,
/// so a big one still fits on the screen. `take` has a button under it that
/// empties it, and says whether it's what the machine made.
pub fn group_section(
    row: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    name: &str,
    group: usize,
    count: usize,
    take: Option<bool>,
) {
    let columns = group_columns(count);
    let rows = count.div_ceil(columns);
    let width = columns as f32 * theme.slot_size + (columns as f32 - 1.0) * theme.slot_gap;
    let grid = Node {
        width: px(width),
        flex_wrap: FlexWrap::Wrap,
        align_content: AlignContent::FlexStart,
        column_gap: px(theme.slot_gap),
        row_gap: px(theme.slot_gap),
        ..default()
    };
    let slots = move |slots: &mut ChildSpawnerCommands| {
        for index in 0..count {
            slots.spawn((
                MachineSlot { group, index },
                item_slot(theme, ItemSlot::default()),
            ));
        }
    };
    section(row, theme, name, |section| {
        if rows as f32 > MACHINE_ROWS {
            let height = MACHINE_ROWS * theme.slot_size + (MACHINE_ROWS - 1.0) * theme.slot_gap;
            let grid = Node {
                height: px(height),
                ..grid
            };
            let line = theme.slot_size + theme.slot_gap;
            scroll_panel(section, theme, grid, line, Name::new("Slot group"), slots);
        } else {
            section.spawn(grid).with_children(slots);
        }
        if let Some(made) = take {
            moving::take_button(section, theme, group, made);
        }
    });
}

/// How many columns a slot group of `count` slots is laid out in: one row
/// up to [`GROUP_ROW`], then as square as it goes (nine is three by three).
pub fn group_columns(count: usize) -> usize {
    if count <= GROUP_ROW {
        count.max(1)
    } else {
        let side = count.isqrt();
        let side = if side * side < count { side + 1 } else { side };
        side.min(GROUP_COLUMNS)
    }
}

/// A bar's numbers: `amount` and, on a line under it, of how much.
pub fn level_numbers(amount: String, capacity: String) -> String {
    format!("{amount}\nof {capacity}")
}

/// The words under a bar, centred: `marker`'s. They have room for two lines
/// whatever they say, so nothing around them moves as they change.
pub fn words_under(
    parent: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    width: Val,
    marker: impl Bundle,
) {
    parent
        .spawn(Node {
            width,
            height: px(theme.lines(2)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_child((
            marker,
            Text::default(),
            TextLayout::justify(Justify::Center),
            theme.text_font(),
            TextColor(theme.text_dim),
        ));
}

/// How wide the energy's numbers are: "999.9 kJ of 999.9 kJ" fits.
const ENERGY_WIDTH: f32 = 170.0;

/// How tall a tank's or the fuel's bar is: two slots.
pub fn level_height(theme: &UiTheme) -> f32 {
    2.0 * theme.slot_size + theme.slot_gap
}

/// Spawns the screen `screen` names. `key` closes it, as its frame says.
pub fn spawn_machine_screen(
    commands: &mut Commands,
    theme: &UiTheme,
    content: &Content,
    screen: MachineScreen,
    key: String,
) {
    let Some(machine) = content.machine(screen.state) else {
        return;
    };
    let state = screen.state;
    let name = machine_name(content, state);
    // Inputs, the progress, then the outputs and the rest.
    let inputs = input_groups(machine);
    let outputs = machine
        .recipes
        .as_ref()
        .map_or_else(Vec::new, |recipes| recipes.output_slots.clone());
    let others = (0..machine.slots.len()).filter(|i| !inputs.contains(i) && !outputs.contains(i));
    // A group that's both an input and an output is drawn once, with the
    // inputs.
    let after: Vec<usize> = outputs
        .iter()
        .copied()
        .filter(|i| !inputs.contains(i))
        .chain(others)
        .collect();
    let group = |row: &mut ChildSpawnerCommands, index: usize| {
        let spec = &machine.slots[index];
        // Out of what it made, or of a machine that only holds things.
        let made = outputs.contains(&index);
        let take = (made || machine.recipes.is_none()).then_some(made);
        let count = spec.count as usize;
        group_section(row, theme, &spec.display_name(), index, count, take);
    };
    let title = FrameTitle {
        name: name.clone(),
        icon: item_for_block(content, screen.state),
        close: key,
        ..default()
    };
    // Clicks go to the machine, not another list.
    let left =
        |half: &mut ChildSpawnerCommands| carried(half, theme, None, ItemUse::Put, SendsToMachine);
    let parts = |half: &mut ChildSpawnerCommands| {
        half.spawn((
            MachineParts,
            Scrollable {
                line: theme.slot_size + theme.slot_gap,
            },
            Node {
                overflow: Overflow::scroll_y(),
                min_height: px(0),
                justify_content: JustifyContent::Center,
                // Every part's name on one line.
                align_items: AlignItems::FlexStart,
                align_content: AlignContent::FlexStart,
                flex_wrap: FlexWrap::Wrap,
                // A furnace's parts fit on one line.
                column_gap: px(12),
                row_gap: px(16),
                ..default()
            },
        ))
        .with_children(|row| {
            for &index in &inputs {
                group(row, index);
            }
            if machine.burns.is_some() {
                section(row, theme, "Burning", |section| {
                    section.spawn((BurnBar, level_bar(theme, theme.fire)));
                    words_under(section, theme, Val::Auto, BurnText);
                });
            }
            if machine.recipes.is_some() {
                progress_section(row, theme);
            }
            for &index in &after {
                group(row, index);
            }
            for (index, tank) in machine.tanks.iter().enumerate() {
                section(row, theme, &tank.display_name(), |section| {
                    section.spawn((TankBar(index), level_bar(theme, NO_FLUID)));
                    words_under(section, theme, Val::Auto, TankText(index));
                });
            }
        });
    };
    let right = |half: &mut ChildSpawnerCommands| {
        let whole = Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            flex_basis: px(0),
            min_height: px(0),
            row_gap: px(12),
            ..default()
        };
        half.spawn((MachinePanel, whole)).with_children(|half| {
            parts(half);
            if machine.energy.is_some() && !fuel_only(content, machine) {
                half.spawn(rule(theme));
                energy_row(half, theme);
            }
            if machine.recipes.is_some() {
                half.spawn(rule(theme));
                makes::makes_section(half, theme, state);
            }
        });
        // Its line is kept while it says nothing, so nothing moves as it
        // comes and goes.
        if content.block_of(state).script.is_some() {
            half.spawn((
                ScriptStatusText,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text_dim),
                Node {
                    min_height: px(theme.lines(1)),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
        }
    };
    commands
        .spawn((
            Name::new(format!("{name} screen")),
            screen,
            frame_root(theme),
        ))
        .with_children(|root| frame(root, theme, title, (), left, right));
}

/// A vertical bar for a tank or what's burning, empty to start with.
pub fn level_bar(theme: &UiTheme, color: Color) -> impl Bundle {
    (
        bar(
            theme,
            Bar {
                fraction: 0.0,
                color,
                vertical: true,
            },
            LEVEL_WIDTH,
            level_height(theme),
        ),
        Tooltip::default(),
    )
}

/// The machine's energy, in a line across its half: a bar, and how much it
/// holds of what it can.
fn energy_row(half: &mut ChildSpawnerCommands, theme: &UiTheme) {
    let color = theme.energy;
    let level = Bar {
        fraction: 0.0,
        color,
        vertical: false,
    };
    let row = Node {
        align_items: AlignItems::Center,
        column_gap: px(16),
        flex_shrink: 0.0,
        ..default()
    };
    half.spawn(row).with_children(|row| {
        row.spawn((
            Text::new("Energy"),
            theme.text_font(),
            TextColor(theme.text_dim),
        ));
        // Takes what the words leave.
        let space = Node {
            flex_grow: 1.0,
            ..default()
        };
        row.spawn(space).with_children(|space| {
            let line = line_bar(theme, level, percent(100));
            space.spawn((EnergyBar, line, Tooltip::default()));
        });
        // As wide whatever it says, so the bar's length holds still.
        row.spawn((
            Node {
                width: px(ENERGY_WIDTH),
                justify_content: JustifyContent::FlexEnd,
                ..default()
            },
            children![(
                EnergyText,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text),
            )],
        ));
    });
}

/// The recipe's progress bar and the status under it.
pub fn progress_section(row: &mut ChildSpawnerCommands, theme: &UiTheme) {
    row.spawn(Node {
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: px(6),
        // Level with the middle of the slots beside it, under their names.
        margin: UiRect::top(px(theme.lines(1) + 3.0 + (theme.slot_size - DOT) / 2.0)),
        ..default()
    })
    .with_children(|section| {
        section.spawn((
            ProgressBar,
            line_bar(
                theme,
                Bar {
                    fraction: 0.0,
                    color: theme.progress,
                    vertical: false,
                },
                px(PROGRESS_WIDTH),
            ),
            Tooltip::default(),
        ));
        words_under(section, theme, px(PROGRESS_WIDTH), StatusText);
    });
}

/// Without a power connection the buffer only carries the fire's heat
/// from one tick to the next. Generators still show their power output.
pub(crate) fn fuel_only(content: &Content, machine: &Machine) -> bool {
    machine.burns.is_some() && power_role(content, machine).is_none()
}

/// What a machine in `state` says of the recipe it's on, over this `fire`:
/// [`status_text`], about its fuel only if that's all it runs on.
pub fn working_text(
    content: &Content,
    state: BlockState,
    progress: &RecipeProgress,
    fire: Option<&Burning>,
    speed: Option<MachineSpeed>,
) -> String {
    if progress.status == RecipeStatus::Running || speed.is_some_and(MachineSpeed::is_stopped) {
        return progress_text(progress, speed);
    }
    let machine = content.machine(state);
    let fuel = machine.is_some_and(|machine| fuel_only(content, machine));
    status_text(progress, fire.filter(|_| fuel))
}

/// What the status line says for `progress`: while it runs, how far along
/// it is ([`progress_text`]).
pub fn status_text(progress: &RecipeProgress, fire: Option<&Burning>) -> String {
    match progress.status {
        RecipeStatus::Idle => "Idle".to_owned(),
        RecipeStatus::Running => progress_text(progress, None),
        RecipeStatus::NoEnergy if fire.is_some_and(Burning::is_lit) => "Heating up".to_owned(),
        RecipeStatus::NoEnergy if fire.is_some() => "Needs fuel".to_owned(),
        RecipeStatus::NoEnergy => "Needs energy".to_owned(),
        RecipeStatus::NeedsHeat(level) if fire.is_some_and(|f| f.is_lit() && f.heat >= level) => {
            "Heating up".to_owned()
        }
        RecipeStatus::NeedsHeat(_) => "Needs hotter fuel".to_owned(),
        RecipeStatus::OutputFull => "Output full".to_owned(),
    }
}

// Use whole ticks for both labels. The bar's floating-point fraction
// can round an exact percentage down (53 of 100 to 52%).
fn progress_percent(progress: &RecipeProgress) -> u64 {
    (u64::from(progress.ticks) * 100)
        .checked_div(u64::from(progress.total))
        .unwrap_or_default()
}

fn progress_tooltip(progress: &RecipeProgress) -> String {
    format!("Progress: {}%", progress_percent(progress))
}

/// Work ticks measure seconds only at the usual speed. At other speeds
/// show the fraction done, even as the speed or power supply changes.
pub fn progress_text(progress: &RecipeProgress, speed: Option<MachineSpeed>) -> String {
    if let Some(speed) = speed
        && speed != MachineSpeed::default()
    {
        let percent = progress_percent(progress);
        return if speed.is_stopped() {
            format!("Paused at {percent}%")
        } else {
            format!("{percent}%")
        };
    }
    let done = progress.ticks / TICKS_PER_SECOND;
    format!("{done} of {}", seconds(progress.total))
}

/// How full, from 0 to 1.
pub fn fraction(amount: u64, capacity: u64) -> f32 {
    if capacity == 0 {
        0.0
    } else {
        (amount as f64 / capacity as f64) as f32
    }
}

pub fn show_slots(
    content: Res<Content>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    player: Option<Single<&Inventory, With<LocalPlayer>>>,
    mut slots: Query<(&MachineSlot, &mut ItemSlot)>,
) {
    let Some(held) = screen.and_then(|screen| machines.get(screen.machine).ok()) else {
        return;
    };
    let spare = player.and_then(|inventory| inventory.spare_weight(&content));
    for (at, mut slot) in &mut slots {
        let stack = held
            .0
            .get(at.group)
            .and_then(|group| group.slots.get(at.index))
            .and_then(Option::as_ref);
        slot.set_if_neq(ItemSlot {
            slot_limit: stack.and_then(|stack| {
                let group = &held.0[at.group];
                let cap = group.slot_size(&content, stack);
                ((cap < group.size || stack.count >= cap) && !stack.is_alone(&content))
                    .then_some((cap, group.size))
            }),
            item: stack.map(|stack| stack.item),
            count: stack.map_or(0, |stack| stack.count),
            fluid: stack.and_then(|stack| slot_fluid(&content, stack)),
            durability: stack
                .and_then(|stack| defaria_core::durability::durability(&content, stack)),
            number: stack.and_then(|stack| slot_number(&content, stack)),
            packed: stack.and_then(|stack| stack.data.packed.clone()),
            missing: stack.and_then(|stack| stack.data.missing_name()),
            note: stack.and_then(|stack| cant_carry(&content, spare, stack)),
            ..default()
        });
    }
}

/// Why a click takes none of `stack` out, if it's that not even one goes in
/// `spare`, what the player can still carry.
fn cant_carry(content: &Content, spare: Option<f32>, stack: &ItemStack) -> Option<String> {
    let each = stack.weight_each(content);
    let spare = spare.filter(|_| Inventory::room_in(spare, each) == 0)?;
    let (weight, room) = format_weights_apart(each, spare);
    let one = if stack.count == 1 { "it" } else { "one" };
    Some(format!(
        "Too heavy to take: {one} weighs {weight}, and you have room for {room} more weight"
    ))
}

pub fn show_tanks(
    content: Res<Content>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Tanks>,
    mut bars: Query<(&TankBar, &mut Bar, &mut Tooltip)>,
    mut numbers: Query<(&TankText, &mut Text)>,
) {
    let Some(screen) = screen else {
        return;
    };
    let (Ok(tanks), Some(machine)) = (machines.get(screen.machine), content.machine(screen.state))
    else {
        return;
    };
    for (&TankBar(index), mut bar, mut tooltip) in &mut bars {
        let (Some(tank), Some(spec)) = (tanks.0.get(index), machine.tanks.get(index)) else {
            continue;
        };
        bar.set_if_neq(Bar {
            fraction: fraction(tank.amount, tank.capacity),
            color: fluid_color(
                &content,
                tank.fluid
                    .as_deref()
                    .and_then(|id| content.default_state(id)),
            ),
            vertical: true,
        });
        let fluid = tank
            .fluid
            .as_deref()
            .map_or_else(|| "Empty".to_owned(), |id| fluid_name(&content, id));
        let text = format!(
            "{} tank: {fluid}\n{} of {}",
            spec.display_name(),
            format_fluid(tank.amount),
            format_fluid(tank.capacity)
        );
        if tooltip.0 != text {
            tooltip.0 = text;
        }
    }
    for (&TankText(index), mut line) in &mut numbers {
        let Some(tank) = tanks.0.get(index) else {
            continue;
        };
        let text = level_numbers(format_fluid(tank.amount), format_fluid(tank.capacity));
        if line.0 != text {
            line.0 = text;
        }
    }
}

pub fn show_energy(
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&EnergyBuffer>,
    mut bars: Query<(&mut Bar, &mut Tooltip), With<EnergyBar>>,
    mut numbers: Query<&mut Text, With<EnergyText>>,
) {
    let Some(energy) = screen.and_then(|screen| machines.get(screen.machine).ok()) else {
        return;
    };
    for (mut bar, mut tooltip) in &mut bars {
        let wanted = fraction(energy.stored, energy.capacity);
        if bar.fraction != wanted {
            bar.fraction = wanted;
        }
        let text = format!(
            "Energy\n{} of {}",
            format_energy(energy.stored),
            format_energy(energy.capacity)
        );
        if tooltip.0 != text {
            tooltip.0 = text;
        }
    }
    let (stored, capacity) = (format_energy(energy.stored), format_energy(energy.capacity));
    let text = format!("{stored} of {capacity}");
    for mut line in &mut numbers {
        if line.0 != text {
            line.0.clone_from(&text);
        }
    }
}

/// What the fuel's numbers say: the seconds left of what's burning at the
/// machine's `speed`, whether it's paused, or that
/// nothing is.
pub fn burning_text(burning: &Burning, speed: MachineSpeed) -> String {
    match speed.seconds_for(burning.left) {
        None => "Paused".into(),
        Some(_) if !burning.is_lit() => "Out".into(),
        Some(seconds) => format!("{seconds} s\nleft"),
    }
}

pub fn show_burning(
    screen: Option<Single<&MachineScreen>>,
    machines: Query<(&Burning, Option<&MachineSpeed>)>,
    mut bars: Query<(&mut Bar, &mut Tooltip), With<BurnBar>>,
    mut numbers: Query<&mut Text, With<BurnText>>,
) {
    let Some((burning, speed)) = screen.and_then(|screen| machines.get(screen.machine).ok()) else {
        return;
    };
    let text = burning_text(burning, speed.copied().unwrap_or_default());
    for (mut bar, mut tooltip) in &mut bars {
        let wanted = burning.fraction();
        if bar.fraction != wanted {
            bar.fraction = wanted;
        }
        let tip = format!("Burning\n{}", text.replace('\n', " "));
        if tooltip.0 != tip {
            tooltip.0 = tip;
        }
    }
    for mut line in &mut numbers {
        if line.0 != text {
            line.0.clone_from(&text);
        }
    }
}

pub fn show_progress(
    content: Res<Content>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<(&RecipeProgress, Option<&Burning>, Option<&MachineSpeed>)>,
    mut bars: Query<(&mut Bar, &mut Tooltip), With<ProgressBar>>,
    mut lines: Query<&mut Text, With<StatusText>>,
) {
    let Some(screen) = screen else { return };
    let Ok((progress, fire, speed)) = machines.get(screen.machine) else {
        return;
    };
    let status = working_text(&content, screen.state, progress, fire, speed.copied());
    for (mut bar, mut tooltip) in &mut bars {
        let wanted = progress.fraction();
        if bar.fraction != wanted {
            bar.fraction = wanted;
        }
        let text = progress_tooltip(progress);
        if tooltip.0 != text {
            tooltip.0 = text;
        }
    }
    for mut line in &mut lines {
        if line.0 != status {
            line.0.clone_from(&status);
        }
    }
}

/// Shows what the machine's script says it's doing.
pub fn show_script_status(
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&MachineStatus>,
    mut lines: Query<&mut Text, With<ScriptStatusText>>,
) {
    let status = screen.and_then(|screen| machines.get(screen.machine).ok());
    let status = status.map_or("", |status| status.0.as_str());
    for mut line in &mut lines {
        if line.0 != status {
            line.0 = status.to_owned();
        }
    }
}

pub fn shift(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
}

/// A click on one of the machine's slots moves its items to the player.
pub fn click_machine_slot(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    travel: Res<PointerTravel>,
    slots: Query<&MachineSlot>,
    screen: Option<Single<&MachineScreen>>,
    machines: Query<&Slots>,
    mut to_server: MessageWriter<ToServer>,
) {
    let Ok(&MachineSlot { group, index }) = slots.get(click.entity) else {
        return;
    };
    if click.button == PointerButton::Middle || !travel.is_click(click.button) {
        return;
    }
    let Some(screen) = screen else {
        return;
    };
    let Ok(held) = machines.get(screen.machine) else {
        return;
    };
    let Some(Some(stack)) = held.0.get(group).and_then(|g| g.slots.get(index)) else {
        return;
    };
    let count = amount(stack.count, click.button, shift(&keys));
    to_server.write(ToServer(ClientMessage::Transfer(Transfer::OutOfMachine {
        group,
        index,
        stack: ItemStack {
            count,
            ..stack.clone()
        },
        bind: None,
    })));
}

/// Asks to move up to `count` of `stack`'s kind from the player into the
/// machine whose screen is open: into slot group `first` first, if one's
/// chosen.
pub fn send_to_machine(
    to_server: &mut MessageWriter<ToServer>,
    stack: &ItemStack,
    count: u32,
    first: Option<usize>,
) {
    to_server.write(ToServer(ClientMessage::Transfer(Transfer::IntoMachine {
        kind: stack.clone(),
        count,
        first,
    })));
}

/// A click on an entry of the player's inventory, in a machine screen,
/// moves its items into the machine.
pub fn click_player_entry(
    click: On<PointerClick>,
    keys: Res<ButtonInput<KeyCode>>,
    clicks: EntryClicks,
    parents: Query<&ChildOf>,
    lists: Query<(), With<SendsToMachine>>,
    screen: Option<Single<&MachineScreen>>,
    mut to_server: MessageWriter<ToServer>,
) {
    let (Some(entry), Ok(parent)) = (clicks.clicked(&click), parents.get(click.entity)) else {
        return;
    };
    if !lists.contains(parent.parent()) || screen.is_none() {
        return;
    }
    let count = amount(entry.stack.count, click.button, shift(&keys));
    send_to_machine(&mut to_server, &entry.stack, count, None);
}

#[cfg(test)]
mod tests {
    use defaria_core::{block_entity::BlockEntityPart, content::BlockState};

    use super::*;
    use crate::ship_screen::ShipScreen;

    #[test]
    fn changing_speed_shows_work_done_and_fuel_time_at_the_current_rate() {
        let progress = RecipeProgress {
            ticks: 20,
            total: 80,
            ..default()
        };
        let fire = Burning {
            left: 60,
            total: 80,
            ..default()
        };
        for (rate, done, left) in [
            (0.0, "Paused at 25%", "Paused"),
            (0.25, "25%", "12 s\nleft"),
            (1.0, "1 of 4 s", "3 s\nleft"),
            (1.5, "25%", "2 s\nleft"),
        ] {
            let speed = MachineSpeed::of(rate).unwrap();
            assert_eq!(progress_text(&progress, Some(speed)), done);
            assert_eq!(burning_text(&fire, speed), left);
            let unlit = if rate == 0.0 { "Paused" } else { "Out" };
            assert_eq!(burning_text(&Burning::default(), speed), unlit);
        }
    }

    #[test]
    fn whole_percentages_and_seconds_stay_exact_at_fractional_speeds() {
        let speed = MachineSpeed::of(0.7).unwrap();
        let progress = RecipeProgress {
            ticks: 53,
            total: 100,
            ..default()
        };
        assert_eq!(progress_text(&progress, Some(speed)), "53%");
        assert_eq!(progress_tooltip(&progress), "Progress: 53%");
        assert_eq!(progress_text(&RecipeProgress::default(), Some(speed)), "0%");
        let mut fire = Burning {
            left: 42,
            total: 80,
            ..default()
        };
        assert_eq!(burning_text(&fire, speed), "3 s\nleft");
        fire.left += 1;
        assert_eq!(burning_text(&fire, speed), "4 s\nleft");
    }

    /// Whether `screen`, open, is still open after `messages` come in one
    /// frame.
    fn open_after<Screen: Component>(screen: Screen, messages: &[ServerMessage]) -> bool {
        let mut app = App::new();
        app.add_message::<FromServer>()
            .add_systems(Update, close_on_server::<Screen>);
        let screen = app.world_mut().spawn(screen).id();
        for message in messages {
            app.world_mut().write_message(FromServer(message.clone()));
        }
        app.update();
        app.world().get_entity(screen).is_ok()
    }

    /// A slot whose item is too heavy to take says so, until there's room.
    #[test]
    fn whats_too_heavy_to_take_says_why() {
        let content = defaria_core::content::fixture();
        let state = content.default_state("fixture:crate").unwrap();
        let stack = |id, count| ItemStack::new(content.default_item(id).unwrap(), count);
        let mut held = Slots::new(state, content).unwrap();
        held.0[0].slots[0] = Some(stack("fixture:stone", 3));
        let mut app = App::new();
        app.insert_resource(content.clone())
            .add_systems(Update, show_slots);
        let machine = app.world_mut().spawn(held).id();
        app.world_mut().spawn(MachineScreen {
            pos: IVec3::ZERO,
            state,
            machine,
        });
        let at = MachineSlot { group: 0, index: 0 };
        let slot = app.world_mut().spawn((at, ItemSlot::default())).id();
        let each = stack("fixture:stone", 1).weight(content);
        for (room, says) in [(each * 0.5, true), (each * 1.5, false)] {
            let inventory = Inventory::new().with_max_weight(room);
            let player = app.world_mut().spawn((inventory, LocalPlayer)).id();
            app.update();
            let note = app.world().get::<ItemSlot>(slot).unwrap().note.clone();
            assert_eq!(note.is_some(), says, "{note:?}");
            assert!(note.is_none_or(|note| note.starts_with("Too heavy to take: one weighs ")));
            app.world_mut().despawn(player);
        }
        // By how little it doesn't fit shows.
        for (count, room, says) in [
            (3, 1.0, "one weighs 2, and you have room for 1 more weight"),
            (
                3,
                0.4,
                "one weighs 2, and you have room for 0.4 more weight",
            ),
            (
                3,
                1.99,
                "one weighs 2, and you have room for 1.99 more weight",
            ),
            (
                1,
                1.99,
                "it weighs 2, and you have room for 1.99 more weight",
            ),
        ] {
            let why = cant_carry(content, Some(room), &stack("fixture:stone", count)).unwrap();
            assert_eq!(why, format!("Too heavy to take: {says}"));
        }
        assert_eq!(cant_carry(content, None, &stack("fixture:stone", 3)), None);
    }

    /// A screen closes when its machine (or ship) goes and when the player
    /// arrives on another planet, unless it was opened after.
    #[test]
    fn a_screen_closes_unless_opened_since() {
        let open = ServerMessage::OpenScreen {
            side: None,
            pos: IVec3::ZERO,
            state: BlockState::AIR,
        };
        let planet = ServerMessage::Planet {
            id: "test:other".into(),
            visit: 1,
        };
        let pos = IVec3::ZERO;
        let machine = MachineScreen {
            machine: Entity::PLACEHOLDER,
            pos,
            state: BlockState::AIR,
        };
        let both = |messages: &[ServerMessage]| {
            let machines = open_after(machine.clone(), messages);
            assert_eq!(open_after(ShipScreen { pos }, messages), machines);
            machines
        };
        assert!(both(&[]));
        for closing in [ServerMessage::CloseScreen, planet] {
            assert!(!both(std::slice::from_ref(&closing)));
            assert!(!both(&[open.clone(), closing.clone()]));
            assert!(both(&[closing, open.clone()]));
        }
    }
}
