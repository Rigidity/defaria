//! Placing blocks at once. When a right click would place the block in
//! hand (no earlier step of a use would claim it, and it can go there:
//! `block_edit::placing_for`, as the server decides), the client puts it
//! in its own copy of the world straight away and numbers the edit, which
//! goes with the use. Until the server says it's acted on that use
//! ([`ServerMessage::EditDone`]), the client keeps its block there over
//! whatever the server sends for that voxel, noting what the server has
//! there; then it takes the server's. If the server placed it too, nothing
//! changes; if it didn't (someone stood there, a script took the click),
//! the block goes: the edit is rolled back.
//!
//! Breaking isn't predicted: it takes time the server keeps, and its
//! cracks show how far along it is.

use bevy::{platform::collections::HashSet, prelude::*};
use defaria_core::{
    block_edit::{claimed_before_placing, placing_for},
    content::Content,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar, held_item},
    inventory::Inventory,
    net::ServerMessage,
    physics::Body,
    player::LocalPlayer,
    stats::Stats,
    use_action::{UseAction, UseStep},
    world::{ChunkCoord, VoxelBlock, Voxels},
};

use crate::{
    net::{ChunkReceived, FromServer, ReceiveSystems},
    session::GameState,
};

pub struct EditPredictionPlugin;

impl Plugin for EditPredictionPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PredictedEdits>()
            .add_systems(OnExit(GameState::Playing), forget)
            .add_systems(Update, predict_placing.in_set(UseStep::Place))
            .add_systems(PreUpdate, settle_edits.after(ReceiveSystems));
    }
}

/// The edits placed at once that the server hasn't answered yet.
#[derive(Resource, Debug, Default)]
pub struct PredictedEdits {
    /// The last edit numbered.
    last: u32,
    pending: Vec<Edit>,
    /// The edit this frame's use carries, for the use to take.
    pub this_use: Option<u32>,
    /// How many edits the server didn't make.
    pub rolled_back: u32,
}

impl PredictedEdits {
    /// How many are waiting for the server.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }
}

/// A voxel placed into at once: the last edit there, the block it placed,
/// and what the server has there as far as the client knows.
#[derive(Debug, Clone, Copy)]
struct Edit {
    number: u32,
    pos: IVec3,
    placed: VoxelBlock,
    server: VoxelBlock,
}

/// A world left: the next starts afresh.
fn forget(mut edits: ResMut<PredictedEdits>) {
    *edits = PredictedEdits::default();
}

/// Places the block in hand at once, for a use the server would place it
/// for: not one on a dropped item, which picks it up.
fn predict_placing(
    content: Res<Content>,
    mut voxels: Voxels,
    mut edits: ResMut<PredictedEdits>,
    player: Query<
        (
            &UseAction,
            &Hotbar,
            &ActiveSlot,
            Option<&Inventory>,
            Option<&GameMode>,
            &Body,
            Option<&Stats>,
        ),
        With<LocalPlayer>,
    >,
) {
    edits.this_use = None;
    let Ok((action, hotbar, active, inventory, mode, body, stats)) = player.single() else {
        return;
    };
    let Some(using) = action.pending() else {
        return;
    };
    if using.on_item {
        return;
    }
    let mode = mode.copied().unwrap_or_default();
    let Some(item) = held_item(hotbar, *active, inventory, mode) else {
        return;
    };
    if claimed_before_placing(&content, &voxels, &using, Some(item), mode, stats) {
        return;
    }
    let boxes = std::iter::once(body.aabb());
    let Some(placing) = placing_for(&content, &voxels, &using, item, mode, boxes) else {
        return;
    };
    let Some(server) = voxels.block(placing.pos) else {
        return;
    };
    edits.last += 1;
    let number = edits.last;
    // One entry a voxel (a slab, then its other half): the newest edit and
    // block, over what the server had before the first.
    match edits
        .pending
        .iter_mut()
        .find(|edit| edit.pos == placing.pos)
    {
        Some(edit) => {
            edit.number = number;
            edit.placed = placing.block;
        }
        None => edits.pending.push(Edit {
            number,
            pos: placing.pos,
            placed: placing.block,
            server,
        }),
    }
    edits.this_use = Some(number);
    voxels.set_block(placing.pos, placing.block);
}

/// Keeps the blocks placed at once over the chunks the server sends,
/// noting what it has there, and takes the server's once it's answered.
fn settle_edits(
    mut received: MessageReader<ChunkReceived>,
    mut messages: MessageReader<FromServer>,
    mut voxels: Voxels,
    mut edits: ResMut<PredictedEdits>,
) {
    let edits = &mut *edits;
    // The old chunk can go and its replacement at the same coordinates
    // arrive in one frame. Drop predictions before touching that chunk.
    // Edit numbers keep counting for the lifetime of the connection.
    let mut done = None;
    for FromServer(message) in messages.read() {
        match message {
            ServerMessage::ChunksOf { .. } => {
                edits.pending.clear();
                done = None;
            }
            ServerMessage::EditDone(number) => done = done.max(Some(*number)),
            _ => {}
        }
    }
    // The server's chunks are in place: each voxel holds the server's
    // block until it's placed into again, so it's read once.
    let received: HashSet<IVec3> = received.read().map(|ChunkReceived(coord)| *coord).collect();
    for edit in &mut edits.pending {
        if !received.contains(&ChunkCoord::split(edit.pos).0.0) {
            continue;
        }
        let Some(now) = voxels.block(edit.pos) else {
            continue;
        };
        edit.server = now;
        if now != edit.placed {
            voxels.set_block(edit.pos, edit.placed);
        }
    }
    // Gone with their chunks.
    edits.pending.retain(|edit| voxels.get(edit.pos).is_some());
    let Some(done) = done else {
        return;
    };
    for edit in edits.pending.extract_if(.., |edit| edit.number <= done) {
        if edit.server != edit.placed {
            edits.rolled_back += 1;
        }
        if voxels.block(edit.pos) != Some(edit.server) {
            voxels.set_block(edit.pos, edit.server);
        }
    }
}
