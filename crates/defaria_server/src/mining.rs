//! Mining: holding left click breaks the block under the crosshair after a
//! time set by its hardness and the tool in hand (see `defaria_core::mining` for the rules,
//! and [`Mining`], which both sides know).

use std::time::Duration;

use bevy::prelude::*;

use defaria_core::effect::{BlockEffect, BlockEffectKind, HIT_INTERVAL};
use defaria_core::mining::{BREAK_DELAY, CREATIVE_REPEAT, Mining, MiningSystems, mining_rule};

use crate::{
    block_edit::{BlockEditSystems, DropRng},
    support::{around, unsupported},
};
use defaria_core::{
    block_edit::crosshair_target,
    content::{BlockState, Content, ItemState},
    game_mode::{GameMode, harvest},
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    player::{Eyes, Player},
    world::{RemeshChunks, VoxelBlock, Voxels},
};

/// How close to a break time or the end of [`BREAK_DELAY`] counts as
/// there, so frame times that don't add up exactly (1/60 s truncated to
/// whole nanoseconds) don't cost a whole extra frame.
const TOLERANCE: Duration = Duration::from_micros(1);

pub struct MiningPlugin;

impl Plugin for MiningPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Mining>()
            .register_type::<Blows>()
            .init_resource::<DropRng>()
            .add_message::<BlockMined>()
            .add_message::<BlockEffect>()
            .add_observer(give_the_player_mining)
            .add_systems(
                Update,
                // After placing, so the two edits on one frame always land
                // in the same order. Before remeshing, so a break shows
                // this frame.
                mine.in_set(MiningSystems)
                    .after(BlockEditSystems)
                    .before(RemeshChunks),
            );
    }
}

/// A player mined the block at `pos`, which was `old` (the half of two
/// they mined, in a voxel of two). Not sent for what broke with it.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockMined {
    pub player: Entity,
    pub pos: IVec3,
    pub old: BlockState,
}

fn give_the_player_mining(add: On<Add<Player>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert((Mining::default(), Blows::default()));
}

/// When a miner may strike its next blow ([`BlockEffectKind::Hit`]), in
/// seconds from now: kept while the button's held, so a blow comes every
/// [`HIT_INTERVAL`] however the crosshair moves between blocks, and
/// cleared when it's let go, so the next press strikes at once.
#[derive(Component, Reflect, Debug, Clone, Copy, Default, PartialEq)]
#[reflect(Component)]
pub struct Blows(pub f32);

impl Blows {
    /// Whether a miner striking at a block this frame, `delta` seconds
    /// long, lands a blow, and counts the time down.
    pub fn strike(&mut self, striking: bool, delta: f32) -> bool {
        // A hair's leeway, so frames that don't add up to the interval
        // exactly (0.05 s five times) don't cost a frame.
        let lands = striking && self.0 <= 1e-4;
        if lands {
            self.0 = HIT_INTERVAL;
        }
        self.0 = (self.0 - delta).max(0.0);
        lands
    }
}

/// Mines the block under each player's crosshair while it holds the
/// button, and breaks it once its break time is up.
fn mine(
    time: Res<Time>,
    content: Res<Content>,
    // What a miner gets for it, in survival.
    mut miners: Query<(
        Entity,
        Eyes,
        &mut Mining,
        Option<&mut Blows>,
        Option<(&mut Inventory, &GameMode)>,
        Option<(&Hotbar, &ActiveSlot)>,
    )>,
    mut voxels: Voxels,
    mut rng: ResMut<DropRng>,
    mut mined: MessageWriter<BlockMined>,
    mut effects: MessageWriter<BlockEffect>,
) {
    for (player, eyes, mut mining, blows, carrier, hand) in &mut miners {
        // A miner with no game mode (some tests' bare players) mines by
        // survival's rules, giving nothing.
        let creative = carrier.as_ref().is_some_and(|(_, mode)| mode.is_creative());
        // The hotbar names kinds of item: in hand is one the player has
        // (a creative player has everything).
        let held = hand
            .and_then(|(hotbar, active)| hotbar.item(*active))
            .filter(|&item| {
                carrier
                    .as_ref()
                    .is_none_or(|(inventory, mode)| mode.is_creative() || inventory.count(item) > 0)
            });
        let broke = mine_one(
            &time,
            &content,
            &eyes.transform(),
            &mut mining,
            carrier,
            held,
            creative,
            &mut voxels,
            &mut rng.0,
        );
        if let Some((pos, old)) = broke {
            mined.write(BlockMined { player, pos, old });
            effects.write(BlockEffect {
                pos,
                state: old,
                kind: BlockEffectKind::Broken,
            });
        } else if let Some(mut blows) = blows {
            // Striking a block it can break: not between blocks, nor at
            // one that won't go (a full inventory).
            let target = mining.target.filter(|_| mining.progress < 1.0);
            if !mining.holding {
                *blows = Blows::default();
            } else if blows.strike(target.is_some(), time.delta_secs())
                && let Some((pos, state)) = target
            {
                effects.write(BlockEffect {
                    pos,
                    state,
                    kind: BlockEffectKind::Hit,
                });
            }
        }
    }
}

fn mine_one(
    time: &Time,
    content: &Content,
    transform: &Transform,
    mining: &mut Mut<Mining>,
    mut carrier: Option<(Mut<Inventory>, &GameMode)>,
    held: Option<ItemState>,
    creative: bool,
    voxels: &mut Voxels,
    rng: &mut u64,
) -> Option<(IVec3, BlockState)> {
    if !mining.holding {
        mining.set_if_neq(Mining::default());
        return None;
    }
    if !mining.delay.is_zero() {
        mining.delay = mining.delay.saturating_sub(time.delta());
        if mining.delay > TOLERANCE {
            return None;
        }
        mining.delay = Duration::ZERO;
    }
    let Some(hit) = crosshair_target(transform, content, voxels) else {
        mining.target = None;
        mining.progress = 0.0;
        mining.elapsed = Duration::ZERO;
        return None;
    };
    let whole = voxels
        .block(hit.block)
        .unwrap_or(VoxelBlock::One(BlockState::AIR));
    // In a voxel of two halves, the half under the crosshair.
    let target = (hit.block, whole.part_at(hit.shape_box));
    // A gravestone goes once it's emptied (`grave`), never broken, which
    // would lose what it holds.
    if content.is_grave(target.1) {
        mining.target = None;
        mining.progress = 0.0;
        mining.elapsed = Duration::ZERO;
        return None;
    }
    let rule = mining_rule(content, target.1, held, creative);
    let seconds = rule.seconds;
    // The engine updating its properties (a pipe joining one placed next
    // to it) doesn't make it another target, but the other half of the
    // voxel is.
    let same = mining.target.is_some_and(|(pos, state)| {
        pos == target.0
            && content.state(state).block == content.state(target.1).block
            && content.half(state) == content.half(target.1)
    });
    if same {
        mining.target = Some(target);
        mining.elapsed += time.delta();
    } else {
        // This frame's time went by before it was the target.
        mining.target = Some(target);
        mining.elapsed = Duration::ZERO;
    }
    let needed = Duration::from_secs_f32(seconds);
    if mining.elapsed + TOLERANCE >= needed {
        // In survival what the block drops has to fit in the miner's
        // inventory, or it stays put.
        // Mined without the tool it needs, it gives nothing.
        if let Some((inventory, mode)) = &mut carrier
            && rule.drops
            && !harvest(**mode, inventory, content, target.1, rng)
        {
            mining.progress = 1.0;
            return None;
        }
        // The other half stays.
        voxels.set(hit.block, content.without(whole, target.1));
        // What rested on it and needed it (a flower on grass, a wire on
        // a wall) breaks with it, into the same inventory if it fits.
        // (Otherwise `support` breaks it, giving nothing.)
        for pos in around(hit.block) {
            if let Some(resting) = unsupported(content, voxels, pos) {
                if let Some((inventory, mode)) = &mut carrier {
                    harvest(**mode, inventory, content, resting, rng);
                }
                voxels.set(pos, BlockState::AIR);
            }
        }
        **mining = Mining {
            holding: true,
            delay: if creative {
                CREATIVE_REPEAT
            } else {
                BREAK_DELAY
            },
            ..default()
        };
        Some(target)
    } else {
        mining.progress = (mining.elapsed.as_secs_f32() / seconds).min(1.0);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::mining::break_time;
    use defaria_core::player::tests::{local_eyes, put_local_eyes};
    use defaria_core::{
        content::{block, fixture},
        testing::{chunk_app, insert_chunk},
        world::Chunk,
    };

    /// Seconds per frame in these tests.
    const STEP: f32 = 0.05;

    /// One chunk with a stone at (5, 1, 5) and a dirt at (5, 1, 7), and a
    /// locked camera looking at the stone from three blocks away.
    fn app() -> App {
        app_with(fixture().clone(), Duration::from_secs_f32(STEP))
    }

    /// [`app`], with these blocks and this long a frame.
    fn app_with(content: Content, step: Duration) -> App {
        let mut app = chunk_app(content, step);
        app.init_resource::<Held>()
            .init_resource::<DropRng>()
            .add_message::<BlockMined>()
            .add_message::<BlockEffect>()
            .add_observer(give_the_player_mining)
            .add_systems(Update, (hold_the_button, mine).chain());
        let mut chunk = Chunk::default();
        chunk.set(5, 1, 5, block("stone"));
        chunk.set(5, 1, 7, block("soil"));
        insert_chunk(&mut app, IVec3::ZERO, chunk);
        app.world_mut()
            .spawn(defaria_core::player::tests::local_player_at(
                Transform::from_xyz(2.5, 1.5, 5.5).looking_to(Vec3::X, Vec3::Y),
            ));
        // Lets the first frame, which has no time step, go by.
        app.update();
        app
    }

    fn at(app: &mut App, pos: IVec3) -> BlockState {
        let mut chunks = app.world_mut().query::<&Chunk>();
        chunks.single(app.world()).unwrap().at(pos)
    }

    fn set(app: &mut App, pos: IVec3, state: BlockState) {
        let mut chunks = app.world_mut().query::<&mut Chunk>();
        let mut chunk = chunks.single_mut(app.world_mut()).unwrap();
        chunk.set(pos.x as usize, pos.y as usize, pos.z as usize, state);
    }

    /// Puts two halves in the voxel at `pos`.
    fn set_halves(app: &mut App, pos: IVec3, block: VoxelBlock) {
        let VoxelBlock::Halves(halves) = block else {
            panic!("not two halves");
        };
        let state = fixture().voxel_state(block).unwrap();
        let mut chunks = app.world_mut().query::<&mut Chunk>();
        let mut chunk = chunks.single_mut(app.world_mut()).unwrap();
        chunk.set_halves_at(pos, state, halves);
    }

    fn block_at(app: &mut App, pos: IVec3) -> VoxelBlock {
        let mut chunks = app.world_mut().query::<&Chunk>();
        chunks.single(app.world()).unwrap().block_at(pos)
    }

    fn mining(app: &mut App) -> Mining {
        let mut miners = app.world_mut().query::<&Mining>();
        *miners.single(app.world()).unwrap()
    }

    /// Whether the player holds the break button, as input would say.
    #[derive(Resource, Default)]
    struct Held(bool);

    fn hold_the_button(held: Res<Held>, mut miners: Query<&mut Mining>) {
        for mut mining in &mut miners {
            mining.holding = held.0;
        }
    }

    fn release(app: &mut App) {
        app.world_mut().resource_mut::<Held>().0 = false;
    }

    /// Runs a frame, with the button pressed on it if `press`.
    fn frame(app: &mut App, press: bool) {
        if press {
            app.world_mut().resource_mut::<Held>().0 = true;
        }
        app.update();
    }

    /// Frames, after the one the button goes down on, that a block of this
    /// state takes to break.
    fn frames_to_break(state: BlockState) -> usize {
        let seconds = break_time(fixture().state(state).hardness);
        (seconds / STEP - 1e-3).ceil() as usize
    }

    fn look_at(app: &mut App, target: Vec3) {
        let eyes = local_eyes(app).looking_at(target, Vec3::Y);
        put_local_eyes(app, eyes);
    }

    /// This frame's blows: where, and at what.
    fn blows(app: &App) -> Vec<(IVec3, BlockState)> {
        (app.world().resource::<Messages<BlockEffect>>())
            .iter_current_update_messages()
            .filter(|effect| effect.kind == BlockEffectKind::Hit)
            .map(|effect| (effect.pos, effect.state))
            .collect()
    }

    /// Mining strikes a blow as it starts and every quarter second while
    /// the button's held, at what it mines: none on the frame it breaks,
    /// none while it waits to mine the next, and a blow as the next
    /// starts; letting go and pressing again strikes at once.
    #[test]
    fn mining_strikes_a_blow_every_quarter_second() {
        let mut app = app();
        let stone = IVec3::new(5, 1, 5);
        let every = (HIT_INTERVAL / STEP).round() as usize;
        let frames = frames_to_break(block("stone"));
        frame(&mut app, true);
        let mut struck = vec![blows(&app)];
        for _ in 1..=frames {
            frame(&mut app, false);
            struck.push(blows(&app));
        }
        assert_eq!(struck[0], [(stone, block("stone"))]);
        let blown: Vec<usize> = (0..struck.len())
            .filter(|&i| !struck[i].is_empty())
            .collect();
        let expected: Vec<usize> = (0..frames).step_by(every).collect();
        assert_eq!(blown, expected, "every {every} frames, not on the break");
        assert_eq!(at(&mut app, stone), BlockState::AIR);
        // Waiting to mine the next: no blows.
        for _ in 0..(BREAK_DELAY.as_secs_f32() / STEP) as usize - 1 {
            frame(&mut app, false);
            assert!(blows(&app).is_empty());
        }
        // Let go and pressed again on the soil: a blow at once.
        release(&mut app);
        frame(&mut app, false);
        look_at(&mut app, Vec3::new(5.5, 1.5, 7.5));
        frame(&mut app, true);
        assert_eq!(blows(&app), [(IVec3::new(5, 1, 7), block("soil"))]);
    }

    /// Sweeping the crosshair from block to block while mining doesn't
    /// strike more often: a blow every quarter second still.
    #[test]
    fn sweeping_strikes_no_faster() {
        let mut app = app();
        set(&mut app, IVec3::new(5, 1, 6), block("stone"));
        let every = (HIT_INTERVAL / STEP).round() as usize;
        let mut count = 0;
        for i in 0..4 * every {
            let z = if i % 2 == 0 { 5.5 } else { 6.5 };
            look_at(&mut app, Vec3::new(5.5, 1.5, z));
            frame(&mut app, i == 0);
            count += blows(&app).len();
        }
        assert_eq!(count, 4);
    }

    #[test]
    fn stone_takes_about_a_second_per_hardness_point() {
        assert!(fixture().state(block("stone")).hardness > 0.0);
        assert_eq!(break_time(2.0), 1.5);
        assert_eq!(break_time(0.0), 0.0);
    }

    #[test]
    fn holding_breaks_the_block_after_its_break_time_and_not_before() {
        let mut app = app();
        let stone = IVec3::new(5, 1, 5);
        let frames = frames_to_break(block("stone"));
        assert!(frames > 1);
        frame(&mut app, true);
        assert_eq!(mining(&mut app).target, Some((stone, block("stone"))));
        for i in 1..frames {
            frame(&mut app, false);
            assert_eq!(at(&mut app, stone), block("stone"), "broke at frame {i}");
            let progress = mining(&mut app).progress;
            assert!(
                (progress - i as f32 / frames as f32).abs() < 0.05,
                "{progress} at {i}"
            );
        }
        let effects = |app: &mut App| {
            let messages = app.world().resource::<Messages<BlockEffect>>();
            messages
                .iter_current_update_messages()
                .copied()
                .filter(|effect| effect.kind != BlockEffectKind::Hit)
                .collect::<Vec<_>>()
        };
        assert!(effects(&mut app).is_empty(), "nothing broken yet");
        frame(&mut app, false);
        assert_eq!(at(&mut app, stone), BlockState::AIR);
        assert_eq!(mining(&mut app).target, None);
        // Said once, with what it was.
        let mined: Vec<(IVec3, BlockState)> = (app.world().resource::<Messages<BlockMined>>())
            .iter_current_update_messages()
            .map(|mined| (mined.pos, mined.old))
            .collect();
        assert_eq!(mined, [(stone, block("stone"))]);
        // Shown breaking.
        assert_eq!(
            effects(&mut app),
            [BlockEffect {
                pos: stone,
                state: block("stone"),
                kind: BlockEffectKind::Broken,
            }]
        );
    }

    /// A pipe being mined that joins a pipe placed next to it is the same
    /// target: mining carries on rather than starting over.
    #[test]
    fn a_property_update_keeps_the_progress() {
        let mut app = app();
        let pos = IVec3::new(5, 1, 5);
        let content = fixture();
        let lone = content.default_state("fixture:pipe").unwrap();
        let joined = content
            .block_state("fixture:pipe", &[("south", "true")])
            .unwrap();
        set(&mut app, pos, lone);
        frame(&mut app, true);
        frame(&mut app, false);
        frame(&mut app, false);
        let before = mining(&mut app).progress;
        assert!(before > 0.0);
        set(&mut app, pos, joined);
        frame(&mut app, false);
        let after = mining(&mut app);
        assert!(after.progress > before, "{} after {before}", after.progress);
        assert_eq!(after.target, Some((pos, joined)));
    }

    #[test]
    fn releasing_starts_over() {
        let mut app = app();
        let stone = IVec3::new(5, 1, 5);
        let frames = frames_to_break(block("stone"));
        frame(&mut app, true);
        for _ in 1..frames {
            frame(&mut app, false);
        }
        release(&mut app);
        frame(&mut app, false);
        assert_eq!(mining(&mut app), Mining::default());
        // Pressing again needs the whole time again.
        frame(&mut app, true);
        for _ in 1..frames {
            frame(&mut app, false);
        }
        assert_eq!(at(&mut app, stone), block("stone"));
        frame(&mut app, false);
        assert_eq!(at(&mut app, stone), BlockState::AIR);
    }

    #[test]
    fn looking_at_another_block_starts_over() {
        let mut app = app();
        let (stone, dirt) = (IVec3::new(5, 1, 5), IVec3::new(5, 1, 7));
        let frames = frames_to_break(block("stone"));
        frame(&mut app, true);
        for _ in 1..frames {
            frame(&mut app, false);
        }
        assert!(mining(&mut app).progress > 0.5);
        look_at(&mut app, dirt.as_vec3() + Vec3::splat(0.5));
        frame(&mut app, false);
        assert_eq!(mining(&mut app).target, Some((dirt, block("soil"))));
        assert_eq!(mining(&mut app).progress, 0.0);
        // Back to the stone: it starts over too.
        look_at(&mut app, stone.as_vec3() + Vec3::splat(0.5));
        frame(&mut app, false);
        assert_eq!(mining(&mut app).target, Some((stone, block("stone"))));
        assert_eq!(mining(&mut app).progress, 0.0);
        for _ in 1..frames {
            frame(&mut app, false);
        }
        assert_eq!(at(&mut app, stone), block("stone"));
        frame(&mut app, false);
        assert_eq!(at(&mut app, stone), BlockState::AIR);
    }

    /// Keep holding after a block breaks and the one behind it starts
    /// after the delay.
    #[test]
    fn holding_on_mines_the_next_block_after_a_delay() {
        let mut app = app();
        set(&mut app, IVec3::new(6, 1, 5), block("soil"));
        let frames = frames_to_break(block("stone"));
        frame(&mut app, true);
        for _ in 0..frames {
            frame(&mut app, false);
        }
        assert_eq!(at(&mut app, IVec3::new(5, 1, 5)), BlockState::AIR);
        let delay = (BREAK_DELAY.as_secs_f32() / STEP).round() as usize;
        for _ in 1..delay {
            frame(&mut app, false);
            assert_eq!(mining(&mut app).target, None);
        }
        frame(&mut app, false);
        assert_eq!(
            mining(&mut app).target,
            Some((IVec3::new(6, 1, 5), block("soil")))
        );
        for _ in 0..frames_to_break(block("soil")) {
            frame(&mut app, false);
        }
        assert_eq!(at(&mut app, IVec3::new(6, 1, 5)), BlockState::AIR);
    }

    /// The block changing under the crosshair, say to another state,
    /// starts over on the new block's whole time.
    #[test]
    fn the_block_changing_starts_over() {
        let mut app = app();
        let pos = IVec3::new(5, 1, 5);
        let frames = frames_to_break(block("stone"));
        frame(&mut app, true);
        for _ in 1..frames {
            frame(&mut app, false);
        }
        assert!(mining(&mut app).progress > 0.5);
        set(&mut app, pos, block("soil"));
        frame(&mut app, false);
        assert_eq!(mining(&mut app).target, Some((pos, block("soil"))));
        assert_eq!(mining(&mut app).progress, 0.0);
        let frames = frames_to_break(block("soil"));
        assert!(frames > 1);
        for _ in 1..frames {
            frame(&mut app, false);
        }
        assert_eq!(at(&mut app, pos), block("soil"));
        frame(&mut app, false);
        assert_eq!(at(&mut app, pos), BlockState::AIR);
    }

    /// A block with no hardness breaks on the frame it's targeted, and
    /// holding on still waits out the delay before the next one.
    #[test]
    fn a_block_with_no_hardness_breaks_at_once() {
        let mut content = fixture().clone();
        content.states[block("stone").0 as usize].hardness = 0.0;
        let mut app = app_with(content, Duration::from_secs_f32(STEP));
        let (first, second) = (IVec3::new(5, 1, 5), IVec3::new(6, 1, 5));
        set(&mut app, second, block("stone"));
        frame(&mut app, true);
        assert_eq!(at(&mut app, first), BlockState::AIR);
        assert_eq!(at(&mut app, second), block("stone"));
        let delay = (BREAK_DELAY.as_secs_f32() / STEP).round() as usize;
        for i in 1..delay {
            frame(&mut app, false);
            assert_eq!(at(&mut app, second), block("stone"), "broke at frame {i}");
        }
        frame(&mut app, false);
        assert_eq!(at(&mut app, second), BlockState::AIR);
    }

    /// At the headless runner's frame time (1/60 s, truncated to whole
    /// nanoseconds), a block that takes 0.75 s breaks on the 45th frame
    /// after the press, and the next starts 15 frames (0.25 s) later, not
    /// a frame late from rounding.
    #[test]
    fn breaks_on_the_frame_its_time_is_up() {
        let mut content = fixture().clone();
        content.states[block("stone").0 as usize].hardness = 1.0;
        // The headless runner's frame: 1/60 s, truncated to whole nanoseconds.
        let mut app = app_with(content, Duration::from_nanos(1_000_000_000 / 60));
        let (stone, next) = (IVec3::new(5, 1, 5), IVec3::new(6, 1, 5));
        set(&mut app, next, block("stone"));
        frame(&mut app, true);
        for i in 1..45 {
            frame(&mut app, false);
            assert_eq!(at(&mut app, stone), block("stone"), "broke at frame {i}");
            assert!(mining(&mut app).progress < 1.0);
        }
        frame(&mut app, false);
        assert_eq!(at(&mut app, stone), BlockState::AIR);
        for i in 1..15 {
            frame(&mut app, false);
            assert_eq!(mining(&mut app).target, None, "started at frame {i}");
        }
        frame(&mut app, false);
        assert_eq!(mining(&mut app).target, Some((next, block("stone"))));
    }

    /// Mining the grass under a flower in survival gives the flower too;
    /// in creative it breaks with the grass, giving nothing.
    #[test]
    fn mining_the_ground_under_a_plant_harvests_it_too() {
        for mode in [GameMode::Survival, GameMode::Creative] {
            let mut app = app();
            let ground = IVec3::new(5, 1, 7);
            let flower = ground + IVec3::Y;
            set(&mut app, ground, defaria_core::content::grass());
            set(&mut app, flower, block("daisy"));
            let player = defaria_core::player::tests::local(&mut app);
            app.world_mut()
                .entity_mut(player)
                .insert((Inventory::new(), mode));
            look_at(&mut app, ground.as_vec3() + Vec3::new(0.5, 0.9, 0.5));
            frame(&mut app, true);
            for _ in 0..frames_to_break(defaria_core::content::grass()) {
                frame(&mut app, false);
            }
            assert_eq!(at(&mut app, ground), BlockState::AIR, "{mode:?}");
            assert_eq!(at(&mut app, flower), BlockState::AIR, "{mode:?}");
            let daisy = defaria_core::game_mode::item_for_block(fixture(), block("daisy")).unwrap();
            let inventory = app.world().get::<Inventory>(player).unwrap();
            let expected = if mode.is_creative() { 0 } else { 1 };
            assert_eq!(inventory.count(daisy), expected, "{mode:?}");
        }
    }

    /// A block with `drops` gives those, in survival, not its own item.
    #[test]
    fn mining_gives_what_a_block_drops() {
        let content = defaria_core::testing::test_content(&[(
            "blocks/shrub.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 drops: [{ item: "fixture:glass", count: 2 }] }"#,
        )]);
        let shrub = content.default_state("test:shrub").unwrap();
        let glass = content.item("fixture:glass").unwrap().default_state();
        let own = defaria_core::game_mode::item_for_block(&content, shrub).unwrap();
        let mut app = app_with(content, Duration::from_secs_f32(STEP));
        let pos = IVec3::new(5, 1, 5);
        set(&mut app, pos, shrub);
        let player = defaria_core::player::tests::local(&mut app);
        app.world_mut()
            .entity_mut(player)
            .insert((Inventory::new(), GameMode::Survival));
        // It has no hardness, so it breaks at once.
        frame(&mut app, true);
        frame(&mut app, false);
        assert_eq!(at(&mut app, pos), BlockState::AIR);
        let inventory = app.world().get::<Inventory>(player).unwrap();
        assert_eq!(inventory.count(glass), 2);
        assert_eq!(inventory.count(own), 0);
    }

    /// Mining the stone a wire lies on, on its side, in survival gives the
    /// wire too.
    #[test]
    fn mining_the_wall_under_a_wire_harvests_it_too() {
        let mut app = app();
        let stone = IVec3::new(5, 1, 5);
        let wire = fixture()
            .block_state("fixture:wire", &[("on", "north")])
            .unwrap();
        let on_wall = stone + IVec3::Z;
        set(&mut app, on_wall, wire);
        let player = defaria_core::player::tests::local(&mut app);
        app.world_mut()
            .entity_mut(player)
            .insert((Inventory::new(), GameMode::Survival));
        look_at(&mut app, stone.as_vec3() + Vec3::new(0.5, 0.9, 0.5));
        frame(&mut app, true);
        for _ in 0..frames_to_break(block("stone")) {
            frame(&mut app, false);
        }
        assert_eq!(at(&mut app, stone), BlockState::AIR);
        assert_eq!(at(&mut app, on_wall), BlockState::AIR);
        let item = defaria_core::game_mode::item_for_block(fixture(), wire).unwrap();
        let inventory = app.world().get::<Inventory>(player).unwrap();
        assert_eq!(inventory.count(item), 1);
    }

    /// A block that needs a tool (the fixture's cobblestone: a level 1
    /// pickaxe) breaks its speed times sooner with one in hand, giving its
    /// item; by hand it takes [`UNSUITED`] times as long and gives
    /// nothing.
    #[test]
    fn tools_mine_what_needs_them() {
        let cobble = block("cobblestone");
        let base = break_time(fixture().state(cobble).hardness);
        let item = defaria_core::game_mode::item_for_block(fixture(), cobble).unwrap();
        let iron = fixture().default_item("fixture:pickaxe").unwrap();
        for (held, owned, seconds, gives) in [
            (Some(iron), true, base / 6.0, 1),
            (None, false, base * defaria_core::mining::UNSUITED, 0),
            // In the hotbar, but not had.
            (Some(iron), false, base * defaria_core::mining::UNSUITED, 0),
        ] {
            let mut app = app();
            let at_pos = IVec3::new(5, 1, 5);
            set(&mut app, at_pos, cobble);
            let player = defaria_core::player::tests::local(&mut app);
            let mut hotbar = Hotbar::default();
            hotbar.assign(0, held);
            let mut inventory = Inventory::new();
            if owned {
                inventory.add(fixture(), defaria_core::inventory::ItemStack::one(iron));
            }
            app.world_mut().entity_mut(player).insert((
                inventory,
                GameMode::Survival,
                hotbar,
                ActiveSlot::default(),
            ));
            let frames = (seconds / STEP - 1e-3).ceil() as usize;
            frame(&mut app, true);
            for _ in 1..frames {
                frame(&mut app, false);
            }
            assert_eq!(at(&mut app, at_pos), cobble, "{held:?} {owned}: not yet");
            frame(&mut app, false);
            assert_eq!(at(&mut app, at_pos), BlockState::AIR, "{held:?} {owned}");
            let inventory = app.world().get::<Inventory>(player).unwrap();
            assert_eq!(inventory.count(item), gives, "{held:?} {owned}");
        }
    }

    /// A creative player breaks what it targets at once, even what needs
    /// a tool it doesn't have, on the frame the button goes down; holding
    /// on breaks the next block every [`CREATIVE_REPEAT`], no sooner.
    #[test]
    fn creative_players_break_at_once() {
        let cobble = block("cobblestone");
        let mut app = app();
        let (first, second, third) = (
            IVec3::new(5, 1, 5),
            IVec3::new(6, 1, 5),
            IVec3::new(7, 1, 5),
        );
        set(&mut app, first, cobble);
        set(&mut app, second, cobble);
        set(&mut app, third, cobble);
        let player = defaria_core::player::tests::local(&mut app);
        app.world_mut()
            .entity_mut(player)
            .insert((Inventory::new(), GameMode::Creative));
        frame(&mut app, true);
        assert_eq!(at(&mut app, first), BlockState::AIR, "broke on the click");
        assert_eq!(at(&mut app, second), cobble);
        assert_eq!(mining(&mut app).progress, 0.0, "no cracks in between");
        let delay = (CREATIVE_REPEAT.as_secs_f32() / STEP).round() as usize;
        for next in [second, third] {
            for i in 1..delay {
                frame(&mut app, false);
                assert_eq!(at(&mut app, next), cobble, "broke at frame {i}");
            }
            frame(&mut app, false);
            assert_eq!(at(&mut app, next), BlockState::AIR);
        }
        // Nothing given: creative breaking takes nothing in.
        assert_eq!(
            app.world().get::<Inventory>(player).unwrap(),
            &Inventory::new()
        );
        // Let go and click again: the next goes at once, without waiting.
        set(&mut app, first, cobble);
        release(&mut app);
        frame(&mut app, false);
        frame(&mut app, true);
        assert_eq!(at(&mut app, first), BlockState::AIR);
    }

    /// In survival, a plant whose item doesn't fit breaks anyway, giving
    /// nothing, as long as the ground under it fits.
    #[test]
    fn a_plant_that_doesnt_fit_breaks_without_its_item() {
        let mut app = app();
        let ground = IVec3::new(5, 1, 7);
        let flower = ground + IVec3::Y;
        set(&mut app, ground, defaria_core::content::grass());
        set(&mut app, flower, block("daisy"));
        let grass =
            defaria_core::game_mode::item_for_block(fixture(), defaria_core::content::grass())
                .unwrap();
        let daisy = defaria_core::game_mode::item_for_block(fixture(), block("daisy")).unwrap();
        // Room for the grass and not a gram more.
        let room = defaria_core::inventory::model::item_weight(fixture(), grass);
        let player = defaria_core::player::tests::local(&mut app);
        app.world_mut()
            .entity_mut(player)
            .insert((Inventory::new().with_max_weight(room), GameMode::Survival));
        look_at(&mut app, ground.as_vec3() + Vec3::new(0.5, 0.9, 0.5));
        frame(&mut app, true);
        for _ in 0..frames_to_break(defaria_core::content::grass()) {
            frame(&mut app, false);
        }
        assert_eq!(at(&mut app, ground), BlockState::AIR);
        assert_eq!(at(&mut app, flower), BlockState::AIR);
        let inventory = app.world().get::<Inventory>(player).unwrap();
        assert_eq!(inventory.count(grass), 1);
        assert_eq!(inventory.count(daisy), 0);
    }

    /// A block on the one mined that doesn't need support (a log on the
    /// grass) stays, and isn't harvested.
    #[test]
    fn mining_leaves_blocks_that_need_no_support() {
        let mut app = app();
        let ground = IVec3::new(5, 1, 7);
        let log = ground + IVec3::Y;
        set(&mut app, ground, defaria_core::content::grass());
        set(&mut app, log, block("log"));
        let player = defaria_core::player::tests::local(&mut app);
        app.world_mut()
            .entity_mut(player)
            .insert((Inventory::new(), GameMode::Survival));
        look_at(&mut app, ground.as_vec3() + Vec3::new(0.5, 0.9, 0.5));
        frame(&mut app, true);
        for _ in 0..frames_to_break(defaria_core::content::grass()) {
            frame(&mut app, false);
        }
        assert_eq!(at(&mut app, ground), BlockState::AIR);
        assert_eq!(at(&mut app, log), block("log"));
        let inventory = app.world().get::<Inventory>(player).unwrap();
        assert_eq!(inventory.entries().len(), 1, "only the grass");
    }
    /// Mining a voxel of two halves breaks the half under the crosshair,
    /// taking that half's time and giving its item in survival, and
    /// leaves the other. Turning to the other half starts over.
    #[test]
    fn mining_a_double_slab_breaks_the_half_under_the_crosshair() {
        let content = fixture();
        let half = |id: &str, values: &[(&str, &str)]| content.block_state(id, values).unwrap();
        let bottom = half("fixture:slab(fixture:stone)", &[("half", "bottom")]);
        let top = half("fixture:slab(fixture:thatch)", &[("half", "top")]);
        let both = content.combine(bottom, top).unwrap();
        let mut app = app();
        let pos = IVec3::new(5, 1, 7);
        set_halves(&mut app, pos, both);
        let player = defaria_core::player::tests::local(&mut app);
        app.world_mut()
            .entity_mut(player)
            .insert((Inventory::new(), GameMode::Survival));
        // The bottom half, then a frame on the top half: that's a new
        // target, its progress from nothing.
        look_at(&mut app, pos.as_vec3() + Vec3::new(0.5, 0.25, 0.0));
        frame(&mut app, true);
        frame(&mut app, false);
        assert_eq!(mining(&mut app).target, Some((pos, bottom)));
        assert!(mining(&mut app).progress > 0.0);
        look_at(&mut app, pos.as_vec3() + Vec3::new(0.5, 0.75, 0.0));
        frame(&mut app, false);
        assert_eq!(mining(&mut app).target, Some((pos, top)));
        assert_eq!(mining(&mut app).progress, 0.0);
        // The thatch takes its own time, and leaves the stone.
        for _ in 0..frames_to_break(top) {
            frame(&mut app, false);
        }
        assert_eq!(block_at(&mut app, pos), VoxelBlock::One(bottom));
        let item = |state| defaria_core::game_mode::item_for_block(fixture(), state).unwrap();
        let inventory = app.world().get::<Inventory>(player).unwrap();
        assert_eq!(inventory.count(item(top)), 1);
        assert_eq!(inventory.count(item(bottom)), 0);
    }

    /// Two halves of the same block are still two targets: turning from
    /// one to the other starts over, so the second can't break early.
    #[test]
    fn halves_of_one_block_are_mined_separately() {
        let content = fixture();
        let half = |h: &str| {
            content
                .block_state("fixture:slab(fixture:stone)", &[("half", h)])
                .unwrap()
        };
        let (bottom, top) = (half("bottom"), half("top"));
        let mut app = app();
        let pos = IVec3::new(5, 1, 7);
        set_halves(&mut app, pos, content.combine(bottom, top).unwrap());
        look_at(&mut app, pos.as_vec3() + Vec3::new(0.5, 0.25, 0.0));
        frame(&mut app, true);
        for _ in 0..frames_to_break(bottom) - 1 {
            frame(&mut app, false);
        }
        assert!(mining(&mut app).progress > 0.5);
        look_at(&mut app, pos.as_vec3() + Vec3::new(0.5, 0.75, 0.0));
        frame(&mut app, false);
        assert_eq!(mining(&mut app).target, Some((pos, top)));
        assert_eq!(mining(&mut app).progress, 0.0);
        frame(&mut app, false);
        assert_eq!(
            block_at(&mut app, pos),
            content.combine(bottom, top).unwrap()
        );
    }
}
