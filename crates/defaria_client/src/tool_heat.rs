//! How hot the tool in the local player's hand is (see
//! `defaria_core::tool_heat`): a bar under the crosshair while it isn't
//! cold, with a mark where it starts to work faster and a word on what to
//! do about it, and steam off it as it vents. (The hand shows it too, in
//! `hand`: it shakes harder and glows.)
//!
//! The server says how hot a tool is after each hit
//! ([`ServerMessage::ToolHeat`]), which this puts on the local player, and
//! it cools here as it does there.

use bevy::prelude::*;

use crate::{
    fly_camera::EyeView, hotbar_ui::HotbarInput, net::FromServer, particles::Burst,
    session::GameState, ui::UiTheme,
};
use defaria_core::{
    content::{Content, HeatStats},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    net::ServerMessage,
    player::LocalPlayer,
    tool_heat::{ToolHeat, ToolHeats, cool_tools},
};

/// The heat it's time to ease off from, before the tool overheats.
const WARN: f32 = 0.82;

/// The bar, in pixels, and how far under the middle of the screen it is:
/// under the mining hint.
const WIDTH: f32 = 120.0;
const HEIGHT: f32 = 8.0;
const BELOW: f32 = 48.0;
/// How far the mark sticks out of it.
const MARK: f32 = 3.0;
/// The line around it, so it shows how full it is in the dark too.
const EDGE: f32 = 1.0;
const EDGE_COLOR: Color = Color::srgba(1.0, 1.0, 1.0, 0.45);

const WARMING: Color = Color::srgb(0.45, 0.65, 0.8);
const HOT: Color = Color::srgb(1.0, 0.65, 0.15);
const TOO_HOT: Color = Color::srgb(1.0, 0.25, 0.15);

/// How often a venting tool lets off steam, in seconds.
const STEAM_EVERY: f32 = 0.12;

pub struct ToolHeatPlugin;

impl Plugin for ToolHeatPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ToolHeats>()
            .register_type::<HeatBar>()
            .add_message::<FromServer>()
            .add_message::<Burst>()
            .add_observer(give_the_player_heats)
            .add_systems(OnEnter(GameState::Playing), spawn_bar)
            .add_systems(
                Update,
                (take_heat, cool_tools, (show_heat, steam).after(HotbarInput))
                    .chain()
                    .run_if(in_state(GameState::Playing)),
            );
    }
}

fn give_the_player_heats(add: On<Add<LocalPlayer>>, mut commands: Commands) {
    commands.entity(add.entity).insert(ToolHeats::default());
}

/// Takes what the server says of the player's tools.
fn take_heat(
    mut messages: MessageReader<FromServer>,
    mut players: Query<&mut ToolHeats, With<LocalPlayer>>,
) {
    for FromServer(message) in messages.read() {
        if let (&ServerMessage::ToolHeat(heat), Ok(mut heats)) = (message, players.single_mut()) {
            heats.set(heat);
        }
    }
}

/// The heat bar, shown while the tool in hand isn't cold.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct HeatBar;

/// How full it is, the mark on it where the tool works faster, and the
/// word under it.
#[derive(Component)]
struct HeatFill;
#[derive(Component)]
struct HotMark;
#[derive(Component)]
struct HeatWord;

fn spawn_bar(mut commands: Commands, theme: Res<UiTheme>) {
    commands
        .spawn((
            Name::new("Tool heat"),
            HeatBar,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                top: percent(50),
                padding: UiRect::top(px(BELOW)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(MARK + 2.0),
                ..default()
            },
            Visibility::Hidden,
            Pickable::IGNORE,
            DespawnOnExit(GameState::Playing),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: px(WIDTH + 2.0 * EDGE),
                    height: px(HEIGHT + 2.0 * EDGE),
                    border: UiRect::all(px(EDGE)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.7)),
                BorderColor::all(EDGE_COLOR),
                Pickable::IGNORE,
            ))
            .with_children(|bar| {
                bar.spawn((
                    HeatFill,
                    Node {
                        height: percent(100),
                        ..default()
                    },
                    BackgroundColor(WARMING),
                    Pickable::IGNORE,
                ));
                bar.spawn((
                    HotMark,
                    Node {
                        position_type: PositionType::Absolute,
                        top: px(-MARK),
                        width: px(2),
                        height: px(HEIGHT + 2.0 * MARK),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                    Pickable::IGNORE,
                ));
            });
            root.spawn((
                HeatWord,
                Text::default(),
                theme.text_font(),
                TextColor(Color::WHITE),
                TextShadow {
                    offset: Vec2::splat(1.0),
                    ..default()
                },
                Pickable::IGNORE,
            ));
        });
}

/// What the bar says of a tool as hot as `heat`: its colour, and the word
/// under it.
pub fn heat_look(stats: &HeatStats, heat: &ToolHeat) -> (Color, &'static str) {
    if heat.venting > 0.0 {
        (TOO_HOT, "Overheated")
    } else if heat.heat >= WARN.max(stats.hot) {
        (TOO_HOT, "Ease off")
    } else if heat.heat >= stats.hot && stats.speed > 1.0 {
        (HOT, "Fast")
    } else {
        (WARMING, "")
    }
}

/// The local player's parts that say how hot what they hold is.
type Holding = (
    &'static ToolHeats,
    &'static Hotbar,
    &'static ActiveSlot,
    Option<&'static GameMode>,
);

/// The tool in hand and how hot it is, if it heats up and isn't cold. In
/// creative it makes no difference, so isn't said.
fn in_hand(
    content: &Content,
    (heats, hotbar, active, mode): (&ToolHeats, &Hotbar, &ActiveSlot, Option<&GameMode>),
) -> Option<(HeatStats, ToolHeat)> {
    let item = hotbar.item(*active)?;
    let stats = content.tool(item)?.heat?;
    let heat = heats.of(item);
    (heat.heat > 0.0 && !mode.is_some_and(|mode| mode.is_creative())).then_some((stats, heat))
}

fn show_heat(
    content: Res<Content>,
    players: Query<Holding, With<LocalPlayer>>,
    mut bars: Query<&mut Visibility, With<HeatBar>>,
    mut fills: Query<(&mut Node, &mut BackgroundColor), With<HeatFill>>,
    mut marks: Query<&mut Node, (With<HotMark>, Without<HeatFill>)>,
    mut words: Query<&mut Text, With<HeatWord>>,
) {
    let held = (players.iter().next()).and_then(|holding| in_hand(&content, holding));
    for mut bar in &mut bars {
        bar.set_if_neq(match held {
            Some(_) => Visibility::Inherited,
            None => Visibility::Hidden,
        });
    }
    let Some((stats, heat)) = held else {
        return;
    };
    let (color, word) = heat_look(&stats, &heat);
    let share = |of: f32| percent(of * 100.0);
    for (mut node, mut background) in &mut fills {
        if node.width != share(heat.heat) {
            node.width = share(heat.heat);
        }
        background.set_if_neq(BackgroundColor(color));
    }
    for mut node in &mut marks {
        if node.left != share(stats.hot) {
            node.left = share(stats.hot);
        }
    }
    for mut text in &mut words {
        if text.0 != word {
            text.0 = word.into();
        }
    }
}

/// Steam comes off the tool in hand while it vents: a puff as it
/// overheats, then a little at a time.
fn steam(
    time: Res<Time>,
    content: Res<Content>,
    players: Query<Holding, With<LocalPlayer>>,
    views: Query<&GlobalTransform, With<EyeView>>,
    // Seconds since the last of it, while it vents.
    mut since: Local<Option<f32>>,
    mut bursts: MessageWriter<Burst>,
) {
    let venting = (players.iter().next())
        .and_then(|holding| in_hand(&content, holding))
        .is_some_and(|(_, heat)| heat.venting > 0.0);
    let (true, Some(eyes)) = (venting, views.iter().next()) else {
        *since = None;
        return;
    };
    let started = since.is_none();
    let waited = since.unwrap_or(STEAM_EVERY) + time.delta_secs();
    if waited < STEAM_EVERY {
        *since = Some(waited);
        return;
    }
    *since = Some(0.0);
    bursts.write(Burst {
        at: eyes.translation() + eyes.forward() * 0.7 + eyes.right() * 0.35 - eyes.up() * 0.25,
        spread: Vec3::splat(0.06),
        ring: 0.0,
        count: if started { 12 } else { 2 },
        colors: vec![Color::srgb(0.9, 0.9, 0.9), Color::srgb(0.75, 0.75, 0.78)],
        speed: 0.3,
        lift: 0.8,
        gravity: -0.5,
        life: 0.5,
        size: 0.06,
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use bevy::state::app::StatesPlugin;
    use defaria_core::{
        player::tests::{local, local_player_at},
        testing::{chunk_app, test_content},
    };

    /// The bar shows what the server says, cools on its own, names what to
    /// do, and is there only for a hot tool in hand, in survival.
    #[test]
    fn the_bar_says_how_hot_the_tool_in_hand_is() {
        let content = test_content(&[(
            "items/borer.json5",
            r#"{ texture: "fixture:moss", tool: { kind: "pickaxe", damage: 0.1, interval: 0.1,
                 heat: { heating: 0.2, cooling: 1, hot: 0.5, speed: 2, vent: 1 } } }"#,
        )]);
        let borer = content.default_item("test:borer").unwrap();
        let mut app = chunk_app(content, Duration::from_millis(100));
        app.add_plugins((StatesPlugin, ToolHeatPlugin))
            .init_resource::<UiTheme>()
            .insert_state(GameState::Playing);
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(borer));
        app.world_mut().spawn((
            local_player_at(Transform::default()),
            hotbar,
            ActiveSlot(0),
            GameMode::Survival,
        ));
        app.update();
        let player = local(&mut app);
        // The word and how full, if it shows.
        let shown = |app: &mut App, heat: Option<(f32, f32)>| {
            if let Some((heat, venting)) = heat {
                app.world_mut()
                    .write_message(FromServer(ServerMessage::ToolHeat(ToolHeat {
                        item: borer,
                        heat,
                        venting,
                        working: 0.1,
                    })));
            }
            app.update();
            let mut bars = app
                .world_mut()
                .query_filtered::<&Visibility, With<HeatBar>>();
            let shows = *bars.single(app.world()).unwrap() == Visibility::Inherited;
            let mut words = app.world_mut().query_filtered::<&Text, With<HeatWord>>();
            let word = words.single(app.world()).unwrap().0.clone();
            shows.then_some(word)
        };
        let some = |word: &str| Some(word.to_string());
        assert_eq!(shown(&mut app, None), None);
        assert_eq!(shown(&mut app, Some((0.3, 0.0))), some(""));
        assert_eq!(shown(&mut app, Some((0.6, 0.0))), some("Fast"));
        assert_eq!(shown(&mut app, Some((0.9, 0.0))), some("Ease off"));
        // It cools by itself, a tenth a frame.
        shown(&mut app, None);
        assert_eq!(shown(&mut app, None), some("Fast"));
        assert_eq!(shown(&mut app, Some((1.0, 1.0))), some("Overheated"));
        app.world_mut().entity_mut(player).insert(ActiveSlot(1));
        assert_eq!(shown(&mut app, None), None);
        app.world_mut()
            .entity_mut(player)
            .insert((ActiveSlot(0), GameMode::Creative));
        assert_eq!(shown(&mut app, None), None);
        app.world_mut()
            .entity_mut(player)
            .insert(GameMode::Survival);
        assert_eq!(shown(&mut app, None), some("Overheated"));
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(shown(&mut app, None), None, "vented");
    }
}
