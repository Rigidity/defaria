//! Check crowns when their chunk loads or thaws, or a stem loses a log.
//! No per-frame forest scan. An unknown support across a streaming edge
//! waits. Loading a save rebuilds pending work from surviving parts.

use crate::{
    block_edit::DropRng,
    dropped_item::drop_block,
    simulation::{ChunkThawed, FrozenChunks},
};
use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use defaria_core::{
    content::{BlockState, Content, Feature, MAX_TREE_REACH, MAX_TRUNK, apart},
    day::WorldTime,
    perlin::splitmix64,
    world::{CHUNK_SIZE, Chunk, ChunkCoord, Stem, TreeChange, VoxelChanged, Voxels},
};
use std::collections::BTreeSet;

pub struct LeafDecayPlugin;

impl Plugin for LeafDecayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Decay>()
            .init_resource::<DropRng>()
            .add_message::<TreeChange>()
            .add_message::<ChunkThawed>()
            .add_observer(loaded)
            .add_observer(unloaded)
            // Consume support changes and deadlines in one system. A
            // hook must not regrow and recut a tree between the two.
            .add_systems(FixedUpdate, wake.pipe(decay));
    }
}

/// Order ties by position, so the drops roll in the same order each run.
#[derive(Resource, Default)]
struct Decay {
    chunks: BTreeSet<(u64, [i32; 3])>,
    scans: HashMap<IVec3, u64>,
    leaves: BTreeSet<(u64, [i32; 3])>,
    // One deadline per leaf even when a neighbouring tree needs a retry.
    pending: HashMap<ChunkCoord, HashMap<IVec3, u64>>,
}

impl Decay {
    // A new cut brings a retry forward instead of starting another
    // series of checks for the same unloaded support.
    fn scan(&mut self, coord: IVec3, at: u64) {
        if let Some(&scheduled) = self.scans.get(&coord) {
            if scheduled <= at {
                return;
            }
            self.chunks.remove(&(scheduled, coord.to_array()));
        }
        self.scans.insert(coord, at);
        self.chunks.insert((at, coord.to_array()));
    }

    fn schedule(&mut self, coord: ChunkCoord, pos: IVec3, at: u64) {
        self.pending
            .entry(coord)
            .or_default()
            .entry(pos)
            .or_insert_with(|| {
                self.leaves.insert((at, pos.to_array()));
                at
            });
    }

    fn cancel(&mut self, pos: IVec3) {
        let coord = ChunkCoord::split(pos).0;
        if let Some(pending) = self.pending.get_mut(&coord)
            && let Some(at) = pending.remove(&pos)
        {
            self.leaves.remove(&(at, pos.to_array()));
            if pending.is_empty() {
                self.pending.remove(&coord);
            }
        }
    }
}

fn unloaded(remove: On<Remove<Chunk>>, chunks: Query<&ChunkCoord>, mut queue: ResMut<Decay>) {
    let Ok(coord) = chunks.get(remove.entity) else {
        return;
    };
    if let Some(at) = queue.scans.remove(&coord.0) {
        queue.chunks.remove(&(at, coord.0.to_array()));
    }
    if let Some(pending) = queue.pending.remove(coord) {
        for (pos, at) in pending {
            queue.leaves.remove(&(at, pos.to_array()));
        }
    }
}

fn loaded(add: On<Add<Chunk>>, chunks: Query<(&ChunkCoord, &Chunk)>, mut queue: ResMut<Decay>) {
    if let Ok((coord, chunk)) = chunks.get(add.entity)
        && !chunk.trees.is_empty()
    {
        queue.scan(coord.0, 0);
    }
}

fn wake(
    mut tree_changes: MessageReader<TreeChange>,
    mut changes: MessageReader<VoxelChanged>,
    mut thawed: MessageReader<ChunkThawed>,
    mut queue: ResMut<Decay>,
) {
    if queue.pending.is_empty() {
        changes.clear();
    } else {
        for change in changes.read() {
            queue.cancel(change.pos);
        }
    }
    for thaw in thawed.read() {
        queue.scan(thaw.0.0, 0);
    }
    // All forms, including layers above or below the trunk. Many cuts
    // in one tree or forest queue the same chunks only once.
    let mut seen = HashSet::new();
    for change in tree_changes.read() {
        let stem = match change {
            TreeChange::LeafSupported(pos) => {
                queue.cancel(*pos);
                continue;
            }
            TreeChange::StemCut(stem) => stem,
        };
        if !seen.insert(stem) {
            continue;
        }
        let reach = IVec3::new(MAX_TREE_REACH, MAX_TRUNK, MAX_TREE_REACH);
        let min = ChunkCoord::split(stem.root - reach).0.0;
        let max = ChunkCoord::split(stem.root + IVec3::Y * stem.height + reach)
            .0
            .0;
        for x in min.x..=max.x {
            for z in min.z..=max.z {
                for y in min.y..=max.y {
                    queue.scan(IVec3::new(x, y, z), 0);
                }
            }
        }
    }
}

/// A layer hangs from the nearest level of its own stem or either
/// adjoining level. A single hole doesn't strip a tree, a stump can't
/// hold up a distant crown, and even a mod's detached top starts supported.
///
/// A shaped tree's leaf hangs from any log near enough (`Stem::hold`);
/// `logs` are those it has ([`Voxels::logs_of`]).
fn supported(
    voxels: &Voxels,
    stem: &Stem,
    logs: impl FnOnce() -> (Vec<IVec3>, Vec<ChunkCoord>),
    pos: IVec3,
) -> Option<bool> {
    if stem.is_shaped() {
        return shape_supports(stem, &logs(), pos);
    }
    let level = pos.y.saturating_sub(stem.root.y).clamp(0, stem.height - 1);
    let mut result = Some(false);
    for y in (level - 1).max(0)..=(level + 1).min(stem.height - 1) {
        let log = stem.root + IVec3::Y * y;
        if voxels.get(log).is_none() {
            result = None;
        } else if voxels.trees_at(log).any(|owner| owner == stem) {
            return Some(true);
        }
    }
    result
}

/// Whether the `logs` left of a shaped tree hold up its leaf at `pos`.
/// None if one that does may be in a chunk that isn't loaded, `missing`.
fn shape_supports(
    stem: &Stem,
    (logs, missing): &(Vec<IVec3>, Vec<ChunkCoord>),
    pos: IVec3,
) -> Option<bool> {
    let hold = i32::from(stem.hold);
    if logs.iter().any(|log| apart(*log, pos) <= hold) {
        return Some(true);
    }
    let near = |chunk: &ChunkCoord| {
        let low = chunk.origin();
        let nearest = pos.clamp(low, low + CHUNK_SIZE as i32 - 1);
        apart(nearest, pos) <= hold
    };
    (!missing.iter().any(near)).then_some(false)
}

/// None waits for a neighbour. Zero means keep it, including placed
/// leaves, and leaves still belonging to another standing tree.
fn delay(content: &Content, voxels: &Voxels, pos: IVec3) -> Option<u64> {
    let mut ticks = 0;
    for (stem, log) in voxels.tree_parts_at(pos) {
        let Some(Feature::Tree(tree)) = content.feature(&stem.feature) else {
            return Some(0);
        };
        if log || tree.leaf_decay == 0 || supported(voxels, stem, || voxels.logs_of(stem), pos)? {
            return Some(0);
        }
        ticks = ticks.max(u64::from(tree.leaf_decay));
    }
    if ticks == 0 {
        return Some(0);
    }
    let mut seed = (pos.x as u64).rotate_left(21) ^ (pos.y as u64).rotate_left(42) ^ pos.z as u64;
    let first = (ticks / 5).max(1);
    Some(first + splitmix64(&mut seed) % (ticks - first + 1))
}

fn due(queue: &mut BTreeSet<(u64, [i32; 3])>, now: u64) -> Option<IVec3> {
    if queue.first()?.0 > now {
        return None;
    }
    Some(IVec3::from_array(queue.pop_first()?.1))
}

const CHUNKS_PER_STEP: usize = 8;
const LEAVES_PER_STEP: usize = 24;

fn decay(
    mut queue: ResMut<Decay>,
    time: Res<WorldTime>,
    frozen: Option<Res<FrozenChunks>>,
    content: Res<Content>,
    mut voxels: Voxels,
    mut rng: ResMut<DropRng>,
    mut commands: Commands,
) {
    let now = time.ticks;
    let frozen = |coord| frozen.as_ref().is_some_and(|f| f.contains(coord));
    for _ in 0..CHUNKS_PER_STEP {
        let Some(coord) = due(&mut queue.chunks, now) else {
            break;
        };
        queue.scans.remove(&coord);
        if frozen(coord) {
            continue;
        }
        let coord = ChunkCoord(coord);
        let Some(trees) = voxels.trees(coord) else {
            continue;
        };
        for tree in trees {
            // Voxel indices run in layers. In an intact forest one
            // support check covers the entire layer, overlaps included.
            // A shaped tree's leaves are each checked, against its logs
            // looked up once.
            let logs = tree.stem.is_shaped().then(|| voxels.logs_of(&tree.stem));
            let mut skip_layer = None;
            for &index in &tree.parts {
                let pos = coord.origin() + Chunk::position_of(index as usize);
                if skip_layer == Some(pos.y) || tree.is_log(index, pos) {
                    continue;
                }
                let support = match &logs {
                    Some(logs) => shape_supports(&tree.stem, logs, pos),
                    None => supported(&voxels, &tree.stem, Default::default, pos),
                };
                if support != Some(false) {
                    if support.is_none() {
                        queue.scan(coord.0, now.saturating_add(20));
                    }
                    skip_layer = logs.is_none().then_some(pos.y);
                    continue;
                }
                match delay(&content, &voxels, pos) {
                    Some(0) => (),
                    Some(ticks) => {
                        queue.schedule(coord, pos, now.saturating_add(ticks));
                    }
                    None => {
                        queue.scan(coord.0, now.saturating_add(20));
                    }
                }
            }
        }
    }
    for _ in 0..LEAVES_PER_STEP {
        let Some(pos) = due(&mut queue.leaves, now) else {
            break;
        };
        queue.cancel(pos);
        let coord = ChunkCoord::split(pos).0.0;
        if frozen(coord) {
            continue;
        }
        match delay(&content, &voxels, pos) {
            Some(0) => continue,
            None => {
                queue.scan(coord, now.saturating_add(20));
                continue;
            }
            Some(_) => (),
        }
        let Some(state) = voxels.get(pos) else {
            continue;
        };
        voxels.set(pos, BlockState::AIR);
        drop_block(&mut commands, &content, pos, state, &mut rng.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dropped_item::DroppedItem,
        save::chunk::{StateNames, decode, encode},
    };
    use bevy::ecs::system::RunSystemOnce;
    use defaria_core::{
        content::{block, fixture},
        testing::{chunk_app, insert_chunk, test_content, unload_chunk},
    };
    use std::time::Duration;

    fn app(content: Content) -> App {
        let mut app = chunk_app(content, Duration::from_millis(20));
        app.init_resource::<WorldTime>()
            .add_plugins(LeafDecayPlugin);
        app.update();
        app
    }

    fn advance(app: &mut App, ticks: u64) {
        for _ in 0..ticks {
            app.world_mut().resource_mut::<WorldTime>().ticks += 1;
            app.update();
        }
    }

    fn drops(app: &mut App) -> usize {
        app.world_mut()
            .query::<&DroppedItem>()
            .iter(app.world())
            .count()
    }

    fn stem(x: i32) -> Stem {
        Stem {
            grown_at: None,
            hold: 0,
            reach: 0,
            root: IVec3::new(x, 1, 6),
            height: 1,
            feature: "fixture:oak".into(),
        }
    }

    fn remove(app: &mut App, pos: IVec3) {
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                voxels.set(pos, BlockState::AIR);
            })
            .unwrap();
    }

    #[test]
    fn a_pending_leaf_waits_for_the_simulation_to_return() {
        use crate::{simulation::SimulationPlugin, streaming::ChunkLoader};
        use defaria_core::streaming::StreamingSettings;

        let mut game = chunk_app(fixture().clone(), Duration::from_millis(20));
        game.init_resource::<WorldTime>()
            .init_resource::<StreamingSettings>()
            .add_plugins((SimulationPlugin, LeafDecayPlugin));
        let loader = game
            .world_mut()
            .spawn((ChunkLoader::default(), GlobalTransform::IDENTITY))
            .id();
        game.update();
        let pos = IVec3::new(7, 2, 6);
        let mut chunk = Chunk::default();
        chunk.set_at(pos, block("leaves"));
        chunk.mark_tree(pos, &stem(7));
        let entity = insert_chunk(&mut game, IVec3::ZERO, chunk);
        advance(&mut game, 2);
        assert_eq!(game.world().resource::<Decay>().leaves.len(), 1);
        game.world_mut().despawn(loader);
        advance(&mut game, 80);
        assert_eq!(
            game.world().get::<Chunk>(entity).unwrap().at(pos),
            block("leaves")
        );
        assert_eq!(drops(&mut game), 0);
        game.world_mut()
            .spawn((ChunkLoader::default(), GlobalTransform::IDENTITY));
        advance(&mut game, 80);
        assert!(game.world().get::<Chunk>(entity).unwrap().at(pos).is_air());
        assert_eq!(drops(&mut game), 1);
    }

    #[test]
    fn a_second_cut_starts_a_fresh_delay_for_reclaimed_leaves() {
        let mut app = app(fixture().clone());
        let pos = IVec3::new(7, 2, 6);
        let mut chunk = Chunk::default();
        chunk.set_at(pos, block("leaves"));
        chunk.mark_tree(pos, &stem(7));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        advance(&mut app, 2);
        let (due, _) = *app.world().resource::<Decay>().leaves.first().unwrap();
        advance(&mut app, due - 3);
        let root = stem(7).root;
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                let new = Stem {
                    grown_at: Some(due - 1),
                    ..stem(7)
                };
                voxels.set(root, block("log"));
                voxels.mark_tree(root, &new);
                voxels.mark_tree(pos, &new);
            })
            .unwrap();
        // Recut before the next simulation step, on which the old
        // deadline would fire.
        remove(&mut app, root);
        advance(&mut app, 5);
        assert_eq!(drops(&mut app), 0);
        advance(&mut app, 80);
        assert_eq!(drops(&mut app), 1);
    }

    #[test]
    fn repeated_checks_keep_one_deadline_until_the_chunk_unloads() {
        let mut app = app(fixture().clone());
        let pos = IVec3::new(7, 2, 6);
        let mut chunk = Chunk::default();
        chunk.set_at(pos, block("leaves"));
        chunk.mark_tree(pos, &stem(7));
        let entity = insert_chunk(&mut app, IVec3::ZERO, chunk);
        advance(&mut app, 2);
        let first = app.world().resource::<Decay>().leaves.clone();
        assert_eq!(first.len(), 1);
        // Only a new scan on thaw will find the second leaf.
        let second = pos + IVec3::Z;
        {
            let mut chunk = app.world_mut().get_mut::<Chunk>(entity).unwrap();
            chunk.set_at(second, block("leaves"));
            chunk.mark_tree(second, &stem(7));
        }
        app.world_mut()
            .write_message(ChunkThawed(ChunkCoord(IVec3::ZERO)));
        advance(&mut app, 2);
        let deadlines = &app.world().resource::<Decay>().leaves;
        assert_eq!(deadlines.len(), 2);
        assert!(first.is_subset(deadlines));
        assert!(deadlines.iter().any(|(_, at)| *at == second.to_array()));
        unload_chunk(&mut app, IVec3::ZERO);
        assert!(app.world().resource::<Decay>().leaves.is_empty());
    }

    /// And none that takes a tool: nothing's in hand as it falls.
    #[test]
    fn decay_rolls_the_leafs_own_drops_with_their_counts() {
        let content = test_content(&[
            (
                "blocks/leaf.json5",
                r#"{model:"fixture:cube", textures:{all:"fixture:crate_side"},
                drops:[{item:"fixture:glass",count:2},{item:"fixture:stone"},
                {item:"leaf",tool:{kind:"axe"}}]}"#,
            ),
            (
                "features/tree.json5",
                r#"{type:"tree",leaf_decay:60,log:{block:"fixture:log"},leaves:{block:"leaf"},
                forms:[{trunk:[1,1],crown:{layers:[[1,0]]}}]}"#,
            ),
        ]);
        let leaf = content.default_state("test:leaf").unwrap();
        let glass = content.default_item("fixture:glass").unwrap();
        let stone = content.default_item("fixture:stone").unwrap();
        let mut game = app(content);
        let pos = IVec3::new(7, 2, 6);
        let mut chunk = Chunk::default();
        chunk.set_at(pos, leaf);
        chunk.mark_tree(
            pos,
            &Stem {
                feature: "test:tree".into(),
                ..stem(7)
            },
        );
        insert_chunk(&mut game, IVec3::ZERO, chunk);
        advance(&mut game, 80);
        let world = game.world_mut();
        let drops: Vec<_> = world
            .query::<&DroppedItem>()
            .iter(world)
            .map(|drop| (drop.stack.item, drop.stack.count))
            .collect();
        assert_eq!(drops.len(), 2);
        assert!(drops.contains(&(glass, 2)));
        assert!(drops.contains(&(stone, 1)));
    }

    #[test]
    fn an_unloaded_stem_waits_and_decay_resumes_after_a_save() {
        let mut game = app(fixture().clone());
        let owner = Stem {
            grown_at: Some(0),
            ..stem(16)
        };
        let mut leaves = Chunk::default();
        for x in 12..16 {
            for z in 3..10 {
                let at = IVec3::new(x, 2, z);
                leaves.set_at(at, block("leaves"));
                leaves.mark_tree(at, &owner);
            }
        }
        insert_chunk(&mut game, IVec3::ZERO, leaves);
        advance(&mut game, 5);
        game.world_mut()
            .write_message(ChunkThawed(ChunkCoord(IVec3::ZERO)));
        advance(&mut game, 5);
        assert_eq!(game.world().resource::<Decay>().chunks.len(), 1);
        advance(&mut game, 70);
        assert_eq!(drops(&mut game), 0);
        let mut trunk = Chunk::default();
        let local = owner.root.with_x(0);
        trunk.set_at(local, block("log"));
        trunk.mark_tree(local, &owner);
        insert_chunk(&mut game, IVec3::X, trunk);
        advance(&mut game, 80);
        assert_eq!(drops(&mut game), 0);
        // A non-mining edit starts the same decay.
        remove(&mut game, owner.root);
        advance(&mut game, 38);
        let lost = drops(&mut game);
        assert!((1..28).contains(&lost), "{lost}");
        let names = StateNames::new(fixture());
        let chunk = unload_chunk(&mut game, IVec3::ZERO);
        let (saved, _) = decode(&encode(&chunk, 198, &names), &names).unwrap();
        assert_eq!(chunk, saved);
        let mut restored = app(fixture().clone());
        insert_chunk(&mut restored, IVec3::ZERO, saved);
        advance(&mut restored, 25);
        assert_eq!(drops(&mut restored), 0);
        // No further edit or thaw. Only the pending retry can find out
        // that the trunk is gone once its empty chunk loads.
        insert_chunk(&mut restored, IVec3::X, Chunk::default());
        advance(&mut restored, 85);
        assert_eq!(drops(&mut restored), 28 - lost);
    }

    #[test]
    fn one_gap_keeps_a_layer_but_a_distant_stump_does_not() {
        let mut app = app(fixture().clone());
        let mut chunk = Chunk::default();
        let mut owner = stem(8);
        owner.height = 4;
        for y in 0..owner.height {
            let pos = owner.root + IVec3::Y * y;
            chunk.set_at(pos, block("log"));
            chunk.mark_tree(pos, &owner);
        }
        let leaf = owner.root + IVec3::X + 3 * IVec3::Y;
        chunk.set_at(leaf, block("leaves"));
        chunk.mark_tree(leaf, &owner);
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        remove(&mut app, owner.root + 3 * IVec3::Y);
        advance(&mut app, 80);
        assert_eq!(drops(&mut app), 0);
        remove(&mut app, owner.root + 2 * IVec3::Y);
        advance(&mut app, 80);
        assert_eq!(drops(&mut app), 1);
    }

    /// A shaped tree's leaves hang from any of its logs near enough,
    /// branches included, and fall once none is.
    #[test]
    fn a_shaped_trees_leaves_hang_from_its_branches() {
        let mut app = app(fixture().clone());
        let mut chunk = Chunk::default();
        let owner = Stem {
            height: 2,
            hold: 2,
            reach: 3,
            ..stem(4)
        };
        // A trunk of two and a branch of two east from its top.
        let branch = [2, 3].map(|x| owner.root + IVec3::new(x, 1, 0));
        let logs = [owner.root, owner.root + IVec3::Y, branch[0], branch[1]];
        for pos in logs {
            chunk.set_at(pos, block("log"));
            chunk.mark_log(pos, &owner);
        }
        let by_the_trunk = owner.root + IVec3::new(-1, 2, 0);
        let at_the_end = branch[1] + IVec3::new(2, 0, 0);
        for pos in [by_the_trunk, at_the_end] {
            chunk.set_at(pos, block("leaves"));
            chunk.mark_tree(pos, &owner);
        }
        let entity = insert_chunk(&mut app, IVec3::ZERO, chunk);
        let left = |app: &App| {
            let chunk = app.world().get::<Chunk>(entity).unwrap();
            [by_the_trunk, at_the_end].map(|pos| !chunk.at(pos).is_air())
        };
        advance(&mut app, 80);
        assert_eq!(left(&app), [true, true]);
        // Its last log near it, though the trunk stands.
        remove(&mut app, branch[1]);
        advance(&mut app, 80);
        assert_eq!(left(&app), [true, false]);
        remove(&mut app, owner.root);
        advance(&mut app, 80);
        assert_eq!(left(&app), [true, false]);
        remove(&mut app, owner.root + IVec3::Y);
        advance(&mut app, 80);
        assert_eq!(left(&app), [false, false]);
    }

    /// A shaped tree's leaf waits for a chunk that isn't loaded only if a
    /// log near enough to hold it may be there.
    #[test]
    fn a_shaped_trees_leaves_wait_only_for_chunks_near_them() {
        let mut app = app(fixture().clone());
        let mut chunk = Chunk::default();
        // Reaching out of the one chunk loaded, to the west.
        let owner = Stem {
            height: 2,
            hold: 2,
            reach: 6,
            ..stem(4)
        };
        let near = IVec3::new(1, owner.root.y + 1, owner.root.z);
        let far = near.with_x(2);
        assert!(owner.root.x - i32::from(owner.reach) < 0);
        for pos in [near, far] {
            chunk.set_at(pos, block("leaves"));
            chunk.mark_tree(pos, &owner);
        }
        let entity = insert_chunk(&mut app, IVec3::ZERO, chunk);
        advance(&mut app, 80);
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        assert!(!chunk.at(near).is_air());
        assert!(chunk.at(far).is_air());
    }

    #[test]
    fn shared_leaves_wait_for_both_trees_and_replacements_never_decay() {
        let mut app = app(fixture().clone());
        let mut chunk = Chunk::default();
        let shared = IVec3::new(7, 2, 6);
        let replaced = shared + IVec3::Z;
        for owner in [stem(6), stem(8)] {
            chunk.set_at(owner.root, block("log"));
            chunk.mark_tree(owner.root, &owner);
        }
        for pos in [shared, replaced] {
            chunk.set_at(pos, block("leaves"));
            chunk.mark_tree(pos, &stem(6));
            chunk.mark_tree(pos, &stem(8));
        }
        let entity = insert_chunk(&mut app, IVec3::ZERO, chunk);
        advance(&mut app, 5);
        remove(&mut app, stem(6).root);
        advance(&mut app, 80);
        assert_eq!(drops(&mut app), 0);
        remove(&mut app, stem(8).root);
        advance(&mut app, 10);
        remove(&mut app, replaced);
        app.world_mut()
            .get_mut::<Chunk>(entity)
            .unwrap()
            .set_at(replaced, block("leaves"));
        advance(&mut app, 70);
        let chunk = app.world().get::<Chunk>(entity).unwrap();
        assert_eq!(chunk.at(replaced), block("leaves"));
        assert!(chunk.at(shared).is_air());
        assert_eq!(drops(&mut app), 1);
    }

    #[test]
    fn leaves_decay_only_if_a_mod_asks_in_its_own_time_and_large_crowns_are_budgeted() {
        let tree = r#"{type:"tree",leaf_decay:1,log:{block:"fixture:log"},leaves:{block:"fixture:leaves"},forms:[{trunk:[1,1],crown:{layers:[]}}]}"#;
        let mut game = app(test_content(&[
            ("features/fast.json5", tree),
            ("features/keep.json5", &tree.replace("leaf_decay:1,", "")),
        ]));
        let mut chunk = Chunk::default();
        let leaf = game
            .world()
            .resource::<Content>()
            .default_state("fixture:leaves")
            .unwrap();
        for index in 0..200 {
            let pos = Chunk::position_of(index);
            let mut owner = stem(8);
            owner.root.y = 15;
            owner.feature = if index < 100 {
                "test:fast"
            } else {
                "test:keep"
            }
            .into();
            chunk.set_at(pos, leaf);
            chunk.mark_tree(pos, &owner);
        }
        insert_chunk(&mut game, IVec3::ZERO, chunk);
        advance(&mut game, 2);
        assert!((1..=LEAVES_PER_STEP * 2).contains(&drops(&mut game)));
        advance(&mut game, 80);
        assert_eq!(drops(&mut game), 100);
    }
}
