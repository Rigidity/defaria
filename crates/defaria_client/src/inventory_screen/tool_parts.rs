//! The parts of the tool picked on the inventory screen, over its right half
//! while they're looked at: each part it has, and under it every other one
//! the player carries that fits, with what the tool would be like with it.
//! Clicking one fits it, and the old one goes in the pack. A button takes
//! the tool apart.
//!
//! For a part picked by itself it's the other way round: the tools it could
//! go on, and what could be put together with it.
//!
//! A **Parts** button by the picked item ([`PartsButton`], in `carried`)
//! opens and closes it, and shows for anything there's something to do
//! with. What's shown is worked out with the same rules the server goes by
//! (`defaria_core::tool_parts`), so nothing's offered that it would refuse.
//! Clicking twice does no more than once ([`ignore_second_click`]): the part
//! that came off is offered where the one clicked was.

use bevy::{prelude::*, ui::InteractionDisabled, ui_widgets::Activate};

use super::{
    carried::PickedItem, list::ListSystems, screen::InventoryScreen, trash::ignore_second_click,
};
use crate::{
    frame::dim_label,
    net::ToServer,
    session::GameState,
    ui::{
        ItemIcon, Prominent, UiTheme, button, pick_row, screen::CloseScreens, scroll_panel,
        set_prominent,
    },
};
use defaria_core::{
    content::{Content, ItemState},
    durability,
    inventory::{Inventory, ItemStack},
    net::ClientMessage,
    player::LocalPlayer,
    tool_heat::ToolHeats,
    tool_parts::{self, PartsChange, Refused},
};

pub struct ToolPartsPlugin;

impl Plugin for ToolPartsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PartsOpen>()
            .register_type::<PartsButton>()
            .register_type::<PartsPanel>()
            .add_observer(toggle)
            .add_observer(change)
            .add_systems(OnEnter(GameState::Playing), close)
            .add_systems(Update, show_parts.after(ListSystems).after(CloseScreens));
    }
}

const ICON: f32 = 24.0;
/// The most ways of putting something together that are listed.
const MOST_WAYS: usize = 32;

/// Whether the player's looking at the picked item's parts.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PartsOpen(pub bool);

/// The button that opens and closes the parts, by the picked item. Gone
/// where there's no panel for them or nothing to do.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct PartsButton;

/// Where the parts are shown, over the half of the frame it's spawned in.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct PartsPanel;

/// What the panel shows now.
#[derive(Component, Debug, Clone, Default, PartialEq)]
struct Shown(Option<PartsView>);

/// Closes the panel.
#[derive(Component, Debug, Clone, Copy)]
struct CloseParts;

/// Something that makes a change when it's clicked.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(bevy::ui_widgets::Button)]
pub struct ChangeButton(pub PartsChange);

/// What there is to do with the parts of an item.
#[derive(Debug, Clone, PartialEq)]
pub struct PartsView {
    pub icon: ItemState,
    pub name: String,
    /// Why nothing can be done now, if so.
    pub not_now: Option<String>,
    pub sections: Vec<Section>,
    /// For a tool: what takes it apart, if it can be.
    pub apart: Option<PartsChange>,
}

/// One part of a tool, or something to do with a loose part.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: String,
    /// The part the tool has now.
    pub has: Option<Choice>,
    pub choices: Vec<Choice>,
    /// What's said without any.
    pub none: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub icon: ItemState,
    pub name: String,
    /// How the tool would be with it, or how the part it has is.
    pub note: String,
    /// `None` for what's there already.
    pub change: Option<PartsChange>,
}

/// Whether there's anything to do with the parts of `item`: a tool made of
/// some, or one of them.
pub fn has_parts(content: &Content, item: ItemState) -> bool {
    !content.parts(item).is_empty() || content.part_of(item).next().is_some()
}

impl PartsView {
    /// What there is to do with `picked`, which is among what's carried.
    pub fn of(
        content: &Content,
        inventory: &Inventory,
        heats: Option<&ToolHeats>,
        picked: &ItemStack,
    ) -> Option<Self> {
        let sections = if content.parts(picked.item).is_empty() {
            loose(content, inventory, heats, picked)
        } else {
            fitted(content, inventory, picked)
        };
        if sections.is_empty() {
            return None;
        }
        let apart = (picked.data.copy)
            .filter(|_| !content.parts(picked.item).is_empty())
            .map(|tool| PartsChange::TakeApart { tool });
        let can = (apart.as_ref())
            .map(|apart| tool_parts::change(content, inventory, heats, apart).map(|_| ()));
        Some(Self {
            icon: picked.item,
            name: content
                .item_name(picked.item)
                .unwrap_or_default()
                .to_owned(),
            not_now: match can {
                Some(Err(Refused::Hot)) => Some("Too hot to change: let it cool.".to_owned()),
                _ => None,
            },
            sections,
            apart: apart.filter(|_| matches!(can, Some(Ok(())))),
        })
    }
}

/// Each part of `tool`, with what's carried that fits in its place.
fn fitted(content: &Content, inventory: &Inventory, tool: &ItemStack) -> Vec<Section> {
    let mut sections = Vec::new();
    for (index, part) in content.parts(tool.item).iter().enumerate() {
        let Some(now) = content.part(tool.item, index) else {
            continue;
        };
        let mut now = ItemStack::one(now);
        if part.wears {
            now.data.table = tool.data.table.clone();
            now.data.wear = tool.data.wear;
        }
        let choices = (inventory.entries().iter())
            .filter_map(|with| swap(content, inventory, tool, index, with, with))
            .collect();
        sections.push(Section {
            has: Some(Choice {
                icon: now.item,
                name: name(content, &now),
                note: condition(content, &now),
                change: None,
            }),
            choices,
            none: "You carry no other that fits.".to_owned(),
            title: content.part_name(tool.item, index).unwrap_or_default(),
        });
    }
    // What wears first: it's what's changed most.
    let wearing = content.wearing_part(tool.item).unwrap_or(0);
    if wearing < sections.len() {
        sections[..=wearing].rotate_right(1);
    }
    sections
}

/// `with` in place of part `index` of `tool`, as a choice that `shows` one of
/// the two, unless it doesn't fit or changes nothing. How hot the tool is
/// is said once, for all of them.
fn swap(
    content: &Content,
    inventory: &Inventory,
    tool: &ItemStack,
    index: usize,
    with: &ItemStack,
    shows: &ItemStack,
) -> Option<Choice> {
    let copy = tool.data.copy?;
    // Asked first, as most of what's carried doesn't.
    content.with_part(tool.item, index, with.item)?;
    let change = PartsChange::Swap {
        tool: copy,
        part: index,
        with: ItemStack {
            count: 1,
            ..with.clone()
        },
    };
    let after = tool_parts::change(content, inventory, None, &change).ok()?;
    let after = after.copy(copy)?;
    // Of the tool, `broken` would seem to be how it is now.
    let still = (shows.item == tool.item)
        .then(|| broken_until(content, after))
        .flatten();
    Some(Choice {
        icon: shows.item,
        name: name(content, shows),
        note: still.unwrap_or_else(|| difference(content, tool, after)),
        change: Some(change),
    })
}

/// The tools `part` could go on, and what it could be put together into
/// with the other parts carried.
fn loose(
    content: &Content,
    inventory: &Inventory,
    heats: Option<&ToolHeats>,
    part: &ItemStack,
) -> Vec<Section> {
    let mut onto = Vec::new();
    for tool in inventory.entries() {
        // One too hot to change isn't there to be offered.
        let hot = heats.is_some_and(|heats| !heats.of(tool.item).is_cold());
        for index in 0..content.parts(tool.item).len() {
            if !hot {
                onto.extend(swap(content, inventory, tool, index, part, tool));
            }
        }
    }
    let mut together = Vec::new();
    if content.part_of(part.item).next().is_none() {
        return Vec::new();
    }
    for (kind, place) in content.part_of(part.item) {
        // Every way to fill the other places from what's carried.
        let mut ways: Vec<Vec<ItemStack>> = vec![Vec::new()];
        for (index, of) in content.parts(kind).iter().enumerate() {
            let fits: Vec<&ItemStack> = if index == place {
                vec![part]
            } else {
                (inventory.entries().iter())
                    .filter(|stack| {
                        content
                            .item_state(stack.item)
                            .is_some_and(|s| s.item == of.item)
                    })
                    .collect()
            };
            ways = (ways.iter())
                .flat_map(|way| {
                    fits.iter().map(|&stack| {
                        let one = ItemStack {
                            count: 1,
                            ..stack.clone()
                        };
                        way.iter().cloned().chain([one]).collect()
                    })
                })
                .take(MOST_WAYS)
                .collect();
        }
        for parts in ways {
            let items: Vec<ItemState> = parts.iter().map(|part| part.item).collect();
            let others = (parts.iter().enumerate())
                .filter(|&(index, _)| index != place)
                .map(|(_, part)| name(content, part))
                .collect::<Vec<_>>();
            let change = PartsChange::Assemble { item: kind, parts };
            let Some(tool) = content.assembled(kind, &items) else {
                continue;
            };
            if let Ok(after) = tool_parts::change(content, inventory, None, &change) {
                // Two alike differ by how worn they'd be.
                let made = after.latest(tool);
                let worn = made.map_or_else(String::new, |made| {
                    broken_until(content, made).unwrap_or_else(|| condition(content, made))
                });
                let mut note = format!("with {}", others.join(" and "));
                if !worn.is_empty() {
                    note = format!("{note}, {worn}");
                }
                together.push(Choice {
                    icon: tool,
                    name: content.item_name(tool).unwrap_or_default().to_owned(),
                    note,
                    change: Some(change),
                });
            }
        }
    }
    vec![
        Section {
            title: "Fit it to".to_owned(),
            has: None,
            choices: onto,
            none: "You carry no tool it would change.".to_owned(),
        },
        Section {
            title: "Put together".to_owned(),
            has: None,
            choices: together,
            none: "You carry no other parts that go with it.".to_owned(),
        },
    ]
}

fn name(content: &Content, stack: &ItemStack) -> String {
    content.item_full_name(stack.item).unwrap_or_default()
}

/// How worn `part` is, if it wears.
fn condition(content: &Content, part: &ItemStack) -> String {
    if let Some(cell) = defaria_core::portable::Cell::read(content, part) {
        return crate::ui::slot::cell_description(cell);
    }
    durability::durability(content, part).map_or_else(String::new, |durability| {
        if durability.is_broken() {
            "broken".to_owned()
        } else {
            let (left, most) = durability.uses();
            format!("{left} of {most} uses left")
        }
    })
}

/// That `tool`, which isn't made yet, would be broken, if it would.
fn broken_until(content: &Content, tool: &ItemStack) -> Option<String> {
    durability::durability(content, tool).filter(|worn| worn.is_broken())?;
    let part = content.part_name(tool.item, content.wearing_part(tool.item)?)?;
    let part = part.to_lowercase();
    Some(format!("would be broken until its {part} is mended"))
}

/// How `after`, a tool with another part, differs from it `before`.
fn difference(content: &Content, before: &ItemStack, after: &ItemStack) -> String {
    if let Some(cell) = defaria_core::portable::Cell::read(content, after) {
        return crate::ui::slot::cell_description(cell);
    }
    let mut says = Vec::new();
    let worn = durability::durability(content, after);
    if durability::durability(content, before) != worn {
        says.push(condition(content, after));
        // It does nothing, however fast it was.
        if worn.is_some_and(|worn| worn.is_broken()) {
            return says.concat();
        }
    }
    if let (Some(was), Some(is)) = (content.tool(before.item), content.tool(after.item)) {
        let speed = |tool: &defaria_core::content::ToolStats| tool.damage / tool.interval;
        says.extend(more(speed(&was), speed(&is), "faster", "slower"));
        if is.level > was.level {
            says.push("for harder blocks".to_owned());
        } else if is.level < was.level {
            says.push("only for softer blocks".to_owned());
        }
        if let (Some(was), Some(is)) = (was.heat, is.heat) {
            let heats = more(was.heating, is.heating, "faster", "slower");
            says.extend(heats.map(|more| format!("heats {more}")));
            let cools = more(was.cooling, is.cooling, "faster", "slower");
            says.extend(cools.map(|more| format!("cools {more}")));
        }
    }
    if says.is_empty() {
        "works the same".to_owned()
    } else {
        says.join(", ")
    }
}

/// By how much `is` is `up` or `down` from `was`: `20% faster`.
fn more(was: f32, is: f32, up: &str, down: &str) -> Option<String> {
    let percent = ((is / was - 1.0) * 100.0).round();
    if !percent.is_finite() || percent == 0.0 {
        return None;
    }
    let way = if percent > 0.0 { up } else { down };
    Some(format!("{}% {way}", percent.abs()))
}

/// The panel, hidden, to go over all of the half it's spawned in, the rest
/// of which is hidden while it shows.
pub fn parts_panel(half: &mut ChildSpawnerCommands) {
    half.spawn((
        Name::new("Tool parts"),
        PartsPanel,
        Shown::default(),
        Node {
            display: Display::None,
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            row_gap: px(10),
            ..default()
        },
        ZIndex(1),
    ));
}

fn close(mut open: ResMut<PartsOpen>) {
    open.set_if_neq(PartsOpen(false));
}

/// Keeps the panel, and the button that opens it, in step with what's
/// picked and carried: worked out again when that changes, and filled again
/// only when it says something else, so a row held down still clicks.
fn show_parts(
    mut commands: Commands,
    theme: Res<UiTheme>,
    content: Res<Content>,
    picked: Res<PickedItem>,
    mut open: ResMut<PartsOpen>,
    player: Option<Single<(Ref<Inventory>, Option<Ref<ToolHeats>>), With<LocalPlayer>>>,
    mut panels: Query<(Entity, &mut Shown, &mut Node), Without<PartsButton>>,
    mut buttons: Query<(Entity, &mut Node, Has<Prominent>), With<PartsButton>>,
    spawned: Query<(), Or<(Added<PartsPanel>, Added<PartsButton>)>>,
    parents: Query<&ChildOf>,
    halves: Query<&Children>,
    mut seen: Query<&mut Visibility>,
) {
    if panels.is_empty() {
        // Opened again, a screen shows what it's for.
        open.set_if_neq(PartsOpen(false));
        return;
    }
    let Some((inventory, heats)) = player.map(|player| player.into_inner()) else {
        return;
    };
    let changed = picked.is_changed()
        || open.is_changed()
        || content.is_changed()
        || inventory.is_changed()
        || heats.as_ref().is_some_and(|heats| heats.is_changed())
        || !spawned.is_empty();
    if !changed {
        return;
    }
    let stack = (inventory.entries().iter()).find(|stack| picked.is(stack));
    let able = stack.filter(|stack| has_parts(&content, stack.item));
    if able.is_none() {
        open.set_if_neq(PartsOpen(false));
    }
    let display = |shown: bool| if shown { Display::Flex } else { Display::None };
    for (button, mut node, prominent) in &mut buttons {
        if node.display != display(able.is_some()) {
            node.display = display(able.is_some());
        }
        set_prominent(&mut commands, button, open.0, prominent);
    }
    let view = able
        .filter(|_| open.0)
        .and_then(|stack| PartsView::of(&content, &inventory, heats.as_deref(), stack));
    for (panel, mut shown, mut node) in &mut panels {
        if shown.0 == view {
            continue;
        }
        node.display = display(view.is_some());
        let half = parents.get(panel).ok().map(ChildOf::parent);
        let beside = half.and_then(|half| halves.get(half).ok());
        for &other in beside
            .into_iter()
            .flatten()
            .filter(|&&other| other != panel)
        {
            if let Ok(mut visibility) = seen.get_mut(other) {
                visibility.set_if_neq(if view.is_some() {
                    Visibility::Hidden
                } else {
                    Visibility::Inherited
                });
            }
        }
        commands
            .entity(panel)
            .despawn_related::<Children>()
            .with_children(|panel| {
                if let Some(view) = &view {
                    fill(panel, &theme, view);
                }
            });
        shown.0.clone_from(&view);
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

fn fill(panel: &mut ChildSpawnerCommands, theme: &UiTheme, view: &PartsView) {
    let row = || Node {
        column_gap: px(12),
        align_items: AlignItems::Center,
        flex_shrink: 0.0,
        ..default()
    };
    // A row that isn't clicked.
    let still = || Node {
        padding: UiRect::horizontal(px(10)),
        ..row()
    };
    let grows = || Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        ..default()
    };
    panel.spawn(row()).with_children(|heading| {
        heading.spawn(icon(view.icon, theme.icon_size));
        heading.spawn((
            Text::new(&view.name),
            theme.title_font(),
            TextColor(theme.text),
            grows(),
        ));
        heading.spawn((CloseParts, button(theme, "Back")));
    });
    let list = Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        height: percent(100),
        row_gap: px(4),
        ..default()
    };
    scroll_panel(panel, theme, list, 48.0, (), |list| {
        for section in &view.sections {
            list.spawn((
                Text::new(&section.title),
                theme.text_font(),
                TextColor(theme.slot_selected),
                Node {
                    margin: UiRect::top(px(6)),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
            if let Some(has) = &section.has {
                list.spawn(still())
                    .with_children(|row| choice(row, theme, has, theme.text));
                list.spawn((
                    dim_label(
                        theme,
                        if section.choices.is_empty() {
                            section.none.clone()
                        } else if view.not_now.is_some() {
                            "You carry these too, which fit:".to_owned()
                        } else {
                            "Click one to change it for:".to_owned()
                        },
                    ),
                    Node {
                        margin: UiRect::left(px(10)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                ));
            } else if section.choices.is_empty() {
                list.spawn((
                    dim_label(theme, section.none.clone()),
                    Node {
                        margin: UiRect::left(px(10)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                ));
            }
            for offered in &section.choices {
                if let (Some(change), None) = (&offered.change, &view.not_now) {
                    list.spawn((pick_row(theme), ChangeButton(change.clone())))
                        .with_children(|row| choice(row, theme, offered, theme.text));
                } else {
                    // Nothing happens on a click, so it doesn't light up.
                    list.spawn(still())
                        .with_children(|row| choice(row, theme, offered, theme.text_dim));
                }
            }
        }
    });
    if view.apart.is_none() && view.not_now.is_none() {
        return;
    }
    panel.spawn(row()).with_children(|foot| {
        if let Some(apart) = &view.apart {
            foot.spawn((ChangeButton(apart.clone()), button(theme, "Take apart")));
        } else {
            foot.spawn((InteractionDisabled, button(theme, "Take apart")));
        }
        if let Some(not_now) = &view.not_now {
            foot.spawn(dim_label(theme, not_now.clone()));
        }
    });
}

/// What a row says: an icon, a name in `color`, and a note under it.
fn choice(row: &mut ChildSpawnerCommands, theme: &UiTheme, choice: &Choice, color: Color) {
    row.spawn(icon(choice.icon, ICON));
    let words = Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        flex_basis: px(0),
        padding: UiRect::vertical(px(4)),
        ..default()
    };
    row.spawn((words, Pickable::IGNORE)).with_children(|words| {
        words.spawn((
            Text::new(&choice.name),
            theme.text_font(),
            TextColor(color),
            Pickable::IGNORE,
        ));
        if !choice.note.is_empty() {
            words.spawn(dim_label(theme, choice.note.clone()));
        }
    });
}

/// The button by the picked item opens the parts, and it or **Back** closes
/// them.
fn toggle(
    pressed: On<Activate>,
    buttons: Query<(), With<PartsButton>>,
    closes: Query<(), With<CloseParts>>,
    mut open: ResMut<PartsOpen>,
) {
    if buttons.contains(pressed.entity) {
        open.0 = !open.0;
    } else if closes.contains(pressed.entity) {
        open.0 = false;
    }
}

/// A row, or the button to take the tool apart, asks the server for it.
fn change(
    pressed: On<Activate>,
    buttons: Query<&ChangeButton>,
    screen: Option<Single<Entity, With<InventoryScreen>>>,
    mut to_server: MessageWriter<ToServer>,
    mut commands: Commands,
) {
    if let Ok(ChangeButton(change)) = buttons.get(pressed.entity) {
        to_server.write(ToServer(ClientMessage::ChangeParts(change.clone())));
        if let Some(screen) = screen {
            ignore_second_click(&mut commands, *screen);
        }
    }
}

#[cfg(test)]
mod tests;
