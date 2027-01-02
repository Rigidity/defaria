//! What the player looks at, at the top of the screen: the block's icon
//! and name, and for a machine, a wire, a pipe or a tube, a few lines on
//! how it's doing: what's wrong first, then what it's working on, holds,
//! gets of power or carries. A block that only some tool keeps, as an axe
//! does leaves, says so in survival while that isn't in hand. Shown while
//! no screen is open, unless the player's setting for it is off.
//!
//! The client names what's under its crosshair itself, at once. The rest
//! only the server knows ([`LookedAt`], sent as it changes), so it follows
//! a moment later: until then the panel stays as it was, for up to
//! [`PATIENCE`] seconds, so looking along a row of wires doesn't make it
//! flicker.

use bevy::prelude::*;

use crate::{
    crosshair::BlockOutlineSystems,
    item_target::TargetedItem,
    machine_screen::{burning_text, fraction, fuel_only, progress_text, working_text},
    mining_hint::tool_words,
    net::{FromServer, ReceiveSystems},
    notice::{self, HudTop, Notices, spawn_notices},
    readouts::eighth,
    replication::{DrawnPose, Replica},
    session::GameState,
    settings::PlayerSettings,
    ui::format::{format_energy, format_power},
    ui::{
        Bar, ItemIcon, UiScreen, UiTheme, bar::DOT, bright_fluid_color, fluid_name, format_count,
        format_fluid, line_bar, playing, scale::ROOM,
    },
};
use defaria_core::{
    block_edit::{aims_at_fluid, target_with},
    content::{BlockState, Content, ItemState},
    game_mode::{GameMode, item_for_block},
    hotbar::{self, ActiveSlot, Hotbar},
    inventory::Inventory,
    looked_at::{
        Doing, FluidLine, FluidState, ItemLine, ItemLineState, LineState, LookedAt, MachineDoing,
        MachinePower, PowerLine, PowerRole, Supply, has_more, power_role,
    },
    machine::Tank,
    mining::{aimed_at, wielded},
    net::ServerMessage,
    player::{Eyes, LocalPlayer},
    recipe::RecipeStatus,
    replication::Kind,
    world::Voxels,
};

/// The longest the panel waits for the server to say how a block is doing
/// before it shows its name alone, in seconds.
const PATIENCE: f32 = 0.25;
/// How many of a machine's tanks it shows, at most.
const MOST_TANKS: usize = 3;
/// The most kinds of item storage is kept to that are named.
const MOST_KEPT: usize = 2;
/// How wide the panel is at least, and at most.
const NARROWEST: f32 = 240.0;
const WIDEST: f32 = 440.0;
/// Between its lines.
const GAP: f32 = 4.0;
/// How far it stays above the crosshair, with room for a line that wraps.
/// What wraps more than that, as only very long names do, is cut off.
const CLEAR: f32 = 36.0;

pub struct LookedAtPlugin;

impl Plugin for LookedAtPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<LookedAtPanel>()
            .init_resource::<Said>()
            .init_resource::<TargetedItem>()
            .add_message::<FromServer>()
            .add_systems(Startup, spawn_panel.after(spawn_notices))
            .add_systems(OnEnter(GameState::Playing), forget)
            .add_systems(PreUpdate, hear.after(ReceiveSystems))
            // Once it's known what the crosshair is on.
            .add_systems(Update, show.after(BlockOutlineSystems));
    }
}

/// The panel saying what the player looks at.
#[derive(Component, Reflect, Debug, Clone, Default)]
#[reflect(Component)]
pub struct LookedAtPanel {
    /// What it shows now, unless it's hidden.
    pub shows: Option<Panel>,
    /// What that was worked out from: what's looked at, what the server
    /// said of it, and the tool that keeps it, if it's not in hand.
    #[reflect(ignore)]
    from: Option<(Seen, Option<LookedAt>, Option<String>)>,
    #[reflect(ignore)]
    wrench: bool,
    /// How tall the notices above it were then.
    #[reflect(ignore)]
    notices: f32,
}

/// What the server last said of what the player looks at.
#[derive(Resource, Debug, Default)]
struct Said {
    of: Option<LookedAt>,
    /// How long the panel's waited for it to say more, in seconds.
    waited: f32,
}

/// What's looked at, in words.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct Panel {
    pub icon: Option<ItemState>,
    pub name: String,
    /// The mod it's from, when there are several.
    pub from: Option<String>,
    pub lines: Vec<Line>,
}

/// A line under the name.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum Line {
    /// How it's doing, beside a dot in a colour saying how well.
    Status(String, Color),
    /// A number, by what it is.
    Number(String, String),
    /// A number out of a most, over a bar as full as it is.
    Meter {
        name: String,
        value: String,
        fraction: f32,
        color: Color,
    },
    /// Items and how many of each, and how many kinds more there are.
    Items(Vec<(ItemState, u32)>, u32),
}

impl Line {
    /// `amount` out of `most`, both as `format` writes them.
    fn out_of(
        name: impl Into<String>,
        (amount, most): (u64, u64),
        format: fn(u64) -> String,
        color: Color,
    ) -> Self {
        Self::Meter {
            name: name.into(),
            value: format!("{} of {}", format(amount), format(most)),
            fraction: fraction(amount, most),
            color,
        }
    }
}

fn spawn_panel(mut commands: Commands, top: Single<Entity, With<HudTop>>) {
    commands.entity(*top).with_child((
        Name::new("Looked at"),
        LookedAtPanel::default(),
        Node {
            display: Display::None,
            ..default()
        },
        Pickable::IGNORE,
    ));
}

/// What was said of one world isn't true of the next.
fn forget(mut said: ResMut<Said>) {
    *said = default();
}

fn hear(mut messages: MessageReader<FromServer>, mut said: ResMut<Said>) {
    for FromServer(message) in messages.read() {
        match message {
            ServerMessage::LookedAt(of) => said.of.clone_from(of),
            ServerMessage::Planet { .. } => said.of = None,
            _ => {}
        }
    }
}

/// A thing under the crosshair.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Seen {
    Item(ItemState),
    Fluid(BlockState),
    /// The block at a voxel, or the half of two there.
    Block(IVec3, BlockState),
}

/// What's under the crosshair of a player with these `eyes` and `held` in
/// hand: with a fluid container, fluid too.
fn seen(
    content: &Content,
    voxels: &Voxels,
    eyes: &defaria_core::player::EyePose,
    held: Option<ItemState>,
) -> Option<Seen> {
    let hit = target_with(held, eyes, content, voxels)?;
    if aims_at_fluid(content, held)
        && let Some((state, fluid)) = voxels.get_with_fluid(hit.block)
        && let Some(fluid) = (fluid.map(|fluid| fluid.kind))
            .or_else(|| content.state(state).is_fluid().then_some(state))
    {
        return Some(Seen::Fluid(fluid));
    }
    let aimed = aimed_at(voxels, hit)?;
    Some(Seen::Block(aimed.pos, aimed.state))
}

/// The item put down that lies in the voxel at `pos`, if the server's said
/// of one.
fn laid_at(pos: IVec3, replicas: &Query<(&Replica, &DrawnPose)>) -> Option<ItemState> {
    replicas.iter().find_map(|(replica, pose)| {
        let Kind::Laid(item) = replica.kind else {
            return None;
        };
        (pose.0.feet.floor().as_ivec3() == pos).then_some(item)
    })
}

/// Shows what's under the crosshair, worked out anew when any of it
/// changes.
fn show(
    mut commands: Commands,
    time: Res<Time>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    settings: Option<Res<PlayerSettings>>,
    voxels: Voxels,
    mut said: ResMut<Said>,
    (targeted, replicas): (Res<TargetedItem>, Query<(&Replica, &DrawnPose)>),
    player: Option<
        Single<
            (
                Eyes,
                Option<&Hotbar>,
                Option<&ActiveSlot>,
                Option<&GameMode>,
                Option<&Inventory>,
            ),
            With<LocalPlayer>,
        >,
    >,
    screens: Query<(), With<UiScreen>>,
    panel: Single<(Entity, &mut LookedAtPanel)>,
    notices: Query<&ComputedNode, With<Notices>>,
) {
    let mut wrench = false;
    let on = settings
        .as_ref()
        .is_none_or(|settings| settings.0.show_looked_at)
        && playing(screens);
    let mut kept_with = None;
    let seen = player.filter(|_| on).and_then(|player| {
        let (eyes, hotbar, active, mode, inventory) = player.into_inner();
        let item = targeted.0.and_then(|item| replicas.get(item).ok());
        if let Some(Kind::Item(item)) = item.map(|(item, _)| item.kind) {
            return Some(Seen::Item(item));
        }
        let held = hotbar.zip(active).and_then(|(h, active)| h.item(*active));
        wrench = hotbar.zip(active).zip(inventory.zip(mode)).is_some_and(
            |((bar, slot), (inventory, mode))| {
                defaria_core::hotbar::holds_wrench(&content, bar, *slot, inventory, *mode)
            },
        );
        let seen = seen(&content, &voxels, &eyes.transform(), held);
        // An item put down is called what it is, not what holds it.
        if let Some(Seen::Block(pos, state)) = seen
            && content.is_laid_item(state)
            && let Some(item) = laid_at(pos, &replicas)
        {
            return Some(Seen::Item(item));
        }
        if let Some(Seen::Block(_, state)) = seen
            && let Some(mode) = mode.filter(|mode| !mode.is_creative())
        {
            // A tool the player has run out of keeps nothing, nor does a
            // broken one.
            let held = (hotbar.zip(active))
                .and_then(|(bar, active)| hotbar::held(bar, *active, inventory, *mode));
            let held = wielded(&content, inventory, held);
            kept_with = (content.kept_with(state, held)).map(|needs| {
                let tool = held.and_then(|item| content.tool(item));
                tool_words(&needs.kind, tool.is_some_and(|tool| tool.is(&needs.kind)))
            });
        }
        seen
    });
    let (root, mut panel) = panel.into_inner();

    // What the server says of it, if it has: until then the panel stays as
    // it was, for a moment.
    let asks = match seen {
        Some(Seen::Block(pos, state)) => defaria_core::looked_at::soil_at(&content, &voxels, pos)
            .or_else(|| has_more(&content, state).then_some(pos)),
        _ => None,
    };
    let of = said.of.as_ref().filter(|of| asks == Some(of.pos)).cloned();
    if asks.is_none() || of.is_some() {
        said.waited = 0.0;
    } else if panel.shows.is_some() && said.waited < PATIENCE {
        said.waited += time.delta_secs();
        return;
    }

    let from = seen.map(|seen| (seen, of, kept_with));
    let notices = (notices.iter())
        .map(|node| node.size().y * node.inverse_scale_factor())
        .sum();
    if panel.from == from
        && panel.wrench == wrench
        && !settings.as_ref().is_some_and(|s| s.is_changed())
        && panel.notices == notices
        && !content.is_changed()
        && !theme.is_changed()
    {
        return;
    }
    let shows = from.as_ref().map(|(seen, of, kept_with)| {
        let mut shows = panel_for(&content, &theme, *seen, of.as_ref());
        if wrench
            && let Seen::Block(_, state) = seen
            && content
                .machine(*state)
                .is_some_and(|m| m.side_kinds().next().is_some())
        {
            use defaria_core::settings::Action;
            let key = |action: Action| {
                settings
                    .as_ref()
                    .map_or_else(|| action.default_binding(), |s| s.0.bindings.get(action))
                    .label()
            };
            shows.lines.insert(
                0,
                Line::Number(
                    "Set sides".into(),
                    format!("{} + {}", key(Action::Sneak), key(Action::Use)),
                ),
            );
        }
        shows
            .lines
            .extend(kept_with.as_deref().map(|tool| kept_line(&theme, tool)));
        let fit = how_many_fit(&theme, &shows, tallest(notices));
        shows.lines.truncate(fit);
        shows
    });
    let most = tallest(notices) + theme.lines(1);
    draw(&mut commands, &theme, root, shows.as_ref(), most);
    *panel = LookedAtPanel {
        wrench,
        shows,
        from,
        notices,
    };
}

/// How tall the panel may be under notices this tall, to stay above the
/// crosshair in the smallest window.
fn tallest(notices: f32) -> f32 {
    ROOM.y / 2.0 - CLEAR - notice::TOP - notices - notice::GAP
}

/// How many of `panel`'s lines fit in one this `tall`, if none wrap. The
/// first ones matter most.
fn how_many_fit(theme: &UiTheme, panel: &Panel, tall: f32) -> usize {
    let text = theme.lines(1);
    let words = theme.lines(1 + u32::from(panel.from.is_some()));
    let title = words.max(panel.icon.map_or(0.0, |_| theme.icon_size));
    // Its padding is half as much above and below as beside it.
    let around = theme.panel_padding + 2.0 * theme.panel_edge;
    let mut room = tall - around - title;
    let fits = |line: &&Line| {
        room -= GAP
            + match line {
                Line::Status(..) | Line::Number(..) => text,
                Line::Meter { .. } => text + GAP + DOT,
                Line::Items(..) => text.max(theme.icon_size / 2.0),
            };
        room >= 0.0
    };
    panel.lines.iter().take_while(fits).count()
}

/// What to show for what's `seen`, with what the server said `of` it.
fn panel_for(content: &Content, theme: &UiTheme, seen: Seen, of: Option<&LookedAt>) -> Panel {
    match seen {
        Seen::Item(item) => {
            // One that no loaded mod defines has none.
            let name = content.item_name(item).unwrap_or("Missing item");
            let id = content.item_of(item).map(|item| item.id.as_str());
            panel_of(name.to_owned(), Some(item), id, content)
        }
        Seen::Fluid(state) => {
            let id = &content.block_of(state).id;
            panel_of(fluid_name(content, id), None, Some(id), content)
        }
        Seen::Block(_, state) => Panel {
            lines: of.map_or_else(Vec::new, |of| lines(content, theme, state, of)),
            ..panel_of(
                content.state(state).name.clone(),
                item_for_block(content, state),
                Some(&content.block_of(state).id),
                content,
            )
        },
    }
}

/// Says that breaking a block gives it only with this `tool`, in words
/// ([`tool_words`]), which isn't in hand.
fn kept_line(theme: &UiTheme, tool: &str) -> Line {
    Line::Status(format!("Only kept with {tool}"), theme.text_dim)
}

/// A panel with no lines yet, of what has this `id`.
fn panel_of(name: String, icon: Option<ItemState>, id: Option<&str>, content: &Content) -> Panel {
    let from = id
        .filter(|_| content.mods.len() > 1)
        .and_then(|id| {
            let (own, _) = id.split_once(':')?;
            content.mods.iter().find(|a_mod| a_mod.id == own)
        })
        .map(|a_mod| a_mod.name.clone());
    Panel {
        icon,
        name,
        from,
        lines: Vec::new(),
    }
}

/// What the server said of a block in `state`, in lines: what's wrong
/// first.
fn lines(content: &Content, theme: &UiTheme, state: BlockState, of: &LookedAt) -> Vec<Line> {
    match &of.doing {
        Doing::Machine(machine) => machine_lines(content, theme, state, of.pos, machine),
        Doing::Wire(line) => wire_lines(content, theme, of.pos, line),
        Doing::Pipe(line) => pipe_lines(content, theme, of.pos, line),
        Doing::Tube(line) => tube_lines(content, theme, of.pos, line),
    }
}

/// How the machine at `pos` is doing.
fn machine_lines(
    content: &Content,
    theme: &UiTheme,
    state: BlockState,
    pos: IVec3,
    of: &MachineDoing,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let status = |text: &str, color| Line::Status(text.to_owned(), color);
    if let Some(says) = of.status.as_ref().filter(|says| !says.0.is_empty()) {
        lines.push(status(&says.0, theme.text));
    }

    // A plant inherits just the status of its soil.
    let Some(machine) = content.machine(state) else {
        return lines;
    };
    if let Some(name) = of.makes.and_then(|makes| content.item_name(makes.item)) {
        lines.push(Line::Number("Makes".into(), name.to_owned()));
    }
    if let Some(keeps) = &of.keeps {
        if let Some((only, more)) = &keeps.only {
            let names = (only.iter().take(MOST_KEPT))
                .filter_map(|&item| content.item_name(item))
                .collect::<Vec<_>>();
            let more = only.len() - names.len() + *more as usize;
            let names = names.join(", ");
            let says = match (names.is_empty(), more) {
                (false, 0) => names,
                (false, more) => format!("{names} and {more} more"),
                // Of mods that are gone.
                (true, _) => "Nothing there is now".to_owned(),
            };
            lines.push(Line::Number("Only".into(), says));
        }
        if let Some(most) = keeps.most {
            let most = format!("{} of each", format_count(most.into()));
            lines.push(Line::Number("Up to".into(), most));
        }
    }
    // Short of power, and why.
    let role = power_role(content, machine);
    let power = of.power.unwrap_or_default();
    let uses = role == Some(PowerRole::Uses);
    let short = uses && power.supply != Supply::Enough;
    // One that makes its own doesn't need a line.
    let makes_its_own = machine.burns.is_some()
        || (of.energy.as_ref()).is_some_and(|energy| energy.generate + energy.max_generate > 0);
    // One that's short stops and starts, many times a second, and waits
    // before it starts the next.
    let working = (of.progress.as_ref()).is_some_and(|progress| match progress.status {
        RecipeStatus::Running => true,
        RecipeStatus::NoEnergy => short,
        RecipeStatus::Idle
        | RecipeStatus::NothingChosen
        | RecipeStatus::NeedsHeat(_)
        | RecipeStatus::OutputFull => false,
    });
    let unjoined = uses && of.line.is_none() && !makes_its_own;
    if unjoined {
        lines.push(status("Not joined to any power", theme.made_first));
    }
    if let Some(line) = of.line.as_ref().filter(|_| uses) {
        if short {
            // It may look dark and still be working, so say if it is.
            let says = match (power.got, working) {
                (0, _) => "No power",
                (_, true) => "Working slowly: short of power",
                (_, false) => "Short of power",
            };
            lines.push(status(says, theme.made_first));
        }
        match power.supply {
            Supply::TooSlow => {
                lines.push(status("Can't take power any faster", theme.made_first));
            }
            Supply::Short => lines.extend(why_short(content, theme, pos, line)),
            Supply::Enough if line.state == LineState::Stopped => {
                lines.extend(why_short(content, theme, pos, line));
            }
            // It needs none while it waits for something else, but would
            // have none to start with.
            Supply::Enough
                if !makes_its_own
                    && (of.energy.as_ref()).is_some_and(|energy| energy.stored == 0)
                    && line.made == 0
                    && line.stored == 0 =>
            {
                lines.push(status("No power on its line", theme.made_first));
            }
            Supply::Enough => {}
        }
    }

    if let Some(progress) = &of.progress {
        let waits = progress.status == RecipeStatus::NoEnergy && unjoined;
        if working {
            lines.push(Line::Meter {
                name: "Progress".into(),
                value: if progress.recipe.is_some() {
                    progress_text(progress)
                } else {
                    "Not started".into()
                },
                fraction: progress.fraction(),
                color: theme.progress,
            });
        } else if !waits {
            // Waiting for energy is said above, better.
            let color = match progress.status {
                RecipeStatus::Idle => theme.text_dim,
                RecipeStatus::Running
                | RecipeStatus::NoEnergy
                | RecipeStatus::NothingChosen
                | RecipeStatus::NeedsHeat(_)
                | RecipeStatus::OutputFull => theme.made_first,
            };
            let lacks = (of.makes)
                .and_then(|makes| Some((makes.lacks?, makes.more_lacks)))
                .filter(|_| progress.status == RecipeStatus::Idle);
            let (text, color) = match lacks {
                Some(((item, count), more)) => {
                    let name = content.item_name(item).unwrap_or_default();
                    let more = match more {
                        0 => String::new(),
                        1 => " and 1 other item".to_owned(),
                        more => format!(" and {more} other items"),
                    };
                    (
                        format!("Waiting for {count} {name}{more}"),
                        theme.made_first,
                    )
                }
                None => (
                    working_text(content, state, progress, of.burning.as_ref()),
                    color,
                ),
            };
            lines.push(Line::Status(text, color));
        }
    } else if of.burning.as_ref().is_some_and(|fire| !fire.is_lit())
        && (of.energy.as_ref()).is_some_and(|energy| energy.room() > 0)
    {
        // A generator, which has no recipe to say so.
        lines.push(status("Needs fuel", theme.made_first));
    }
    if let Some(fire) = of.burning.as_ref().filter(|fire| fire.is_lit()) {
        lines.push(Line::Meter {
            name: "Fuel".into(),
            value: burning_text(fire).replace('\n', " "),
            fraction: fire.fraction(),
            color: theme.fire,
        });
    }
    lines.extend(role.and_then(|role| power_line(theme, role, power)));
    if let Some(energy) = (of.energy.as_ref())
        .filter(|energy| energy.capacity > 0 && !short && !fuel_only(content, machine))
    {
        let stored = (energy.stored, energy.capacity);
        lines.push(Line::out_of("Stored", stored, format_energy, theme.energy));
    }
    // Those with something in them, or one that hasn't, if none have.
    let tanks = || of.tanks.iter().flat_map(|tanks| &tanks.0);
    let full: Vec<&Tank> = tanks().filter(|tank| tank.amount > 0).collect();
    let more = full.len().saturating_sub(MOST_TANKS);
    let shown = (full.into_iter()).take(MOST_TANKS).chain(
        tanks()
            .next()
            .filter(|_| tanks().all(|tank| tank.amount == 0)),
    );
    for tank in shown {
        let fluid = tank.fluid.as_deref();
        let state = fluid.and_then(|id| content.default_state(id));
        lines.push(Line::out_of(
            fluid.map_or_else(|| "Empty".into(), |fluid| fluid_name(content, fluid)),
            (tank.amount, tank.capacity),
            format_fluid,
            bright_fluid_color(content, state),
        ));
    }
    if more > 0 {
        let tanks = if more == 1 { "tank" } else { "tanks" };
        lines.push(status(&format!("{more} more {tanks}"), theme.text_dim));
    }
    if !of.items.is_empty() {
        lines.push(Line::Items(of.items.clone(), of.more_kinds));
    }
    lines
}

/// What a machine of this `role` gives a power line or gets of it, unless
/// that's nothing.
fn power_line(theme: &UiTheme, role: PowerRole, power: MachinePower) -> Option<Line> {
    let MachinePower {
        given, got, needed, ..
    } = power;
    let (name, watts) = match role {
        PowerRole::Uses if power.supply != Supply::Enough => {
            let gets = (got, needed);
            return Some(Line::out_of("Gets", gets, format_power, theme.made_first));
        }
        PowerRole::Uses => ("Uses", needed),
        PowerRole::Makes => ("Gives", given),
        PowerRole::Stores if got >= given => ("Charging", got - given),
        PowerRole::Stores => ("Giving", given - got),
    };
    (watts > 0).then(|| Line::Number(name.into(), format_power(watts)))
}

/// Why the machines on a power line go without, as seen from `from`:
/// nothing on one that's fine by now.
fn why_short(content: &Content, theme: &UiTheme, from: IVec3, line: &PowerLine) -> Option<Line> {
    let says = |text: &str, color| Line::Status(text.to_owned(), color);
    Some(match line.state {
        LineState::Stopped => says("Part of its line isn't loaded", theme.text_dim),
        LineState::Fine => return None,
        LineState::Short => says("Not enough power on its line", theme.made_first),
        LineState::TooFar => says("Part of its line is too far away to run", theme.made_first),
        LineState::HeldBack => weak_link(content, theme, from, line).unwrap_or_else(|| {
            let carries = format_power(line.limit);
            let text = format!("Its line can't carry over {carries}");
            says(&text, theme.missing)
        }),
    })
}

/// Which wire holds a line back, and where it is from `from`.
fn weak_link(content: &Content, theme: &UiTheme, from: IVec3, line: &PowerLine) -> Option<Line> {
    let text = part(content, from, line.weakest?, "This is full", "Held back by");
    Some(Line::Status(text, theme.missing))
}

/// Names a part of a network, looking from `from`: as `this` if it's the
/// one there, or what it is and where, after `other`.
fn part(
    content: &Content,
    from: IVec3,
    (at, state): (IVec3, BlockState),
    this: &str,
    other: &str,
) -> String {
    if at == from {
        return this.to_owned();
    }
    let name = &content.state(state).name;
    format!("{other} {name}, {}", way(at - from))
}

/// How a power line is doing, looking at the wire at `pos`.
fn wire_lines(content: &Content, theme: &UiTheme, pos: IVec3, line: &PowerLine) -> Vec<Line> {
    let mut lines = Vec::new();
    if let Some(reach) = line.no_cables {
        let says = format!("No cables: needs another within {reach} blocks, with nothing between");
        lines.push(Line::Status(says, theme.made_first));
    }
    let mut color = theme.energy;
    match line.state {
        LineState::Fine => {}
        LineState::Stopped => {
            lines.push(stopped(theme));
        }
        LineState::HeldBack => {
            color = theme.missing;
            lines.push(Line::Status("Its line can't carry enough".into(), color));
            lines.extend(weak_link(content, theme, pos, line));
        }
        LineState::Short => {
            lines.push(Line::Status("Not enough power".into(), theme.made_first));
        }
        LineState::TooFar => {
            lines.push(Line::Status("Not enough power".into(), theme.made_first));
            lines.push(too_far(theme));
        }
    }
    let carries = (line.carried, line.limit);
    lines.push(Line::out_of("Through it", carries, format_power, color));
    if line.needed > 0 {
        lines.push(Line::Number("Needed".into(), format_power(line.needed)));
    }
    if line.made > 0 || line.needed > 0 {
        lines.push(Line::Number("Made".into(), format_power(line.made)));
    }
    if line.capacity > 0 {
        let (stored, capacity) = (format_energy(line.stored), format_energy(line.capacity));
        let value = format!("{stored} of {capacity}");
        lines.push(Line::Number("Stored".into(), value));
    }
    lines
}

/// What a network that reaches into land that isn't loaded says.
fn stopped(theme: &UiTheme) -> Line {
    Line::Status("Stopped: part of it isn't loaded".into(), theme.text_dim)
}

/// What one with a machine on it that's too far away to run says.
fn too_far(theme: &UiTheme) -> Line {
    Line::Status("Part of it is too far away to run".into(), theme.made_first)
}

/// Which part of a network that carries all it can is the slowest, looking
/// at the one at `pos`: what to change for it to carry more.
fn slowest_part(
    content: &Content,
    theme: &UiTheme,
    pos: IVec3,
    slowest: Option<(IVec3, BlockState)>,
) -> Option<Line> {
    let text = part(
        content,
        pos,
        slowest?,
        "This is its slowest part",
        "Slowest part:",
    );
    Some(Line::Status(text, theme.text_dim))
}

/// How the pipes joined to the one at `pos` are doing.
fn pipe_lines(content: &Content, theme: &UiTheme, pos: IVec3, line: &FluidLine) -> Vec<Line> {
    let fluid = |id: &str| fluid_name(content, id);
    let wrong = |text| Line::Status(text, theme.made_first);
    let state = match &line.state {
        FluidState::Fine => None,
        FluidState::Stopped => Some(stopped(theme)),
        FluidState::Mixed => Some(wrong("Holds two fluids, so it takes no more in".to_owned())),
        FluidState::TooHot(hot) => Some(wrong(format!("{} is too hot for it", fluid(hot)))),
        FluidState::Refuses {
            fluid: other,
            holds,
        } => Some(wrong(format!(
            "Won't take {} with {}",
            fluid(other),
            fluid(holds)
        ))),
        FluidState::TooFar => Some(too_far(theme)),
        FluidState::Full => Some(wrong("Full, and nothing takes it".to_owned())),
    };
    let mut lines = Vec::from_iter(state);
    for held in &line.held {
        lines.push(Line::out_of(
            fluid_name(content, &held.fluid),
            (held.amount, line.capacity),
            format_fluid,
            bright_fluid_color(content, content.default_state(&held.fluid)),
        ));
    }
    if line.held.is_empty() {
        let holds = (0, line.capacity);
        let color = bright_fluid_color(content, None);
        lines.push(Line::out_of("Empty", holds, format_fluid, color));
    }
    let flows = (line.moved, line.limit);
    let rate = |amount| format!("{}/s", format_fluid(amount));
    lines.push(Line::out_of("Flows", flows, rate, theme.progress));
    if line.moved > 0 && line.moved >= line.limit {
        lines.extend(slowest_part(content, theme, pos, line.slowest));
    }
    lines
}

/// How the tubes joined to the one at `pos` are doing.
fn tube_lines(content: &Content, theme: &UiTheme, pos: IVec3, line: &ItemLine) -> Vec<Line> {
    let mut lines = Vec::new();
    let name = |item| content.item_name(item).unwrap_or("Missing item");
    match line.state {
        ItemLineState::Fine => {}
        ItemLineState::Stopped => lines.push(stopped(theme)),
        ItemLineState::TooFar => lines.push(too_far(theme)),
        ItemLineState::Stuck(item, at) => {
            let name = name(item);
            let text = if at == pos {
                format!("Stuck here: {name}")
            } else {
                format!("Stuck {}: {name}", way(at - pos))
            };
            lines.push(Line::Status(text, theme.made_first));
        }
        ItemLineState::Unwanted(item) => {
            let text = format!("Nothing takes {}", name(item));
            lines.push(Line::Status(text, theme.made_first));
        }
        // Not a fault: a line with more than enough to send comes to this.
        ItemLineState::NoRoom(item) => {
            let text = format!("No room for {}", name(item));
            lines.push(Line::Status(text, theme.text_dim));
        }
    }
    let tenths = |rate: f32| (rate * 10.0).round() / 10.0;
    lines.push(Line::Meter {
        name: "Carries".into(),
        value: format!("{} of {} items/s", tenths(line.sent), tenths(line.limit)),
        fraction: (line.sent / line.limit.max(f32::EPSILON)).min(1.0),
        color: theme.progress,
    });
    // Over a second, only whole items are counted.
    let most = if line.limit < 1.0 {
        line.limit
    } else {
        line.limit.floor()
    };
    if line.sent > 0.0 && line.sent >= most * 0.95 {
        lines.extend(slowest_part(content, theme, pos, line.slowest));
    }
    if !line.items.is_empty() {
        lines.push(Line::Items(line.items.clone(), line.more_kinds));
    }
    lines
}

/// Which way `to` is and how far, in blocks: `6 blocks west`, `9 blocks
/// north-east, 3 up`.
fn way(to: IVec3) -> String {
    const EIGHTHS: [&str; 8] = [
        "north",
        "north-east",
        "east",
        "south-east",
        "south",
        "south-west",
        "west",
        "north-west",
    ];
    let flat = to.as_vec3().xz();
    let blocks = |count: u32| format!("{count} block{}", if count == 1 { "" } else { "s" });
    let vertical = if to.y > 0 { "up" } else { "down" };
    if flat == Vec2::ZERO {
        return format!("{} {vertical}", blocks(to.y.unsigned_abs()));
    }
    let side = EIGHTHS[eighth(flat.x.atan2(-flat.y))];
    let along = format!("{} {side}", blocks(flat.length().round() as u32));
    match to.y {
        0 => along,
        y => format!("{along}, {} {vertical}", y.unsigned_abs()),
    }
}

/// Puts `panel` on the screen in place of what was there, at `most` so
/// tall, or nothing.
fn draw(commands: &mut Commands, theme: &UiTheme, root: Entity, panel: Option<&Panel>, most: f32) {
    let mut root = commands.entity(root);
    root.despawn_children();
    let Some(panel) = panel else {
        root.insert(Node {
            display: Display::None,
            ..default()
        });
        return;
    };
    root.insert((
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(GAP),
            min_width: px(if panel.lines.is_empty() {
                0.0
            } else {
                NARROWEST
            }),
            max_width: px(WIDEST),
            max_height: px(most.max(0.0)),
            overflow: Overflow::clip_y(),
            padding: UiRect::axes(px(theme.panel_padding), px(theme.panel_padding / 2.0)),
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::all(px(theme.row_radius)),
            ..default()
        },
        BackgroundColor(theme.panel),
        BorderColor::all(theme.panel_border),
    ))
    .with_children(|root| {
        root.spawn((
            Node {
                align_items: AlignItems::Center,
                column_gap: px(8),
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|title| {
            if let Some(item) = panel.icon {
                title.spawn(icon(item, theme.icon_size));
            }
            title
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|words| {
                    words.spawn((
                        Text::new(&panel.name),
                        theme.title_font(),
                        TextColor(theme.text),
                        Pickable::IGNORE,
                    ));
                    if let Some(from) = &panel.from {
                        words.spawn(words_of(theme, from, theme.text_dim));
                    }
                });
        });
        for line in &panel.lines {
            draw_line(root, theme, line);
        }
    });
}

fn draw_line(root: &mut ChildSpawnerCommands, theme: &UiTheme, line: &Line) {
    let row = Node {
        align_items: AlignItems::Center,
        column_gap: px(8),
        ..default()
    };
    let number = |root: &mut ChildSpawnerCommands, name: &str, value: &str| {
        root.spawn((
            Node {
                justify_content: JustifyContent::SpaceBetween,
                column_gap: px(16),
                ..row.clone()
            },
            Pickable::IGNORE,
            children![
                words_of(theme, name, theme.text_dim),
                words_of(theme, value, theme.text),
            ],
        ));
    };
    match line {
        Line::Status(text, color) => {
            root.spawn((
                row,
                Pickable::IGNORE,
                children![
                    (
                        Node {
                            width: px(8),
                            height: px(8),
                            flex_shrink: 0.0,
                            border_radius: BorderRadius::MAX,
                            ..default()
                        },
                        BackgroundColor(*color),
                        Pickable::IGNORE,
                    ),
                    words_of(theme, text, *color),
                ],
            ));
        }
        Line::Number(name, value) => number(root, name, value),
        Line::Meter {
            name,
            value,
            fraction,
            color,
        } => {
            number(root, name, value);
            let bar = Bar {
                fraction: *fraction,
                color: *color,
                vertical: false,
            };
            root.spawn((line_bar(theme, bar, percent(100)), Pickable::IGNORE));
        }
        Line::Items(items, more) => {
            root.spawn((row.clone(), Pickable::IGNORE))
                .with_children(|root| {
                    for &(item, count) in items {
                        root.spawn((
                            Node {
                                column_gap: px(2),
                                ..row.clone()
                            },
                            Pickable::IGNORE,
                            children![
                                icon(item, theme.icon_size / 2.0),
                                words_of(theme, &count.to_string(), theme.text),
                            ],
                        ));
                    }
                    if *more > 0 {
                        let text = format!("+{more} more");
                        root.spawn(words_of(theme, &text, theme.text_dim));
                    }
                });
        }
    }
}

fn icon(item: ItemState, size: f32) -> impl Bundle {
    (
        ItemIcon(Some(item)),
        Node {
            width: px(size),
            height: px(size),
            flex_shrink: 0.0,
            ..default()
        },
        Pickable::IGNORE,
    )
}

fn words_of(theme: &UiTheme, text: &str, color: Color) -> impl Bundle + use<> {
    (
        Text::new(text),
        theme.text_font(),
        TextColor(color),
        Pickable::IGNORE,
    )
}

#[cfg(test)]
mod tests;
