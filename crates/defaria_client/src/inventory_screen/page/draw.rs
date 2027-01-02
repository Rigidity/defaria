//! Drawing an item's page: its nodes, which [`page`] spawns empty, filled
//! with what a [`PageView`] says.

use bevy::{prelude::*, ui::InteractionDisabled};

use super::view::{Act, Cell, ChoiceRow, Foot, PageView, RecipeView, Row, Section, SlotView};
use crate::{
    inventory_screen::{
        attributes::{Change, Compared},
        page::Pane,
        screen::rule,
        trash::{ask_to_trash, trash_button},
    },
    ui::{
        Faded, ItemIcon, ItemSlot, PickRow, Prominent, Tooltip, UiButton, UiTheme, button,
        button_node, item_slot, pick_row, scroll::ScrollsFor, scroll_panel,
    },
};
use defaria_core::{content::ItemState, inventory::ItemStack};

/// The icon of something in one of its rows.
const ROW_ICON: f32 = 24.0;
/// How big a fluid's colour is, and a variant's icon.
const SWATCH: f32 = 14.0;
const CHOICE_ICON: f32 = 20.0;
/// Between the parts of the page, and between the rows of one.
const PART_GAP: f32 = 10.0;
const ROW_GAP: f32 = 2.0;
/// How many more or fewer a click with Shift makes.
pub const BIG_STEP: u32 = 10;

/// The nodes a page fills.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct PageNodes {
    pub head: Entity,
    pub foot: Entity,
}

/// What a page shows now: `None` before it's first drawn.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct Shown(pub Option<PageView>);

/// The page, empty till it's filled, to fill a pane: but for its foot, which
/// [`page_foot`] has.
pub fn page(pane: &mut ChildSpawnerCommands, theme: &UiTheme) -> PageParts {
    let column = Node {
        flex_direction: FlexDirection::Column,
        ..default()
    };
    let head = Node {
        flex_shrink: 0.0,
        column_gap: px(6),
        align_items: AlignItems::Start,
        ..default()
    };
    let head = pane.spawn((Name::new("Page head"), head)).id();
    let list = Node {
        flex_grow: 1.0,
        flex_basis: px(0),
        min_width: px(0),
        height: percent(100),
        row_gap: px(PART_GAP),
        ..column
    };
    let body = scroll_panel(pane, theme, list, ROW_ICON, Name::new("Page"), |_| {});
    // The pointer's still up there after a click on a tab.
    pane.commands().entity(head).insert(ScrollsFor(body));
    PageParts { head, body }
}

/// A [`page`] that has no foot yet.
pub struct PageParts {
    head: Entity,
    body: Entity,
}

/// The page's buttons, at the very bottom of the screen: under the crafting
/// queue, which comes and goes, so they stay under the pointer.
pub fn page_foot(half: &mut ChildSpawnerCommands, page: PageParts) {
    let PageParts { head, body } = page;
    let foot = Node {
        flex_direction: FlexDirection::Column,
        flex_shrink: 0.0,
        row_gap: px(8),
        display: Display::None,
        ..default()
    };
    let foot = (Name::new("Page foot"), Pane::Foot, foot, ScrollsFor(body));
    let foot = half.spawn(foot).id();
    (half.commands().entity(body)).insert((PageNodes { head, foot }, Shown::default()));
}

/// Fills the page's `nodes`, its own scrolling part `body`, with `view`.
pub fn draw(
    commands: &mut Commands,
    theme: &UiTheme,
    body: Entity,
    nodes: &PageNodes,
    view: &PageView,
) {
    (commands.entity(nodes.head).despawn_related::<Children>())
        .with_children(|head| fill_head(head, theme, view));
    (commands.entity(body).despawn_related::<Children>())
        .with_children(|body| fill_body(body, theme, view));
    (commands.entity(nodes.foot).despawn_related::<Children>())
        .with_children(|foot| fill_foot(foot, theme, &view.foot));
}

/// The way back, and the tabs at the other end.
fn fill_head(head: &mut ChildSpawnerCommands, theme: &UiTheme, view: &PageView) {
    head.spawn((Act::Back, button(theme, "Back"))).insert(Node {
        margin: UiRect::right(auto()),
        flex_shrink: 0.0,
        ..button_node(theme)
    });
    // One by itself leads nowhere.
    if view.tabs.len() < 2 {
        return;
    }
    // Under each other when there are too many for a row, as a machine that's
    // made and used has.
    let tabs = Node {
        flex_wrap: FlexWrap::Wrap,
        justify_content: JustifyContent::FlexEnd,
        column_gap: px(6),
        row_gap: px(6),
        min_width: px(0),
        ..default()
    };
    head.spawn(tabs).with_children(|tabs| {
        for (tab, name) in &view.tabs {
            let mut button = tabs.spawn((Act::Tab(*tab), button(theme, name.as_str())));
            if *tab == view.tab {
                button.insert(Prominent);
            }
        }
    });
}

fn words(theme: &UiTheme, text: impl Into<String>, color: Color) -> impl Bundle {
    (
        Text::new(text),
        theme.text_font(),
        TextColor(color),
        Pickable::IGNORE,
    )
}

fn fill_body(body: &mut ChildSpawnerCommands, theme: &UiTheme, view: &PageView) {
    let column = |gap: f32| Node {
        flex_direction: FlexDirection::Column,
        flex_shrink: 0.0,
        row_gap: px(gap),
        ..default()
    };
    body.spawn(Node {
        column_gap: px(10),
        align_items: AlignItems::Center,
        flex_shrink: 0.0,
        ..default()
    })
    .with_children(|head| {
        let mut shown = head.spawn(item_slot(
            theme,
            ItemSlot {
                explained: true,
                ..view.slot.clone()
            },
        ));
        (shown.entry::<Node>()).and_modify(|mut node| node.flex_shrink = 0.0);
        if let Some(entry) = &view.entry {
            shown.insert(entry.clone());
        }
        let title = Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            min_width: px(0),
            ..column(2.0)
        };
        head.spawn(title).with_children(|title| {
            title.spawn((
                Text::new(&view.name),
                theme.title_font(),
                TextColor(theme.text),
            ));
            title.spawn(words(theme, &view.line, theme.text_dim));
        });
    });
    for row in &view.choices {
        choice_row(body, theme, row);
    }
    let section = |parent: &mut ChildSpawnerCommands, node: Node, section: &Section| {
        parent.spawn(node).with_children(|all| {
            section_title(all, theme, &section.title, &section.says);
            for row in &section.rows {
                section_row(all, theme, row);
            }
            if !section.slots.is_empty() {
                section_slots(all, theme, &section.slots);
            }
        });
    };
    if view.beside {
        let line = Node {
            column_gap: px(PART_GAP),
            flex_shrink: 0.0,
            ..default()
        };
        body.spawn(line).with_children(|line| {
            for shown in &view.sections {
                let half = Node {
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    min_width: px(0),
                    ..column(ROW_GAP)
                };
                section(line, half, shown);
            }
        });
    } else {
        for shown in &view.sections {
            section(body, column(ROW_GAP), shown);
        }
    }
    if !view.made_first.is_empty() {
        let first = view.made_first.join(", ");
        body.spawn(column(0.0))
            .with_children(|all| section_title(all, theme, "Made first", &first));
    }
    for (index, recipe) in view.recipes.iter().enumerate() {
        if index > 0 {
            body.spawn(rule(theme));
        }
        body.spawn(column(4.0))
            .with_children(|whole| recipe_view(whole, theme, recipe));
    }
    if let Some(numbers) = &view.numbers {
        body.spawn(column(1.0)).with_children(|all| {
            section_title(all, theme, &numbers.title, "");
            for row in &numbers.rows {
                number_row(all, theme, row);
            }
        });
    }
    if let Some((holds, each)) = view.inside.split_first() {
        body.spawn(column(1.0)).with_children(|all| {
            section_title(all, theme, holds, "");
            for line in each {
                all.spawn(words(theme, line.trim_start(), theme.text_dim));
            }
        });
    }
    if let Some(about) = &view.about {
        body.spawn((
            words(theme, about, theme.text_dim),
            Node {
                flex_shrink: 0.0,
                ..default()
            },
        ));
    }
}

fn section_title(parent: &mut ChildSpawnerCommands, theme: &UiTheme, title: &str, says: &str) {
    let line = Node {
        column_gap: px(8),
        margin: UiRect::bottom(px(2)),
        ..default()
    };
    parent.spawn(line).with_children(|line| {
        line.spawn((Text::new(title), theme.title_font(), TextColor(theme.text)));
        if !says.is_empty() {
            line.spawn((
                words(theme, says, theme.text_dim),
                Node {
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    ..default()
                },
            ));
        }
    });
}

fn section_slots(parent: &mut ChildSpawnerCommands, theme: &UiTheme, slots: &[SlotView]) {
    let line = Node {
        flex_wrap: FlexWrap::Wrap,
        align_items: AlignItems::Center,
        column_gap: px(theme.slot_gap),
        row_gap: px(theme.slot_gap),
        ..default()
    };
    parent.spawn(line).with_children(|line| {
        for view in slots {
            let mut shown = line.spawn(item_slot(theme, view.slot.clone()));
            if let Some(act) = &view.act {
                shown.insert(act.clone());
            }
            if !view.says.is_empty() {
                line.spawn((
                    words(theme, &view.says, theme.text_dim),
                    TextLayout::no_wrap(),
                    Node {
                        margin: UiRect::horizontal(px(8)),
                        ..default()
                    },
                ));
            }
        }
    });
}

/// A way to make something: who does it and how long it takes, over what
/// goes in and what comes of it.
fn recipe_view(whole: &mut ChildSpawnerCommands, theme: &UiTheme, recipe: &RecipeView) {
    let line = Node {
        column_gap: px(6),
        row_gap: px(4),
        align_items: AlignItems::Center,
        ..default()
    };
    whole.spawn(line.clone()).with_children(|line| {
        line.spawn((
            Text::new(&recipe.who),
            theme.title_font(),
            TextColor(theme.text),
            Node {
                flex_shrink: 1.0,
                ..default()
            },
        ));
        line.spawn((
            words(theme, &recipe.time, theme.text_dim),
            TextLayout::no_wrap(),
            Node {
                margin: UiRect::right(auto()),
                ..default()
            },
        ));
        if let Some((does, make)) = &recipe.make {
            line.spawn((make.clone(), button(theme, does.as_str())));
        }
    });
    let wrapped = Node {
        flex_wrap: FlexWrap::Wrap,
        ..line.clone()
    };
    whole.spawn(wrapped).with_children(|line| {
        for taken in &recipe.takes {
            cell(line, theme, taken);
        }
        line.spawn((
            words(theme, "makes", theme.text_dim),
            Node {
                margin: UiRect::horizontal(px(4)),
                ..default()
            },
        ));
        for given in &recipe.gives {
            cell(line, theme, given);
        }
    });
    if let Some((more, act)) = &recipe.more {
        whole
            .spawn(line)
            .with_child((act.clone(), button(theme, more.as_str())));
    }
}

fn cell(line: &mut ChildSpawnerCommands, theme: &UiTheme, cell: &Cell) {
    if let Some((slot, act)) = &cell.slot {
        let mut shown = line.spawn((act.clone(), item_slot(theme, slot.clone())));
        (shown.entry::<Node>()).and_modify(|mut node| node.flex_shrink = 0.0);
    }
    if let Some(color) = cell.swatch {
        line.spawn((
            Node {
                width: px(SWATCH),
                height: px(SWATCH),
                border_radius: BorderRadius::MAX,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(color),
            Pickable::IGNORE,
        ));
    }
    if !cell.text.is_empty() {
        line.spawn(words(theme, &cell.text, theme.text));
    }
}

fn icon(item: Option<ItemState>, size: f32) -> impl Bundle {
    (
        ItemIcon(item),
        Node {
            width: px(size),
            height: px(size),
            flex_shrink: 0.0,
            ..default()
        },
        Pickable::IGNORE,
    )
}

/// What varies, with every value it can have by its name, and what it is
/// then.
fn choice_row(body: &mut ChildSpawnerCommands, theme: &UiTheme, row: &ChoiceRow) {
    body.spawn(Node {
        column_gap: px(4),
        row_gap: px(4),
        flex_shrink: 0.0,
        flex_wrap: FlexWrap::Wrap,
        align_items: AlignItems::Center,
        ..default()
    })
    .with_children(|line| {
        line.spawn((
            words(theme, &row.label, theme.text),
            Node {
                width: percent(100),
                ..default()
            },
        ));
        for choice in &row.choices {
            let mut option = line.spawn((
                choice.act.clone(),
                UiButton,
                BackgroundColor(theme.button),
                BorderColor::all(theme.button_edge),
                Node {
                    column_gap: px(5),
                    padding: UiRect::axes(px(8), px(2)),
                    ..button_node(theme)
                },
            ));
            if choice.selected {
                option.insert(Prominent);
            }
            if !choice.able {
                option.insert(Faded);
            }
            option.with_children(|option| {
                if choice.icon.is_some() {
                    option.spawn(icon(choice.icon, CHOICE_ICON));
                }
                option.spawn((
                    words(theme, &choice.name, theme.text),
                    TextLayout::no_wrap(),
                ));
            });
        }
    });
}

/// An attribute, what it was if it changes, and what it is, in the colour of
/// how that's for the player. The words say it too, not the colour alone.
fn number_row(parent: &mut ChildSpawnerCommands, theme: &UiTheme, row: &Compared) {
    let color = match row.change {
        Change::Better => theme.enough,
        Change::Worse => theme.missing,
        Change::Same => theme.text,
    };
    parent
        .spawn(Node {
            column_gap: px(6),
            justify_content: JustifyContent::FlexEnd,
            ..default()
        })
        .with_children(|line| {
            line.spawn((
                words(theme, &row.now.name, theme.text_dim),
                TextLayout::no_wrap(),
                Node {
                    margin: UiRect::right(auto()),
                    ..default()
                },
            ));
            if let Some(was) = &row.was {
                let was = format!("{was} to");
                line.spawn((words(theme, was, theme.text_dim), TextLayout::no_wrap()));
            }
            line.spawn((words(theme, &row.now.text, color), TextLayout::no_wrap()));
        });
}

fn section_row(parent: &mut ChildSpawnerCommands, theme: &UiTheme, row: &Row) {
    let mut line = parent.spawn(pick_row(theme));
    match &row.act {
        Some(act) => {
            line.insert((act.clone(), PickRow::default()));
        }
        // Nothing happens on a click, so it doesn't light up.
        None => {
            line.remove::<PickRow>();
        }
    }
    if let Some(tooltip) = &row.tooltip {
        line.insert(Tooltip(tooltip.clone()));
    }
    line.entry::<Node>().and_modify(|mut node| {
        node.padding = UiRect::axes(px(6), px(2));
        node.column_gap = px(8);
    });
    line.with_children(|line| {
        if row.icon.is_some() {
            line.spawn(icon(row.icon, ROW_ICON));
        }
        // The note goes under the name where there's no room beside it.
        let about = Node {
            flex_grow: 1.0,
            flex_basis: px(0),
            min_width: px(0),
            flex_wrap: FlexWrap::Wrap,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: px(8),
            ..default()
        };
        line.spawn((about, Pickable::IGNORE)).with_children(|line| {
            let name = match &row.count {
                Some(count) => format!("{count} {}", row.name),
                None => row.name.clone(),
            };
            let color = if row.dim { theme.text_dim } else { theme.text };
            line.spawn(words(theme, name, color));
            if !row.note.is_empty() {
                line.spawn(words(theme, &row.note, row.tone.color(theme)));
            }
        });
    });
}

fn fill_foot(foot: &mut ChildSpawnerCommands, theme: &UiTheme, shows: &Foot) {
    let line = || Node {
        column_gap: px(6),
        align_items: AlignItems::Center,
        ..default()
    };
    let end = || Node {
        margin: UiRect::left(auto()),
        ..button_node(theme)
    };
    if *shows != Foot::Nothing {
        foot.spawn(rule(theme));
    }
    match shows {
        Foot::Nothing => {}
        Foot::Make {
            label,
            amount,
            most,
            all,
            make,
            says,
        } => {
            foot.spawn(words(theme, says, theme.text_dim));
            foot.spawn(line()).with_children(|line| {
                let mut step = |act: Act, label: &str, says: String, on: bool| {
                    let mut step = line.spawn((act, button(theme, label)));
                    step.insert(Tooltip(says));
                    if !on {
                        step.insert(InteractionDisabled);
                    }
                };
                let big = || format!("Shift: {BIG_STEP}");
                step(Act::Amount(-1), "-", big(), *amount > 1);
                step(Act::Amount(1), "+", big(), amount < most);
                let says = match all < most {
                    true => format!("{all} at once, as they don't stack"),
                    false => "As many as you can".to_owned(),
                };
                step(Act::AmountTo(*all), "All", says, amount < all);
                let mut go = line.spawn((Prominent, button(theme, label.as_str())));
                go.insert(end());
                match make {
                    Some(make) => go.insert(make.clone()),
                    None => go.remove::<Prominent>().insert(InteractionDisabled),
                };
            });
        }
        Foot::Fit { label, act, says } => {
            foot.spawn(line()).with_children(|line| {
                line.spawn((
                    words(theme, says, theme.text_dim),
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0),
                        ..default()
                    },
                ));
                line.spawn((act.clone(), Prominent, button(theme, label.as_str())));
            });
        }
        Foot::Carried {
            wear,
            stack,
            apart,
            says,
        } => {
            if let Some(says) = says {
                foot.spawn(words(theme, says, theme.text_dim));
            }
            foot.spawn(line()).with_children(|line| {
                // First, where the way to use it is looked for.
                if let Some(wear) = wear {
                    let mut on = line.spawn((Act::Wear(stack.clone()), button(theme, "Wear")));
                    on.insert(Tooltip(wear.says.clone()));
                    if !wear.able {
                        on.insert(InteractionDisabled);
                    }
                }
                let drops: &[(u32, &str)] = match stack.count {
                    1 => &[(1, "Drop")],
                    all => &[(1, "Drop 1"), (all, "Drop all")],
                };
                for &(count, label) in drops {
                    let stack = ItemStack {
                        count,
                        ..stack.clone()
                    };
                    line.spawn((Act::Drop(stack), button(theme, label)));
                }
                if let Some(apart) = apart {
                    line.spawn((apart.clone(), button(theme, "Take apart")));
                }
                // At the other end, so it isn't clicked by mistake for these.
                line.spawn(trash_button(theme))
                    .insert(end())
                    .observe(ask_to_trash);
            });
        }
        Foot::Take(stacks) => {
            foot.spawn(line()).with_children(|line| {
                for (index, stack) in stacks.iter().enumerate() {
                    let label = format!("Take {}", stack.count);
                    let mut take = line.spawn((Act::Take(stack.clone()), button(theme, label)));
                    if index == 0 {
                        take.insert(Prominent);
                    }
                }
            });
        }
    }
}
