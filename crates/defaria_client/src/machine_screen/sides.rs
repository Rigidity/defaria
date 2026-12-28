//! A wrench opens all six faces, including those hidden by other blocks.
//! Selections always show the server's view, including another player's edits.
use super::{Replaced, close_on_server, machine_name};
use crate::{
    frame::{self, FrameTitle, button_row, frame_root, panel, spawn_close_button},
    input::actions::Actions,
    net::{FromServer, ReceiveSystems, ToServer},
    session::GameState,
    ui::{
        Prominent, UiScreen, UiTheme, button, button_node, screen::CloseScreens, scroll_panel,
        set_prominent, typing,
    },
};
use bevy::{prelude::*, ui_widgets::Activate};
use defaria_core::{
    content::{BlockState, Content, Direction, Machine, PortRole, title_case},
    machine::sides::Side,
    net::{ClientMessage, ServerMessage},
    settings::Action,
};

pub(super) struct SideScreenPlugin;

impl Plugin for SideScreenPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SideScreen>()
            .register_type::<SideButton>()
            .add_observer(closed)
            .add_observer(select)
            // Apply refreshes before Update handles Escape. A command flush
            // between opening the pause menu and closing screens would let
            // the same Escape immediately close that menu again.
            .add_systems(PreUpdate, open.after(ReceiveSystems))
            .add_systems(
                Update,
                (
                    close_on_server::<SideScreen>.in_set(CloseScreens),
                    close.run_if(not(typing)).in_set(CloseScreens),
                    show.after(CloseScreens),
                )
                    .chain(),
            );
    }
}

#[derive(Component, Reflect, Debug)]
#[reflect(Component)]
#[require(UiScreen)]
pub struct SideScreen {
    pub pos: IVec3,
    state: BlockState,
    aimed: Direction,
}

#[derive(Component, Reflect, Debug)]
#[reflect(Component)]
pub struct SideButton(pub Option<Side>);

fn open(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    screens: Query<(Entity, &SideScreen)>,
    actions: Actions,
    content: Res<Content>,
    theme: Res<UiTheme>,
) {
    // A turn refreshes an existing panel. A delayed state update must
    // never reopen one the player has already dismissed.
    let mut request = None;
    for FromServer(msg) in messages.read() {
        match *msg {
            ServerMessage::OpenScreen { pos, state, side } => request = Some((pos, state, side)),
            ServerMessage::Sides { state, .. } => {
                if let Some((_, current, _)) = &mut request {
                    *current = state;
                } else if let Ok((_, screen)) = screens.single()
                    && state != screen.state
                    && let Some((old, new)) =
                        content.machine(screen.state).zip(content.machine(state))
                    && (old.sides != new.sides || old.ports != new.ports)
                {
                    request = Some((screen.pos, state, Some(screen.aimed)));
                }
            }
            _ => {}
        }
    }
    let Some((pos, state, side)) = request else {
        return;
    };
    for (screen, _) in &screens {
        commands.entity(screen).try_insert(Replaced).try_despawn();
    }
    let Some(side) = side else { return };
    let Some(machine) = content.machine(state) else {
        return;
    };
    let key = actions.binding(Action::Inventory).label();
    let name = machine_name(&content, state);
    let kinds: Vec<_> = machine.side_kinds().collect();
    let column = |parent: &mut ChildSpawnerCommands, kinds: &[usize]| {
        let list = Node {
            flex_grow: 1.0,
            height: percent(100),
            min_width: px(0),
            flex_direction: FlexDirection::Column,
            row_gap: px(9),
            ..default()
        };
        scroll_panel(parent, &theme, list, theme.slot_size, (), |list| {
            for &kind in kinds {
                rows(list, &theme, &content, machine, side, kind);
            }
        });
    };
    let reset = |row: &mut ChildSpawnerCommands| {
        row.spawn((SideButton(None), button(&theme, "Reset all sides")));
    };
    commands
        .spawn((
            Name::new("Machine sides"),
            SideScreen {
                pos,
                state,
                aimed: side,
            },
            DespawnOnExit(GameState::Playing),
            frame_root(&theme),
        ))
        .with_children(|root| {
            if kinds.len() == 1 {
                panel(root, &theme, &name, px(frame::SIZE.y), |panel| {
                    column(panel, &kinds);
                    button_row(panel, |row| {
                        spawn_close_button(row, &theme, &key, "close");
                        reset(row);
                    });
                });
            } else {
                let title = FrameTitle {
                    name,
                    close: key,
                    ..default()
                };
                let (left, right) = kinds.split_at(kinds.len().div_ceil(2));
                frame::frame(
                    root,
                    &theme,
                    title,
                    (),
                    |half| {
                        column(half, left);
                        button_row(half, reset);
                    },
                    |half| column(half, right),
                );
            }
        });
}

fn rows(
    list: &mut ChildSpawnerCommands,
    theme: &UiTheme,
    content: &Content,
    machine: &Machine,
    aimed: Direction,
    kind: usize,
) {
    let network = &content.networks[kind];
    list.spawn((
        Text::new(network.name.clone()),
        theme.title_font(),
        TextColor(theme.text),
    ));
    let routes = machine.routes(kind);
    for face in Direction::ALL {
        let world = machine.sides[face as usize];
        let here = aimed == world;
        let name = match (machine.front, face) {
            (Some(_), Direction::North) => Some("Front"),
            (Some(_), Direction::South) => Some("Back"),
            (Some(_), Direction::West) => Some("Left"),
            (Some(_), Direction::East) => Some("Right"),
            _ => None,
        };
        let direction = title_case(world.name());
        let name = match name {
            Some(name) => format!("{name} ({})", &direction[..1]),
            None => direction,
        };
        list.spawn((
            Node {
                column_gap: px(6),
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                padding: UiRect::all(px(6)),
                border_radius: BorderRadius::all(px(theme.row_radius)),
                ..default()
            },
            BackgroundColor(if here {
                theme.slot_selected_fill
            } else {
                theme.slot
            }),
        ))
        .with_children(|row| {
            row.spawn((
                Text::new(name),
                theme.text_font(),
                TextColor(if here {
                    theme.slot_selected
                } else {
                    theme.text
                }),
                Node {
                    width: px(84),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
            row.spawn(Node {
                flex_wrap: FlexWrap::Wrap,
                flex_grow: 1.0,
                min_width: px(0),
                row_gap: px(4),
                column_gap: px(4),
                justify_content: JustifyContent::End,
                ..default()
            })
            .with_children(|buttons| {
                for source in routes.iter().copied().map(Some).chain([None]) {
                    let label = route_label(machine, kind, &routes, source);
                    buttons
                        .spawn((
                            SideButton(Some(Side { kind, face, source })),
                            button(theme, label),
                        ))
                        .insert(Node {
                            min_width: px(58),
                            ..button_node(theme)
                        });
                }
            });
        });
    }
}

fn route_label(
    machine: &Machine,
    kind: usize,
    routes: &[(Direction, PortRole)],
    source: Option<(Direction, PortRole)>,
) -> String {
    match source {
        None => "Off".to_string(),
        Some((from, role)) => {
            let word = match role {
                PortRole::Input => "In",
                PortRole::Output => "Out",
                _ => "Both",
            };
            if routes.iter().filter(|r| r.1 == role).count() > 1 {
                let port = machine.declared(kind, from).unwrap();
                let group = port
                    .slots
                    .map(|i| machine.slots[i].display_name())
                    .or_else(|| port.tank.map(|i| machine.tanks[i].display_name()))
                    .unwrap_or_default();
                format!("{word} · {group} ({})", port.face.name())
            } else {
                word.into()
            }
        }
    }
}

fn select(
    pressed: On<Activate>,
    screens: Query<&SideScreen>,
    buttons: Query<&SideButton>,
    mut out: MessageWriter<ToServer>,
) {
    if let Ok(screen) = screens.single()
        && let Ok(button) = buttons.get(pressed.entity)
    {
        out.write(ToServer(ClientMessage::SetSide {
            pos: screen.pos,
            change: button.0,
        }));
    }
}

fn show(
    mut commands: Commands,
    mut messages: MessageReader<FromServer>,
    content: Res<Content>,
    buttons: Query<(Entity, &SideButton, Has<Prominent>)>,
) {
    let Some((state, settings)) = messages
        .read()
        .filter_map(|FromServer(msg)| match msg {
            ServerMessage::Sides { state, settings } => Some((*state, settings)),
            _ => None,
        })
        .last()
    else {
        return;
    };
    let Some(machine) = content.machine(state) else {
        return;
    };
    for (entity, button, on) in &buttons {
        if let Some(side) = button.0 {
            let world = machine.sides[side.face as usize];
            let selected = settings.port(machine, side.kind, world)
                == side
                    .source
                    .and_then(|route| machine.route(side.kind, world, route));
            set_prominent(&mut commands, entity, selected, on);
        }
    }
}

fn close(mut commands: Commands, actions: Actions, screens: Query<Entity, With<SideScreen>>) {
    if actions.just_pressed(Action::Inventory) {
        for screen in &screens {
            commands.entity(screen).try_despawn();
        }
    }
}

fn closed(
    event: On<Remove<SideScreen>>,
    screens: Query<(&SideScreen, Has<Replaced>)>,
    mut out: MessageWriter<ToServer>,
) {
    if let Ok((screen, false)) = screens.get(event.entity) {
        out.write(ToServer(ClientMessage::CloseScreen(screen.pos)));
    }
}
