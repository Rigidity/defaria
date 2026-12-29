//! Tools heating up as players mine with them (see
//! `defaria_core::tool_heat` for the rules): each hit that does damage
//! heats the one it was made with ([`HitLanded`]), and `mining` lands none
//! with one that's venting.

use bevy::prelude::*;

use crate::mining::HitLanded;
use defaria_core::{
    content::{Content, GameSound},
    effect::SoundAt,
    mining::MiningSystems,
    physics::Body,
    player::Player,
    tool_heat::{ToolHeat, ToolHeats, cool_tools},
};

pub struct ToolHeatPlugin;

impl Plugin for ToolHeatPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<ToolHeats>()
            .add_message::<ToolHeated>()
            .add_message::<SoundAt>()
            .add_observer(give_the_player_heats)
            .add_systems(
                Update,
                (
                    cool_tools.before(MiningSystems),
                    heat_tools.after(MiningSystems),
                ),
            )
            // What scripts did to them, too, before the frame's sent.
            .add_systems(Last, sound_overheating.before(crate::server::SendSystems));
    }
}

/// A player's tool heated to this, or a script changed how hot it is: told
/// to that player's client.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct ToolHeated {
    pub player: Entity,
    pub heat: ToolHeat,
    /// Whether that overheated it.
    pub overheated: bool,
}

fn give_the_player_heats(add: On<Add<Player>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert_if_new(ToolHeats::default());
}

/// Heats the tool each hit was made with.
fn heat_tools(
    content: Res<Content>,
    mut landed: MessageReader<HitLanded>,
    mut players: Query<&mut ToolHeats>,
    mut heated: MessageWriter<ToolHeated>,
) {
    for hit in landed.read() {
        // (Looked at first, so tools that don't heat leave it unchanged.)
        if let Some(item) = hit.item
            && content.tool(item).is_some_and(|tool| tool.heat.is_some())
            && let Ok(mut heats) = players.get_mut(hit.player)
            && let Some(heat) = heats.work(&content, item, hit.seconds)
        {
            heated.write(ToolHeated {
                player: hit.player,
                heat,
                overheated: heat.venting > 0.0,
            });
        }
    }
}

/// A tool overheating is heard where its player is.
fn sound_overheating(
    content: Res<Content>,
    mut heated: MessageReader<ToolHeated>,
    players: Query<&Body>,
    mut sounds: MessageWriter<SoundAt>,
) {
    for heated in heated.read().filter(|heated| heated.overheated) {
        if let Ok(body) = players.get(heated.player) {
            let at = body.position + bevy::math::DVec3::Y;
            sounds.write_batch(SoundAt::item(
                &content,
                heated.heat.item,
                GameSound::Overheat,
                at,
            ));
        }
    }
}
