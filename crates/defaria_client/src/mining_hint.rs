//! Why a hit did nothing, under the crosshair: "Needs a pickaxe". Shown
//! when the server says a hit on the block the local player aims at did no
//! damage ([`BlockEffectKind::Blocked`]), beside the dull sound it makes
//! (`sound`), and gone [`HINT_TIME`] later, or once a hit does some.

use bevy::prelude::*;

use crate::{net::FromServer, session::GameState, ui::UiTheme};
use defaria_core::{
    content::Content,
    effect::BlockEffectKind,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    mining::{Blocked, aim, hit_rule},
    net::ServerMessage,
    player::{Eyes, LocalPlayer},
    world::Voxels,
};

/// How long the hint stays after the last hit that did nothing, in
/// seconds; it fades over the last [`HINT_FADE`] of them.
pub const HINT_TIME: f32 = 1.6;
pub const HINT_FADE: f32 = 0.4;

/// How far under the middle of the screen it is, in pixels.
const BELOW: f32 = 22.0;

pub struct MiningHintPlugin;

impl Plugin for MiningHintPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<MiningHint>()
            .add_message::<FromServer>()
            .add_systems(OnEnter(GameState::Playing), spawn_hint)
            .add_systems(Update, show_hint.run_if(in_state(GameState::Playing)));
    }
}

/// The hint's text, and the seconds it has left.
#[derive(Component, Reflect, Debug, Default, Clone, Copy)]
#[reflect(Component)]
pub struct MiningHint(pub f32);

fn spawn_hint(mut commands: Commands, theme: Res<UiTheme>) {
    commands.spawn((
        Name::new("Mining hint"),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            top: percent(50),
            justify_content: JustifyContent::Center,
            ..default()
        },
        Pickable::IGNORE,
        DespawnOnExit(GameState::Playing),
        children![(
            MiningHint::default(),
            Text::default(),
            theme.text_font(),
            TextColor(Color::WHITE),
            TextShadow {
                offset: Vec2::splat(1.0),
                ..default()
            },
            Node {
                margin: UiRect::top(px(BELOW)),
                ..default()
            },
            Pickable::IGNORE,
        )],
    ));
}

/// What a block that `blocked` a hit needs, `kind` being its kind of tool.
pub fn hint_text(blocked: Blocked, kind: &str) -> String {
    let kind = kind.replace('_', " ");
    match blocked {
        Blocked::Kind => {
            let vowel = kind.starts_with(['a', 'e', 'i', 'o', 'u']);
            format!("Needs {} {kind}", if vowel { "an" } else { "a" })
        }
        Blocked::Level => format!("Needs a better {kind}"),
        Blocked::Never => "Can't be broken".into(),
    }
}

/// Says why a hit on the block the local player aims at did nothing, and
/// fades it.
fn show_hint(
    time: Res<Time>,
    content: Res<Content>,
    voxels: Voxels,
    mut messages: MessageReader<FromServer>,
    players: Query<
        (
            Eyes,
            Option<(&Hotbar, &ActiveSlot)>,
            Option<(&Inventory, &GameMode)>,
        ),
        With<LocalPlayer>,
    >,
    mut hints: Query<(&mut MiningHint, &mut Text, &mut TextColor, &mut TextShadow)>,
) {
    let Some((mut hint, mut text, mut color, mut shadow)) = hints.iter_mut().next() else {
        return;
    };
    if hint.0 > 0.0 {
        hint.0 -= time.delta_secs();
    }
    let mut hits = (messages.read())
        .filter_map(|FromServer(message)| match message {
            ServerMessage::BlockEffect(effect) => Some(effect),
            _ => None,
        })
        .filter(|effect| matches!(effect.kind, BlockEffectKind::Blocked | BlockEffectKind::Hit))
        .peekable();
    if hits.peek().is_some()
        && let Some((eyes, hand, carrier)) = players.iter().next()
        && let Some(aimed) = aim(&content, &eyes.transform(), &voxels)
        && let Some(hit) = hits.filter(|effect| effect.pos == aimed.pos).last()
    {
        let item = hand
            .and_then(|(hotbar, active)| hotbar.item(*active))
            .filter(|&item| {
                carrier.is_none_or(|(inventory, &mode)| {
                    defaria_core::game_mode::has_one(mode, Some(inventory), item)
                })
            });
        // A block that takes a hit this can't explain (its drops don't fit,
        // or a script says so) says nothing.
        match hit_rule(&content, aimed.state, item) {
            Err(blocked) if hit.kind == BlockEffectKind::Blocked => {
                let needs = content.state(aimed.state).tool.as_ref();
                let kind = needs.map_or("", |needs| &needs.kind);
                text.set_if_neq(Text(hint_text(blocked, kind)));
                hint.0 = HINT_TIME;
            }
            _ => hint.0 = 0.0,
        }
    }
    let alpha = (hint.0 / HINT_FADE).clamp(0.0, 1.0);
    color.set_if_neq(TextColor(Color::WHITE.with_alpha(alpha)));
    let faded = TextShadow {
        color: TextShadow::default().color.with_alpha(0.75 * alpha),
        ..*shadow
    };
    if shadow.color != faded.color {
        *shadow = faded;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use bevy::state::app::StatesPlugin;
    use defaria_core::{
        content::{block, fixture},
        effect::BlockEffect,
        player::tests::local_player_at,
        testing::{chunk_app, insert_chunk},
        world::Chunk,
    };

    #[test]
    fn hints_name_the_tool() {
        assert_eq!(hint_text(Blocked::Kind, "pickaxe"), "Needs a pickaxe");
        assert_eq!(hint_text(Blocked::Kind, "axe"), "Needs an axe");
        assert_eq!(hint_text(Blocked::Kind, "rock_saw"), "Needs a rock saw");
        assert_eq!(
            hint_text(Blocked::Level, "pickaxe"),
            "Needs a better pickaxe"
        );
    }

    /// A hit that did nothing to the block aimed at says what it needs,
    /// for a while; one elsewhere, or that did something, says nothing.
    #[test]
    fn a_blocked_hit_says_what_the_block_needs() {
        let mut app = chunk_app(fixture().clone(), Duration::from_millis(100));
        app.add_plugins((StatesPlugin, MiningHintPlugin))
            .init_resource::<UiTheme>()
            .insert_state(GameState::Playing);
        let stone = IVec3::new(5, 1, 5);
        let mut chunk = Chunk::default();
        chunk.set_at(stone, block("stone"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        app.world_mut().spawn(local_player_at(
            Transform::from_xyz(2.5, 1.5, 5.5).looking_to(Vec3::X, Vec3::Y),
        ));
        app.update();
        let hit = |app: &mut App, pos, kind| {
            let effect = BlockEffect {
                pos,
                state: block("stone"),
                kind,
            };
            app.world_mut()
                .write_message(FromServer(ServerMessage::BlockEffect(effect)));
            app.update();
        };
        let shown = |app: &mut App| {
            let mut hints = app.world_mut().query::<(&Text, &TextColor)>();
            let (text, color) = hints.single(app.world()).unwrap();
            (color.0.alpha() > 0.0).then(|| text.0.clone())
        };
        assert_eq!(shown(&mut app), None);
        hit(&mut app, stone + IVec3::Y, BlockEffectKind::Blocked);
        assert_eq!(shown(&mut app), None);
        hit(&mut app, stone, BlockEffectKind::Blocked);
        assert_eq!(shown(&mut app).as_deref(), Some("Needs a pickaxe"));
        for _ in 0..(HINT_TIME * 10.0) as usize + 1 {
            app.update();
        }
        assert_eq!(shown(&mut app), None);
        hit(&mut app, stone, BlockEffectKind::Blocked);
        hit(&mut app, stone, BlockEffectKind::Hit);
        assert_eq!(shown(&mut app), None);
    }
}
