//! What the player looks at, at the top of the screen: the block's icon
//! and name, and for a machine or a wire, a few lines on how it's doing:
//! what's wrong first, then what it's working on, holds, and gets of
//! power. Shown while no screen is open, unless the player's setting for
//! it is off.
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
    machine_screen::{burning_text, format_energy, format_power, fraction, fuel_only, status_text},
    net::{FromServer, ReceiveSystems},
    notice::{HudTop, spawn_notices},
    replication::Replica,
    session::GameState,
    settings::PlayerSettings,
    ui::{
        Bar, ItemIcon, UiScreen, UiTheme, fluid_color, fluid_name, format_fluid, line_bar, playing,
    },
};
use defaria_core::{
    block_edit::{aims_at_fluid, fluid_target},
    content::{BlockState, Content, ItemState, Solver},
    game_mode::item_for_block,
    hotbar::{ActiveSlot, Hotbar},
    looked_at::{LookedAt, MachinePower, PowerLine, PowerRole},
    mining::aim,
    net::ServerMessage,
    player::{Eyes, LocalPlayer},
    recipe::RecipeStatus,
    replication::Kind,
    world::Voxels,
};

/// The longest the panel waits for the server to say how a block is doing
/// before it shows its name alone, in seconds.
const PATIENCE: f32 = 0.25;
/// How wide the panel is at least, and at most.
const NARROWEST: f32 = 200.0;
const WIDEST: f32 = 360.0;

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
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct LookedAtPanel;

/// What the panel shows now.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct Shown(pub Option<Panel>);

/// What the server last said of what the player looks at.
#[derive(Resource, Debug, Default)]
struct Said {
    of: Option<LookedAt>,
    /// How long the panel's waited for it to say more, in seconds.
    waited: f32,
}

/// What's looked at, in words.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub icon: Option<ItemState>,
    pub name: String,
    /// The mod it's from, when there are several.
    pub from: Option<String>,
    pub lines: Vec<Line>,
}

/// A line under the name.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// How it's doing, beside a dot in a colour saying how well.
    Status(String, Color),
    /// A number, by what it is.
    Number(&'static str, String),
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

fn spawn_panel(mut commands: Commands, top: Single<Entity, With<HudTop>>) {
    commands.entity(*top).with_child((
        Name::new("Looked at"),
        LookedAtPanel,
        Shown::default(),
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
    eyes: &Transform,
    held: Option<ItemState>,
) -> Option<Seen> {
    if aims_at_fluid(content, held)
        && let Some(hit) = fluid_target(eyes, content, voxels)
        && let Some((state, fluid)) = voxels.get_with_fluid(hit.block)
    {
        if content.state(state).is_fluid() {
            return Some(Seen::Fluid(state));
        }
        if state.is_air() {
            return fluid.map(|fluid| Seen::Fluid(fluid.kind));
        }
        return Some(Seen::Block(hit.block, state));
    }
    let aimed = aim(content, eyes, voxels)?;
    Some(Seen::Block(aimed.pos, aimed.state))
}

/// Whether the server has something to say of a block in `state`.
fn has_more(content: &Content, state: BlockState) -> bool {
    content.machine(state).is_some()
        || content
            .conduit(state)
            .is_some_and(|conduit| content.networks[conduit.network].solver == Solver::Energy)
}

/// Shows what's under the crosshair, made anew when any of it changes.
fn show(
    mut commands: Commands,
    time: Res<Time>,
    content: Res<Content>,
    theme: Res<UiTheme>,
    settings: Option<Res<PlayerSettings>>,
    voxels: Voxels,
    mut said: ResMut<Said>,
    (targeted, replicas): (Res<TargetedItem>, Query<&Replica>),
    player: Option<Single<(Eyes, Option<&Hotbar>, Option<&ActiveSlot>), With<LocalPlayer>>>,
    screens: Query<(), With<UiScreen>>,
    panel: Single<(Entity, &mut Shown), With<LookedAtPanel>>,
) {
    let on = settings.is_none_or(|settings| settings.0.show_looked_at) && playing(screens);
    let seen = player.filter(|_| on).and_then(|player| {
        let (eyes, hotbar, active) = player.into_inner();
        let item = targeted.0.and_then(|item| replicas.get(item).ok());
        if let Some(Kind::Item(item)) = item.map(|item| item.kind) {
            return Some(Seen::Item(item));
        }
        let held = hotbar.zip(active).and_then(|(h, active)| h.item(*active));
        seen(&content, &voxels, &eyes.transform(), held)
    });
    let (root, mut shown) = panel.into_inner();
    let asks = matches!(seen, Some(Seen::Block(_, state)) if has_more(&content, state));
    if !asks {
        said.waited = 0.0;
    }

    let wanted = match seen {
        None => None,
        Some(Seen::Item(item)) => Some(panel_of(
            content.item_name(item).unwrap_or_default().to_owned(),
            Some(item),
            content.item_of(item).map(|item| item.id.as_str()),
            &content,
        )),
        Some(Seen::Fluid(state)) => {
            let id = &content.block_of(state).id;
            let name = fluid_name(&content, id);
            Some(panel_of(name, None, Some(id), &content))
        }
        Some(Seen::Block(pos, state)) => {
            let of = said.of.clone().filter(|of| asks && of.pos == pos);
            if asks && of.is_none() && shown.0.is_some() && said.waited < PATIENCE {
                said.waited += time.delta_secs();
                return;
            }
            let mut panel = panel_of(
                content.state(state).name.clone(),
                item_for_block(&content, state),
                Some(&content.block_of(state).id),
                &content,
            );
            if let Some(of) = &of {
                said.waited = 0.0;
                panel.lines = lines(&content, &theme, state, of);
            }
            Some(panel)
        }
    };
    if shown.0 != wanted {
        draw(&mut commands, &theme, root, wanted.as_ref());
        shown.0 = wanted;
    }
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
pub fn lines(content: &Content, theme: &UiTheme, state: BlockState, of: &LookedAt) -> Vec<Line> {
    let Some(machine) = content.machine(state) else {
        return (of.line.as_ref())
            .map(|line| wire_lines(content, theme, of.pos, line))
            .unwrap_or_default();
    };
    let mut lines = Vec::new();
    let parts = &of.machine;
    let status = |text: &str, color| Line::Status(text.to_owned(), color);
    if let Some(says) = parts.status.as_ref().filter(|says| !says.0.is_empty()) {
        lines.push(status(&says.0, theme.text));
    }

    // Short of power, and why.
    let uses = (of.energy).filter(|energy| energy.does == PowerRole::Uses);
    let short = uses.is_some_and(|energy| energy.short);
    if uses.is_some() && of.line.is_none() {
        lines.push(status("Not joined to any power", theme.made_first));
    } else if short {
        lines.push(status("Short of power", theme.made_first));
    }
    if uses.is_some()
        && let Some(line) = &of.line
        && (short || line.frozen)
    {
        lines.push(why_short(content, theme, of.pos, line));
    }

    if let Some(progress) = &parts.progress {
        let text = status_text(progress, parts.burning.as_ref());
        match progress.status {
            RecipeStatus::Idle => lines.push(status(&text, theme.text_dim)),
            RecipeStatus::Running => lines.push(Line::Meter {
                name: "Working".into(),
                value: text,
                fraction: progress.fraction(),
                color: theme.progress,
            }),
            // Said above, better.
            RecipeStatus::NoEnergy if uses.is_some() && (short || of.line.is_none()) => {}
            RecipeStatus::NoEnergy | RecipeStatus::NeedsHeat(_) | RecipeStatus::OutputFull => {
                lines.push(status(&text, theme.made_first));
            }
        }
    }
    if let Some(fire) = parts.burning.as_ref().filter(|fire| fire.is_lit()) {
        lines.push(Line::Meter {
            name: "Fuel".into(),
            value: burning_text(fire).replace('\n', " "),
            fraction: fire.fraction(),
            color: theme.fire,
        });
    }
    if let Some(energy) = of.energy {
        lines.extend(power_line(theme, energy));
    }
    if let Some(energy) = (parts.energy.as_ref())
        .filter(|energy| energy.capacity > 0 && !short && !fuel_only(content, machine))
    {
        lines.push(Line::Meter {
            name: "Stored".into(),
            value: format!(
                "{} of {}",
                format_energy(energy.stored),
                format_energy(energy.capacity)
            ),
            fraction: fraction(energy.stored, energy.capacity),
            color: theme.energy,
        });
    }
    for tank in parts.tanks.iter().flat_map(|tanks| &tanks.0) {
        let fluid = tank.fluid.as_deref();
        lines.push(Line::Meter {
            name: fluid.map_or_else(|| "Empty".into(), |fluid| fluid_name(content, fluid)),
            value: format!(
                "{} of {}",
                format_fluid(tank.amount),
                format_fluid(tank.capacity)
            ),
            fraction: fraction(tank.amount, tank.capacity),
            color: fluid_bar(content, fluid),
        });
    }
    if !of.items.is_empty() {
        lines.push(Line::Items(of.items.clone(), of.more_kinds));
    }
    lines
}

/// The colour of a bar of `fluid`: its own, light enough to show on the
/// panel.
fn fluid_bar(content: &Content, fluid: Option<&str>) -> Color {
    let state = fluid.and_then(|id| content.default_state(id));
    let color = Hsla::from(fluid_color(content, state));
    color.with_lightness(color.lightness.max(0.55)).into()
}

/// What a machine gives a power line or gets of it, unless that's
/// nothing.
fn power_line(theme: &UiTheme, energy: MachinePower) -> Option<Line> {
    let MachinePower {
        given, got, needed, ..
    } = energy;
    let number = |name, watts| Some(Line::Number(name, format_power(watts)));
    match energy.does {
        PowerRole::Uses if energy.short => Some(Line::Meter {
            name: "Gets".into(),
            value: format!("{} of {}", format_power(got), format_power(needed)),
            fraction: fraction(got, needed),
            color: theme.made_first,
        }),
        PowerRole::Uses if needed > 0 => number("Uses", needed),
        PowerRole::Makes if given > 0 => number("Gives", given),
        PowerRole::Stores if got > given => number("Charging", got - given),
        PowerRole::Stores if given > got => number("Giving", given - got),
        _ => None,
    }
}

/// Why the machines on a power line go without, as seen from `from`.
fn why_short(content: &Content, theme: &UiTheme, from: IVec3, line: &PowerLine) -> Line {
    let (text, color) = if line.frozen {
        ("Part of its line isn't loaded".to_owned(), theme.text_dim)
    } else if !line.is_full() {
        ("Not enough power on its line".to_owned(), theme.made_first)
    } else if let Some(weakest) = weak_link(content, theme, from, line) {
        return weakest;
    } else {
        let carries = format_power(line.limit);
        let text = format!("Its line can't carry over {carries}");
        (text, theme.missing)
    };
    Line::Status(text, color)
}

/// Which wire holds a line back, and where it is from `from`.
fn weak_link(content: &Content, theme: &UiTheme, from: IVec3, line: &PowerLine) -> Option<Line> {
    let (at, state) = line.weakest?;
    let text = if at == from {
        "This is its weakest part".to_owned()
    } else {
        let name = &content.state(state).name;
        format!("Held back by {name}, {}", way(at - from))
    };
    Some(Line::Status(text, theme.missing))
}

/// How a power line is doing, looking at the wire at `pos`.
fn wire_lines(content: &Content, theme: &UiTheme, pos: IVec3, line: &PowerLine) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut color = theme.energy;
    if line.frozen {
        let text = "Stopped: part of it isn't loaded";
        lines.push(Line::Status(text.into(), theme.text_dim));
    } else if line.short && line.is_full() {
        color = theme.missing;
        lines.push(Line::Status("Can't carry enough".into(), color));
        lines.extend(weak_link(content, theme, pos, line));
    } else if line.short {
        lines.push(Line::Status("Not enough power".into(), theme.made_first));
    }
    lines.push(Line::Meter {
        name: "Carries".into(),
        value: format!(
            "{} of {}",
            format_power(line.carried),
            format_power(line.limit)
        ),
        fraction: fraction(line.carried, line.limit),
        color,
    });
    if line.needed > 0 {
        lines.push(Line::Number("Needed", format_power(line.needed)));
    }
    if line.made > 0 || line.needed > 0 {
        lines.push(Line::Number("Made", format_power(line.made)));
    }
    if line.capacity > 0 {
        let (stored, capacity) = (format_energy(line.stored), format_energy(line.capacity));
        lines.push(Line::Number("Stored", format!("{stored} of {capacity}")));
    }
    lines
}

/// Which way `to` is and how far, in blocks: `6 blocks west`, `9 blocks
/// north-east, 3 up`. North is -Z and east +X, as blocks' directions are.
pub fn way(to: IVec3) -> String {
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
    let eighth = flat.x.atan2(-flat.y) / std::f32::consts::FRAC_PI_4;
    let side = EIGHTHS[eighth.round().rem_euclid(8.0) as usize % 8];
    let along = format!("{} {side}", blocks(flat.length().round() as u32));
    match to.y {
        0 => along,
        y => format!("{along}, {} {vertical}", y.unsigned_abs()),
    }
}

/// Puts `panel` on the screen in place of what was there, or nothing.
fn draw(commands: &mut Commands, theme: &UiTheme, root: Entity, panel: Option<&Panel>) {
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
            row_gap: px(4),
            min_width: px(if panel.lines.is_empty() {
                0.0
            } else {
                NARROWEST
            }),
            max_width: px(WIDEST),
            padding: UiRect::axes(px(theme.panel_padding), px(theme.panel_padding / 2.0)),
            border: UiRect::all(px(theme.panel_edge)),
            border_radius: BorderRadius::all(px(theme.row_radius)),
            ..default()
        },
        BackgroundColor(theme.pod),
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
