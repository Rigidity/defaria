//! What a player holding a wrench, or a conduit to build with, is shown of
//! the lines they look at ([`ServerMessage::LineView`]): which way things
//! go along them, where they're full or stuck, and where machines join
//! them; and the cables strung between power poles, which everyone sees
//! ([`ServerMessage::Cables`]). `defaria_server`'s `server::line_view` and
//! `server::cables` work them out, and `defaria_client`'s modules of the
//! same names draw them.
//!
//! [`ServerMessage::LineView`]: crate::net::ServerMessage::LineView
//! [`ServerMessage::Cables`]: crate::net::ServerMessage::Cables

use bevy::prelude::*;

use crate::{
    content::{BlockState, Content, Direction, PortRole},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar, held_item, holds_wrench},
    inventory::Inventory,
};

/// The lines on what a player looks at: a conduit's own, or all those a
/// machine is on.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct LineView {
    pub lines: Vec<Line>,
    /// Ports of the machines on them, and every port of the machine looked
    /// at.
    pub ports: Vec<LinePort>,
}

/// One network, as far as it's near enough to show.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Line {
    /// Its kind, an index into [`Content::networks`].
    pub network: usize,
    pub runs: Vec<LineRun>,
    /// Whether anything moved along it in the last second.
    pub moving: bool,
    /// Where it's full or something's stuck in it.
    pub trouble: Vec<IVec3>,
}

/// A row of conduits without branches.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LineRun {
    /// Its ends, and each conduit between where it turns.
    pub path: Vec<IVec3>,
    /// Which way things go: 1 along the path, -1 back along it, 0 neither.
    pub way: i8,
}

/// A machine's port.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LinePort {
    pub pos: IVec3,
    pub face: Direction,
    /// An index into [`Content::networks`].
    pub network: usize,
    pub role: PortRole,
    /// Whether a conduit's joined to it.
    pub joined: bool,
}

/// A cable between two conduits that hold them, with the states they're in:
/// one may be in land the client doesn't have.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Cable {
    pub ends: [(IVec3, BlockState); 2],
}

/// Whether a player is shown lines: they hold a wrench, or a block that
/// joins them.
pub fn shows_lines(
    content: &Content,
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: &Inventory,
    mode: GameMode,
) -> bool {
    holds_wrench(content, hotbar, active, inventory, mode)
        || held_item(hotbar, active, Some(inventory), mode)
            .and_then(|item| content.item_state(item)?.block)
            .is_some_and(|block| content.conduit(block).is_some())
}

/// `path` with only its ends and where it turns. Each cable keeps both its
/// ends, however straight they go on.
pub fn turns(path: &[IVec3]) -> Vec<IVec3> {
    let mut out: Vec<IVec3> = Vec::new();
    for (i, &pos) in path.iter().enumerate() {
        let straight = i > 0 && i + 1 < path.len() && {
            let way = pos - path[i - 1];
            way == path[i + 1] - pos && way.abs().element_sum() == 1
        };
        if !straight {
            out.push(pos);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_keeps_its_ends_and_turns() {
        let at = |x, z| IVec3::new(x, 0, z);
        let path = [at(0, 0), at(1, 0), at(2, 0), at(2, 1), at(2, 2), at(2, 20)];
        assert_eq!(turns(&path), [at(0, 0), at(2, 0), at(2, 2), at(2, 20)]);
        assert_eq!(turns(&path[..2]), path[..2]);
        assert_eq!(turns(&path[..1]), path[..1]);
        assert!(turns(&[]).is_empty());
        let poles = [at(0, 0), at(8, 0), at(16, 0)];
        assert_eq!(turns(&poles), poles);
    }
}
