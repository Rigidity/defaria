use std::{collections::BTreeMap, time::Duration};

use bevy::{ecs::system::RunSystemOnce, math::DVec3, time::TimeUpdateStrategy};

use defaria_core::{
    block_edit::Hit,
    content::{ItemState, block, fixture},
    inventory::{ItemStack, model::ItemData},
    net::{ClientLink, link},
    player::{Look, player},
    streaming::StreamingSettings,
    testing::temp_folder,
    use_action::{Use, UseActionPlugin},
    world::{Chunk, ChunkCoord, ChunkMap, KeptVoxel, VoxelFluid},
};

use super::*;
use crate::{
    block_entity::BlockEntityPlugin,
    server::PlayerInputs,
    stats::{Dead, StatsPlugin, set_health},
    streaming::SaveNow,
    testing::{HOME, finish_saving, move_loader, planet_folder, world_app},
};

/// The floor of the tests' column of air, around [`HOME`].
const FLOOR: i32 = 30;
/// Where the tests' players stand: in the air above the floor.
const ABOVE: DVec3 = DVec3::new(8.5, 45.0, 8.5);
/// Where a grave goes for a player dying at [`ABOVE`]: on the floor.
const GRAVE: IVec3 = IVec3::new(8, FLOOR + 1, 8);

fn app(folder: Option<&std::path::Path>) -> App {
    let mut app = world_app(fixture().clone())
        .plugins((BlockEntityPlugin, UseActionPlugin, StatsPlugin, GravePlugin))
        .resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .folder(folder)
        .build();
    // A column of air over a stone floor.
    let mut voxels = vec![];
    for y in FLOOR + 1..60 {
        for x in 6..11 {
            for z in 6..11 {
                voxels.push((IVec3::new(x, y, z), BlockState::AIR));
            }
        }
    }
    voxels.push((IVec3::new(8, FLOOR, 8), block("stone")));
    set(&mut app, &voxels);
    app
}

fn set(app: &mut App, voxels: &[(IVec3, BlockState)]) {
    let voxels = voxels.to_vec();
    app.world_mut()
        .run_system_once(move |mut world: Voxels| {
            for &(pos, state) in &voxels {
                assert!(world.set(pos, state), "{pos} isn't loaded");
            }
        })
        .unwrap();
    app.update();
}

fn get(app: &mut App, pos: IVec3) -> Option<BlockState> {
    app.world_mut()
        .run_system_once(move |world: Voxels| world.get(pos))
        .unwrap()
}

fn item(id: &str) -> ItemState {
    fixture().default_item(id).unwrap()
}

/// A survival player at `feet`, carrying `items`.
fn spawn_player(app: &mut App, feet: DVec3, items: &[ItemStack]) -> (Entity, ClientLink) {
    let content = fixture();
    let mut inventory = Inventory::new().with_max_weight(1.0e9);
    for stack in items {
        assert_eq!(inventory.add(content, stack.clone()), None);
    }
    let (client, server) = link();
    let player = app
        .world_mut()
        .spawn((
            Name::new("Ada"),
            player(feet, Look::default()),
            GameMode::Survival,
            inventory,
            Connection::new(server),
            PlayerInputs::new(true),
        ))
        .id();
    app.update();
    (player, client)
}

fn kill(app: &mut App, player: Entity) {
    set_health(app.world_mut(), player, 0.0).unwrap();
    app.update();
    app.update();
}

/// What a player carries: a pile of stone, a bucket of water and a
/// pickaxe with data of its own.
fn carried() -> Vec<ItemStack> {
    let mut pickaxe = ItemStack::one(item("fixture:pickaxe"));
    pickaxe.data.table = Some(BTreeMap::from([(
        "kills".to_string(),
        defaria_core::block_entity::Value::Int(3),
    )]));
    vec![
        ItemStack::new(item("fixture:stone"), 20),
        ItemStack {
            item: item("fixture:bucket"),
            data: ItemData::holding("fixture:water", 500),
            count: 1,
        },
        pickaxe,
    ]
}

/// What `items` add up to, by item and data, to compare piles.
fn totals(items: &[ItemStack]) -> BTreeMap<(u32, String), u64> {
    let mut totals = BTreeMap::new();
    for stack in items {
        let data = format!("{:?} {:?}", stack.data.fluid, stack.data.table);
        *totals.entry((stack.item.0, data)).or_insert(0) += u64::from(stack.count);
    }
    totals
}

fn grave_items(app: &mut App, pos: IVec3) -> Option<Vec<ItemStack>> {
    let entity = app.world().resource::<BlockEntities>().get(pos)?;
    let items = app.world().get::<GraveItems>(entity)?;
    Some(items.carried.entries().to_vec())
}

fn inventory(app: &App, player: Entity) -> Vec<ItemStack> {
    app.world()
        .get::<Inventory>(player)
        .unwrap()
        .entries()
        .to_vec()
}

fn use_grave(app: &mut App, player: Entity, pos: IVec3) {
    app.world_mut()
        .entity_mut(player)
        .insert(UseAction(Some(Use {
            eyes: Transform::default().into(),
            target: Some(Hit {
                block: pos,
                normal: IVec3::Y,
                shape_box: 0,
                at: Vec3::new(0.5, 1.0, 0.5),
            }),
            sneak: false,
            on_item: false,
        })));
    app.update();
    app.update();
}

#[test]
fn dying_leaves_what_was_carried_in_a_grave_on_the_ground() {
    let mut app = app(None);
    let (player, _client) = spawn_player(&mut app, ABOVE, &carried());
    kill(&mut app, player);
    let grave = fixture().grave().unwrap();
    assert_eq!(get(&mut app, GRAVE), Some(grave), "on the floor, below");
    assert!(inventory(&app, player).is_empty());
    assert_eq!(
        app.world().get::<Inventory>(player).unwrap().max_weight,
        Some(1.0e9),
        "the weight limit stays"
    );
    assert_eq!(
        totals(&grave_items(&mut app, GRAVE).unwrap()),
        totals(&carried())
    );
}

#[test]
fn creative_players_and_empty_handed_ones_leave_no_grave() {
    let mut app = app(None);
    let (player, _client) = spawn_player(&mut app, ABOVE, &carried());
    app.world_mut()
        .entity_mut(player)
        .insert(GameMode::Creative);
    app.update();
    // Creative players aren't hurt, but a command can still kill them.
    kill(&mut app, player);
    assert_eq!(get(&mut app, GRAVE), Some(BlockState::AIR));
    assert_eq!(totals(&inventory(&app, player)), totals(&carried()));

    let (empty, _client) = spawn_player(&mut app, ABOVE, &[]);
    kill(&mut app, empty);
    assert_eq!(get(&mut app, GRAVE), Some(BlockState::AIR));
}

/// The gravestone is the planet's, called by its own name; on a planet
/// with none, dying keeps everything.
#[test]
fn the_planet_says_what_a_grave_is() {
    let mut app = app(None);
    let mut content = defaria_core::testing::test_content(&[(
        "blocks/urn.json5",
        r#"{ name: "Urn", model: "fixture:cube", textures: { all: "fixture:crate_side" },
             grave: true, mineable: false, item: false }"#,
    )]);
    let urn = content.default_state("test:urn").unwrap();
    content.planets[0].grave = Some(urn);
    app.insert_resource(content.clone());
    let (player, mut client) = spawn_player(&mut app, ABOVE, &carried());
    kill(&mut app, player);
    assert_eq!(get(&mut app, GRAVE), Some(urn));
    let at = format!("{} {} {}", GRAVE.x, GRAVE.y, GRAVE.z);
    let told = format!("What you carried is in an urn at {at}: use it to take it back");
    assert!(client.receive().iter().any(|message| matches!(
        message,
        ServerMessage::Chat(line) if line.text == told
    )));

    set(&mut app, &[(GRAVE, BlockState::AIR)]);
    content.planets[0].grave = None;
    app.insert_resource(content);
    let (player, _client) = spawn_player(&mut app, ABOVE, &carried());
    kill(&mut app, player);
    assert_eq!(get(&mut app, GRAVE), Some(BlockState::AIR));
    assert_eq!(totals(&inventory(&app, player)), totals(&carried()));
}

#[test]
fn what_the_crafting_queue_took_goes_in_the_grave_too() {
    let mut app = app(None);
    let (player, _client) = spawn_player(&mut app, ABOVE, &carried());
    // As if a job had taken five stone.
    let mut queue = CraftingQueue::default();
    let step = defaria_core::crafting::CraftStep {
        recipe: "fixture:anything".into(),
        unit: 0,
        last: true,
        ticks: 1000,
        from_player: vec![(item("fixture:stone"), 5)],
        from_job: vec![],
        outputs: vec![],
        kept: vec![],
    };
    queue.jobs.push(crate::crafting::CraftJob {
        id: 0,
        item: item("fixture:stone"),
        steps: [step].into(),
        made: vec![],
        ticks: 0,
        weight_to_free: None,
        repair: false,
    });
    app.world_mut().entity_mut(player).insert(queue);
    kill(&mut app, player);
    let mut expected = carried();
    expected[0].count += 5;
    assert_eq!(
        totals(&grave_items(&mut app, GRAVE).unwrap()),
        totals(&expected)
    );
    assert!(
        app.world()
            .get::<CraftingQueue>(player)
            .unwrap()
            .jobs
            .is_empty()
    );
}

#[test]
fn a_grave_keeps_the_water_where_it_lands_even_when_emptied() {
    let mut app = app(None);
    let water = block("water");
    let at_grave = |app: &mut App| {
        app.world_mut()
            .run_system_once(|voxels: Voxels| voxels.get_with_fluid(GRAVE))
            .unwrap()
    };
    for amount in [0, 375, FULL_FLUID] {
        let fluid = VoxelFluid::of(water, amount);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.set_fluid(GRAVE, fluid))
            .unwrap();
        let (dead, _client) = spawn_player(&mut app, ABOVE, &carried());
        kill(&mut app, dead);
        assert_eq!(
            at_grave(&mut app),
            Some((fixture().grave().unwrap(), fluid))
        );
        let (taker, _client) = spawn_player(&mut app, ABOVE + DVec3::X, &[]);
        use_grave(&mut app, taker, GRAVE);
        assert_eq!(at_grave(&mut app), Some((BlockState::AIR, fluid)));
        assert_eq!(totals(&inventory(&app, taker)), totals(&carried()));
    }
}

#[test]
fn anyone_takes_it_back_and_an_emptied_grave_goes() {
    let mut app = app(None);
    let (dead, _client) = spawn_player(&mut app, ABOVE, &carried());
    kill(&mut app, dead);
    // Someone else, carrying a little already.
    let (other, mut client) = spawn_player(
        &mut app,
        ABOVE + DVec3::X,
        &[ItemStack::new(item("fixture:stone"), 1)],
    );
    use_grave(&mut app, other, GRAVE);
    assert_eq!(get(&mut app, GRAVE), Some(BlockState::AIR), "emptied: gone");
    let mut expected = carried();
    expected[0].count += 1;
    assert_eq!(totals(&inventory(&app, other)), totals(&expected));
    assert!(inventory(&app, dead).is_empty());
    // It said nothing: everything fit.
    assert!(!client.receive().iter().any(|message| matches!(
        message,
        ServerMessage::Chat(line) if line.text.contains("can't carry")
    )));
}

#[test]
fn what_doesnt_fit_stays_until_it_does() {
    let mut app = app(None);
    let (dead, _client) = spawn_player(&mut app, ABOVE, &carried());
    kill(&mut app, dead);
    let content = fixture();
    let stone = item("fixture:stone");
    // Room for five stone, and nothing else.
    let (taker, mut client) = spawn_player(&mut app, ABOVE + DVec3::X, &[]);
    let each = ItemStack::one(stone).weight_each(content);
    app.world_mut()
        .get_mut::<Inventory>(taker)
        .unwrap()
        .max_weight = Some(each * 5.0);
    use_grave(&mut app, taker, GRAVE);
    assert_eq!(get(&mut app, GRAVE), content.grave(), "still there");
    assert_eq!(app.world().get::<Inventory>(taker).unwrap().count(stone), 5);
    assert!(client.receive().iter().any(|message| matches!(
        message,
        ServerMessage::Chat(line) if line.text.contains("can't carry")
    )));
    // Nothing lost or made: what's left and what was taken add up.
    let mut both = grave_items(&mut app, GRAVE).unwrap();
    both.extend(inventory(&app, taker));
    assert_eq!(totals(&both), totals(&carried()));

    // With room, the rest.
    app.world_mut()
        .get_mut::<Inventory>(taker)
        .unwrap()
        .max_weight = None;
    use_grave(&mut app, taker, GRAVE);
    assert_eq!(get(&mut app, GRAVE), Some(BlockState::AIR));
    assert_eq!(totals(&inventory(&app, taker)), totals(&carried()));
}

#[test]
fn a_grave_cant_be_placed_against_or_used_sneaking() {
    let mut app = app(None);
    let (dead, _client) = spawn_player(&mut app, ABOVE, &carried());
    kill(&mut app, dead);
    let (other, _client) = spawn_player(&mut app, ABOVE + DVec3::X, &[]);
    app.world_mut()
        .entity_mut(other)
        .insert(UseAction(Some(Use {
            eyes: Transform::default().into(),
            target: Some(Hit {
                block: GRAVE,
                normal: IVec3::Y,
                shape_box: 0,
                at: Vec3::ZERO,
            }),
            sneak: true,
            on_item: false,
        })));
    app.update();
    assert!(inventory(&app, other).is_empty(), "sneaking takes nothing");
    assert_eq!(get(&mut app, GRAVE), fixture().grave());
}

#[test]
fn two_deaths_in_one_place_make_two_graves() {
    let mut app = app(None);
    let (first, _a) = spawn_player(&mut app, ABOVE, &carried());
    let (second, _b) = spawn_player(
        &mut app,
        ABOVE,
        &[ItemStack::new(item("fixture:cobblestone"), 3)],
    );
    kill(&mut app, first);
    kill(&mut app, second);
    assert_eq!(
        totals(&grave_items(&mut app, GRAVE).unwrap()),
        totals(&carried())
    );
    assert_eq!(
        totals(&grave_items(&mut app, GRAVE + IVec3::Y).unwrap()),
        totals(&[ItemStack::new(item("fixture:cobblestone"), 3)]),
        "on top of the first"
    );
}

#[test]
fn a_grave_is_saved_with_its_chunk() {
    let folder = temp_folder("grave-saved");
    let mut app = app(Some(&folder));
    let (dead, _client) = spawn_player(&mut app, ABOVE, &carried());
    kill(&mut app, dead);
    // Take some, so what's saved isn't what was put in.
    let (taker, _client) = spawn_player(&mut app, ABOVE + DVec3::X, &[]);
    let content = fixture();
    let each = ItemStack::one(item("fixture:stone")).weight_each(content);
    app.world_mut()
        .get_mut::<Inventory>(taker)
        .unwrap()
        .max_weight = Some(each * 7.0);
    use_grave(&mut app, taker, GRAVE);
    let left = grave_items(&mut app, GRAVE).unwrap();
    assert!(!left.is_empty());
    // Far away, so its chunk unloads (and saves), then back. (Players
    // keep their chunks loaded.)
    app.world_mut().entity_mut(dead).despawn();
    app.world_mut().entity_mut(taker).despawn();
    move_loader(&mut app, HOME + Vec3::X * 16.0 * 40.0);
    assert!(grave_items(&mut app, GRAVE).is_none(), "unloaded");
    move_loader(&mut app, HOME);
    assert_eq!(get(&mut app, GRAVE), content.grave());
    assert_eq!(
        totals(&grave_items(&mut app, GRAVE).unwrap()),
        totals(&left)
    );
}

/// A grave keeps items no loaded mod defines too, and gives them back.
#[test]
fn a_grave_keeps_missing_items() {
    let folder = temp_folder("grave-missing");
    let mut app = app(Some(&folder));
    let mut gems = ItemStack::new(ItemState::MISSING, 12);
    gems.data.missing = Some("gone:gem".into());
    let (dead, _client) = spawn_player(&mut app, ABOVE, std::slice::from_ref(&gems));
    kill(&mut app, dead);
    assert_eq!(
        grave_items(&mut app, GRAVE),
        Some(vec![gems.clone()]),
        "as they die"
    );
    app.world_mut().entity_mut(dead).despawn();
    move_loader(&mut app, HOME + Vec3::X * 16.0 * 40.0);
    assert!(grave_items(&mut app, GRAVE).is_none(), "unloaded");
    move_loader(&mut app, HOME);
    let (taker, _client) = spawn_player(&mut app, ABOVE + DVec3::X, &[]);
    use_grave(&mut app, taker, GRAVE);
    assert_eq!(inventory(&app, taker), [gems]);
}

#[test]
fn a_grave_cant_be_mined() {
    use crate::mining::MiningPlugin;
    use defaria_core::{mining::Mining, physics::Body};
    let mut app = app(None);
    app.add_plugins(MiningPlugin);
    let (dead, _client) = spawn_player(&mut app, ABOVE, &carried());
    kill(&mut app, dead);
    // A creative player standing on the floor beside it, looking at it.
    let feet = DVec3::new(9.5, (FLOOR + 1) as f64, 8.5);
    let (miner, _client) = spawn_player(&mut app, feet, &[]);
    let look = Look {
        yaw: std::f32::consts::FRAC_PI_2,
        pitch: -0.6,
    };
    let mut entity = app.world_mut().entity_mut(miner);
    entity.insert((GameMode::Creative, look));
    entity.get_mut::<Body>().unwrap().teleport(feet);
    entity.get_mut::<Mining>().unwrap().holding = true;
    app.update();
    // Aiming at it, so it's the gravestone that isn't mined.
    let content = fixture().clone();
    let target = app
        .world_mut()
        .run_system_once(
            move |players: Query<defaria_core::player::Eyes>, voxels: Voxels| {
                let eyes = players.get(miner).unwrap().transform();
                defaria_core::block_edit::crosshair_target(&eyes, &content, &voxels)
            },
        )
        .unwrap();
    assert_eq!(target.map(|hit| hit.block), Some(GRAVE));
    for _ in 0..200 {
        app.update();
    }
    assert_eq!(get(&mut app, GRAVE), fixture().grave());
}

mod spot {
    use super::*;

    /// Lava burns: a gravestone floats on its top rather than sinking to
    /// the bottom, where nobody could reach it.
    #[test]
    fn on_top_of_a_fluid_that_hurts() {
        let mut app = app(None);
        let content = fixture().clone();
        let lava = block("lava");
        set(
            &mut app,
            &(FLOOR + 1..FLOOR + 6)
                .map(|y| (IVec3::new(8, y, 8), lava))
                .collect::<Vec<_>>(),
        );
        let top = IVec3::new(8, FLOOR + 6, 8);
        for feet in [GRAVE, GRAVE + IVec3::Y * 3, top + IVec3::Y * 5] {
            let content = content.clone();
            let spot = app
                .world_mut()
                .run_system_once(move |voxels: Voxels| grave_spot(&content, &voxels, feet))
                .unwrap();
            assert_eq!(spot, Some(top), "died at {feet}");
        }
        // A film of it on the floor: on the floor, in the film.
        let beside = IVec3::new(9, FLOOR, 8);
        set(&mut app, &[(beside, block("stone"))]);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                voxels.pour(beside + IVec3::Y, lava, 100);
            })
            .unwrap();
        let spot = app
            .world_mut()
            .run_system_once(move |voxels: Voxels| {
                grave_spot(fixture(), &voxels, beside + IVec3::Y * 3)
            })
            .unwrap();
        assert_eq!(spot, Some(beside + IVec3::Y));
    }

    #[test]
    fn on_the_ground_below_through_air_and_fluid() {
        let mut app = app(None);
        let content = fixture().clone();
        let at = |app: &mut App, feet: IVec3| {
            let content = content.clone();
            app.world_mut()
                .run_system_once(move |voxels: Voxels| grave_spot(&content, &voxels, feet))
                .unwrap()
        };
        assert_eq!(at(&mut app, GRAVE + IVec3::Y * 10), Some(GRAVE));
        assert_eq!(at(&mut app, GRAVE), Some(GRAVE));
        // Water from the floor up: it sinks to the floor.
        let water = block("water");
        set(
            &mut app,
            &(FLOOR + 1..FLOOR + 6)
                .map(|y| (IVec3::new(8, y, 8), water))
                .collect::<Vec<_>>(),
        );
        assert_eq!(at(&mut app, GRAVE + IVec3::Y * 4), Some(GRAVE));
        // Died inside the floor: on it.
        assert_eq!(at(&mut app, GRAVE - IVec3::Y), Some(GRAVE));
    }

    /// A block no loaded mod defines is kept where it was: a gravestone
    /// goes on top of it, not in its place.
    #[test]
    fn not_where_something_missing_is_kept() {
        let mut app = app(None);
        app.world_mut()
            .run_system_once(|map: Res<ChunkMap>, mut chunks: Query<&mut Chunk>| {
                let (coord, local) = ChunkCoord::split(GRAVE);
                let mut chunk = chunks.get_mut(map.get(coord).unwrap()).unwrap();
                let block = vec!["gone:lantern".to_owned()];
                chunk.keep_at(local, KeptVoxel { block, ..default() });
            })
            .unwrap();
        for feet in [GRAVE, GRAVE + IVec3::Y * 5] {
            let spot = app
                .world_mut()
                .run_system_once(move |voxels: Voxels| grave_spot(fixture(), &voxels, feet))
                .unwrap();
            assert_eq!(spot, Some(GRAVE + IVec3::Y), "died at {feet}");
        }
    }

    #[test]
    fn with_no_ground_near_where_they_died() {
        let mut app = app(None);
        let content = fixture().clone();
        // Nothing under the column down to the bottom of what's loaded.
        let mut y = FLOOR;
        let mut column = vec![];
        while get(&mut app, IVec3::new(8, y, 8)).is_some() {
            column.push((IVec3::new(8, y, 8), BlockState::AIR));
            y -= 1;
        }
        set(&mut app, &column);
        let feet = IVec3::new(8, 50, 8);
        let spot = app
            .world_mut()
            .run_system_once(move |voxels: Voxels| grave_spot(&content, &voxels, feet))
            .unwrap();
        assert_eq!(spot, Some(feet));
    }
}

/// Who a gravestone's is, which their client is told.
mod theirs {
    use super::*;
    use crate::grave::owners::{GRAVES_FILE, Graves};
    use defaria_core::identity::PlayerId;

    const ADA: PlayerId = PlayerId([1; 32]);
    const BOB: PlayerId = PlayerId([2; 32]);

    fn known_player(app: &mut App, id: PlayerId, items: &[ItemStack]) -> (Entity, ClientLink) {
        let (player, client) = spawn_player(app, ABOVE, items);
        app.world_mut().entity_mut(player).insert(id);
        app.update();
        (player, client)
    }

    /// The last word a client had of its gravestones.
    fn told(client: &mut ClientLink) -> Option<Vec<IVec3>> {
        (client.receive().into_iter())
            .rev()
            .find_map(|message| match message {
                ServerMessage::Graves(graves) => Some(graves),
                _ => None,
            })
    }

    /// Only the player who died is told, until anyone empties it.
    #[test]
    fn until_its_emptied() {
        let mut app = app(None);
        let (ada, mut adas) = known_player(&mut app, ADA, &carried());
        let (bob, mut bobs) = known_player(&mut app, BOB, &[]);
        assert_eq!(told(&mut adas), Some(vec![]));
        assert_eq!(told(&mut bobs), Some(vec![]));
        kill(&mut app, ada);
        assert_eq!(told(&mut adas), Some(vec![GRAVE]));
        assert_eq!(told(&mut bobs), None);
        use_grave(&mut app, bob, GRAVE);
        assert_eq!(get(&mut app, GRAVE), Some(BlockState::AIR));
        assert_eq!(told(&mut adas), Some(vec![]));
        assert_eq!(told(&mut bobs), None);
    }

    /// The planet remembers it with its chunk unloaded, and when it's
    /// opened again, before the chunk's there.
    #[test]
    fn while_nobodys_near_and_when_the_worlds_opened_again() {
        let folder = temp_folder("graves");
        let mut world = app(Some(&folder));
        let (ada, _client) = known_player(&mut world, ADA, &carried());
        kill(&mut world, ada);
        assert_eq!(world.world().resource::<Graves>().of(ADA), [GRAVE]);
        // Ada leaves, and nobody's near.
        world.world_mut().despawn(ada);
        move_loader(&mut world, HOME + Vec3::X * 2000.0);
        assert_eq!(get(&mut world, GRAVE), None, "unloaded");
        assert_eq!(world.world().resource::<Graves>().of(ADA), [GRAVE]);
        world.world_mut().write_message(AppExit::Success);
        world.update();
        drop(world);
        let text = std::fs::read_to_string(planet_folder(&folder).join(GRAVES_FILE)).unwrap();
        assert!(text.contains(&ADA.to_string()), "{text}");

        let again = world_app(fixture().clone())
            .plugins((BlockEntityPlugin, UseActionPlugin, StatsPlugin, GravePlugin))
            .folder(Some(&folder))
            .build();
        assert_eq!(again.world().resource::<Graves>().of(ADA), [GRAVE]);
    }

    /// Whose it is is saved with the chunk it's in, and not before, so a
    /// crash leaves both or neither: made, and then emptied.
    #[test]
    fn saved_with_its_chunk() {
        let folder = temp_folder("graves-saved");
        let mut app = app(Some(&folder));
        // By itself only much later, however long the disk takes.
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .autosave_seconds = 1000.0;
        let file = planet_folder(&folder).join(GRAVES_FILE);
        let listed = || std::fs::read_to_string(&file).is_ok_and(|t| t.contains(&ADA.to_string()));
        let save = |app: &mut App| {
            app.world_mut().resource_mut::<SaveNow>().ask(SaveNow::Now);
            finish_saving(app);
        };
        let (ada, _client) = known_player(&mut app, ADA, &carried());
        save(&mut app);
        kill(&mut app, ada);
        finish_saving(&mut app);
        assert!(!listed(), "made, not saved");
        save(&mut app);
        assert!(listed(), "saved");

        let (bob, _client) = known_player(&mut app, BOB, &[]);
        use_grave(&mut app, bob, GRAVE);
        assert_eq!(app.world().resource::<Graves>().of(ADA), []);
        finish_saving(&mut app);
        assert!(listed(), "emptied, not saved");
        save(&mut app);
        assert!(!listed(), "saved again");
    }

    /// One the file has that isn't in the world is forgotten as its chunk
    /// loads.
    #[test]
    fn but_not_one_that_isnt_there() {
        let folder = temp_folder("graves-gone");
        let far = IVec3::new(100_000, 40, 0);
        let text = format!(
            "{{ format: 1, graves: [{{ at: {:?}, player: \"{ADA}\" }}, {{ at: {:?}, player: \"{ADA}\" }}] }}",
            GRAVE.to_array(),
            far.to_array(),
        );
        let planet = planet_folder(&folder);
        std::fs::create_dir_all(&planet).unwrap();
        std::fs::write(planet.join(GRAVES_FILE), text).unwrap();
        let app = app(Some(&folder));
        assert_eq!(app.world().resource::<Graves>().of(ADA), [far]);
    }
}

mod with_what_was_worn {
    use super::*;

    const ADA: PlayerId = PlayerId([1; 32]);
    const BOB: PlayerId = PlayerId([2; 32]);

    fn gear() -> Worn {
        let on = |slot: &str, id: &str| (slot.to_owned(), ItemStack::one(item(id)));
        Worn([on("back", "fixture:pack"), on("head", "fixture:lamp_cap")].into())
    }

    /// A player by `id`, with as much stone as weighs `weight`, by the limit
    /// of what they wear.
    fn dressed(app: &mut App, id: PlayerId, worn: Worn, weight: f32) -> (Entity, ClientLink) {
        let each = ItemStack::one(item("fixture:stone")).weight(fixture());
        let stone = ItemStack::new(item("fixture:stone"), (weight / each) as u32);
        let items = if stone.count > 0 { vec![stone] } else { vec![] };
        let (player, client) = spawn_player(app, ABOVE, &items);
        let limit = max_weight(fixture(), &worn);
        app.world_mut().entity_mut(player).insert((id, worn));
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.max_weight = Some(limit);
        app.update();
        (player, client)
    }

    /// Everything a player has, on and off, and what they wear.
    fn all(app: &App, player: Entity) -> (BTreeMap<(u32, String), u64>, Vec<String>) {
        let worn = app.world().get::<Worn>(player).unwrap();
        let mut items = inventory(app, player);
        items.extend(worn.0.values().cloned());
        (totals(&items), worn.0.keys().cloned().collect())
    }

    fn respawn(app: &mut App, player: Entity) {
        app.world_mut().entity_mut(player).remove::<Dead>();
        set_health(app.world_mut(), player, 100.0).unwrap();
        // As `game_mode` has it, with nothing on.
        let bare = max_weight(fixture(), &Worn::default());
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.max_weight = Some(bare);
    }

    /// Someone who dies with more than they'd carry without their pack gets
    /// it all back in one go: what they wore goes on first.
    #[test]
    fn its_owner_puts_it_back_on_first() {
        let mut app = app(None);
        let bare = max_weight(fixture(), &Worn::default());
        let (ada, _client) = dressed(&mut app, ADA, gear(), bare + 90.0);
        let before = all(&app, ada);
        kill(&mut app, ada);
        assert_eq!(
            all(&app, ada),
            (BTreeMap::new(), vec![]),
            "all of it's left"
        );
        use_grave(&mut app, ada, GRAVE);
        assert_eq!(all(&app, ada), (BTreeMap::new(), vec![]), "still dead");
        respawn(&mut app, ada);
        use_grave(&mut app, ada, GRAVE);
        assert_eq!(all(&app, ada), before);
        let limit = app.world().get::<Inventory>(ada).unwrap().max_weight;
        assert_eq!(limit, Some(bare + 100.0));
        assert_eq!(get(&mut app, GRAVE), Some(BlockState::AIR));
    }

    /// With other things on by then, those stay on, and what was in their
    /// slots is only carried.
    #[test]
    fn what_has_no_free_slot_is_carried() {
        let mut app = app(None);
        let (ada, _client) = dressed(&mut app, ADA, gear(), 10.0);
        kill(&mut app, ada);
        respawn(&mut app, ada);
        let mut cap = gear();
        cap.0.remove("back");
        app.world_mut().entity_mut(ada).insert(cap);
        use_grave(&mut app, ada, GRAVE);
        assert_eq!(all(&app, ada).1, ["back", "head"]);
        let carried = app.world().get::<Inventory>(ada).unwrap();
        assert_eq!(carried.count(item("fixture:lamp_cap")), 1);
        assert_eq!(carried.count(item("fixture:pack")), 0);
    }

    /// Another player gets it as items, and what they can't carry stays,
    /// still to be put on by who wore it, though the chunk's been away.
    #[test]
    fn another_player_gets_items_and_leaves_the_rest() {
        let folder = temp_folder("grave-worn");
        let mut app = app(Some(&folder));
        let (ada, _client) = dressed(&mut app, ADA, gear(), 400.0);
        let before = all(&app, ada);
        kill(&mut app, ada);
        let (bob, _client) = dressed(&mut app, BOB, Worn::default(), 0.0);
        let mut inventory = app.world_mut().get_mut::<Inventory>(bob).unwrap();
        // Room for the cap and not the pack, once it's as full as it gets.
        inventory.max_weight = Some(400.0 + 1.0);
        use_grave(&mut app, bob, GRAVE);
        let (took, wears) = all(&app, bob);
        assert_eq!(wears, [""; 0], "nothing's put on them");
        assert_eq!(
            app.world()
                .get::<Inventory>(bob)
                .unwrap()
                .count(item("fixture:lamp_cap")),
            1
        );
        for player in [bob, ada] {
            app.world_mut().entity_mut(player).despawn();
        }
        move_loader(&mut app, HOME + Vec3::X * 16.0 * 40.0);
        assert!(grave_items(&mut app, GRAVE).is_none(), "unloaded");
        move_loader(&mut app, HOME);
        let (ada, _client) = dressed(&mut app, ADA, Worn::default(), 0.0);
        use_grave(&mut app, ada, GRAVE);
        let (mut back, wears) = all(&app, ada);
        assert_eq!(wears, ["back"]);
        for (kind, count) in took {
            *back.entry(kind).or_insert(0) += count;
        }
        assert_eq!(back, before.0, "nothing's lost or made");
        assert_eq!(get(&mut app, GRAVE), Some(BlockState::AIR));
    }

    /// One saved before it kept what was worn is a plain list.
    #[test]
    fn an_older_grave_loads() {
        let content = fixture();
        let grave = content.grave().unwrap();
        let mut now = GraveItems::default();
        now.carried
            .add(content, ItemStack::new(item("fixture:stone"), 7));
        now.worn = gear();
        let saved = now.save(content);
        assert_eq!(
            GraveItems::load(&saved, 2, grave, content),
            Some(now.clone())
        );
        let Value::Table(parts) = saved else {
            panic!("a table")
        };
        let old = GraveItems::load(&parts["carried"], 1, grave, content).unwrap();
        assert_eq!((old.carried, old.worn), (now.carried, Worn::default()));
        assert_eq!(GraveItems::load(&parts["carried"], 3, grave, content), None);
    }
}
