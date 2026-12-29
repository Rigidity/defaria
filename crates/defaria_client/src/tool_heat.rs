//! How hot the tool in the local player's hand is (see
//! `defaria_core::tool_heat`): a bar under the crosshair while it isn't
//! cold, with a mark where it starts to work faster and a word on what to
//! do about it, and what comes off it as it overheats and vents. (The hand
//! shows it too, in `hand`: it shakes harder and glows.) The colours, words
//! and particles are the tool's ([`HeatLook`]).
//!
//! The server says how hot a tool is after each hit
//! ([`ServerMessage::ToolHeat`]), which this puts on the local player, and
//! it cools here as it does there.

use bevy::prelude::*;

use crate::{
    fly_camera::EyeView,
    hotbar_ui::HotbarInput,
    net::FromServer,
    particles::{Burst, effect_burst},
    session::GameState,
    ui::{Bar, UiTheme, bar::DOT, line_bar},
};
use defaria_core::{
    content::{Content, HeatLook, HeatStats, ItemState},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    net::ServerMessage,
    player::LocalPlayer,
    tool_heat::{ToolHeat, ToolHeats, cool_tools},
};

/// How wide the bar is, in pixels, and how far under the middle of the
/// screen: under the mining hint.
const WIDTH: f32 = 120.0;
const BELOW: f32 = 48.0;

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
                (
                    take_heat,
                    cool_tools,
                    (show_heat, vent.before(crate::particles::SpawnBursts)).after(HotbarInput),
                )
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

/// The bar in it, the mark on that where the tool works faster, and the
/// word under it.
#[derive(Component)]
struct HeatLine;
#[derive(Component)]
struct HotMark;
#[derive(Component)]
struct HeatWord;
/// What the word is on, there only while there is one.
#[derive(Component)]
struct WordPod;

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
                row_gap: px(4),
                ..default()
            },
            Visibility::Hidden,
            Pickable::IGNORE,
            DespawnOnExit(GameState::Playing),
        ))
        .with_children(|root| {
            let cold = Bar {
                fraction: 0.0,
                color: theme.text,
                vertical: false,
            };
            root.spawn((
                Node {
                    padding: UiRect::axes(px(DOT), px(4)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(theme.pod),
                Pickable::IGNORE,
            ))
            .with_children(|pod| {
                pod.spawn((
                    HeatLine,
                    line_bar(&theme, cold, px(WIDTH)),
                    Pickable::IGNORE,
                ))
                .with_child((
                    HotMark,
                    Node {
                        position_type: PositionType::Absolute,
                        width: px(2),
                        height: px(DOT),
                        ..default()
                    },
                    BackgroundColor(theme.text),
                    Pickable::IGNORE,
                ));
            });
            root.spawn((
                WordPod,
                Node {
                    display: Display::None,
                    padding: UiRect::axes(px(10), px(2)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(theme.pod),
                Pickable::IGNORE,
            ))
            .with_child((
                HeatWord,
                Text::default(),
                theme.text_font(),
                TextColor(theme.text),
                Pickable::IGNORE,
            ));
        });
}

/// What the bar says of a tool as hot as `heat`: its colour, and the word
/// under it.
pub fn shown_heat<'a>(look: &'a HeatLook, stats: &HeatStats, heat: &ToolHeat) -> (Color, &'a str) {
    if heat.venting > 0.0 {
        (look.over, &look.words.over)
    } else if (look.warn).is_some_and(|warn| heat.heat >= warn.max(stats.hot)) {
        (look.over, &look.words.warn)
    } else if heat.heat >= stats.hot {
        (look.hot, &look.words.hot)
    } else {
        (look.warming, "")
    }
}

/// The local player's parts that say how hot what they hold is.
type Holding = (
    &'static ToolHeats,
    &'static Hotbar,
    &'static ActiveSlot,
    Option<&'static GameMode>,
);

/// The tool in hand, how it looks and how hot it is, if it heats up and
/// isn't cold. In creative it makes no difference, so isn't said.
fn in_hand<'a>(
    content: &'a Content,
    (heats, hotbar, active, mode): (&ToolHeats, &Hotbar, &ActiveSlot, Option<&GameMode>),
) -> Option<(&'a HeatLook, HeatStats, ToolHeat)> {
    let item = hotbar.item(*active)?;
    let stats = content.tool(item)?.heat?;
    let heat = heats.of(item);
    let shows = heat.heat > 0.0 && !mode.is_some_and(|mode| mode.is_creative());
    shows.then_some((content.heat_look(item)?, stats, heat))
}

fn show_heat(
    content: Res<Content>,
    players: Query<Holding, With<LocalPlayer>>,
    mut bars: Query<&mut Visibility, With<HeatBar>>,
    mut lines: Query<&mut Bar, With<HeatLine>>,
    mut marks: Query<&mut Node, With<HotMark>>,
    mut words: Query<&mut Text, With<HeatWord>>,
    mut pods: Query<&mut Node, (With<WordPod>, Without<HotMark>)>,
) {
    let held = (players.iter().next()).and_then(|holding| in_hand(&content, holding));
    for mut bar in &mut bars {
        bar.set_if_neq(match held {
            Some(_) => Visibility::Inherited,
            None => Visibility::Hidden,
        });
    }
    let Some((look, stats, heat)) = held else {
        return;
    };
    let (color, word) = shown_heat(look, &stats, &heat);
    for mut line in &mut lines {
        line.set_if_neq(Bar {
            fraction: heat.heat,
            color,
            ..*line
        });
    }
    let at = percent(stats.hot * 100.0);
    for mut mark in &mut marks {
        if mark.left != at {
            mark.left = at;
        }
    }
    for mut text in &mut words {
        if text.0 != word {
            text.0 = word.into();
        }
    }
    let display = match word {
        "" => Display::None,
        _ => Display::Flex,
    };
    for mut pod in &mut pods {
        if pod.display != display {
            pod.display = display;
        }
    }
}

/// Particles come off the tool in hand as it overheats, and then every so
/// often while it vents, as its look says.
fn vent(
    origin: crate::origin::Origin,
    time: Res<Time>,
    content: Res<Content>,
    players: Query<(Holding, &ToolHeats), With<LocalPlayer>>,
    views: Query<&GlobalTransform, With<EyeView>>,
    // The tools venting that have been seen to, and the seconds since the
    // last of what each vents: so one put away and taken out again goes on
    // as it was.
    mut seen: Local<Vec<(ItemState, f32)>>,
    mut bursts: MessageWriter<Burst>,
) {
    let Some((holding, heats)) = players.iter().next() else {
        return;
    };
    seen.retain(|&(item, _)| heats.of(item).venting > 0.0);
    let venting = in_hand(&content, holding).filter(|(_, _, heat)| heat.venting > 0.0);
    let (Some((look, _, heat)), Some(eyes)) = (venting, views.iter().next()) else {
        return;
    };
    let effect = match seen.iter_mut().find(|(item, _)| *item == heat.item) {
        None => {
            seen.push((heat.item, 0.0));
            look.overheats
        }
        Some((_, waited)) => {
            *waited += time.delta_secs();
            let due = look.vents.filter(|vents| *waited >= vents.every);
            if due.is_some() {
                *waited = 0.0;
            }
            due.map(|vents| vents.effect)
        }
    };
    if let Some(effect) = effect.and_then(|effect| content.particles.get(effect as usize)) {
        let at = origin.local(origin.previous(eyes)) + eyes.forward() * 0.7 + eyes.right() * 0.35
            - eyes.up() * 0.25;
        bursts.write(effect_burst(effect, at));
    }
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

    fn playing(content: Content) -> App {
        let mut app = chunk_app(content, Duration::from_millis(100));
        app.add_plugins((StatesPlugin, ToolHeatPlugin))
            .init_resource::<UiTheme>()
            .insert_state(GameState::Playing);
        app
    }

    /// The bar shows what the server says, cools on its own, names what to
    /// do, and is there only for a hot tool in hand, in survival.
    #[test]
    fn the_bar_says_how_hot_the_tool_in_hand_is() {
        let content = test_content(&[(
            "items/borer.json5",
            r##"{ texture: "fixture:moss", tool: { kind: "pickaxe", damage: 0.1, interval: 0.1,
                 heat: { heating: 0.2, cooling: 1, hot: 0.5, speed: 2, vent: 1,
                         look: { colors: { warming: "#0000ff", hot: "#00ff00", over: "#ff0000" },
                                 warn: 0.8 },
                         words: { hot: "Quick", warn: "Careful", over: "Boom" } } } }"##,
        )]);
        let borer = content.default_item("test:borer").unwrap();
        let mut app = playing(content);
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
        assert_eq!(shown(&mut app, Some((0.6, 0.0))), some("Quick"));
        assert_eq!(shown(&mut app, Some((0.9, 0.0))), some("Careful"));
        // It cools by itself, a tenth a frame.
        shown(&mut app, None);
        assert_eq!(shown(&mut app, None), some("Quick"));
        assert_eq!(shown(&mut app, Some((1.0, 1.0))), some("Boom"));
        app.world_mut().entity_mut(player).insert(ActiveSlot(1));
        assert_eq!(shown(&mut app, None), None);
        app.world_mut()
            .entity_mut(player)
            .insert((ActiveSlot(0), GameMode::Creative));
        assert_eq!(shown(&mut app, None), None);
        app.world_mut()
            .entity_mut(player)
            .insert(GameMode::Survival);
        assert_eq!(shown(&mut app, None), some("Boom"));
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(shown(&mut app, None), None, "vented");
    }

    /// The words and colours are the tool's own, by how hot it is; one that
    /// doesn't warn goes on as it is until it overheats.
    #[test]
    fn a_tools_look_says_what_its_heat_is_shown_as() {
        let look = |look: &str| {
            let content = test_content(&[(
                "items/saw.json5",
                &format!(
                    r##"{{ texture: "fixture:moss", tool: {{ kind: "axe", damage: 1, heat: {{
                         heating: 1, cooling: 1, hot: 0.5, vent: 1, look: {{ {look} }},
                         words: {{ hot: "Cold", warn: "Icing", over: "Frozen" }} }} }} }}"##
                ),
            )]);
            let saw = content.default_item("test:saw").unwrap();
            let stats = content.tool(saw).unwrap().heat.unwrap();
            let look = content.heat_look(saw).unwrap();
            [(0.4, 0.0), (0.5, 0.0), (0.9, 0.0), (1.0, 1.0)].map(|(heat, venting)| {
                let heat = ToolHeat {
                    item: saw,
                    heat,
                    venting,
                    working: 0.0,
                };
                let (color, word) = shown_heat(look, &stats, &heat);
                (color.to_srgba().to_u8_array_no_alpha(), word.to_owned())
            })
        };
        let (blue, cyan, white) = ([0, 0, 255], [0, 255, 255], [255; 3]);
        let colors = r##"colors: { warming: "#0000ff", hot: "#00ffff", over: "#ffffff" }"##;
        let shown = look(&format!("{colors}, warn: 0.8"));
        let of = |color: [u8; 3], word: &str| (color, word.to_owned());
        assert_eq!(
            shown,
            [
                of(blue, ""),
                of(cyan, "Cold"),
                of(white, "Icing"),
                of(white, "Frozen")
            ]
        );
        assert_eq!(look(colors)[2], of(cyan, "Cold"), "it never warns");
        // Below where it's hot, it warns from there.
        assert_eq!(look("warn: 0.1")[0], of(white, ""));
        assert_eq!(look("warn: 0.1")[1], of(white, "Icing"));
    }

    /// As it overheats one effect comes off it, then the other over and
    /// over until it's vented; a tool that names none gives none off.
    #[test]
    fn what_comes_off_a_venting_tool_is_its_own() {
        let bursts = |look: &str| {
            let content = test_content(&[
                (
                    "particles/puff.json5",
                    r##"{ count: 9, speed: 0, lift: 0, gravity: 0, spread: 0, colors: ["#ffffff"], life: 1, size: 0.1 }"##,
                ),
                (
                    "particles/wisp.json5",
                    r##"{ count: 1, colors: ["#ffffff"], life: 1, size: 0.1 }"##,
                ),
                (
                    "items/borer.json5",
                    &format!(
                        r#"{{ texture: "fixture:moss", tool: {{ kind: "pickaxe", damage: 0.1,
                             heat: {{ heating: 0.2, cooling: 1, vent: 1, look: {{ {look} }} }} }} }}"#
                    ),
                ),
            ]);
            let borer = content.default_item("test:borer").unwrap();
            let mut app = playing(content);
            app.init_resource::<crate::voxel_material::BlockTiles>()
                .add_plugins((
                    crate::origin::OriginPlugin,
                    crate::particles::ParticlePlugin,
                ));
            let mut hotbar = Hotbar::default();
            hotbar.assign(0, Some(borer));
            let player = app
                .world_mut()
                .spawn((
                    local_player_at(Transform::from_xyz(127.875, 0.0, 0.0)),
                    hotbar,
                    ActiveSlot(0),
                    GameMode::Survival,
                ))
                .id();
            app.world_mut().spawn((
                EyeView,
                GlobalTransform::from_translation(Vec3::X * 127.875),
            ));
            app.update();
            // Cross the origin boundary in the frame of the first puff.
            app.world_mut()
                .get_mut::<defaria_core::player::DrawnFeet>(player)
                .unwrap()
                .0
                .x = 128.0;
            let mut read = app
                .world()
                .resource::<Messages<Burst>>()
                .get_cursor_current();
            app.world_mut()
                .write_message(FromServer(ServerMessage::ToolHeat(ToolHeat {
                    item: borer,
                    heat: 1.0,
                    venting: 1.0,
                    working: 0.0,
                })));
            let mut counts = Vec::new();
            for frame in 0..15 {
                app.update();
                if frame == 0 && !look.is_empty() {
                    let world = app.world_mut();
                    let mut particles =
                        world.query_filtered::<&Transform, With<crate::particles::Particle>>();
                    let puff = particles.iter(world).next().unwrap();
                    assert!((puff.translation.x - (127.875 + 0.35 - 128.0)).abs() < 1e-5);
                }
                let messages = app.world().resource::<Messages<Burst>>();
                counts.extend(read.read(messages).map(|burst| burst.count));
            }
            counts
        };
        // Every fourth tenth of a second of the one it vents.
        let both = r#"overheats: "puff", vents: { particles: "wisp", every: 0.35 }"#;
        assert_eq!(bursts(both), [9, 1, 1]);
        assert_eq!(bursts(r#"overheats: "puff""#), [9]);
        assert!(bursts("").is_empty());
    }

    /// Putting a venting tool away and taking it out again doesn't
    /// overheat it again; another that's venting overheats as it's seen to.
    #[test]
    fn a_tool_overheats_once_however_its_held() {
        let borer = r##"{ texture: "fixture:moss", tool: { kind: "pickaxe", damage: 0.1,
            heat: { heating: 0.2, cooling: 1, vent: 10, look: { overheats: "puff" } } } }"##;
        let content = test_content(&[
            (
                "particles/puff.json5",
                r##"{ count: 9, colors: ["#ffffff"], life: 1, size: 0.1 }"##,
            ),
            ("items/one.json5", borer),
            ("items/two.json5", borer),
        ]);
        let tools = ["one", "two"].map(|id| content.default_item(&format!("test:{id}")).unwrap());
        let mut app = playing(content);
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(tools[0]));
        hotbar.assign(1, Some(tools[1]));
        app.world_mut().spawn((
            local_player_at(Transform::default()),
            hotbar,
            ActiveSlot(0),
            GameMode::Survival,
        ));
        app.world_mut().spawn((EyeView, GlobalTransform::default()));
        app.update();
        let player = local(&mut app);
        let mut read = (app.world().resource::<Messages<Burst>>()).get_cursor_current();
        for item in tools {
            app.world_mut()
                .write_message(FromServer(ServerMessage::ToolHeat(ToolHeat {
                    item,
                    heat: 1.0,
                    venting: 10.0,
                    working: 0.0,
                })));
        }
        let counts = [0, 2, 0, 1, 0, 1].map(|slot| {
            app.world_mut().entity_mut(player).insert(ActiveSlot(slot));
            app.update();
            read.read(app.world().resource::<Messages<Burst>>()).count()
        });
        assert_eq!(counts, [1, 0, 0, 1, 0, 0]);
    }
}
