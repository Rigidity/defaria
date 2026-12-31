use std::sync::OnceLock;

use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

use super::*;
use crate::{
    block_edit::BlockEditPlugin,
    block_entity::{BlockEntityPlugin, SavedParts},
    connections::ConnectionsPlugin,
    fluid_container::FluidContainerPlugin,
    machine::MachinePlugin,
    mining::{HitFilter, IncomingHit, IncomingHits, MiningPlugin},
    network::NetworkCorePlugin,
    script::{ScriptPlugin, hooks::HookSettings, storage::ScriptStorage},
    support::SupportPlugin,
    testing::world_app,
    wrench::WrenchPlugin,
};
use defaria_core::{
    block_edit::crosshair_target,
    content::load::order,
    inventory::model::{ItemData, is_unique},
    machine::Slots,
    mining::{Blocked, HitBlocked, MiningSystems},
    script::{ScriptRuntime, ScriptSettings, Side, source::ScriptSources},
    testing::{test_content, test_mods},
    use_action::UseActionPlugin,
    world::VoxelFluid,
};

/// What things are put down on, and where they lie.
const GROUND: IVec3 = IVec3::new(3, 50, -5);
const POS: IVec3 = IVec3::new(3, 51, -5);

/// Says what's put down, as it's put down, and tries to change it.
const SHELF: &str = r#"
function on_placed(block)
    local item = block:laid_item()
    storage.placed = item.id
    storage.pages = item.data.pages
    item.data.pages = 100
    storage.beside = block:neighbour("down"):laid_item() == nil
end
"#;

/// An item too heavy to have picked up, a unique one that keeps data, and a
/// script for what's put down.
const FILES: [(&str, &str); 4] = [
    (
        "items/anvil.json5",
        r#"{ texture: "fixture:moss", weight: 90 }"#,
    ),
    (
        "items/diary.json5",
        r#"{ texture: "fixture:moss", weight: 1, unique: true, data: { pages: 0 } }"#,
    ),
    (
        "patches/fixture/blocks/laid_item.json5",
        r#"{ script: "test:shelf" }"#,
    ),
    ("scripts/shelf.luau", SHELF),
];

/// The fixture with [`FILES`].
fn content() -> &'static Content {
    static CONTENT: OnceLock<Content> = OnceLock::new();
    CONTENT.get_or_init(|| test_content(&FILES))
}

/// The hits to land next, and why those that did nothing did, so far.
#[derive(Resource, Default)]
struct Hits {
    next: Vec<IncomingHit>,
    blocked: Vec<Blocked>,
    /// Where something's been placed so far, whoever placed it.
    placed: Vec<IVec3>,
    /// And where that's been shown, and heard.
    shown: Vec<IVec3>,
}

/// Loaded land with [`GROUND`] a stone in a clear space.
fn app() -> App {
    app_with(|_| {})
}

/// The same, with whatever `more` adds before it starts.
fn app_with(more: impl FnOnce(&mut App)) -> App {
    app_of(content().clone(), more)
}

/// The same, playing `content`.
fn app_of(content: Content, more: impl FnOnce(&mut App)) -> App {
    let mut app = world_app(content)
        .plugins((
            UseActionPlugin,
            BlockEntityPlugin,
            ConnectionsPlugin,
            BlockEditPlugin,
            MiningPlugin,
            SupportPlugin,
            WrenchPlugin,
            FluidContainerPlugin,
            LaidItemPlugin,
        ))
        .with(more)
        .build();
    app.init_resource::<Hits>().add_systems(
        Update,
        (
            (|mut hits: ResMut<Hits>, mut incoming: ResMut<IncomingHits>| {
                incoming.0.append(&mut hits.next);
            })
            .in_set(HitFilter),
            (|mut blocked: MessageReader<HitBlocked>, mut hits: ResMut<Hits>| {
                hits.blocked.extend(blocked.read().map(|hit| hit.why));
            })
            .after(MiningSystems),
            |mut placed: MessageReader<Placed>,
             mut effects: MessageReader<BlockEffect>,
             mut hits: ResMut<Hits>| {
                hits.placed.extend(placed.read().map(|placed| placed.pos));
                let placed = |effect: &&BlockEffect| effect.kind == BlockEffectKind::Placed;
                let shown = effects.read().filter(placed).map(|effect| effect.pos);
                hits.shown.extend(shown);
            },
        ),
    );
    for offset in 0..75 {
        let at = IVec3::new(offset % 5 - 2, offset / 25 + 1, offset / 5 % 5 - 2);
        set(&mut app, GROUND + at, BlockState::AIR);
    }
    set(&mut app, GROUND, state("stone"));
    app.update();
    app
}

fn state(id: &str) -> BlockState {
    content().default_state(&format!("fixture:{id}")).unwrap()
}

fn item(id: &str) -> ItemState {
    content().default_item(id).unwrap()
}

fn set(app: &mut App, pos: IVec3, state: BlockState) {
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| {
            voxels.set(pos, state);
        })
        .unwrap();
}

fn get(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
        .unwrap()
}

/// A player in `mode` with `stack` in hand, and nothing else.
fn player(app: &mut App, mode: GameMode, stack: Option<ItemStack>) -> Entity {
    let mut inventory = Inventory::new();
    let mut hotbar = Hotbar::default();
    if let Some(stack) = stack {
        assert_eq!(inventory.add(content(), stack), None);
        hotbar.bind(0, &inventory.entries()[0]);
    }
    app.world_mut()
        .spawn((
            UseAction::default(),
            hotbar,
            ActiveSlot::default(),
            inventory,
            mode,
        ))
        .id()
}

/// Eyes two blocks over [`GROUND`]'s top and a little back from its middle,
/// looking down at it, turned `yaw` quarters.
fn eyes(yaw: f32) -> Transform {
    let turned = Quat::from_rotation_y(yaw * FRAC_PI_2);
    let middle = GROUND.as_vec3() + Vec3::new(0.5, 1.0, 0.5);
    Transform::from_translation(middle + Vec3::Y * 2.0 + turned * Vec3::Z * 0.3)
        .looking_at(middle, turned * Vec3::NEG_Z)
}

/// With `fixture`'s and `test`'s scripts running.
fn scripted() -> App {
    app_with(|app| {
        let sources = ScriptSources::from_mods(&order(test_mods(&FILES), &mut Vec::new()));
        app.insert_resource(ScriptRuntime::new(
            Side::Server,
            sources,
            ScriptSettings::untimed(),
        ))
        .insert_resource(HookSettings::untimed())
        .insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(20),
        ))
        .add_plugins(ScriptPlugin);
    })
}

/// `player` right clicks, looking the way `eyes` do.
fn click(app: &mut App, player: Entity, eyes: Transform, sneak: bool) {
    let eyes = eyes.into();
    let target = (app.world_mut())
        .run_system_once(move |content: Res<Content>, voxels: Voxels| {
            crosshair_target(&eyes, &content, &voxels)
        })
        .unwrap();
    let using = Use {
        eyes,
        target,
        sneak,
        on_item: false,
    };
    (app.world_mut().entity_mut(player)).insert(UseAction(Some(using)));
    app.update();
    app.update();
}

/// Lands a hit of `player`'s that breaks what's at [`POS`].
fn mine(app: &mut App, player: Entity) {
    let state = get(app, POS);
    hit(app, player, POS, state);
    app.update();
    app.update();
}

/// `player` lands a hit next frame that breaks the block at `pos`, which is
/// `state` by then.
fn hit(app: &mut App, player: Entity, pos: IVec3, state: BlockState) {
    let creative = app.world().get::<GameMode>(player).unwrap().is_creative();
    let hit = IncomingHit {
        player,
        pos,
        part: 0,
        state,
        item: None,
        copy: None,
        heat: 0.0,
        creative,
        damage: 100.0,
        wear: 0,
        seconds: 0.25,
        blocked: None,
    };
    app.world_mut().resource_mut::<Hits>().next.push(hit);
}

fn lying(app: &App) -> Option<LaidItem> {
    let entity = app.world().resource::<BlockEntities>().get(POS)?;
    app.world().get::<LaidItem>(entity).cloned()
}

fn carried(app: &App, player: Entity) -> Vec<ItemStack> {
    let inventory = app.world().get::<Inventory>(player).unwrap();
    inventory.entries().to_vec()
}

fn dropped(app: &mut App) -> Vec<ItemStack> {
    let mut items = app.world_mut().query::<&DroppedItem>();
    let items = items.iter(app.world());
    items.map(|item| item.stack.clone()).collect()
}

/// Copies like those the hard cases are: a worn tool, a full bucket, one
/// with its own data.
fn hard_cases() -> [ItemStack; 3] {
    let mut worn = ItemStack::one(item("fixture:pickaxe"));
    worn.data.wear = 17;
    let bucket = ItemStack {
        item: item("fixture:bucket"),
        data: ItemData::holding("fixture:water", 700),
        count: 1,
    };
    let mut diary = ItemStack::one(item("test:diary"));
    diary.data.table = Some([("pages".to_owned(), Value::Int(3))].into());
    [worn, bucket, diary]
}

/// Whatever's laid down is that very thing, and so is what's taken up:
/// nothing's lost, and there's never another.
#[test]
fn what_is_laid_down_is_taken_up_as_it_was() {
    for stack in hard_cases() {
        for mode in [GameMode::Survival, GameMode::Creative] {
            let mut app = app();
            let player = player(&mut app, mode, Some(stack.clone()));
            click(&mut app, player, eyes(0.0), true);
            assert_eq!(get(&mut app, POS), state("laid_item"));
            assert_eq!(lying(&app).unwrap().stack, Some(stack.clone()), "{mode:?}");
            assert_eq!(carried(&app, player), []);
            mine(&mut app, player);
            assert!(get(&mut app, POS).is_air());
            assert_eq!(carried(&app, player), std::slice::from_ref(&stack));
            assert_eq!(dropped(&mut app), []);
        }
    }
}

/// Every item that places no block can be laid down and taken up, and one
/// that does is placed, with Shift too.
#[test]
fn every_item_that_places_nothing_can_be_laid() {
    let mut app = app();
    let mut laid = 0;
    for def in &content().items {
        let stack = ItemStack::one(def.default_state());
        let places = content().item_state(stack.item).unwrap().block;
        if places.is_some() || def.uses_shift {
            continue;
        }
        let player = player(&mut app, GameMode::Survival, Some(stack.clone()));
        click(&mut app, player, eyes(0.0), true);
        assert_eq!(
            lying(&app).and_then(|laid| laid.stack),
            Some(stack.clone()),
            "{}",
            def.id
        );
        mine(&mut app, player);
        assert_eq!(carried(&app, player), [stack], "{}", def.id);
        app.world_mut().despawn(player);
        laid += 1;
    }
    assert!(laid > 10, "{laid}");
    let one = ItemStack::one(item("fixture:planks"));
    let player = player(&mut app, GameMode::Survival, Some(one));
    click(&mut app, player, eyes(0.0), true);
    assert_eq!(get(&mut app, POS), state("planks"));
}

/// One of a stack is laid, and only with Shift; none goes on top of it, and
/// none where there's no ground.
#[test]
fn one_at_a_time_on_the_ground_with_shift() {
    let mut app = app();
    let three = ItemStack::new(item("fixture:moss"), 3);
    assert!(!is_unique(content(), three.item));
    let player = player(&mut app, GameMode::Survival, Some(three));
    click(&mut app, player, eyes(0.0), false);
    assert!(get(&mut app, POS).is_air(), "without Shift");
    click(&mut app, player, eyes(0.0), true);
    assert_eq!(lying(&app).unwrap().stack.unwrap().count, 1);
    assert_eq!(carried(&app, player)[0].count, 2);
    click(&mut app, player, eyes(0.0), true);
    assert!(get(&mut app, POS + IVec3::Y).is_air());
    assert_eq!(carried(&app, player)[0].count, 2);
    // On the ground's side, with nothing under it.
    set(&mut app, POS, BlockState::AIR);
    app.update();
    let side = GROUND.as_vec3() + Vec3::new(0.5, 0.5, 1.0);
    set(&mut app, GROUND + IVec3::Z, BlockState::AIR);
    set(&mut app, GROUND + IVec3::Z - IVec3::Y, BlockState::AIR);
    let at = Transform::from_translation(side + Vec3::Z * 0.9).looking_at(side, Vec3::Y);
    click(&mut app, player, at, true);
    assert!(get(&mut app, GROUND + IVec3::Z).is_air());
    assert_eq!(carried(&app, player)[0].count, 2);
}

/// Shift and right click where one's just been laid doesn't pour the next
/// bucket over it, aimed at the ground or at a wall behind it.
#[test]
fn a_second_bucket_isnt_poured_on_the_first() {
    let [_, bucket, _] = hard_cases();
    let wall = POS + IVec3::NEG_Z;
    let foot = wall.as_vec3() + Vec3::new(0.5, 0.5, 1.0);
    let at_wall = Transform::from_translation(foot + Vec3::new(0.0, 1.0, 1.5));
    for eyes in [eyes(0.0), at_wall.looking_at(foot, Vec3::Y)] {
        let mut app = app();
        set(&mut app, wall, state("stone"));
        app.update();
        let two = ItemStack {
            count: 2,
            ..bucket.clone()
        };
        let player = player(&mut app, GameMode::Survival, Some(two));
        click(&mut app, player, eyes, true);
        assert_eq!(lying(&app).unwrap().stack, Some(bucket.clone()));
        click(&mut app, player, eyes, true);
        assert_eq!(lying(&app).unwrap().stack, Some(bucket.clone()));
        assert_eq!(carried(&app, player), std::slice::from_ref(&bucket));
    }
}

/// Its top is away from whoever laid it.
#[test]
fn it_lies_the_way_they_look() {
    for (yaw, turn) in [(0.0, 0), (0.9, 1), (2.0, 2), (3.1, 3), (-0.4, 0)] {
        let mut app = app();
        let moss = ItemStack::one(item("fixture:moss"));
        let player = player(&mut app, GameMode::Survival, Some(moss));
        click(&mut app, player, eyes(yaw), true);
        assert_eq!(lying(&app).unwrap().turn, turn, "{yaw}");
        let entity = app.world().resource::<BlockEntities>().get(POS).unwrap();
        let looks = app.world().get::<Look>(entity).unwrap().yaw_rotation() * Vec3::NEG_Z;
        let theirs = Quat::from_rotation_y(yaw * FRAC_PI_2) * Vec3::NEG_Z;
        assert!(looks.dot(theirs) > 0.7, "{yaw}: {looks} for {theirs}");
    }
}

/// In creative, one carried by nobody is laid from nowhere, and is theirs
/// once it's taken up.
#[test]
fn creative_lays_what_it_has_none_of() {
    let mut app = app();
    let player = player(&mut app, GameMode::Creative, None);
    let moss = item("fixture:moss");
    let mut hotbar = app.world_mut().get_mut::<Hotbar>(player).unwrap();
    hotbar.assign(0, Some(moss));
    click(&mut app, player, eyes(0.0), true);
    let one = ItemStack::one(moss);
    assert_eq!(lying(&app).unwrap().stack, Some(one.clone()));
    mine(&mut app, player);
    assert_eq!(carried(&app, player), [one]);
}

/// One gone with what it lay on, or replaced by something else, is left
/// there as it was.
#[test]
fn without_its_block_it_drops() {
    let [worn, ..] = hard_cases();
    for (pos, block) in [(GROUND, BlockState::AIR), (POS, state("stone"))] {
        let mut app = app();
        let player = player(&mut app, GameMode::Survival, Some(worn.clone()));
        click(&mut app, player, eyes(0.0), true);
        set(&mut app, pos, block);
        app.update();
        app.update();
        assert_eq!(dropped(&mut app), std::slice::from_ref(&worn), "{pos}");
        assert_eq!(carried(&app, player), []);
    }
}

/// Who mines what it lies on leaves it lying there too.
#[test]
fn mining_the_ground_under_it_drops_it() {
    let [worn, ..] = hard_cases();
    let mut app = app();
    let owner = player(&mut app, GameMode::Survival, Some(worn.clone()));
    click(&mut app, owner, eyes(0.0), true);
    hit(&mut app, owner, GROUND, state("stone"));
    app.update();
    app.update();
    assert!(get(&mut app, POS).is_air());
    assert_eq!(dropped(&mut app), [worn]);
}

/// Mined, or what it lies on is, in the very frame it's laid, before its
/// block has a block entity: it stays till the next hit, or drops.
#[test]
fn one_laid_and_mined_at_once_isnt_lost() {
    let [worn, ..] = hard_cases();
    for (pos, block, stays) in [(POS, "laid_item", true), (GROUND, "stone", false)] {
        let mut app = app();
        let player = player(&mut app, GameMode::Survival, Some(worn.clone()));
        hit(&mut app, player, pos, state(block));
        click(&mut app, player, eyes(0.0), true);
        assert_eq!(lying(&app).is_some(), stays, "{pos}");
        let there = lying(&app).and_then(|laid| laid.stack);
        let all: Vec<_> = (there.into_iter())
            .chain(dropped(&mut app))
            .chain(carried(&app, player).into_iter().filter(|s| *s == worn))
            .collect();
        assert_eq!(all, std::slice::from_ref(&worn), "{pos}");
    }
}

/// Taking up what lies in a block that holds more spills the rest.
#[test]
fn a_shelf_with_slots_spills_them() {
    let shelf = "patches/fixture/blocks/laid_item.json5";
    let shelves = test_content(&[(shelf, "{ machine: { slots: { shelf: 1 } } }")]);
    let mut app = app_of(shelves, |app| {
        app.add_plugins((NetworkCorePlugin, MachinePlugin));
    });
    let [worn, ..] = hard_cases();
    let player = player(&mut app, GameMode::Survival, Some(worn.clone()));
    click(&mut app, player, eyes(0.0), true);
    let stone = ItemStack::new(item("fixture:stone"), 5);
    let entity = app.world().resource::<BlockEntities>().get(POS).unwrap();
    let mut slots = app.world_mut().get_mut::<Slots>(entity).unwrap();
    assert_eq!(slots.0[0].insert(content(), stone.clone()), None);
    mine(&mut app, player);
    assert_eq!(carried(&app, player), [worn]);
    assert_eq!(dropped(&mut app), [stone]);
}

/// Laid over a plant, it gives the player what a block placed there would;
/// and it's something placed, as quests count.
#[test]
fn it_goes_over_plants_as_a_block_does() {
    let mut app = app();
    set(&mut app, GROUND, state("soil"));
    set(&mut app, POS, state("daisy"));
    app.update();
    let [worn, ..] = hard_cases();
    let player = player(&mut app, GameMode::Survival, Some(worn.clone()));
    click(&mut app, player, eyes(0.0), true);
    assert_eq!(lying(&app).unwrap().stack, Some(worn));
    assert_eq!(
        carried(&app, player),
        [ItemStack::one(item("fixture:daisy"))]
    );
    let hits = app.world().resource::<Hits>();
    assert_eq!(
        (&hits.placed[..], &hits.shown[..]),
        (&[POS][..], &[POS][..])
    );
}

/// What someone can't carry stays where it lies, and they're told why.
#[test]
fn one_too_heavy_to_carry_stays() {
    let mut app = app();
    let anvil = ItemStack::one(item("test:anvil"));
    let strong = player(&mut app, GameMode::Survival, Some(anvil.clone()));
    click(&mut app, strong, eyes(0.0), true);
    let weak = player(&mut app, GameMode::Survival, None);
    app.world_mut()
        .get_mut::<Inventory>(weak)
        .unwrap()
        .max_weight = Some(40.0);
    mine(&mut app, weak);
    assert_eq!(lying(&app).unwrap().stack, Some(anvil));
    assert_eq!(carried(&app, weak), []);
    let whys = &app.world().resource::<Hits>().blocked;
    assert!(
        matches!(whys[..], [Blocked::TooHeavy { weight: 90.0, .. }]),
        "{whys:?}"
    );
}

/// Shift stays the wrench's and the bucket's own where they have a use for
/// it, and lays them elsewhere.
#[test]
fn a_tool_with_its_own_use_for_shift_keeps_it() {
    let [_, bucket, _] = hard_cases();
    let wrench = ItemStack::one(item("fixture:wrench"));
    for (stack, on) in [(&wrench, "electric_furnace"), (&bucket, "electric_furnace")] {
        let mut app = app();
        set(&mut app, GROUND, state(on));
        app.update();
        let player = player(&mut app, GameMode::Survival, Some(stack.clone()));
        click(&mut app, player, eyes(0.0), true);
        assert_eq!(lying(&app), None, "{on}");
    }
    // Poured on the furnace, and here onto the water, or beside it: where
    // it's just been taken from, the rest is still flowing back in.
    for water in [POS, POS + IVec3::X] {
        let mut app = app();
        set(&mut app, water - IVec3::Y, state("stone"));
        let fluid = VoxelFluid {
            kind: state("water"),
            amount: 300,
        };
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.set_fluid(water, Some(fluid)))
            .unwrap();
        let player = player(&mut app, GameMode::Survival, Some(bucket.clone()));
        click(&mut app, player, eyes(0.0), true);
        assert_eq!(lying(&app), None, "{water}");
    }
    // Aimed at from far above, with nothing by the ground.
    let mut app = app();
    let high = POS + IVec3::Y * 2;
    let fluid = VoxelFluid {
        kind: state("water"),
        amount: 300,
    };
    app.world_mut()
        .run_system_once(move |mut voxels: Voxels| voxels.set_fluid(high, Some(fluid)))
        .unwrap();
    let above = POS.as_vec3() + Vec3::new(0.5, 3.6, 0.5);
    let down = Transform::from_translation(above).looking_to(Vec3::NEG_Y, Vec3::NEG_Z);
    let moss = ItemStack::one(item("fixture:moss"));
    for (stack, lies) in [(bucket, false), (moss, true)] {
        let player = player(&mut app, GameMode::Survival, Some(stack));
        click(&mut app, player, down, true);
        assert_eq!(lying(&app).is_some(), lies);
    }
}

/// The wrench keeps Shift on a wire lying on the floor, aimed at from its
/// side, where another item is laid in front of it.
#[test]
fn a_wrench_isnt_laid_beside_a_wire() {
    let wrench = ItemStack::one(item("fixture:wrench"));
    let mut app = app();
    set(&mut app, GROUND + IVec3::Z, state("stone"));
    set(&mut app, POS, state("wire"));
    app.update();
    let corner = POS.as_vec3();
    let side = Transform::from_translation(corner + Vec3::new(0.5, 0.56, 2.3))
        .looking_at(corner + Vec3::new(0.5, 0.06, 0.5), Vec3::Y);
    let moss = ItemStack::one(item("fixture:moss"));
    for (stack, lies) in [(wrench, false), (moss, true)] {
        let player = player(&mut app, GameMode::Survival, Some(stack.clone()));
        click(&mut app, player, side, true);
        let there = get(&mut app, POS + IVec3::Z) == state("laid_item");
        assert_eq!(there, lies, "{stack:?}");
    }
}

/// An item with a script is used with Shift on a block that would be used
/// without it, and laid anywhere else, unless it says Shift's its own.
#[test]
fn a_scripted_item_keeps_shift_where_it_needs_it() {
    let [_, bucket, _] = hard_cases();
    let moss = ItemStack::one(item("fixture:moss"));
    let whistle = ItemStack::one(item("fixture:whistle"));
    let stick = ItemStack::one(item("fixture:stick"));
    for (stack, on, lies) in [
        (&moss, "stone", true),
        (&moss, "switch_lamp", false),
        (&moss, "electric_furnace", false),
        (&moss, "plaque", false),
        (&bucket, "plaque", true),
        (&whistle, "stone", false),
        (&bucket, "switch_lamp", false),
        (&stick, "switch_lamp", true),
    ] {
        let mut app = scripted();
        set(&mut app, GROUND, state(on));
        app.update();
        let player = player(&mut app, GameMode::Survival, Some(stack.clone()));
        click(&mut app, player, eyes(0.0), true);
        let name = &content().item_of(stack.item).unwrap().id;
        assert_eq!(lying(&app).is_some(), lies, "{name} on {on}");
    }
}

/// It's saved as it lies, and read back the same; one whose mod is gone is
/// kept.
#[test]
fn it_is_saved_with_its_block() {
    let block = state("laid_item");
    for stack in hard_cases().into_iter().map(Some).chain([None]) {
        let laid = LaidItem { stack, turn: 3 };
        let saved = laid.save(content());
        let back = LaidItem::load(&saved, LaidItem::VERSION, block, content());
        assert_eq!(back, Some(laid));
    }
    let diary = LaidItem {
        stack: Some(hard_cases()[2].clone()),
        turn: 1,
    };
    let without = defaria_core::content::fixture();
    let there = without.default_state("fixture:laid_item").unwrap();
    let missing = LaidItem::load(&diary.save(content()), 1, there, without).unwrap();
    assert_eq!(missing.stack.as_ref().unwrap().item, ItemState::MISSING);
    let back = LaidItem::load(&missing.save(without), 1, block, content());
    assert_eq!(back, Some(diary));

    let mut app = app();
    let [worn, ..] = hard_cases();
    let player = player(&mut app, GameMode::Survival, Some(worn));
    click(&mut app, player, eyes(0.0), true);
    let entity = app.world().resource::<BlockEntities>().get(POS).unwrap();
    let saved = &app.world().get::<SavedParts>(entity).unwrap().0["laid_item"];
    assert_eq!(saved.value, lying(&app).unwrap().save(content()));
}

/// Clients are shown it as it's laid, with the light it gives off in hand,
/// and not once it's gone.
#[test]
fn extended_item_stays_extended_when_laid_down() {
    let mut app = app();
    let lamp = item("fixture:long_hand_lamp");
    let player = player(&mut app, GameMode::Survival, Some(ItemStack::one(lamp)));
    click(&mut app, player, eyes(0.0), true);
    let mut shown = app.world_mut().query::<(&Replicated, &HandLight)>();
    let (_, hand) = shown
        .iter(app.world())
        .find(|(shown, _)| shown.0 == Kind::Laid(lamp))
        .unwrap();
    assert_eq!(
        hand.visual_sources().collect::<Vec<_>>(),
        [([5, 4, 2], true)]
    );
}

#[test]
fn clients_are_shown_it() {
    let mut app = app();
    let lamp = item("fixture:hand_lamp");
    let light = content().item_of(lamp).unwrap().light.unwrap();
    let player = player(&mut app, GameMode::Survival, Some(ItemStack::one(lamp)));
    click(&mut app, player, eyes(0.0), true);
    let mut shown = app.world_mut().query::<(&Replicated, &HandLight)>();
    let all = |app: &App, shown: &mut QueryState<(&Replicated, &HandLight)>| {
        let shown = shown.iter(app.world());
        shown
            .filter(|(shown, _)| shown.0.is_still())
            .map(|(shown, light)| (shown.0, light.emission()))
            .collect::<Vec<_>>()
    };
    assert_eq!(all(&app, &mut shown), [(Kind::Laid(lamp), light)]);
    mine(&mut app, player);
    assert_eq!(all(&app, &mut shown), []);
}

/// A player's `lays` has to name a block that holds an item, which no item
/// places.
#[test]
fn what_lays_names_is_checked() {
    let errors = |files: &[(&str, &str)]| Content::from_mods(test_mods(files)).errors;
    let human = "patches/fixture/players/human.json5";
    for (files, error) in [
        (
            &[(human, r#"{ lays: "stone" }"#)][..],
            "`lays`: `fixture:stone` holds no item: it has no `laid_item`",
        ),
        (
            &[(human, r#"{ lays: "gone" }"#)],
            "`lays`: no block `fixture:gone`",
        ),
        (
            &[("patches/fixture/blocks/laid_item.json5", "{ item: true }")],
            "a `laid_item` needs `item: false`: putting an item down is what places it",
        ),
    ] {
        let errors = errors(files);
        assert!(errors.iter().any(|e| e.ends_with(error)), "{errors:#?}");
    }
    let content = test_content(&[(human, "{ lays: null }")]);
    assert_eq!(content.lays(), None);
}

/// A script sees what's put down as its block is placed, a copy that it
/// can't change it by.
#[test]
fn scripts_read_what_lies_there() {
    let mut app = scripted();
    let [.., diary] = hard_cases();
    let player = player(&mut app, GameMode::Survival, Some(diary.clone()));
    click(&mut app, player, eyes(0.0), true);
    // Hooks run on physics steps, which aren't every update's.
    for _ in 0..10 {
        app.update();
    }
    let storage = &app.world().resource::<ScriptStorage>().0["test"];
    assert_eq!(storage["placed"], Value::Text("test:diary".into()));
    assert_eq!(storage["pages"], Value::Int(3));
    assert_eq!(storage["beside"], Value::Bool(true));
    assert_eq!(lying(&app).unwrap().stack, Some(diary));
}
