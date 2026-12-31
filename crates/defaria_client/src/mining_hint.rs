//! Why a hit did nothing, under the crosshair: "Needs a pickaxe". Shown
//! when the server says so of the local player's
//! ([`ServerMessage::HitBlocked`]), beside the dull sound everyone hears
//! (`sound`), and gone [`HINT_TIME`] later, or once it's out of date: the
//! player looks at a block (or half of one) it isn't true of or takes
//! something else in hand, or that block is hit or gone.

use bevy::prelude::*;

use crate::{net::FromServer, session::GameState, ui::UiTheme, ui::format::format_weights_apart};
use defaria_core::{
    content::{BlockState, Content, with_article},
    effect::BlockEffectKind,
    hotbar::ActiveSlot,
    mining::{Aimed, Blocked, aim},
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

/// The hint, whose text says why the hit did nothing.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct MiningHint {
    /// Seconds it has left.
    pub left: f32,
    /// The block hit, and its state, or its half's.
    pub pos: IVec3,
    pub state: BlockState,
    pub why: Blocked,
}

impl MiningHint {
    /// Whether it's as true of `aimed`: what it was said of, or another
    /// that needs the same tool, as along a wall.
    fn says(&self, content: &Content, aimed: &Aimed) -> bool {
        let needs = |state| content.state(state).tool.as_ref();
        match self.why {
            Blocked::Kind => {
                needs(self.state).map(|tool| &tool.kind)
                    == needs(aimed.state).map(|tool| &tool.kind)
            }
            Blocked::Level | Blocked::Broken => needs(self.state) == needs(aimed.state),
            Blocked::NoPower | Blocked::Never | Blocked::Full | Blocked::TooHeavy { .. } => {
                (self.pos, self.state) == (aimed.pos, aimed.state)
            }
        }
    }
}

/// What the hint's words are on.
#[derive(Component)]
struct HintPod;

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
            HintPod,
            Node {
                margin: UiRect::top(px(BELOW)),
                padding: UiRect::axes(px(10), px(2)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(Color::NONE),
            Pickable::IGNORE,
            children![(
                MiningHint {
                    left: 0.0,
                    pos: IVec3::ZERO,
                    state: BlockState::AIR,
                    why: Blocked::Never,
                },
                Text::default(),
                theme.text_font(),
                TextColor(Color::NONE),
                Pickable::IGNORE,
            )],
        )],
    ));
}

/// What a block that `blocked` a hit needs, `kind` being its kind of tool.
pub fn hint_text(blocked: Blocked, kind: &str) -> String {
    match blocked {
        Blocked::Kind => format!("Needs {}", tool_words(kind, false)),
        Blocked::Level => format!("Needs {}", tool_words(kind, true)),
        Blocked::Broken => format!("Your {} is broken: mend it", kind.replace('_', " ")),
        Blocked::NoPower => "Wear a pack with a charged cell".into(),
        Blocked::Never => "Can't be broken".into(),
        Blocked::Full => "Too heavy to carry".into(),
        Blocked::TooHeavy { weight, room } => {
            let (weight, room) = format_weights_apart(weight, room);
            format!("Too heavy to pick up: it weighs {weight}, and you can carry {room} more")
        }
    }
}

/// A tool of this `kind` in words, or, for a player holding one that isn't
/// good enough, a `better` one.
pub fn tool_words(kind: &str, better: bool) -> String {
    let kind = kind.replace('_', " ");
    match better {
        true => format!("a better {kind}"),
        false => with_article(&kind),
    }
}

/// Says why the local player's hit did nothing, and fades it.
fn show_hint(
    time: Res<Time>,
    theme: Res<UiTheme>,
    content: Res<Content>,
    voxels: Voxels,
    mut messages: MessageReader<FromServer>,
    players: Query<(Eyes, Option<Ref<ActiveSlot>>), With<LocalPlayer>>,
    mut hints: Query<(&mut MiningHint, &mut Text, &mut TextColor)>,
    mut pods: Query<&mut BackgroundColor, With<HintPod>>,
) {
    let Some((mut hint, mut text, mut color)) = hints.iter_mut().next() else {
        return;
    };
    if hint.left > 0.0 {
        hint.left -= time.delta_secs();
    }
    // A tool change dismisses the previous explanation. The server
    // may also send a new one with that very change, e.g. when a hit
    // automatically selects a tool but the pickup won't fit.
    let player = players.iter().next();
    if let Some((_, Some(slot))) = &player
        && slot.is_changed()
    {
        hint.left = 0.0;
    }
    for FromServer(message) in messages.read() {
        match message {
            &ServerMessage::HitBlocked { pos, state, why } => {
                let needs = content.state(state).tool.as_ref();
                let kind = needs.map_or("", |needs| &needs.kind);
                text.set_if_neq(Text(hint_text(why, kind)));
                *hint = MiningHint {
                    left: HINT_TIME,
                    pos,
                    state,
                    why,
                };
            }
            ServerMessage::BlockEffect(effect)
                if effect.pos == hint.pos && effect.kind != BlockEffectKind::Blocked =>
            {
                hint.left = 0.0;
            }
            _ => {}
        }
    }
    if hint.left > 0.0
        && let Some((eyes, _)) = player
        && aim(&content, &eyes.transform(), &voxels)
            .is_none_or(|aimed| !hint.says(&content, &aimed))
    {
        hint.left = 0.0;
    }
    let alpha = (hint.left / HINT_FADE).clamp(0.0, 1.0);
    let faded = |color: Color| color.with_alpha(color.alpha() * alpha);
    color.set_if_neq(TextColor(faded(theme.text)));
    for mut pod in &mut pods {
        pod.set_if_neq(BackgroundColor(faded(theme.pod)));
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
        player::tests::{local, local_player_at, put_local_eyes},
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
        for (weight, room, says) in [
            (803.0, 497.0, "it weighs 803, and you can carry 497 more"),
            (20.4, 19.6, "it weighs 20.4, and you can carry 19.6 more"),
            (3.0, 2.99, "it weighs 3, and you can carry 2.99 more"),
        ] {
            let heavy = hint_text(Blocked::TooHeavy { weight, room }, "axe");
            assert_eq!(heavy, format!("Too heavy to pick up: {says}"));
        }
        assert_eq!(
            hint_text(Blocked::Broken, "pickaxe"),
            "Your pickaxe is broken: mend it"
        );
    }

    /// A hit that did nothing says what the block needs, for a while, or
    /// until a hit on that block does something, or the player looks at
    /// one that needs something else or picks another slot.
    #[test]
    fn a_blocked_hit_says_what_the_block_needs() {
        let mut app = chunk_app(fixture().clone(), Duration::from_millis(100));
        app.add_plugins((StatesPlugin, MiningHintPlugin))
            .init_resource::<UiTheme>()
            .insert_state(GameState::Playing);
        let (pos, state) = (IVec3::new(5, 1, 5), block("stone"));
        let mut chunk = Chunk::default();
        chunk.set_at(pos, state);
        chunk.set_at(pos + IVec3::Z, state);
        chunk.set_at(pos - IVec3::Z, block("planks"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        let at_the_stone = Transform::from_xyz(2.5, 1.5, 5.5).looking_to(Vec3::X, Vec3::Y);
        app.world_mut()
            .spawn((local_player_at(at_the_stone), ActiveSlot(0)));
        app.update();
        let blocked = ServerMessage::HitBlocked {
            pos,
            state,
            why: Blocked::Kind,
        };
        let hit = |pos| {
            ServerMessage::BlockEffect(BlockEffect {
                pos,
                state,
                kind: BlockEffectKind::Hit,
            })
        };
        let shown = |app: &mut App, message: Option<ServerMessage>| {
            if let Some(message) = message {
                app.world_mut().write_message(FromServer(message));
            }
            app.update();
            let mut hints = app.world_mut().query::<(&Text, &TextColor)>();
            let (text, color) = hints.single(app.world()).unwrap();
            (color.0.alpha() > 0.0).then(|| text.0.clone())
        };
        let needs = Some("Needs a pickaxe");
        assert_eq!(shown(&mut app, None), None);
        assert_eq!(shown(&mut app, Some(blocked.clone())).as_deref(), needs);
        assert_eq!(shown(&mut app, Some(hit(pos + IVec3::Y))).as_deref(), needs);
        for _ in 0..(HINT_TIME * 10.0) as usize {
            app.update();
        }
        assert_eq!(shown(&mut app, None), None);
        assert_eq!(shown(&mut app, Some(blocked.clone())).as_deref(), needs);
        assert_eq!(shown(&mut app, Some(hit(pos))), None);
        // At the stone beside it, which needs the same, and at planks. That
        // one's too heavy says nothing of the other.
        for (why, text) in [
            (Blocked::Kind, "Needs a pickaxe"),
            (Blocked::Full, "Too heavy to carry"),
        ] {
            let blocked = ServerMessage::HitBlocked { pos, state, why };
            assert_eq!(shown(&mut app, Some(blocked)).as_deref(), Some(text));
            let at = |z: f32| at_the_stone.looking_at(Vec3::new(5.5, 1.5, z), Vec3::Y);
            put_local_eyes(&mut app, at(6.5));
            let same = (why == Blocked::Kind).then_some(text);
            assert_eq!(shown(&mut app, None).as_deref(), same);
            put_local_eyes(&mut app, at(4.5));
            assert_eq!(shown(&mut app, None), None);
            put_local_eyes(&mut app, at_the_stone);
        }
        assert_eq!(shown(&mut app, Some(blocked)).as_deref(), needs);
        let player = local(&mut app);
        app.world_mut().entity_mut(player).insert(ActiveSlot(1));
        assert_eq!(shown(&mut app, None), None);

        // A single blocked hit can also have switched to the right tool.
        app.world_mut().entity_mut(player).insert(ActiveSlot(0));
        let full = ServerMessage::HitBlocked {
            pos,
            state,
            why: Blocked::Full,
        };
        assert_eq!(
            shown(&mut app, Some(full)).as_deref(),
            Some("Too heavy to carry")
        );
    }
}
