//! Tells each client of the cables strung between poles near it
//! ([`ServerMessage::Cables`]): those with an end in a chunk it has, and
//! the pole its player has picked with a wrench.

use bevy::prelude::*;

use super::{Connection, SendSystems};
use crate::network::{Networks, spans::PickedPole};
use defaria_core::{
    content::Content,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar, holds_wrench},
    inventory::Inventory,
    line_view::Cable,
    net::ServerMessage,
    world::ChunkCoord,
};

/// The least time between looks at which cables a client should have, in
/// seconds.
const BETWEEN: f32 = 0.1;

pub struct CablesPlugin;

impl Plugin for CablesPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<PickedPole>()
            .register_required_components::<Connection, Told>()
            .add_systems(Last, (let_go, tell_cables).chain().in_set(SendSystems));
    }
}

/// What a client was last told.
#[derive(Component, Debug, Default)]
struct Told {
    cables: Vec<Cable>,
    picked: Option<IVec3>,
    wait: f32,
}

/// A player who puts the wrench away has no pole picked any more.
fn let_go(
    content: Res<Content>,
    mut players: Query<(&mut PickedPole, &Hotbar, &ActiveSlot, &Inventory, &GameMode)>,
) {
    for (mut picked, hotbar, active, inventory, mode) in &mut players {
        if picked.0.is_some() && !holds_wrench(&content, hotbar, *active, inventory, *mode) {
            picked.0 = None;
        }
    }
}

fn tell_cables(
    time: Res<Time>,
    networks: Res<Networks>,
    mut players: Query<(&mut Connection, &PickedPole, &mut Told)>,
) {
    for (mut connection, picked, mut told) in &mut players {
        told.wait -= time.delta_secs();
        if told.wait > 0.0 && told.picked == picked.0 {
            continue;
        }
        told.wait = BETWEEN;
        let has = |pos: IVec3| connection.sent.contains(&ChunkCoord::split(pos).0.0);
        let mut cables: Vec<Cable> = (networks.cables())
            .filter(|&(a, b)| has(a) || has(b))
            .filter_map(|(a, b)| {
                Some(Cable {
                    ends: [(a, networks.state(a)?), (b, networks.state(b)?)],
                })
            })
            .collect();
        cables.sort_by_key(|cable| cable.ends.map(|(pos, _)| pos.to_array()));
        if cables != told.cables || picked.0 != told.picked {
            told.cables.clone_from(&cables);
            told.picked = picked.0;
            connection.send(ServerMessage::Cables {
                cables,
                picked: picked.0,
            });
        }
    }
}
