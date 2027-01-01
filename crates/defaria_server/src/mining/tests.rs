use std::time::Duration;

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::dropped_item::DroppedItem;
use defaria_core::{
    content::{GameSound, block, fixture, grass},
    day::WorldTime,
    durability::WEAR_PER_USE,
    effect::SoundAt,
    game_mode::item_for_block,
    inventory::{ItemStack, model::item_weight},
    mending::{Damage, MendClock, PartDamage},
    mining::{Blocked as Why, CREATIVE_REPEAT},
    network::TICKS_PER_SECOND,
    player::tests::{local, local_eyes, local_player_at, put_local_eyes},
    testing::{HAND_DAMAGE, HAND_INTERVAL, chunk_app, insert_chunk, test_content},
    use_action::UseActionPlugin,
    world::Chunk,
};

/// Seconds per frame in these tests, unless they say.
const STEP: f32 = 0.05;
/// Frames from one hit to the next while the button's held.
const EVERY: usize = 5;

const STONE: IVec3 = IVec3::new(5, 1, 5);
const SOIL: IVec3 = IVec3::new(5, 1, 7);

/// One chunk with a stone at [`STONE`] and dirt at [`SOIL`], and a player
/// with nothing looking at the stone from three blocks away.
fn app() -> App {
    app_with(fixture().clone(), Duration::from_secs_f32(STEP))
}

/// [`app`], with these blocks and this long a frame.
fn app_with(content: Content, step: Duration) -> App {
    let mut app = chunk_app(content, step);
    app.init_resource::<Held>()
        .add_plugins((MiningPlugin, UseActionPlugin))
        .init_resource::<Wear>()
        .init_resource::<Whys>()
        .add_systems(
            Update,
            (
                hold_the_button.before(MiningSystems),
                (keep_the_wear, keep_the_whys).after(MiningSystems),
            ),
        );
    let mut chunk = Chunk::default();
    chunk.set(5, 1, 5, block("stone"));
    chunk.set(5, 1, 7, block("soil"));
    insert_chunk(&mut app, IVec3::ZERO, chunk);
    app.world_mut().spawn((
        local_player_at(Transform::from_xyz(2.5, 1.5, 5.5).looking_to(Vec3::X, Vec3::Y)),
        Inventory::new(),
        Hotbar::default(),
        ActiveSlot::default(),
        GameMode::Survival,
    ));
    // Lets the first frame, which has no time step, go by.
    app.update();
    app
}

/// A `kind` of the fixture's tools with a head of `head`.
fn tool(kind: &str, head: &str) -> ItemState {
    tool_in(fixture(), kind, head)
}

/// [`tool`], in `content`: a test's own blocks move the numbers of items.
fn tool_in(content: &Content, kind: &str, head: &str) -> ItemState {
    let item = content.item(&format!("fixture:{kind}")).unwrap();
    item.state(&[("head", &format!("fixture:{head}"))]).unwrap()
}

/// Gives the player `item`, and puts it in hand.
fn hold(app: &mut App, item: ItemState) {
    let player = local(app);
    let content = app.world().resource::<Content>().clone();
    let mut player = app.world_mut().entity_mut(player);
    let mut inventory = player.get_mut::<Inventory>().unwrap();
    inventory.add(&content, ItemStack::one(item));
    let mut hotbar = player.get_mut::<Hotbar>().unwrap();
    hotbar.assign(0, Some(item));
}

fn count(app: &mut App, item: ItemState) -> u32 {
    let player = local(app);
    app.world().get::<Inventory>(player).unwrap().count(item)
}

fn chunk(app: &mut App) -> Mut<'_, Chunk> {
    let mut chunks = app.world_mut().query::<&mut Chunk>();
    chunks.single_mut(app.world_mut()).unwrap()
}

fn at(app: &mut App, pos: IVec3) -> BlockState {
    chunk(app).at(pos)
}

fn set(app: &mut App, pos: IVec3, state: BlockState) {
    chunk(app).set(pos.x as usize, pos.y as usize, pos.z as usize, state);
}

/// Puts two halves in the voxel at `pos`.
fn set_halves(app: &mut App, pos: IVec3, block: VoxelBlock) {
    let VoxelBlock::Halves(halves) = block else {
        panic!("not two halves");
    };
    let state = fixture().voxel_state(block).unwrap();
    chunk(app).set_halves_at(pos, state, halves);
}

fn block_at(app: &mut App, pos: IVec3) -> VoxelBlock {
    chunk(app).block_at(pos)
}

fn damage(app: &mut App, pos: IVec3) -> Damage {
    let clock = MendClock::new(app.world().resource(), app.world().resource());
    clock.damage(chunk(app).damage_at(pos))
}

/// `seconds` of the world's time go by at once.
fn pass(app: &mut App, seconds: f32) {
    let ticks = (seconds * TICKS_PER_SECOND as f32).round() as u64;
    app.world_mut().resource_mut::<WorldTime>().ticks += ticks;
}

/// `hits` hits of `amount` on a whole block of `state`.
fn hits_of(hits: u16, amount: f32, state: BlockState) -> Damage {
    let share = damage_share(amount, fixture().state(state).hardness);
    [share * hits, 0]
}

/// Whether the player holds the break button, as input would say.
#[derive(Resource, Default)]
struct Held(bool);

fn hold_the_button(held: Res<Held>, mut miners: Query<&mut Mining>) {
    for mut mining in &mut miners {
        mining.hold(held.0);
    }
}

/// Runs `frames` frames with the button held or not, and returns the
/// frames something was hit on, with what became of each hit.
fn run(app: &mut App, frames: usize, held: bool) -> Vec<(usize, BlockEffectKind)> {
    app.world_mut().resource_mut::<Held>().0 = held;
    let mut hits = Vec::new();
    for frame in 0..frames {
        app.update();
        hits.extend(
            effects(app)
                .into_iter()
                .map(|effect| (frame, effect.kind))
                .collect::<Vec<_>>(),
        );
    }
    hits
}

/// Clicks: a frame with the button down, then `frames` in all.
fn click(app: &mut App, frames: usize) -> Vec<(usize, BlockEffectKind)> {
    let mut hits = run(app, 1, true);
    hits.extend(
        run(app, frames - 1, false)
            .into_iter()
            .map(|(frame, kind)| (frame + 1, kind)),
    );
    hits
}

fn effects(app: &App) -> Vec<BlockEffect> {
    (app.world().resource::<Messages<BlockEffect>>())
        .iter_current_update_messages()
        .copied()
        .collect()
}

/// Takes the wear of every hit so far that cost any.
fn wear(app: &mut App) -> Vec<u32> {
    std::mem::take(&mut app.world_mut().resource_mut::<Wear>().0)
}

/// The wear of each hit since [`wear`] last took it.
#[derive(Resource, Default)]
struct Wear(Vec<u32>);

fn keep_the_wear(mut landed: MessageReader<HitLanded>, mut wear: ResMut<Wear>) {
    let costly = landed.read().map(|hit| hit.wear).filter(|&wear| wear > 0);
    wear.0.extend(costly);
}

/// Why each hit that did nothing did, since this last took them.
fn whys(app: &mut App) -> Vec<Why> {
    std::mem::take(&mut app.world_mut().resource_mut::<Whys>().0)
}

#[derive(Resource, Default)]
struct Whys(Vec<Why>);

fn keep_the_whys(mut blocked: MessageReader<HitBlocked>, mut whys: ResMut<Whys>) {
    whys.0.extend(blocked.read().map(|hit| hit.why));
}

fn look_at(app: &mut App, target: Vec3) {
    let eyes = local_eyes(app).looking_at(target, Vec3::Y);
    put_local_eyes(app, eyes);
}

use BlockEffectKind::{Blocked, Broken, Hit};

/// Holding the button hits at once and then every quarter second, each
/// hit adding its damage, and the one that takes the last of the block's
/// hardness breaks it, giving its item.
#[test]
fn holding_hits_until_the_block_breaks() {
    assert_eq!((EVERY as f32 * STEP * 100.0).round(), HAND_INTERVAL * 100.0);
    let mut app = app();
    let stone = block("stone");
    let pickaxe = tool("pickaxe", "stone");
    hold(&mut app, pickaxe);
    // 0.7 a hit, of 1.5.
    assert_eq!(run(&mut app, 1, true), [(0, Hit)]);
    assert_eq!(damage(&mut app, STONE), hits_of(1, 0.7, stone));
    let player = local(&mut app);
    assert_eq!(run(&mut app, EVERY, true), [(EVERY - 1, Hit)]);
    assert_eq!(damage(&mut app, STONE), hits_of(2, 0.7, stone));
    assert!(run(&mut app, EVERY - 1, true).is_empty());
    assert_eq!(at(&mut app, STONE), stone);
    assert_eq!(run(&mut app, 1, true), [(0, Broken)]);
    assert_eq!(at(&mut app, STONE), BlockState::AIR);
    assert_eq!(damage(&mut app, STONE), [0; 2]);
    let mined: Vec<_> = (app.world().resource::<Messages<BlockMined>>())
        .iter_current_update_messages()
        .copied()
        .collect();
    let expected = BlockMined {
        player,
        pos: STONE,
        old: stone,
    };
    assert_eq!(mined, [expected]);
    let item = item_for_block(fixture(), stone).unwrap();
    assert_eq!(count(&mut app, item), 1);
    // Three hits, the last as dear as the others.
    assert_eq!(wear(&mut app), [WEAR_PER_USE; 3]);
}

/// Clicking a swing at a time does what holding does, in as many hits and
/// for as much wear, whether the clicks are slow, frantic or uneven, and
/// never in less time.
#[test]
fn clicking_does_what_holding_does() {
    let outcome = |mine: &dyn Fn(&mut App) -> Vec<(usize, BlockEffectKind)>| {
        let mut app = app();
        hold(&mut app, tool("pickaxe", "stone"));
        let hits: Vec<_> = mine(&mut app).into_iter().map(|(_, kind)| kind).collect();
        assert_eq!(at(&mut app, STONE), BlockState::AIR);
        let item = item_for_block(fixture(), block("stone")).unwrap();
        (hits, wear(&mut app), count(&mut app, item))
    };
    let held = outcome(&|app| run(app, 2 * EVERY + 1, true));
    // A click a second.
    let slow = outcome(&|app| (0..3).flat_map(|_| click(app, 20)).collect());
    assert_eq!(slow, held);
    // As fast as they come: held one frame, let go the next.
    let frantic = outcome(&|app| {
        let mut hits = Vec::new();
        for frame in 0..=2 * EVERY {
            assert_ne!(at(app, STONE), BlockState::AIR, "broke by {frame}");
            hits.extend(run(app, 1, frame % 2 == 0));
        }
        hits
    });
    assert_eq!(frantic, held);
    // A click, a rest, then holding.
    let mixed = outcome(&|app| {
        let mut hits = click(app, 13);
        hits.extend(run(app, EVERY + 1, true));
        hits
    });
    assert_eq!(mixed, held);
}

/// Hits land as often whatever the frame rate: at the headless runner's
/// (1/60 s, truncated to whole nanoseconds), every 15th frame.
#[test]
fn hits_land_on_time_at_any_frame_rate() {
    for (nanos, every) in [(1_000_000_000 / 60, 15), (1_000_000_000 / 20, 5)] {
        let mut app = app_with(fixture().clone(), Duration::from_nanos(nanos));
        hold(&mut app, tool("pickaxe", "stone"));
        let hits = run(&mut app, 2 * every + 1, true);
        assert_eq!(hits, [(0, Hit), (every, Hit), (2 * every, Broken)]);
    }
}

/// Damage stays when the player stops, looks away or changes tool, and
/// anyone's hits add to it.
#[test]
fn damage_stays_when_the_player_stops() {
    let mut app = app();
    let stone = block("stone");
    hold(&mut app, tool("pickaxe", "stone"));
    click(&mut app, 40);
    assert_eq!(damage(&mut app, STONE), hits_of(1, 0.7, stone));
    look_at(&mut app, SOIL.as_vec3() + 0.5);
    run(&mut app, 40, false);
    assert_eq!(damage(&mut app, STONE), hits_of(1, 0.7, stone));
    // Finished off with a better pickaxe, which needn't start over.
    look_at(&mut app, STONE.as_vec3() + 0.5);
    hold(&mut app, tool("pickaxe", "iron"));
    assert_eq!(click(&mut app, 10), [(0, Broken)]);
    // Each paid for its own hit.
    assert_eq!(wear(&mut app), [WEAR_PER_USE; 2]);
}

/// A swing at nothing takes as long as a hit, so what comes under the
/// crosshair next is hit in time with the swings the player sees.
#[test]
fn swinging_at_air_keeps_time() {
    let mut app = app();
    hold(&mut app, tool("pickaxe", "stone"));
    look_at(&mut app, Vec3::new(5.0, 9.0, 5.5));
    assert!(run(&mut app, 2, true).is_empty());
    look_at(&mut app, STONE.as_vec3() + Vec3::splat(0.5));
    assert_eq!(run(&mut app, EVERY, true), [(EVERY - 2, Hit)]);
}

/// Sweeping the crosshair from block to block hits no more often than
/// holding it on one.
#[test]
fn sweeping_hits_no_faster() {
    let mut app = app();
    let beside = STONE + IVec3::Z;
    set(&mut app, beside, block("stone"));
    hold(&mut app, tool("pickaxe", "stone"));
    let mut hits = 0;
    for frame in 0..4 * EVERY {
        let target = if frame % 2 == 0 { STONE } else { beside };
        look_at(&mut app, target.as_vec3() + 0.5);
        hits += run(&mut app, 1, true).len();
    }
    assert_eq!(hits, 4);
}

/// The wrong tool, too low a level of the right one, and a bare hand do
/// nothing to a block that needs a tool, however long they try: it's
/// shown and heard as blocked, and costs nothing.
#[test]
fn what_cant_damage_a_block_does_nothing() {
    let gold = fixture()
        .block_state("fixture:stone", &[("ore", "fixture:gold")])
        .unwrap();
    for (target, held, why) in [
        (block("stone"), None, Why::Kind),
        (block("stone"), Some(tool("axe", "iron")), Why::Kind),
        (block("log"), None, Why::Kind),
        (block("log"), Some(tool("pickaxe", "iron")), Why::Kind),
        (block("soil"), None, Why::Kind),
        // Its own `tool.level` of 1, and its ore's of 2.
        (
            block("cobblestone"),
            Some(tool("pickaxe", "copper")),
            Why::Level,
        ),
        (gold, Some(tool("pickaxe", "stone")), Why::Level),
    ] {
        let mut app = app();
        set(&mut app, STONE, target);
        if let Some(held) = held {
            hold(&mut app, held);
        }
        let hits = run(&mut app, 100, true);
        assert_eq!(hits.len(), 20, "{target:?} with {held:?}");
        assert!(hits.iter().all(|&(_, kind)| kind == Blocked));
        assert_eq!(whys(&mut app), [why; 20]);
        assert_eq!(at(&mut app, STONE), target);
        assert_eq!(damage(&mut app, STONE), [0; 2]);
        assert!(wear(&mut app).is_empty());
    }
}

/// A tool in the hotbar that the player no longer has is a bare hand.
#[test]
fn a_tool_the_player_lacks_does_nothing() {
    let mut app = app();
    hold(&mut app, tool("pickaxe", "iron"));
    let player = local(&mut app);
    app.world_mut().entity_mut(player).insert(Inventory::new());
    assert_eq!(click(&mut app, 5), [(0, Blocked)]);
}

/// What needs no tool breaks by hand, or with anything held, which it
/// doesn't wear.
#[test]
fn weak_things_break_by_hand() {
    let glass = block("glass");
    for held in [None, Some(tool("pickaxe", "iron"))] {
        let mut app = app();
        set(&mut app, STONE, glass);
        if let Some(held) = held {
            hold(&mut app, held);
        }
        assert_eq!(click(&mut app, EVERY), [(0, Hit)]);
        assert_eq!(damage(&mut app, STONE), hits_of(1, HAND_DAMAGE, glass));
        assert_eq!(click(&mut app, EVERY), [(0, Broken)]);
        assert!(wear(&mut app).is_empty());
    }
}

/// A block with no hardness breaks on the first hit, at no cost, and
/// holding on still waits before the next one.
#[test]
fn a_block_with_no_hardness_breaks_at_once() {
    let mut content = fixture().clone();
    content.states[block("stone").0 as usize].hardness = 0.0;
    let mut app = app_with(content, Duration::from_secs_f32(STEP));
    set(&mut app, STONE + IVec3::X, block("stone"));
    hold(&mut app, tool("pickaxe", "stone"));
    let hits = run(&mut app, EVERY + 1, true);
    assert_eq!(hits, [(0, Broken), (EVERY, Broken)]);
    assert!(wear(&mut app).is_empty());
}

/// A damaged pipe that joins a pipe placed next to it is the same block:
/// it stays damaged. Another block in its place starts whole.
#[test]
fn damage_is_the_blocks_own() {
    #[derive(Resource)]
    struct Put(Option<BlockState>);
    let content = fixture();
    let lone = content.default_state("fixture:pipe").unwrap();
    let joined = content
        .block_state("fixture:pipe", &[("south", "true")])
        .unwrap();
    let mut app = app();
    app.insert_resource(Put(None)).add_systems(
        Update,
        (|mut put: ResMut<Put>, mut voxels: Voxels| {
            if let Some(state) = put.0.take() {
                voxels.set(STONE, state);
            }
        })
        .before(MiningSystems),
    );
    set(&mut app, STONE, lone);
    hold(&mut app, tool("pickaxe", "iron"));
    click(&mut app, EVERY);
    let before = damage(&mut app, STONE);
    assert!(before[0] > 0);
    app.insert_resource(Put(Some(joined)));
    app.update();
    assert_eq!(at(&mut app, STONE), joined);
    assert_eq!(damage(&mut app, STONE), before);
    app.insert_resource(Put(Some(block("stone"))));
    app.update();
    assert_eq!(damage(&mut app, STONE), [0; 2]);
}

/// Each half of a voxel of two has its own damage and needs its own tool,
/// and breaking one leaves the other as damaged as it was.
#[test]
fn halves_are_damaged_apart() {
    let content = fixture();
    let half = |id: &str, half| content.block_state(id, &[("half", half)]).unwrap();
    let bottom = half("fixture:slab(fixture:stone)", "bottom");
    let top = half("fixture:slab(fixture:stone)", "top");
    let mut app = app();
    set_halves(&mut app, SOIL, content.combine(bottom, top).unwrap());
    hold(&mut app, tool("pickaxe", "copper"));
    let low = SOIL.as_vec3() + Vec3::new(0.5, 0.25, 0.0);
    let high = SOIL.as_vec3() + Vec3::new(0.5, 0.75, 0.0);
    let [hit, _] = hits_of(1, 0.35, bottom);
    look_at(&mut app, low);
    click(&mut app, EVERY);
    assert_eq!(damage(&mut app, SOIL), [hit, 0]);
    look_at(&mut app, high);
    click(&mut app, EVERY);
    assert_eq!(damage(&mut app, SOIL), [hit, hit]);
    let mut hits = Vec::new();
    while block_at(&mut app, SOIL) != VoxelBlock::One(bottom) {
        assert!(hits.len() < 10, "{hits:?}");
        hits.extend(click(&mut app, EVERY));
    }
    // The bottom's damage is a whole block's now.
    assert_eq!(damage(&mut app, SOIL), [hit, 0]);
    assert_eq!(count(&mut app, item_for_block(content, top).unwrap()), 1);

    // The top's too, when it's the bottom that breaks, and the other way
    // round when a bottom's put back under it.
    let both = content.combine(bottom, top).unwrap();
    set_halves(&mut app, SOIL, both);
    chunk(&mut app).set_damage_at(SOIL, [FULL_DAMAGE - 1, 700].map(PartDamage::lasting));
    look_at(&mut app, low);
    assert_eq!(click(&mut app, EVERY), [(0, Broken)]);
    assert_eq!(block_at(&mut app, SOIL), VoxelBlock::One(top));
    assert_eq!(damage(&mut app, SOIL), [700, 0]);
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set_block(SOIL, both))
        .unwrap();
    assert_eq!(block_at(&mut app, SOIL), both);
    assert_eq!(damage(&mut app, SOIL), [0, 700]);
}

/// A half that breaks by hand on one that needs a pickaxe: each by its
/// own rule.
#[test]
fn halves_need_their_own_tools() {
    let content = fixture();
    let half = |id: &str, half| content.block_state(id, &[("half", half)]).unwrap();
    let bottom = half("fixture:slab(fixture:stone)", "bottom");
    let top = half("fixture:slab(fixture:thatch)", "top");
    let mut app = app();
    set_halves(&mut app, SOIL, content.combine(bottom, top).unwrap());
    look_at(&mut app, SOIL.as_vec3() + Vec3::new(0.5, 0.25, 0.0));
    assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
    look_at(&mut app, SOIL.as_vec3() + Vec3::new(0.5, 0.75, 0.0));
    run(&mut app, 10 * EVERY, true);
    assert_eq!(block_at(&mut app, SOIL), VoxelBlock::One(bottom));
}

/// A block left alone mends, from ten seconds after its last hit, and a
/// hit on it then adds to what's left.
#[test]
fn a_block_left_alone_mends() {
    let mut app = app();
    let stone = block("stone");
    hold(&mut app, tool("pickaxe", "stone"));
    click(&mut app, EVERY);
    click(&mut app, EVERY);
    let two = hits_of(2, 0.7, stone);
    pass(&mut app, 10.0);
    assert_eq!(damage(&mut app, STONE), two, "not yet");
    // A minute's all of a block: this is a half.
    pass(&mut app, 30.25);
    let half = two[0] - damage(&mut app, STONE)[0];
    assert!((half as f32 / FULL_DAMAGE as f32 - 0.5).abs() < 0.01);
    click(&mut app, EVERY);
    let left = two[0] - half + hits_of(1, 0.7, stone)[0];
    assert_eq!(damage(&mut app, STONE), [left, 0], "one more, not broken");
    pass(&mut app, 10.0);
    assert_eq!(damage(&mut app, STONE), [left, 0], "put off again");
    pass(&mut app, 60.0);
    assert_eq!(damage(&mut app, STONE), [0; 2]);
    assert_eq!(at(&mut app, STONE), stone);
}

/// Content with a pickaxe, `test:slow`, with `tool` for the rest of its
/// `tool`, on a planet where blocks start to mend after two seconds.
fn slow(tool: &str) -> Content {
    let text = format!(
        r#"{{ texture: "fixture:moss", unique: true, tool: {{ kind: "pickaxe", damage: 0.15,
             durability: 100, {tool} }} }}"#
    );
    let mut content = test_content(&[("items/slow.json5", Box::leak(text.into_boxed_str()))]);
    content.set_planet("fixture:masses").unwrap();
    content
}

/// However long a tool takes between hits, or vents once it's overheated,
/// steady hits with it lose nothing in between: a block takes as many as
/// its hardness says.
#[test]
fn steady_hits_lose_nothing_to_mending() {
    // A swing longer than the delay, and a vent after every other hit.
    for (content, wait) in [
        (slow("interval: 5"), 5.0),
        (
            slow(
                "interval: 1, heat: { heating: 0.5, cooling: 0.001, hot: 0.9, speed: 1, vent: 45 }",
            ),
            46.0,
        ),
    ] {
        let item = content.default_item("test:slow").unwrap();
        let mut app = app_with(content, Duration::from_secs_f32(STEP));
        hold(&mut app, item);
        let ticks = STEP * TICKS_PER_SECOND as f32;
        assert_eq!(ticks, 1.0, "a frame's a tick of the world's");
        let mut hits = Vec::new();
        for frame in 0..(12.0 * wait / STEP) as usize {
            pass(&mut app, STEP);
            hits.extend(
                run(&mut app, 1, true)
                    .into_iter()
                    .map(|(_, kind)| (frame, kind)),
            );
            if at(&mut app, STONE).is_air() {
                break;
            }
        }
        // 0.15 a hit, of 1.5.
        assert_eq!(hits.len(), 10, "{hits:?}");
        let longest = hits.windows(2).map(|two| two[1].0 - two[0].0).max();
        let longest = longest.unwrap() as f32 * STEP;
        assert!((longest - wait).abs() < 1.5, "{longest} {hits:?}");
    }
}

/// A block that would break if the player had room for it keeps its damage
/// while they keep hitting it.
#[test]
fn hits_with_no_room_put_mending_off() {
    let mut app = app();
    let pickaxe = tool("pickaxe", "iron");
    let player = local(&mut app);
    hold(&mut app, pickaxe);
    assert_eq!(click(&mut app, EVERY), [(0, Hit)]);
    let once = damage(&mut app, STONE);
    // Room changed since the first hit.
    app.world_mut()
        .get_mut::<Inventory>(player)
        .unwrap()
        .max_weight = Some(item_weight(fixture(), pickaxe));
    for _ in 0..5 {
        pass(&mut app, 8.0);
        assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
        assert_eq!(damage(&mut app, STONE), once);
    }
    // What can't damage it doesn't.
    hold(&mut app, tool("axe", "iron"));
    app.world_mut().get_mut::<SwitchTools>(player).unwrap().0 = ToolSwitch::Never;
    pass(&mut app, 8.0);
    assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
    pass(&mut app, 8.0);
    assert!(damage(&mut app, STONE)[0] < once[0]);
}

/// So does a tool that takes longer between hits than blocks do to start
/// mending.
#[test]
fn slow_hits_with_no_room_put_mending_off() {
    let content = slow("interval: 5");
    let item = content.default_item("test:slow").unwrap();
    let room = item_weight(&content, item);
    let mut app = app_with(content, Duration::from_secs_f32(STEP));
    let player = local(&mut app);
    app.world_mut()
        .entity_mut(player)
        .insert(Inventory::new().with_max_weight(room));
    hold(&mut app, item);
    let nearly = [FULL_DAMAGE - 100, 0];
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set_damage(STONE, nearly))
        .unwrap();
    let mut hits = 0;
    for _ in 0..(16.0 / STEP) as usize {
        pass(&mut app, STEP);
        for (_, kind) in run(&mut app, 1, true) {
            assert_eq!(kind, Blocked);
            hits += 1;
        }
        assert_eq!(damage(&mut app, STONE), nearly, "after {hits} hits");
    }
    assert_eq!(hits, 4);
}

/// What doesn't fit in the player's inventory stays put, at no cost to
/// the tool.
#[test]
fn a_block_that_doesnt_fit_stays() {
    let mut app = app();
    let pickaxe = tool("pickaxe", "iron");
    let room = item_weight(fixture(), pickaxe);
    let player = local(&mut app);
    app.world_mut()
        .entity_mut(player)
        .insert(Inventory::new().with_max_weight(room));
    hold(&mut app, pickaxe);
    let hits = run(&mut app, 2 * EVERY + 1, true);
    assert_eq!(hits, [(0, Blocked), (EVERY, Blocked), (2 * EVERY, Blocked)]);
    assert_eq!(at(&mut app, STONE), block("stone"));
    assert_eq!(damage(&mut app, STONE), [0; 2]);
    assert!(wear(&mut app).is_empty());
    assert_eq!(whys(&mut app), [Why::Full; 3]);
}

/// Check the whole guaranteed pickup against the pack, including a
/// partially filled stack. Never roll optional extras on a nonfinal hit.
#[test]
fn the_minimum_pickup_must_fit_together() {
    let content = test_content(&[(
        "blocks/shrub.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" }, hardness: 2,
          drops: [{ item: "fixture:glass", count: [2, 3] },
                  { item: "fixture:stone", tool: { kind: "axe" } },
                  { item: "fixture:stone", chance: 0.5 }] }"#,
    )]);
    let shrub = content.default_state("test:shrub").unwrap();
    let axe = tool_in(&content, "axe", "iron");
    let glass = content.default_item("fixture:glass").unwrap();
    let stone = content.default_item("fixture:stone").unwrap();
    let room = item_weight(&content, axe) + 3.0 * item_weight(&content, glass);
    let mut pack = Inventory::new().with_max_weight(room);
    pack.add(&content, ItemStack::one(glass));
    let mut app = app_with(content.clone(), Duration::from_secs_f32(STEP));
    let player = local(&mut app);
    app.world_mut().entity_mut(player).insert(pack);
    set(&mut app, STONE, shrub);
    hold(&mut app, axe);
    let seed = app.world().resource::<DropRng>().0;
    assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
    assert_eq!(whys(&mut app), [Why::Full]);
    assert_eq!(damage(&mut app, STONE), [0; 2]);
    app.world_mut()
        .get_mut::<Inventory>(player)
        .unwrap()
        .max_weight = Some(room + item_weight(&content, stone));
    assert_eq!(click(&mut app, EVERY), [(0, Hit)]);
    assert_eq!(count(&mut app, glass), 1);
    assert_eq!(app.world().resource::<DropRng>().0, seed);
}

/// A block with `drops` gives those, in survival, not its own item.
#[test]
fn mining_gives_what_a_block_drops() {
    let content = test_content(&[(
        "blocks/shrub.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
             drops: [{ item: "fixture:glass", count: 2 }] }"#,
    )]);
    let shrub = content.default_state("test:shrub").unwrap();
    let glass = content.default_item("fixture:glass").unwrap();
    let own = item_for_block(&content, shrub).unwrap();
    let mut app = app_with(content, Duration::from_secs_f32(STEP));
    set(&mut app, STONE, shrub);
    assert_eq!(click(&mut app, 2), [(0, Broken)]);
    assert_eq!(count(&mut app, glass), 2);
    assert_eq!(count(&mut app, own), 0);
}

/// Breaks the ground at [`SOIL`], from above its edge.
fn dig_the_ground(app: &mut App) {
    set(app, SOIL, grass());
    hold(app, tool("shovel", "iron"));
    look_at(app, SOIL.as_vec3() + Vec3::new(0.5, 0.9, 0.5));
    assert_eq!(click(app, 2), [(0, Broken)]);
    assert_eq!(at(app, SOIL), BlockState::AIR);
}

/// Mining the grass under a flower in survival gives the flower too; in
/// creative it breaks with the grass, giving nothing.
#[test]
fn mining_the_ground_under_a_plant_harvests_it_too() {
    for (mode, gives) in [(GameMode::Survival, 1), (GameMode::Creative, 0)] {
        let mut app = app();
        let player = local(&mut app);
        app.world_mut().entity_mut(player).insert(mode);
        set(&mut app, SOIL + IVec3::Y, block("daisy"));
        dig_the_ground(&mut app);
        assert_eq!(at(&mut app, SOIL + IVec3::Y), BlockState::AIR, "{mode:?}");
        let daisy = item_for_block(fixture(), block("daisy")).unwrap();
        assert_eq!(count(&mut app, daisy), gives, "{mode:?}");
    }
}

/// In survival, a plant whose item doesn't fit breaks anyway, giving
/// nothing, as long as the ground under it fits.
#[test]
fn a_plant_that_doesnt_fit_breaks_without_its_item() {
    let mut app = app();
    set(&mut app, SOIL + IVec3::Y, block("daisy"));
    let ground = item_for_block(fixture(), grass()).unwrap();
    let daisy = item_for_block(fixture(), block("daisy")).unwrap();
    // Room for the shovel and the grass, and not a gram more.
    let room = item_weight(fixture(), ground) + item_weight(fixture(), tool("shovel", "iron"));
    let player = local(&mut app);
    app.world_mut()
        .entity_mut(player)
        .insert(Inventory::new().with_max_weight(room));
    dig_the_ground(&mut app);
    assert_eq!(at(&mut app, SOIL + IVec3::Y), BlockState::AIR);
    assert_eq!(count(&mut app, ground), 1);
    assert_eq!(count(&mut app, daisy), 0);
}

/// What rests on a block mined goes in the inventory if it fits; one that
/// `drops_unsupported` and doesn't is left lying where it was, what the
/// tool that mined it gives.
#[test]
fn what_drops_unsupported_is_left_lying_if_it_doesnt_fit() {
    let content = test_content(&[(
        "patches/fixture/blocks/tuft.json5",
        r#"{ drops_unsupported: true, weight: 1000,
             drops: [{ item: "fixture:tuft", tool: { kind: "shovel" } }] }"#,
    )]);
    let tuft = item_for_block(&content, block("tuft")).unwrap();
    let mut app = app_with(content, Duration::from_secs_f32(STEP));
    let player = local(&mut app);
    app.world_mut()
        .entity_mut(player)
        .insert(Inventory::new().with_max_weight(500.0));
    set(&mut app, SOIL + IVec3::Y, block("tuft"));
    dig_the_ground(&mut app);
    assert_eq!(at(&mut app, SOIL), BlockState::AIR);
    assert_eq!(count(&mut app, tuft), 0);
    assert_eq!(at(&mut app, SOIL + IVec3::Y), BlockState::AIR);
    let mut dropped = app.world_mut().query::<&DroppedItem>();
    let [dropped] = dropped.iter(app.world()).collect::<Vec<_>>()[..] else {
        panic!("one dropped item")
    };
    assert_eq!(dropped.stack, ItemStack::one(tuft));
}

/// One that fits is only in the inventory, and one a creative player breaks
/// is nowhere: neither is left lying as well.
#[test]
fn what_drops_unsupported_isnt_left_lying_if_it_fits_or_in_creative() {
    let content = test_content(&[(
        "patches/fixture/blocks/tuft.json5",
        r#"{ drops_unsupported: true, drops: [{ item: "fixture:tuft" }] }"#,
    )]);
    let tuft = item_for_block(&content, block("tuft")).unwrap();
    for (mode, gives) in [(GameMode::Survival, 1), (GameMode::Creative, 0)] {
        let mut app = app_with(content.clone(), Duration::from_secs_f32(STEP));
        let player = local(&mut app);
        app.world_mut().entity_mut(player).insert(mode);
        set(&mut app, SOIL + IVec3::Y, block("tuft"));
        dig_the_ground(&mut app);
        assert_eq!(at(&mut app, SOIL + IVec3::Y), BlockState::AIR, "{mode:?}");
        assert_eq!(count(&mut app, tuft), gives, "{mode:?}");
        let mut dropped = app.world_mut().query::<&DroppedItem>();
        assert_eq!(dropped.iter(app.world()).count(), 0, "{mode:?}");
    }
}

/// Those drops are rolled once: a chance of one is no smaller for it not
/// fitting.
#[test]
fn what_is_left_lying_is_what_was_rolled() {
    let content = test_content(&[(
        "patches/fixture/blocks/tuft.json5",
        r#"{ drops_unsupported: true, weight: 1000,
             drops: [{ item: "fixture:tuft", chance: 0.5 }] }"#,
    )]);
    let shovel = tool("shovel", "iron");
    let mut outcomes = [0, 0];
    for seed in 0..12 {
        // What the ground gives is rolled first, then the tuft.
        let mut rng = seed;
        content.roll_drops_with(grass(), Some(shovel), &mut rng);
        let gives = content.roll_drops_with(block("tuft"), Some(shovel), &mut rng);
        let mut app = app_with(content.clone(), Duration::from_secs_f32(STEP));
        app.insert_resource(DropRng(seed));
        let player = local(&mut app);
        app.world_mut()
            .entity_mut(player)
            .insert(Inventory::new().with_max_weight(500.0));
        set(&mut app, SOIL + IVec3::Y, block("tuft"));
        dig_the_ground(&mut app);
        let mut dropped = app.world_mut().query::<&DroppedItem>();
        let dropped = dropped.iter(app.world()).count();
        assert_eq!(dropped, gives.len(), "seed {seed}");
        outcomes[dropped] += 1;
    }
    assert!(outcomes[0] > 0 && outcomes[1] > 0, "{outcomes:?}");
}

/// A block on the one mined that doesn't need support (a log on the
/// grass) stays, and isn't harvested.
#[test]
fn mining_leaves_blocks_that_need_no_support() {
    let mut app = app();
    set(&mut app, SOIL + IVec3::Y, block("log"));
    dig_the_ground(&mut app);
    assert_eq!(at(&mut app, SOIL + IVec3::Y), block("log"));
    let log = item_for_block(fixture(), block("log")).unwrap();
    assert_eq!(count(&mut app, log), 0);
}

/// Mining the stone a wire lies on, on its side, in survival gives the
/// wire too.
#[test]
fn mining_the_wall_under_a_wire_harvests_it_too() {
    let mut app = app();
    let wire = fixture()
        .block_state("fixture:wire", &[("on", "north")])
        .unwrap();
    set(&mut app, STONE + IVec3::Z, wire);
    hold(&mut app, tool("pickaxe", "iron"));
    look_at(&mut app, STONE.as_vec3() + Vec3::new(0.5, 0.9, 0.5));
    run(&mut app, EVERY + 1, true);
    assert_eq!(at(&mut app, STONE), BlockState::AIR);
    assert_eq!(at(&mut app, STONE + IVec3::Z), BlockState::AIR);
    assert_eq!(count(&mut app, item_for_block(fixture(), wire).unwrap()), 1);
}

/// A creative player breaks what it targets at once, even what needs a
/// tool it doesn't have, on the frame the button goes down; holding on
/// breaks the next block every [`CREATIVE_REPEAT`], and each click
/// another at once.
#[test]
fn creative_players_break_at_once() {
    let cobble = block("cobblestone");
    let mut app = app();
    for i in 0..3 {
        set(&mut app, STONE + IVec3::X * i, cobble);
    }
    let player = local(&mut app);
    app.world_mut()
        .entity_mut(player)
        .insert(GameMode::Creative);
    let every = (CREATIVE_REPEAT / STEP).round() as usize;
    let hits = run(&mut app, 2 * every + 1, true);
    assert_eq!(hits, [(0, Broken), (every, Broken), (2 * every, Broken)]);
    // Nothing given, and nothing worn.
    assert_eq!(
        app.world().get::<Inventory>(player).unwrap(),
        &Inventory::new()
    );
    assert!(wear(&mut app).is_empty());
    // Let go and clicked again: at once, without waiting.
    set(&mut app, STONE, cobble);
    run(&mut app, 1, false);
    assert_eq!(click(&mut app, 1), [(0, Broken)]);
    assert!(whys(&mut app).is_empty());
    // A gravestone doesn't.
    set(&mut app, STONE, fixture().grave().unwrap());
    run(&mut app, 1, false);
    assert_eq!(click(&mut app, 1), [(0, Blocked)]);
    assert_eq!(whys(&mut app), [Why::Never]);
}

/// A block that says it can't be mined isn't, by any tool nor in creative,
/// though its material needs only a pickaxe.
#[test]
fn what_cant_be_mined_isnt() {
    let content = test_content(&[(
        "blocks/bedrock.json5",
        r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
             hardness: 0.1, made_of: "fixture:stone", mineable: false }"#,
    )]);
    let bedrock = content.default_state("test:bedrock").unwrap();
    let pickaxe = tool_in(&content, "pickaxe", "iron");
    let mut app = app_with(content, Duration::from_secs_f32(STEP));
    set(&mut app, STONE, bedrock);
    hold(&mut app, pickaxe);
    assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
    let player = local(&mut app);
    app.world_mut()
        .entity_mut(player)
        .insert(GameMode::Creative);
    assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
    assert_eq!(whys(&mut app), [Why::Never, Why::Never]);
    assert_eq!(at(&mut app, STONE), bedrock);
}

/// Mining gives the drops that take a tool only with it in hand.
#[test]
fn the_tool_in_hand_decides_some_drops() {
    let content = test_content(&[
        (
            "blocks/hive.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 drops: [{ item: "honey", tool: { kind: "axe" } }] }"#,
        ),
        ("items/honey.json5", "{}"),
    ]);
    let hive = content.default_state("test:hive").unwrap();
    let honey = content.default_item("test:honey").unwrap();
    let axe = tool_in(&content, "axe", "iron");
    let mut app = app_with(content, Duration::from_secs_f32(STEP));
    set(&mut app, STONE, hive);
    assert_eq!(click(&mut app, EVERY), [(0, Broken)]);
    assert_eq!(count(&mut app, honey), 0, "by hand");
    set(&mut app, STONE, hive);
    hold(&mut app, axe);
    assert_eq!(click(&mut app, EVERY), [(0, Broken)]);
    assert_eq!(count(&mut app, honey), 1, "with an axe");
}

/// What rests on a block mined goes by the tool that mined it too.
#[test]
fn the_tool_in_hand_decides_what_a_resting_block_drops() {
    for (kind, gives) in [("shovel", 1), ("axe", 0)] {
        let content = test_content(&[(
            "patches/fixture/blocks/daisy.json5",
            &format!(r#"{{ drops: [{{ item: "fixture:glass", tool: {{ kind: "{kind}" }} }}] }}"#),
        )]);
        let mut app = app_with(content, Duration::from_secs_f32(STEP));
        set(&mut app, SOIL + IVec3::Y, block("daisy"));
        dig_the_ground(&mut app);
        assert_eq!(at(&mut app, SOIL + IVec3::Y), BlockState::AIR);
        let glass = item_for_block(fixture(), block("glass")).unwrap();
        assert_eq!(count(&mut app, glass), gives, "{kind}");
    }
}

/// Puts these in the player's hotbar, from the first slot, one of each
/// carried, with the first in hand.
fn carry(app: &mut App, items: &[ItemState]) {
    let content = app.world().resource::<Content>().clone();
    let player = local(app);
    let mut player = app.world_mut().entity_mut(player);
    let mut hotbar = Hotbar::default();
    for (slot, &item) in items.iter().enumerate() {
        hotbar.assign(slot, Some(item));
        let mut inventory = player.get_mut::<Inventory>().unwrap();
        inventory.add(&content, ItemStack::one(item));
    }
    player.insert((hotbar, ActiveSlot(0)));
}

fn in_hand(app: &mut App) -> usize {
    let player = local(app);
    app.world().get::<ActiveSlot>(player).unwrap().0
}

/// A hit on what the item in hand can't damage is made with the first in
/// the hotbar that can, by kind and level, which stays in hand after. One
/// that can is never switched from, nor on a block that breaks by hand.
#[test]
fn a_hit_switches_to_the_first_tool_that_works() {
    let mut app = app();
    let (axe, copper) = (tool("axe", "iron"), tool("pickaxe", "copper"));
    let (stone, iron) = (tool("pickaxe", "stone"), tool("pickaxe", "iron"));
    // Named in the hotbar, but none carried.
    carry(&mut app, &[axe, stone, copper, iron]);
    let player = local(&mut app);
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    assert!(inventory.remove(stone, 1));
    // Copper's level 0 does for stone, and it's that hit's damage and wear.
    assert_eq!(click(&mut app, EVERY), [(0, Hit)]);
    assert_eq!(in_hand(&mut app), 2);
    assert_eq!(damage(&mut app, STONE), hits_of(1, 0.35, block("stone")));
    assert_eq!(wear(&mut app), [WEAR_PER_USE]);
    // It works, so it stays, though iron's better.
    click(&mut app, EVERY);
    assert_eq!(in_hand(&mut app), 2);
    // Not for cobblestone (level 1).
    set(&mut app, STONE, block("cobblestone"));
    click(&mut app, EVERY);
    assert_eq!(in_hand(&mut app), 3);
    // Glass breaks with anything.
    set(&mut app, STONE, block("glass"));
    click(&mut app, EVERY);
    assert_eq!(in_hand(&mut app), 3);
    // Nothing for dirt: what's in hand stays, and the hit does nothing.
    look_at(&mut app, SOIL.as_vec3() + Vec3::splat(0.5));
    wear(&mut app);
    assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
    assert_eq!(in_hand(&mut app), 3);
    assert!(wear(&mut app).is_empty());
}

/// Of two pickaxes alike, the one the slot in hand names is the one that
/// wears, though the other came later; and once it's gone, the slot is of
/// the other.
#[test]
fn the_copy_in_hand_is_the_one_that_wears() {
    let mut app = app();
    app.add_plugins(crate::durability::DurabilityPlugin);
    let pickaxe = tool("pickaxe", "iron");
    carry(&mut app, &[pickaxe, pickaxe]);
    let player = local(&mut app);
    let first = {
        let inventory = app.world().get::<Inventory>(player).unwrap();
        inventory.entries()[0].clone()
    };
    (app.world_mut().get_mut::<Hotbar>(player).unwrap()).bind(0, &first);
    click(&mut app, EVERY);
    let wears = |app: &App| -> Vec<u32> {
        let inventory = app.world().get::<Inventory>(player).unwrap();
        let picks = (inventory.entries().iter()).filter(|stack| stack.item == pickaxe);
        picks.map(|stack| stack.data.wear).collect()
    };
    assert_eq!(wears(&app), [WEAR_PER_USE, 0]);
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    assert!(inventory.remove_copy(first.data.copy.unwrap()));
    set(&mut app, STONE, block("stone"));
    click(&mut app, EVERY);
    assert_eq!(wears(&app), [WEAR_PER_USE]);
}

/// A broken pickaxe does nothing to stone, says it's broken and wears no
/// more; it isn't switched to while another works, and is switched from. On
/// what needs no tool it's as good as a hand.
#[test]
fn a_broken_tool_is_a_bare_hand() {
    let mut app = app();
    app.add_plugins(crate::durability::DurabilityPlugin);
    let pickaxe = tool("pickaxe", "iron");
    let most = defaria_core::durability::most(fixture(), pickaxe).unwrap();
    carry(&mut app, &[pickaxe]);
    let player = local(&mut app);
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    let copy = inventory.entries()[0].data.copy.unwrap();
    inventory.copy_mut(copy).unwrap().data.wear = most;
    let broken = inventory.entries()[0].clone();
    (app.world_mut().get_mut::<Hotbar>(player).unwrap()).bind(0, &broken);
    whys(&mut app);
    set(&mut app, STONE, block("stone"));
    click(&mut app, EVERY);
    assert_eq!(whys(&mut app), [Why::Broken]);
    // What needs no tool it breaks just as fast as a hand does.
    let dig = |app: &mut App| {
        set(app, STONE, block("beacon"));
        chunk(app).set_damage_at(STONE, default());
        click(app, EVERY);
        damage(app, STONE)
    };
    let with_it = dig(&mut app);
    assert_ne!(with_it, [0; 2]);
    let slot = in_hand(&mut app);
    app.world_mut().entity_mut(player).insert(ActiveSlot(8));
    assert_eq!(with_it, dig(&mut app));
    app.world_mut().entity_mut(player).insert(ActiveSlot(slot));
    set(&mut app, STONE, block("stone"));
    let worn = |app: &App| {
        let inventory = app.world().get::<Inventory>(player).unwrap();
        inventory.copy(copy).unwrap().data.wear
    };
    assert_eq!(worn(&app), most);

    // Another that works is switched to, whichever comes first.
    let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
    assert!(inventory.add(fixture(), ItemStack::one(pickaxe)).is_none());
    let whole = inventory.latest(pickaxe).unwrap().clone();
    (app.world_mut().get_mut::<Hotbar>(player).unwrap()).bind(3, &whole);
    click(&mut app, EVERY);
    assert_eq!(in_hand(&mut app), 3);
    assert!(whys(&mut app).is_empty());
    assert_eq!(worn(&app), most);
}

/// Holding on from dirt into stone switches without another click, in the
/// same number of hits as clicking.
#[test]
fn holding_switches_as_clicking_does() {
    let tools = [tool("shovel", "iron"), tool("pickaxe", "iron")];
    let hits = |held: bool| {
        let mut app = app();
        carry(&mut app, &tools);
        set(&mut app, STONE, block("soil"));
        set(&mut app, STONE + IVec3::X, block("stone"));
        let mut hits = Vec::new();
        for _ in 0..8 {
            hits.extend(match held {
                true => run(&mut app, EVERY, true),
                false => click(&mut app, EVERY),
            });
        }
        assert!(at(&mut app, STONE + IVec3::X).is_air());
        assert_eq!(in_hand(&mut app), 1);
        hits.into_iter().map(|(_, kind)| kind).collect::<Vec<_>>()
    };
    let held = hits(true);
    assert_eq!(held, hits(false));
    assert!(!held.contains(&Blocked), "{held:?}");
}

#[test]
fn tool_switching_uses_whats_actually_in_hand() {
    use ToolSwitch::{Always, Never, ToolsOnly};
    let axe = tool("axe", "iron");
    let pick = tool("pickaxe", "iron");
    let plain = fixture().default_item("fixture:stone").unwrap();
    let slot_after = |first: ItemState,
                      carried: bool,
                      mode: GameMode,
                      target: BlockState,
                      setting: ToolSwitch| {
        let mut app = app();
        carry(&mut app, &[first, pick]);
        set(&mut app, STONE, target);
        let player = local(&mut app);
        let mut entity = app.world_mut().entity_mut(player);
        assert_eq!(entity.get::<SwitchTools>().unwrap().0, ToolsOnly);
        if !carried {
            assert!(entity.get_mut::<Inventory>().unwrap().remove(first, 1));
        }
        entity.insert((mode, SwitchTools(setting)));
        click(&mut app, EVERY);
        in_hand(&mut app)
    };
    let stone = block("stone");
    for setting in [ToolsOnly, Always, Never] {
        let after = |first, carried| slot_after(first, carried, GameMode::Survival, stone, setting);
        assert_eq!(after(axe, true), usize::from(setting != Never));
        assert_eq!(after(axe, false), usize::from(setting == Always));
        assert_eq!(after(plain, true), usize::from(setting == Always));
        assert_eq!(slot_after(axe, true, GameMode::Creative, stone, setting), 0);
        assert_eq!(
            slot_after(
                axe,
                true,
                GameMode::Survival,
                fixture().grave().unwrap(),
                setting
            ),
            0
        );
    }
}

#[test]
fn a_chainsaw_cannot_cut_rock_dirt_or_metal() {
    let saw = fixture().default_item("fixture:chainsaw").unwrap();
    for target in ["stone", "soil", "machine_casing"] {
        let mut app = app();
        hold(&mut app, saw);
        set(&mut app, STONE, block(target));
        assert_eq!(run(&mut app, 1, true), [(0, Blocked)]);
        assert_eq!(whys(&mut app), [Why::Kind]);
        assert_eq!(damage(&mut app, STONE), [0; 2]);
        assert!(wear(&mut app).is_empty());
        assert_eq!(heat_of(&mut app, saw), (0.0, 0.0));
    }
}

#[test]
fn a_chainsaw_cuts_until_it_vents() {
    let saw = fixture().default_item("fixture:chainsaw").unwrap();
    let mut app = app_with(fixture().clone(), Duration::from_secs_f64(1.0 / FPS as f64));
    hold(&mut app, saw);
    let cuts = drill_for(&mut app, saw, block("log"), 5.0, |_| true);
    assert!(!cuts.is_empty());
    // Two full hits and half of another per oak log, cold or hot.
    assert!(cuts.iter().all(|&(_, cost)| cost == 1125), "{cuts:?}");
    assert!(heat_of(&mut app, saw).1 > 0.0);
    assert!(run(&mut app, FPS, true).is_empty());
    run(&mut app, FPS, false);
    assert_eq!(heat_of(&mut app, saw), (0.0, 0.0));
    assert!(!run(&mut app, 1, true).is_empty());
}

/// Frames a second in the drill's tests.
const FPS: usize = 60;

/// A drill as the base game's iron one, in a world of its own.
fn drill_app(items: &[ItemState]) -> (App, ItemState) {
    drill_app_at(FPS, items)
}

/// [`drill_app`], at `fps` frames a second.
fn drill_app_at(fps: usize, items: &[ItemState]) -> (App, ItemState) {
    let content = test_content(&[(
        "items/drill.json5",
        r#"{ texture: "fixture:moss", unique: true, tool: {
             kind: ["pickaxe", "shovel"], damage: 0.3, interval: 0.1, level: 2,
             durability: 540, wear: 0.3, steady: true,
             heat: { heating: 0.22, cooling: 0.8, hot: 0.5, speed: 1.9, vent: 2 } },
             sounds: { overheat: "fixture:stone" } }"#,
    )]);
    let drill = content.default_item("test:drill").unwrap();
    let mut app = app_with(content, Duration::from_secs_f64(1.0 / fps as f64));
    let hotbar: Vec<ItemState> = [drill].into_iter().chain(items.iter().copied()).collect();
    carry(&mut app, &hotbar);
    (app, drill)
}

fn heat_of(app: &mut App, item: ItemState) -> (f32, f32) {
    let player = local(app);
    let heat = app.world().get::<ToolHeats>(player).unwrap().of(item);
    (heat.heat, heat.venting)
}

/// Runs a frame at a time for `seconds`, the button held as `hold` says
/// of how hot the drill is, putting `state` back each time it's broken.
/// Returns the frame each broke on and the wear each took.
fn drill_for(
    app: &mut App,
    drill: ItemState,
    state: BlockState,
    seconds: f32,
    mut hold: impl FnMut(f32) -> bool,
) -> Vec<(usize, u32)> {
    let mut blocks = Vec::new();
    let mut cost = 0;
    set(app, STONE, state);
    wear(app);
    for frame in 0..(seconds * FPS as f32) as usize {
        let held = hold(heat_of(app, drill).0);
        run(app, 1, held);
        cost += wear(app).iter().sum::<u32>();
        if at(app, STONE).is_air() {
            blocks.push((frame, std::mem::take(&mut cost)));
            set(app, STONE, state);
        }
    }
    blocks
}

/// Held on, a drill gets faster once it's hot, then overheats, with a
/// clank, and does nothing until it's vented. However hot it was, each
/// block wore it the same: its hardness's worth.
#[test]
fn a_drill_is_faster_hot_and_wears_the_same() {
    let (mut app, drill) = drill_app(&[]);
    let stone = block("stone");
    let blocks = drill_for(&mut app, drill, stone, 4.3, |_| true);
    let took: Vec<usize> = blocks.windows(2).map(|two| two[1].0 - two[0].0).collect();
    let (cold, hot) = (took[0] as f32, *took.last().unwrap() as f32);
    assert!((1.7..2.1).contains(&(cold / hot)), "{took:?}");
    let hardness = fixture().state(stone).hardness;
    let each = hardness * WEAR_PER_USE as f32;
    for (_, wear) in &blocks {
        assert!((*wear as f32 - each).abs() < 0.01 * each, "{blocks:?}");
    }
    // Over the top.
    let mut clanks = 0;
    // (This drill has a sound of its own for it.)
    let overheat = fixture().sound("fixture:stone").unwrap();
    assert_ne!(fixture().game_sound(GameSound::Overheat), Some(overheat));
    for _ in 0..FPS {
        set(&mut app, STONE, stone);
        run(&mut app, 1, true);
        clanks += (app.world().resource::<Messages<SoundAt>>())
            .iter_current_update_messages()
            .filter(|sound| sound.sound == overheat)
            .count();
    }
    // (Heard as the frame's sent, with the server's own systems: see
    // `tool_heat`.)
    assert_eq!(clanks, 1);
    let (_, venting) = heat_of(&mut app, drill);
    assert!(venting > 0.5, "{venting}");
    assert_eq!(run(&mut app, FPS / 2, true), [], "nothing while it vents");
    // Cold again, and on it goes with the button still held.
    assert!(!run(&mut app, 2 * FPS, true).is_empty());
    assert!(heat_of(&mut app, drill).0 < 0.5);
}

/// Easing off before it overheats, and on again while it's still hot,
/// drills more than holding on and waiting out each vent.
#[test]
fn minding_the_heat_beats_holding_on() {
    let blocks = |mind: bool| {
        let (mut app, drill) = drill_app(&[]);
        let mut on = true;
        drill_for(&mut app, drill, block("stone"), 20.0, |heat| {
            on = match heat {
                heat if heat > 0.9 => false,
                heat if heat < 0.65 => true,
                _ => on,
            };
            on || !mind
        })
        .len()
    };
    let (minding, holding) = (blocks(true), blocks(false));
    assert!(minding * 10 > holding * 12, "{minding} against {holding}");
}

/// Clicking as fast as hits land does what holding does, heat, wear and
/// all.
#[test]
fn clicking_a_drill_does_what_holding_it_does() {
    let blocks = |hold: bool| {
        let (mut app, drill) = drill_app(&[]);
        let mut frame = 0;
        drill_for(&mut app, drill, block("stone"), 10.0, |_| {
            frame += 1;
            hold || frame % 2 == 1
        })
    };
    let (held, clicked) = (blocks(true), blocks(false));
    let wear = |blocks: &[(usize, u32)]| blocks.iter().map(|(_, wear)| wear).sum::<u32>();
    // A click may come a frame after the hit it lands could have.
    assert!(held.len().abs_diff(clicked.len()) <= held.len() / 8 + 1);
    assert!(clicked.len() <= held.len(), "{held:?} {clicked:?}");
    let per_block = |blocks: &[(usize, u32)]| wear(blocks) / blocks.len() as u32;
    assert!(per_block(&held).abs_diff(per_block(&clicked)) < 20);
}

/// It's the player who keeps the heat: a drill switched away from cools,
/// or goes on venting, while the next tool works at once.
#[test]
fn a_drill_put_away_cools() {
    let pickaxe = tool("pickaxe", "iron");
    let (mut app, drill) = drill_app(&[pickaxe]);
    let slot = |app: &mut App, slot| {
        let player = local(app);
        app.world_mut().entity_mut(player).insert(ActiveSlot(slot));
    };
    let drill_until = |app: &mut App, done: fn((f32, f32)) -> bool| {
        for _ in 0..10 * FPS {
            if done(heat_of(app, drill)) {
                return;
            }
            set(app, STONE, block("stone"));
            run(app, 1, true);
        }
        panic!("it never got there");
    };
    drill_until(&mut app, |(heat, _)| heat >= 0.6);
    slot(&mut app, 1);
    set(&mut app, STONE, block("stone"));
    run(&mut app, FPS / 2, true);
    let (heat, _) = heat_of(&mut app, drill);
    assert!((0.1..0.35).contains(&heat), "{heat}");
    // Overheated, then put away: the pickaxe hits meanwhile.
    slot(&mut app, 0);
    drill_until(&mut app, |(_, venting)| venting > 0.0);
    slot(&mut app, 1);
    set(&mut app, STONE, block("stone"));
    assert!(!run(&mut app, FPS / 2, true).is_empty());
    assert!((1.0..1.7).contains(&heat_of(&mut app, drill).1));
    run(&mut app, 2 * FPS, false);
    let player = local(&mut app);
    assert_eq!(
        app.world().get::<ToolHeats>(player),
        Some(&ToolHeats::default())
    );
}

/// It does a pickaxe's and a shovel's work, so it's never switched from
/// for either, even venting; wood still wants the axe.
#[test]
fn a_drill_is_kept_for_dirt_and_rock() {
    let others = [
        tool("pickaxe", "iron"),
        tool("shovel", "iron"),
        tool("axe", "iron"),
    ];
    let (mut app, drill) = drill_app(&others);
    for state in ["stone", "soil", "cobblestone"] {
        set(&mut app, STONE, block(state));
        assert!(!run(&mut app, 5, true).is_empty(), "{state}");
        assert_eq!(in_hand(&mut app), 0, "{state}");
    }
    let player = local(&mut app);
    let overheat = |app: &mut App| {
        let content = app.world().resource::<Content>().clone();
        let mut heats = app.world_mut().get_mut::<ToolHeats>(player).unwrap();
        heats.add(&content, drill, 1.0);
    };
    overheat(&mut app);
    set(&mut app, STONE, block("stone"));
    assert_eq!(run(&mut app, 10, true), []);
    assert_eq!(in_hand(&mut app), 0);
    set(&mut app, STONE, block("log"));
    assert!(!run(&mut app, 2, true).is_empty());
    assert_eq!(in_hand(&mut app), 3);
    // Venting it mines nothing, so the pickaxe is picked before it; cold
    // again, it's the first that works.
    set(&mut app, STONE, block("stone"));
    run(&mut app, FPS / 2, true);
    assert_eq!(in_hand(&mut app), 1);
    app.world_mut().entity_mut(player).insert(ActiveSlot(3));
    run(&mut app, 3 * FPS, false);
    set(&mut app, STONE, block("stone"));
    run(&mut app, FPS / 2, true);
    assert_eq!(in_hand(&mut app), 0);
}

/// With nothing else that works, a venting drill is still switched to.
#[test]
fn a_venting_drill_is_better_than_nothing() {
    let (mut app, drill) = drill_app(&[tool("axe", "iron")]);
    let player = local(&mut app);
    let content = app.world().resource::<Content>().clone();
    let mut heats = app.world_mut().get_mut::<ToolHeats>(player).unwrap();
    heats.add(&content, drill, 1.0);
    app.world_mut().entity_mut(player).insert(ActiveSlot(1));
    run(&mut app, 5, true);
    assert_eq!(in_hand(&mut app), 0);
}

/// In creative it's as any other item: nothing heats, and it breaks
/// blocks however hot it was.
#[test]
fn a_drill_in_creative_never_heats() {
    let (mut app, drill) = drill_app(&[]);
    let player = local(&mut app);
    app.world_mut()
        .entity_mut(player)
        .insert(GameMode::Creative);
    let content = app.world().resource::<Content>().clone();
    let mut heats = app.world_mut().get_mut::<ToolHeats>(player).unwrap();
    heats.add(&content, drill, 1.0);
    assert_eq!(run(&mut app, 1, true), [(0, Broken)]);
    run(&mut app, 3 * FPS, true);
    assert_eq!(heat_of(&mut app, drill), (0.0, 0.0));
}

/// Its heating goes by the work it does, whatever the frame rate: it
/// overheats in the 4.5 seconds its numbers say, or later only where frames
/// are too long to land every hit.
#[test]
fn a_drill_overheats_at_any_frame_rate() {
    for fps in [15, 20, 30, 50, 60, 144] {
        let (mut app, drill) = drill_app_at(fps, &[]);
        let overheats = (0..10 * fps).find(|_| {
            set(&mut app, STONE, block("stone"));
            run(&mut app, 1, true);
            heat_of(&mut app, drill).1 > 0.0
        });
        let took = overheats.expect("it never overheated") as f32 / fps as f32;
        let most = if fps < 20 { 5.5 } else { 4.8 };
        assert!((4.3..most).contains(&took), "{took} s at {fps} fps");
    }
}

/// What breaks by hand breaks no faster with it, hot or cold.
#[test]
fn a_hot_drill_breaks_weak_things_no_faster() {
    let took = |hot: bool| {
        let (mut app, drill) = drill_app(&[]);
        let content = app.world().resource::<Content>().clone();
        let player = local(&mut app);
        set(&mut app, STONE, block("glass"));
        (0..FPS).find(|_| {
            if hot {
                let mut heats = app.world_mut().get_mut::<ToolHeats>(player).unwrap();
                let heat = heats.of(drill).heat;
                heats.add(&content, drill, 0.7 - heat);
            }
            run(&mut app, 1, true);
            at(&mut app, STONE).is_air()
        })
    };
    let (cold, hot) = (took(false).unwrap(), took(true).unwrap());
    assert!(hot + 6 >= cold, "{hot} frames hot, {cold} cold");
}

mod trees {
    use super::*;
    use crate::durability::DurabilityPlugin;
    use defaria_core::{durability, world::Stem};

    fn tree(height: i32, head: &str) -> App {
        let mut app = app();
        app.add_plugins(DurabilityPlugin);
        plant(&mut app, STONE - IVec3::Y, height, "fixture:oak");
        hold(&mut app, tool("axe", head));
        app
    }

    fn plant(app: &mut App, root: IVec3, height: i32, id: &str) {
        let stem = Stem {
            hold: 0,
            reach: 0,
            grown_at: None,
            root,
            height,
            feature: id.into(),
        };
        let log = app
            .world()
            .resource::<Content>()
            .default_state("fixture:log")
            .unwrap();
        let mut chunk = chunk(app);
        for y in 0..height {
            let pos = root + IVec3::Y * y;
            chunk.set_at(pos, log);
            chunk.mark_tree(pos, &stem);
        }
    }

    #[test]
    fn the_first_chainsaw_fells_a_tree_or_cuts_one_log_sneaking() {
        let saw = fixture().default_item("fixture:chainsaw").unwrap();
        let axe = tool("axe", "iron");
        let drill = fixture().default_item("fixture:drill").unwrap();
        let cut = |height, tool, hot, sneaking| {
            let mut app = app_with(fixture().clone(), Duration::from_secs_f64(1.0 / FPS as f64));
            plant(&mut app, STONE - IVec3::Y, height, "fixture:oak");
            carry(
                &mut app,
                &[drill, tool, if tool == saw { axe } else { saw }],
            );
            sneak(&mut app, sneaking);
            if hot {
                let player = local(&mut app);
                app.world_mut()
                    .get_mut::<ToolHeats>(player)
                    .unwrap()
                    .add(fixture(), saw, 0.6);
            }
            let frame = (0..FPS)
                .find(|_| {
                    run(&mut app, 1, true);
                    at(&mut app, STONE).is_air()
                })
                .unwrap();
            assert_eq!(in_hand(&mut app), 1);
            for y in 0..height {
                assert_eq!(at(&mut app, STONE.with_y(y)).is_air(), !sneaking || y == 1);
            }
            frame
        };
        for (height, cold, hot, swung) in [(4, 24, 13, 15), (7, 36, 19, 30)] {
            assert_eq!(cut(height, saw, false, false), cold);
            assert_eq!(cut(height, saw, true, false), hot);
            assert_eq!(cut(height, axe, false, false), swung);
        }
        assert_eq!(cut(7, saw, false, true), 12);
    }

    #[test]
    fn whole_stems_take_more_hits_but_cost_exactly_the_logs() {
        for (size, head, hits, cost) in [
            (4, "iron", 2, 4),
            (4, "stone", 3, 8),
            (7, "iron", 3, 7),
            (7, "stone", 4, 14),
            (10, "stone", 6, 20),
        ] {
            let mut app = tree(size, head);
            let adjacent = STONE + IVec3::Z - IVec3::Y;
            plant(&mut app, adjacent, size, "fixture:oak");
            let placed = STONE.with_y(size);
            set(&mut app, placed, block("log"));
            for _ in 1..hits {
                assert_eq!(click(&mut app, EVERY), [(0, Hit)]);
            }
            click(&mut app, EVERY);
            for y in 0..size {
                assert!(at(&mut app, STONE.with_y(y)).is_air(), "{size} {head}");
                assert_eq!(at(&mut app, adjacent.with_y(y)), block("log"));
            }
            assert_eq!(at(&mut app, placed), block("log"));
            let log = item_for_block(fixture(), block("log")).unwrap();
            assert_eq!(count(&mut app, log), size as u32);
            assert_eq!(wear(&mut app).iter().sum::<u32>(), cost * WEAR_PER_USE);
        }
    }

    /// An axe that never wears has no copies to tell apart, and fells a
    /// whole tree all the same.
    #[test]
    fn an_axe_that_isnt_unique_fells_the_whole_tree() {
        let content = test_content(&[(
            "items/axe.json5",
            r#"{ texture: "fixture:moss", tool: { kind: "axe", damage: 1 } }"#,
        )]);
        let axe = content.default_item("test:axe").unwrap();
        let mut app = app_with(content, Duration::from_secs_f32(STEP));
        app.add_plugins(DurabilityPlugin);
        plant(&mut app, STONE - IVec3::Y, 4, "fixture:oak");
        hold(&mut app, axe);
        for _ in 0..10 {
            click(&mut app, EVERY);
        }
        for y in 0..4 {
            assert!(at(&mut app, STONE.with_y(y)).is_air(), "{y}");
        }
    }

    /// A shaped tree comes down with its branches, wherever they are, and
    /// nothing that's not its own.
    #[test]
    fn a_shaped_tree_is_felled_branches_and_all() {
        let mut app = app();
        app.add_plugins(DurabilityPlugin);
        let stem = Stem {
            feature: "fixture:oak".into(),
            root: STONE - IVec3::Y,
            height: 4,
            hold: 2,
            reach: 1,
            grown_at: None,
        };
        // A trunk that steps aside, and a branch.
        let logs = [(0, 0, 0), (0, 1, 0), (0, 2, 1), (0, 3, 1), (1, 2, 1)];
        let logs = logs.map(|(x, y, z)| stem.root + IVec3::new(x, y, z));
        let log = block("log");
        let mut chunk = chunk(&mut app);
        for pos in logs {
            chunk.set_at(pos, log);
            chunk.mark_log(pos, &stem);
        }
        let placed = stem.root + IVec3::Y * 2;
        chunk.set_at(placed, log);
        hold(&mut app, tool("axe", "iron"));
        while !at(&mut app, STONE).is_air() {
            assert!(!at(&mut app, logs[4]).is_air());
            click(&mut app, EVERY);
        }
        for pos in logs {
            assert!(at(&mut app, pos).is_air(), "{pos}");
        }
        assert_eq!(at(&mut app, placed), log);
        assert_eq!(count(&mut app, item_for_block(fixture(), log).unwrap()), 5);
        assert_eq!(wear(&mut app).iter().sum::<u32>(), 5 * WEAR_PER_USE);
    }

    /// One reaching a chunk that isn't loaded can't be priced, so only the
    /// log hit comes down.
    #[test]
    fn a_shaped_tree_reaching_an_unloaded_chunk_is_cut_a_log_at_a_time() {
        let mut app = app();
        app.add_plugins(DurabilityPlugin);
        let stem = Stem {
            feature: "fixture:oak".into(),
            root: STONE - IVec3::Y,
            height: 4,
            hold: 2,
            reach: defaria_core::content::MAX_TREE_REACH as u8,
            grown_at: None,
        };
        let log = block("log");
        let mut chunk = chunk(&mut app);
        for y in 0..4 {
            chunk.set_at(stem.root + IVec3::Y * y, log);
            chunk.mark_log(stem.root + IVec3::Y * y, &stem);
        }
        hold(&mut app, tool("axe", "iron"));
        while !at(&mut app, STONE).is_air() {
            click(&mut app, EVERY);
        }
        for y in [-1, 1, 2] {
            assert_eq!(at(&mut app, STONE + IVec3::Y * y), log);
        }
        assert_eq!(count(&mut app, item_for_block(fixture(), log).unwrap()), 1);
    }

    #[test]
    fn natural_logs_spill_once_even_when_felled_together() {
        for (single, grown_at) in [(false, None), (true, None), (false, Some(100))] {
            let mut app = app();
            app.add_plugins(DurabilityPlugin);
            let stem = Stem {
                feature: "fixture:bent_oak".into(),
                root: STONE - IVec3::Y,
                height: 4,
                hold: 2,
                reach: 0,
                grown_at,
            };
            for y in 0..4 {
                let pos = STONE.with_y(y);
                let state = if y == 3 {
                    fixture()
                        .block_state("fixture:log", &[("axis", "x")])
                        .unwrap()
                } else {
                    block("log")
                };
                set(&mut app, pos, state);
                chunk(&mut app).mark_log(pos, &stem);
            }
            hold(&mut app, tool("axe", "iron"));
            sneak(&mut app, single);
            for _ in 0..2 {
                click(&mut app, EVERY);
                if at(&mut app, STONE).is_air() {
                    break;
                }
            }
            for y in 0..4 {
                let pos = STONE.with_y(y);
                let fluid = chunk(&mut app).fluid_at(pos);
                if single && pos != STONE {
                    assert!(fluid.is_none());
                    assert!(!at(&mut app, pos).is_air());
                } else {
                    assert!(at(&mut app, pos).is_air());
                    if y == 3 || grown_at.is_some() {
                        assert!(fluid.is_none());
                        continue;
                    }
                    let fluid = fluid.unwrap();
                    assert_eq!(fluid.kind, block("water"));
                    assert_eq!(fluid.amount, 125);
                }
            }
            chunk(&mut app).set_fluid_at(STONE, None, 1000);
            set(&mut app, STONE, block("log"));
            click(&mut app, EVERY);
            assert!(at(&mut app, STONE).is_air());
            assert!(chunk(&mut app).fluid_at(STONE).is_none());
        }
    }

    /// Every log of a stem felled drops by the axe in hand, not only the
    /// one hit.
    #[test]
    fn every_log_felled_drops_by_the_tool_in_hand() {
        let mut app = tree(4, "iron");
        let content = test_content(&[(
            "patches/fixture/blocks/log.json5",
            r#"{ drops: [{ item: "fixture:glass", tool: { kind: "axe" } }] }"#,
        )]);
        app.insert_resource(content);
        for _ in 0..2 {
            click(&mut app, EVERY);
        }
        for y in 0..4 {
            assert!(at(&mut app, STONE.with_y(y)).is_air(), "{y}");
        }
        let glass = item_for_block(fixture(), block("glass")).unwrap();
        assert_eq!(count(&mut app, glass), 4);
    }

    #[test]
    fn a_wire_on_another_log_is_harvested_too() {
        let mut app = tree(4, "iron");
        let wire = fixture()
            .block_state("fixture:wire", &[("on", "north")])
            .unwrap();
        let pos = STONE.with_y(3) + IVec3::Z;
        set(&mut app, pos, wire);
        run(&mut app, 2 * EVERY, true);
        assert!(at(&mut app, pos).is_air());
        assert_eq!(count(&mut app, item_for_block(fixture(), wire).unwrap()), 1);
    }

    #[test]
    fn a_turned_natural_log_still_belongs_to_the_stem() {
        for y in [1, 3] {
            let mut app = tree(4, "iron");
            let turned = fixture()
                .block_state("fixture:log", &[("axis", "x")])
                .unwrap();
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    voxels.update(STONE.with_y(y), turned);
                })
                .unwrap();
            run(&mut app, 2 * EVERY, true);
            assert!(at(&mut app, STONE.with_y(3)).is_air());
            assert_eq!(wear(&mut app), [4000]);
        }
    }

    #[test]
    fn a_log_that_takes_no_damage_cannot_be_priced_for_felling() {
        for y in [1, 3] {
            let mut app = tree(4, "iron");
            let turned = fixture()
                .block_state("fixture:log", &[("axis", "x")])
                .unwrap();
            // Even a mix of finite material values can overflow.
            app.world_mut().resource_mut::<Content>().states[turned.0 as usize].hardness =
                f32::INFINITY;
            app.world_mut()
                .run_system_once(move |mut voxels: Voxels| {
                    voxels.update(STONE.with_y(y), turned);
                })
                .unwrap();
            click(&mut app, EVERY);
            assert_eq!(at(&mut app, STONE).is_air(), y != 1);
            assert_eq!(at(&mut app, STONE.with_y(y)), turned);
            assert_eq!(at(&mut app, STONE.with_y(0)), block("log"));
        }
    }

    #[test]
    fn only_extra_logs_overflow_to_the_ground() {
        let mut app = tree(4, "iron");
        let player = local(&mut app);
        let axe = tool("axe", "iron");
        let log = item_for_block(fixture(), block("log")).unwrap();
        let room = item_weight(fixture(), axe) + item_weight(fixture(), log);
        app.world_mut()
            .entity_mut(player)
            .insert(Inventory::new().with_max_weight(room));
        hold(&mut app, axe);
        run(&mut app, 2 * EVERY, true);
        assert_eq!(count(&mut app, log), 1);
        let world = app.world_mut();
        let dropped = world
            .query::<&DroppedItem>()
            .iter(world)
            .filter(|d| d.stack.item == log)
            .map(|d| d.stack.count)
            .sum::<u32>();
        assert_eq!(dropped, 3);
        assert_eq!(wear(&mut app), [4000]);
    }

    #[test]
    fn felling_needs_room_for_the_target_log_from_the_start() {
        let mut app = tree(4, "iron");
        let player = local(&mut app);
        let axe = tool("axe", "iron");
        let room = item_weight(fixture(), axe);
        app.world_mut()
            .entity_mut(player)
            .insert(Inventory::new().with_max_weight(room));
        hold(&mut app, axe);
        assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
        assert_eq!(whys(&mut app), [Why::Full]);
        assert_eq!(damage(&mut app, STONE), [0; 2]);
        assert!(wear(&mut app).is_empty());
    }

    #[test]
    fn a_tree_that_stops_fitting_doesnt_mend_between_hits() {
        let mut app = tree(4, "iron");
        let player = local(&mut app);
        assert_eq!(click(&mut app, EVERY), [(0, Hit)]);
        let once = damage(&mut app, STONE);
        app.world_mut()
            .get_mut::<Inventory>(player)
            .unwrap()
            .max_weight = Some(item_weight(fixture(), tool("axe", "iron")));
        for _ in 0..4 {
            pass(&mut app, 8.0);
            assert_eq!(click(&mut app, EVERY), [(0, Blocked)]);
            assert_eq!(damage(&mut app, STONE), once);
        }
    }

    #[test]
    fn exactly_enough_fells_one_unit_short_chops_normally() {
        let content = test_content(&[(
            "items/axe.json5",
            r#"{texture:"fixture:moss",unique:true,
            tool:{kind:"axe",damage:0.7,durability:20,wear:1.5}}"#,
        )]);
        let axe = content.default_item("test:axe").unwrap();
        for left in [11999, 12000] {
            let mut app = app_with(content.clone(), Duration::from_secs_f32(STEP));
            app.add_plugins(DurabilityPlugin);
            plant(&mut app, STONE - IVec3::Y, 4, "fixture:oak");
            hold(&mut app, axe);
            let player = local(&mut app);
            let mut inv = app.world_mut().get_mut::<Inventory>(player).unwrap();
            let spent = durability::most(&content, axe).unwrap() - left;
            let copy = inv.latest(axe).unwrap().data.copy.unwrap();
            durability::wear(&content, &mut inv, copy, spent);
            click(&mut app, EVERY);
            click(&mut app, EVERY);
            if left == 11999 {
                assert!(at(&mut app, STONE).is_air());
                assert_eq!(at(&mut app, STONE + IVec3::Y), block("log"));
                assert_eq!(wear(&mut app), [1500, 1500]);
            } else {
                assert!(!at(&mut app, STONE).is_air());
                click(&mut app, EVERY);
                assert!(at(&mut app, STONE + IVec3::Y).is_air());
                // Broken, and still theirs.
                assert_eq!(count(&mut app, axe), 1);
                assert!(broken(&mut app, &content, axe));
            }
        }
    }

    /// Whether the one `tool` the player has is worn through.
    fn broken(app: &mut App, content: &Content, tool: ItemState) -> bool {
        let player = local(app);
        let inventory = app.world().get::<Inventory>(player).unwrap();
        durability::is_broken(content, inventory.latest(tool).unwrap())
    }

    fn sneak(app: &mut App, yes: bool) {
        let player = local(app);
        app.world_mut().get_mut::<Player>(player).unwrap().sneaking = yes;
    }

    #[test]
    fn changing_mode_or_axe_uses_the_damage_left() {
        let mut app = tree(4, "stone");
        click(&mut app, EVERY);
        assert_eq!(
            damage(&mut app, STONE),
            hits_of(1, 0.7 / (1.0 + 0.30 * 3.0), block("log"))
        );
        sneak(&mut app, true);
        click(&mut app, EVERY);
        assert!(at(&mut app, STONE).is_air());
        assert_eq!(at(&mut app, STONE - IVec3::Y), block("log"));
        assert_eq!(wear(&mut app), [1000, 1000]);

        let mut app = tree(7, "stone");
        sneak(&mut app, true);
        click(&mut app, EVERY);
        assert_eq!(damage(&mut app, STONE), hits_of(1, 0.7, block("log")));
        sneak(&mut app, false);
        hold(&mut app, tool("axe", "iron"));
        click(&mut app, EVERY);
        assert!(at(&mut app, STONE - IVec3::Y).is_air());
        assert_eq!(wear(&mut app), [1000, 7000]);
    }

    #[test]
    fn pre_damaged_logs_and_replaced_gaps_cost_only_remaining_work() {
        let mut app = tree(6, "stone");
        chunk(&mut app).set_damage_at(STONE.with_y(5), [40000, 0].map(PartDamage::lasting));
        set(&mut app, STONE.with_y(3), BlockState::AIR);
        set(&mut app, STONE.with_y(3), block("log"));
        run(&mut app, 4 * EVERY, true);
        assert!(at(&mut app, STONE.with_y(5)).is_air());
        assert_eq!(at(&mut app, STONE.with_y(3)), block("log"));
        assert_eq!(wear(&mut app).iter().sum::<u32>(), 9000);
    }

    #[test]
    fn creative_and_placed_logs_are_single_cuts() {
        for creative in [false, true] {
            let mut app = tree(5, "iron");
            if creative {
                let player = local(&mut app);
                app.world_mut()
                    .entity_mut(player)
                    .insert(GameMode::Creative);
            } else {
                set(&mut app, STONE, BlockState::AIR);
                set(&mut app, STONE, block("log"));
            }
            assert_eq!(click(&mut app, EVERY), [(0, Broken)]);
            assert_eq!(at(&mut app, STONE.with_y(0)), block("log"));
            assert_eq!(wear(&mut app).len(), usize::from(!creative));
        }
    }

    #[test]
    fn a_stem_through_a_chunk_border_needs_both_chunks() {
        for loaded in [false, true] {
            let mut app = tree(16, "iron");
            let mut upper = Chunk::default();
            let stem = {
                let mut bottom = chunk(&mut app);
                let stem = &mut bottom.trees[0].stem;
                stem.height = 17;
                stem.clone()
            };
            upper.set_at(stem.root, block("log"));
            upper.mark_tree(stem.root, &stem);
            if loaded {
                insert_chunk(&mut app, IVec3::Y, upper);
            }
            click(&mut app, EVERY);
            if loaded {
                run(&mut app, 5 * EVERY, true);
            }
            app.world_mut()
                .run_system_once(move |voxels: Voxels| {
                    assert_eq!(voxels.get(STONE), Some(BlockState::AIR));
                    assert_eq!(voxels.get(stem.root).unwrap().is_air(), loaded);
                    assert_eq!(
                        voxels.get(stem.root + IVec3::Y * 16),
                        loaded.then_some(BlockState::AIR)
                    );
                })
                .unwrap();
            assert_eq!(
                wear(&mut app).iter().sum::<u32>(),
                if loaded { 17000 } else { 1000 }
            );
        }
    }

    /// Another survival player, with `axe` in hand.
    fn joined_by(app: &mut App, content: &Content, eyes: Transform, axe: ItemState) -> Entity {
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(axe));
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(axe));
        app.world_mut()
            .spawn((
                local_player_at(eyes),
                inventory,
                hotbar,
                ActiveSlot(0),
                GameMode::Survival,
            ))
            .id()
    }

    /// A log only comes down, and is paid for, by one of two hits on
    /// different logs of a tree in one frame.
    #[test]
    fn two_players_felling_parts_of_a_tree_pay_for_their_own() {
        let content = ruled(r#"logs:"above""#, 1.0);
        let mut app = app_with(content.clone(), Duration::from_secs_f32(STEP));
        app.add_plugins(DurabilityPlugin);
        plant(&mut app, STONE - IVec3::Y, 6, "test:tree");
        let axe = content.default_item("test:axe").unwrap();
        hold(&mut app, axe);
        let player = local(&mut app);
        // The other aims a log lower, and is asked after.
        let eyes = local_eyes(&mut app);
        let lower =
            Transform::from_translation(eyes.translation - Vec3::Y).with_rotation(eyes.rotation);
        let other = joined_by(&mut app, &content, lower, axe);
        for _ in 0..2 {
            click(&mut app, EVERY);
        }
        let log = item_for_block(&content, content.default_state("fixture:log").unwrap()).unwrap();
        let logs = [player, other].map(|id| app.world().get::<Inventory>(id).unwrap().count(log));
        assert_eq!(logs.iter().sum::<u32>(), 6, "{logs:?}");
        // Each hit log costs a hit and a half's wear, and so does each
        // other: nobody pays for one they didn't get.
        let mut worn = wear(&mut app);
        worn.sort();
        let mut own: Vec<u32> = logs.iter().map(|n| n * 1500).filter(|n| *n > 0).collect();
        own.sort();
        assert_eq!(worn, own);
    }

    #[test]
    fn two_players_finishing_together_drop_and_pay_once() {
        let mut app = tree(4, "iron");
        click(&mut app, EVERY);
        let player = local(&mut app);
        let eyes = local_eyes(&mut app);
        let other = joined_by(&mut app, fixture(), eyes, tool("axe", "iron"));
        click(&mut app, EVERY);
        let log = item_for_block(fixture(), block("log")).unwrap();
        let logs = [player, other].map(|id| app.world().get::<Inventory>(id).unwrap().count(log));
        assert!(logs == [4, 0] || logs == [0, 4]);
        assert_eq!(wear(&mut app), [4000]);
    }

    #[test]
    fn mod_trees_are_felled_only_if_they_ask_by_the_tool_they_name() {
        let single = r#"{ type:"tree", log:{block:"fixture:log"}, leaves:{block:"fixture:leaves"},
            forms:[{trunk:[4,4],crown:{layers:[]}}] }"#;
        let felled = |tool: &str, cost: &str| {
            let felling = format!(r#"felling:{{tool:"{tool}",cost:{cost}}},forms:"#);
            single.replace("forms:", &felling)
        };
        let content = test_content(&[
            (
                "items/axe.json5",
                r#"{texture:"fixture:moss",unique:true,
                tool:{kind:"axe",damage:1,durability:6,wear:1.5}}"#,
            ),
            // Also an axe, so that it can cut a log at all.
            (
                "items/saw.json5",
                r#"{texture:"fixture:moss",unique:true,
                tool:{kind:["axe","saw"],damage:1,durability:6,wear:1.5}}"#,
            ),
            ("features/tough.json5", &felled("axe", "0.75")),
            ("features/natural.json5", &felled("axe", "0.3")),
            ("features/sawn.json5", &felled("saw", "0.3")),
            ("features/single.json5", single),
        ]);
        for (tool, id, hits) in [
            ("test:axe", "test:natural", 2),
            ("test:axe", "test:single", 1),
            ("test:axe", "test:tough", 4),
            ("test:axe", "test:sawn", 1),
            ("test:saw", "test:sawn", 2),
        ] {
            let mut app = app_with(content.clone(), Duration::from_secs_f32(STEP));
            plant(&mut app, STONE - IVec3::Y, 4, id);
            hold(&mut app, content.default_item(tool).unwrap());
            for _ in 1..hits {
                assert_eq!(click(&mut app, EVERY), [(0, Hit)]);
            }
            click(&mut app, EVERY);
            assert!(at(&mut app, STONE).is_air());
            assert_eq!(at(&mut app, STONE.with_y(0)).is_air(), hits > 1);
            assert_eq!(wear(&mut app), [if hits == 1 { 1500 } else { 6000 }]);
        }
    }

    /// The test mods with a tree felled by `felling`'s rules, `cost` 0, and
    /// an axe that wears 1.5 of its 9 uses a hit and does `damage`: 1
    /// breaks a log.
    fn ruled(felling: &str, damage: f32) -> Content {
        let tree = format!(
            r#"{{ type:"tree", log:{{block:"fixture:log"}}, leaves:{{block:"fixture:leaves"}},
            felling:{{tool:"axe",cost:0,{felling}}},
            forms:[{{trunk:[4,4],crown:{{layers:[]}}}}] }}"#
        );
        let content = test_content(&[
            (
                "items/axe.json5",
                &format!(
                    r#"{{texture:"fixture:moss",unique:true,
                    tool:{{kind:"axe",damage:{damage},durability:9,wear:1.5}}}}"#
                ),
            ),
            ("features/tree.json5", &tree),
        ]);
        assert_eq!(content.errors, [""; 0]);
        content
    }

    /// Hits the second log up of a tree of 6 felled by `felling`'s rules,
    /// `hits` times, with an axe that has `uses` of 9 left: which logs
    /// stand, what the hits wore the axe and whether it still works.
    fn chop(felling: &str, sneaking: bool, uses: f32, hits: usize) -> (Vec<i32>, u32, bool) {
        chop_with(1.0, felling, sneaking, uses, hits)
    }

    /// [`chop`] with an axe that does `damage`.
    fn chop_with(
        damage: f32,
        felling: &str,
        sneaking: bool,
        uses: f32,
        hits: usize,
    ) -> (Vec<i32>, u32, bool) {
        let content = ruled(felling, damage);
        let mut app = app_with(content.clone(), Duration::from_secs_f32(STEP));
        app.add_plugins(DurabilityPlugin);
        plant(&mut app, STONE - IVec3::Y, 6, "test:tree");
        let axe = content.default_item("test:axe").unwrap();
        hold(&mut app, axe);
        let player = local(&mut app);
        let mut inv = app.world_mut().get_mut::<Inventory>(player).unwrap();
        let copy = inv.latest(axe).unwrap().data.copy.unwrap();
        durability::wear(&content, &mut inv, copy, durability::wear_units(9.0 - uses));
        sneak(&mut app, sneaking);
        for _ in 0..hits {
            click(&mut app, EVERY);
        }
        let standing = (-1..5)
            .filter(|&y| !at(&mut app, STONE + IVec3::Y * y).is_air())
            .collect();
        let worn = wear(&mut app).iter().sum();
        (standing, worn, !broken(&mut app, &content, axe))
    }

    /// What stands once only the log hit is cut.
    const ONE_CUT: [i32; 5] = [-1, 1, 2, 3, 4];

    #[test]
    fn a_tree_says_what_a_sneaking_players_cut_does() {
        for (rule, sneaking, whole) in [
            ("log", false, true),
            ("log", true, false),
            ("tree", false, true),
            ("tree", true, true),
            ("only", false, false),
            ("only", true, true),
        ] {
            let felling = format!(r#"sneaking:"{rule}""#);
            // One hit cuts a log; a whole tree takes another.
            let first = chop(&felling, sneaking, 9.0, 1).0;
            assert_eq!(first == ONE_CUT, !whole, "{rule} {sneaking}: {first:?}");
            let second = chop(&felling, sneaking, 9.0, 2).0;
            assert_eq!(second.is_empty(), whole, "{rule} {sneaking}: {second:?}");
        }
    }

    #[test]
    fn a_tree_says_what_a_tool_too_worn_for_it_does() {
        // Six logs cost 9 uses. 6 or 7.4 pay for four: the one hit, the two
        // beside it and the nearest left.
        let (log, part, tree) = (
            r#"too_worn:"log""#,
            r#"too_worn:"part""#,
            r#"too_worn:"tree""#,
        );
        assert_eq!(chop(log, false, 6.0, 1), (ONE_CUT.into(), 1500, true));
        assert_eq!(chop(part, false, 7.4, 2), (vec![3, 4], 6000, true));
        assert_eq!(chop(part, false, 6.0, 2), (vec![3, 4], 6000, false));
        // Of the two as near, the lower goes first.
        assert_eq!(chop(part, false, 3.0, 2), (vec![1, 2, 3, 4], 3000, false));
        // One that pays for the log hit alone cuts just that.
        assert_eq!(chop(part, false, 2.0, 1), (ONE_CUT.into(), 1500, true));
        assert_eq!(chop(tree, false, 2.0, 2), (vec![], 9000, false));
        // Even one that would break before it was through the log it hits.
        let (standing, _, whole) = chop_with(0.4, tree, false, 2.0, 2);
        assert_eq!((standing.len(), whole), (6, true));
        let (standing, _, whole) = chop_with(0.4, tree, false, 2.0, 3);
        assert_eq!((standing.len(), whole), (0, false));
        // With enough left it's the same whatever the tree says.
        for rule in [log, part, tree] {
            assert_eq!(chop(rule, false, 9.0, 2), (vec![], 9000, false), "{rule}");
        }
    }

    #[test]
    fn a_tree_says_which_logs_fall_in_how_many_hits_and_what_they_wear() {
        assert_eq!(
            chop(r#"logs:"above""#, false, 9.0, 2),
            (vec![-1], 5 * 1500, true)
        );
        for hits in [1, 2, 3, 5] {
            let rule = format!("min_hits:{hits}");
            assert_eq!(chop(&rule, false, 9.0, hits).0, [0; 0], "{hits}");
            if hits > 1 {
                assert_eq!(chop(&rule, false, 9.0, hits - 1).0.len(), 6, "{hits}");
            }
        }
        // The log hit costs its own whatever the others do.
        assert_eq!(chop("wear:0", false, 9.0, 2), (vec![], 1500, true));
        assert_eq!(
            chop("wear:0.5", false, 9.0, 2),
            (vec![], 1500 + 5 * 750, true)
        );
        // Too much for the axe at twice the wear, so it's one log.
        assert_eq!(chop("wear:2", false, 9.0, 1), (ONE_CUT.into(), 1500, true));
    }
}

#[test]
fn only_a_working_axe_of_sufficient_level_keeps_the_bush() {
    let content = test_content(&[(
        "patches/fixture/items/axe.json5",
        r#"{ tool: { durability: 100 } }"#,
    )]);
    let bush = block("dead_bush");
    let whole = item_for_block(fixture(), bush).unwrap();
    let stick = fixture().default_item("fixture:stick").unwrap();
    for (head, broken, keeps) in [
        ("iron", false, true),
        ("iron", true, false),
        ("stone", false, false),
    ] {
        let mut app = app_with(content.clone(), Duration::from_secs_f32(STEP));
        let axe = tool_in(&content, "axe", head);
        carry(&mut app, &[axe]);
        let player = local(&mut app);
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        let copy = inventory.entries()[0].data.copy.unwrap();
        let wear = if broken {
            defaria_core::durability::most(&content, axe).unwrap()
        } else {
            0
        };
        inventory.copy_mut(copy).unwrap().data.wear = wear;
        let stack = inventory.entries()[0].clone();
        app.world_mut()
            .get_mut::<Hotbar>(player)
            .unwrap()
            .bind(0, &stack);
        set(&mut app, STONE, bush);
        click(&mut app, EVERY);
        assert_eq!(at(&mut app, STONE), BlockState::AIR);
        assert_eq!(count(&mut app, whole), u32::from(keeps));
        assert_eq!(count(&mut app, stick), u32::from(!keeps));
        assert_eq!(
            app.world()
                .get::<Inventory>(player)
                .unwrap()
                .copy(copy)
                .unwrap()
                .data
                .wear,
            wear
        );
    }
}
