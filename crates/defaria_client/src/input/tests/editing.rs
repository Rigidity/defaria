//! Breaking and placing blocks with the mouse, end to end: input, the
//! edit and the remesh.

use bevy::{
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};

use crate::{
    crosshair::{Crosshair, show_crosshair, spawn_crosshair},
    input::{mining::MiningInputPlugin, using::UseInputPlugin},
    ui::UiScreen,
};
use crate::{
    hotbar_ui::select_with_keys,
    meshing::{
        ModelFaces, apply_finished_meshes, model_faces::update_model_faces, remesh_changed_chunks,
        testing::finish_meshing,
    },
    voxel_material::BlockMaterial,
};
use bevy::math::DVec3;
use defaria_core::block_edit::*;
use defaria_core::{
    content::{BlockState, Content, Direction},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    physics::Body,
    player::LocalPlayer,
    use_action::UseStep,
    world::{RemeshChunks, Voxels},
};
use defaria_core::{
    content::{FULL_FLUID, block, fixture},
    inventory::{ItemStack, player::new_player},
    player::SIZE,
    testing::{chunk_app, insert_chunk, test_content},
    use_action::{UseActionPlugin, UseSystems},
    world::{Chunk, ChunkCoord, VoxelBlock},
};
use defaria_server::block_edit::{BlockEditPlugin, Placed};
use defaria_server::{
    mining::MiningPlugin,
    script::{
        BlockUsed, ItemUsed, ScriptIndex,
        using::{use_scripted_block, use_scripted_item},
    },
};
use std::time::Duration;

/// Two chunks side by side along X, a camera locked in front of them,
/// and the edit, mining and remesh systems; no rendering.
fn app() -> (App, Entity, Entity) {
    let content = fixture().clone();
    let (_, hotbar) = new_player(&content);
    let (mut app, left, right) = app_with(content, hotbar);
    let mut chunk = app.world_mut().get_mut::<Chunk>(left).unwrap();
    // A wall at x = 14..=15 of the left chunk, on the chunk border.
    for y in 0..4 {
        chunk.set(15, y, 5, block("stone"));
    }
    chunk.set(14, 1, 5, block("soil"));
    let mut chunk = app.world_mut().get_mut::<Chunk>(right).unwrap();
    chunk.set(0, 1, 5, block("stone"));
    // Meshes the new chunks and lets their change ticks pass.
    finish_meshing(&mut app);
    (app, left, right)
}

/// The player's hotbar and active slot.
fn player(app: &mut App) -> (Hotbar, ActiveSlot) {
    let mut players = app
        .world_mut()
        .query_filtered::<(&Hotbar, &ActiveSlot), With<LocalPlayer>>();
    let (hotbar, active) = players.single(app.world()).unwrap();
    (hotbar.clone(), *active)
}

fn set_hotbar(app: &mut App, hotbar: Hotbar) {
    let mut players = app
        .world_mut()
        .query_filtered::<&mut Hotbar, With<LocalPlayer>>();
    *players.single_mut(app.world_mut()).unwrap() = hotbar;
}

/// [`app`] with `content`, the player's hotbar `hotbar`, and both
/// chunks empty.
fn app_with(content: Content, hotbar: Hotbar) -> (App, Entity, Entity) {
    let mut app = chunk_app(content, Duration::from_millis(50));
    app.add_plugins((
        AssetPlugin::default(),
        BlockEditPlugin,
        MiningPlugin,
        MiningInputPlugin,
        UseActionPlugin,
        UseInputPlugin,
    ))
    .init_asset::<Mesh>()
    .init_resource::<ModelFaces>()
    .init_resource::<crate::lighting::placed::Tints>()
    .insert_resource(BlockMaterial::unloaded(Handle::default()))
    .init_resource::<ButtonInput<KeyCode>>()
    .init_resource::<ButtonInput<MouseButton>>()
    .add_message::<BlockUsed>()
    .add_message::<ItemUsed>()
    .add_systems(
        Update,
        (
            select_with_keys.before(UseSystems).before(RemeshChunks),
            (
                update_model_faces,
                remesh_changed_chunks,
                apply_finished_meshes,
            )
                .chain()
                .in_set(RemeshChunks),
        ),
    );
    app.world_mut().spawn((
        Window::default(),
        CursorOptions {
            grab_mode: CursorGrabMode::Locked,
            ..default()
        },
        PrimaryWindow,
    ));
    let mut chunks = [Entity::PLACEHOLDER; 2];
    for (i, coord) in [IVec3::ZERO, IVec3::X].into_iter().enumerate() {
        chunks[i] = insert_chunk(&mut app, coord, Chunk::default());
    }
    // Looking along +X at block (14, 1, 5) from three blocks away.
    app.world_mut()
        .spawn((
            defaria_core::player::tests::local_player_at(
                Transform::from_xyz(11.5, 1.5, 5.5).looking_to(Vec3::X, Vec3::Y),
            ),
            Inventory::new(),
            hotbar,
            ActiveSlot::default(),
        ))
        // Just eyes: a body would be in the way of blocks placed close by.
        .remove::<Body>();
    (app, chunks[0], chunks[1])
}

fn voxel(app: &App, chunk: Entity, x: usize, y: usize, z: usize) -> BlockState {
    app.world().get::<Chunk>(chunk).unwrap().get(x, y, z)
}

/// The voxel's block: its state, or its two halves.
fn block_at(app: &App, chunk: Entity, x: i32, y: i32, z: i32) -> VoxelBlock {
    let chunk = app.world().get::<Chunk>(chunk).unwrap();
    chunk.block_at(IVec3::new(x, y, z))
}

/// How much fluid the voxel holds.
fn fluid(app: &App, chunk: Entity, x: i32, y: i32, z: i32) -> u16 {
    let chunk = app.world().get::<Chunk>(chunk).unwrap();
    chunk.fluid_amount_at(IVec3::new(x, y, z))
}

fn mesh(app: &App, chunk: Entity) -> Option<AssetId<Mesh>> {
    app.world().get::<Mesh3d>(chunk).map(|mesh| mesh.id())
}

fn vertices(app: &App, chunk: Entity) -> usize {
    let id = mesh(app, chunk).expect("chunk has a mesh");
    let meshes = app.world().resource::<Assets<Mesh>>();
    meshes.get(id).unwrap().count_vertices()
}

fn look_at(app: &mut App, from: Vec3, dir: Vec3) {
    defaria_core::player::tests::put_local_eyes(
        app,
        Transform::from_translation(from).looking_to(dir, Vec3::Y),
    );
}

fn click(app: &mut App, button: MouseButton) {
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.release_all();
    mouse.clear();
    mouse.press(button);
    app.update();
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.release(button);
    mouse.clear();
}

/// The block under the crosshair.
fn aimed(app: &mut App) -> Option<defaria_core::mining::Aimed> {
    let eyes = defaria_core::player::tests::local_eyes(app);
    app.world_mut()
        .run_system_cached_with(
            |eyes: In<Transform>, content: Res<Content>, voxels: Voxels| {
                defaria_core::mining::aim(&content, &eyes.0.into(), &voxels)
            },
            eyes,
        )
        .unwrap()
}

/// Puts the best tool for the block under the crosshair in hand, in the
/// last slot, and returns the slot that was.
fn take_its_tool(app: &mut App) -> ActiveSlot {
    let item = aimed(app)
        .and_then(|aimed| fixture().state(aimed.state).tool.as_ref())
        .map(|tool| {
            fixture()
                .default_item(&format!("fixture:{}", tool.kind))
                .unwrap()
        });
    let (mut hotbar, before) = player(app);
    hotbar.assign(8, item);
    set_hotbar(app, hotbar);
    set_active(app, ActiveSlot(8));
    before
}

fn set_active(app: &mut App, active: ActiveSlot) {
    let mut slots = app
        .world_mut()
        .query_filtered::<&mut ActiveSlot, With<LocalPlayer>>();
    *slots.single_mut(app.world_mut()).unwrap() = active;
}

/// Holds left click, with the tool it needs, until the targeted block
/// breaks.
fn mine_target(app: &mut App) {
    let before = take_its_tool(app);
    let target = aimed(app).expect("nothing to mine").pos;
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.release_all();
    mouse.clear();
    mouse.press(MouseButton::Left);
    for _ in 0..200 {
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        if world_voxel(app, target).is_air() {
            break;
        }
    }
    set_active(app, before);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    app.update();
}

fn press_key(app: &mut App, key: KeyCode) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.press(key);
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    keys.release(key);
    keys.clear();
}

#[test]
fn mining_breaks_the_targeted_block_and_remeshes() {
    let (mut app, left, _) = app();
    let before = mesh(&app, left);
    mine_target(&mut app);
    assert_eq!(voxel(&app, left, 14, 1, 5), BlockState::AIR);
    assert_eq!(voxel(&app, left, 15, 1, 5), block("stone"));
    assert_ne!(mesh(&app, left), before);
    // Again: the next block along is now the target.
    mine_target(&mut app);
    assert_eq!(voxel(&app, left, 15, 1, 5), BlockState::AIR);
}

#[test]
fn right_click_places_the_active_block_against_the_face() {
    let (mut app, left, _) = app();
    press_key(&mut app, KeyCode::Digit6);
    assert_eq!(player(&mut app).1, ActiveSlot(5));
    // Against the west face, so the log runs along X.
    let log = fixture().block("fixture:log").unwrap();
    let log = log.state(&[("axis", "x")]).unwrap();
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), log);
    // Placing again stacks toward the camera, but never into it.
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 12, 1, 5), log);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 11, 1, 5), BlockState::AIR);
}

#[test]
fn placing_on_a_fluid_keeps_the_water_below() {
    for (item, plant) in [
        ("floating_stone", BlockState::AIR),
        ("floating_stone", block("tuft")),
        ("stone", block("tuft")),
    ] {
        let (mut app, left, _) = app();
        let mut hotbar = player(&mut app).0;
        hotbar.assign(0, fixture().default_item(&format!("fixture:{item}")));
        set_hotbar(&mut app, hotbar);
        let mut chunk = app.world_mut().get_mut::<Chunk>(left).unwrap();
        chunk.set(12, 0, 5, block("soil"));
        chunk.set(12, 1, 5, plant);
        app.world_mut()
            .get_mut::<Chunk>(left)
            .unwrap()
            .fill_fluid_at(IVec3::new(12, 1, 5), block("water"));
        look_at(
            &mut app,
            Vec3::new(11.5, 4.0, 5.5),
            Vec3::new(1.0, -2.0, 0.0),
        );
        app.update();
        press_key(&mut app, KeyCode::Digit1);
        click(&mut app, MouseButton::Right);
        if item == "stone" {
            assert_eq!(voxel(&app, left, 12, 1, 5), block("stone"));
        } else {
            assert_eq!(voxel(&app, left, 12, 1, 5), plant);
            assert_eq!(voxel(&app, left, 12, 2, 5), block("stone"));
            assert_eq!(fluid(&app, left, 12, 1, 5), FULL_FLUID);
        }
    }
}

/// The crosshair passes through fluids to the block behind, and a
/// block placed against it into the fluid in the way, leaving no room
/// for any, deletes it; mining the block behind leaves the fluid alone.
#[test]
fn fluids_are_passed_through_and_replaced() {
    let (mut app, left, _) = app();
    let mut chunk = app.world_mut().get_mut::<Chunk>(left).unwrap();
    for x in 12..14 {
        chunk.fill_fluid_at(IVec3::new(x, 1, 5), block("water"));
    }
    chunk.fill_fluid_at(IVec3::new(13, 2, 5), block("lava"));
    app.update();
    assert!(
        target_shape(
            fixture(),
            block("water"),
            &defaria_core::content::Around::AIR
        )
        .is_empty()
    );
    assert!(
        target_shape(
            fixture(),
            block("lava"),
            &defaria_core::content::Around::AIR
        )
        .is_empty()
    );
    // The dirt behind the water is the target: placing goes into the
    // water against it.
    press_key(&mut app, KeyCode::Digit1);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), block("stone"));
    assert_eq!(fluid(&app, left, 13, 1, 5), 0, "stone leaves no room");
    assert_eq!(fluid(&app, left, 12, 1, 5), FULL_FLUID);
    mine_target(&mut app);
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);
    assert_eq!(fluid(&app, left, 12, 1, 5), FULL_FLUID);
}

/// A slab placed into water keeps the half of the water it leaves room
/// for, and the crosshair picks the slab, not the water; breaking it
/// leaves that water behind.
#[test]
fn a_slab_placed_in_water_keeps_its_share() {
    let (mut app, left, _) = app();
    let mut chunk = app.world_mut().get_mut::<Chunk>(left).unwrap();
    chunk.fill_fluid_at(IVec3::new(13, 1, 5), block("water"));
    app.update();
    let mut hotbar = player(&mut app).0;
    hotbar.assign(0, fixture().default_item("fixture:slab(fixture:stone)"));
    set_hotbar(&mut app, hotbar);
    press_key(&mut app, KeyCode::Digit1);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), block("slab(stone)"));
    assert_eq!(fluid(&app, left, 13, 1, 5), FULL_FLUID / 2);
    mine_target(&mut app);
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);
    assert_eq!(fluid(&app, left, 13, 1, 5), FULL_FLUID / 2, "left behind");
}

/// A log placed against each face of a block runs along that face's
/// axis, whichever way you came at it.
#[test]
fn logs_placed_against_each_face_run_along_it() {
    let (mut app, left, _) = app();
    let target = IVec3::new(7, 7, 10);
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(7, 7, 10, block("stone"));
    press_key(&mut app, KeyCode::Digit6);
    let log = fixture().block("fixture:log").unwrap();
    for face in Direction::ALL {
        let normal = face.normal();
        let axis = face.axis_name();
        // Three blocks out from the face, looking back at it, a little
        // off center so the view isn't straight along the axis.
        let from = (target + normal * 3).as_vec3() + Vec3::splat(0.5);
        let dir = (target.as_vec3() + Vec3::new(0.6, 0.55, 0.45) - from).normalize();
        let up = if normal.y == 0 { Vec3::Y } else { Vec3::Z };
        defaria_core::player::tests::put_local_eyes(
            &mut app,
            Transform::from_translation(from).looking_to(dir, up),
        );
        click(&mut app, MouseButton::Right);
        let pos = (target + normal).as_uvec3();
        let placed = voxel(&app, left, pos.x as usize, pos.y as usize, pos.z as usize);
        assert_eq!(placed, log.state(&[("axis", axis)]).unwrap(), "{face:?}");
    }
}

/// Placing through a click tells a face from its opposite, and reads
/// the view the way the camera looks: a half placed on top of a block
/// is its bottom half and one placed underneath its top, and a block
/// facing the way you look faces west when you look mostly west.
#[test]
fn placing_reads_the_clicked_face_and_the_view() {
    let content = test_content(&[
        ("models/m.json5", "{ faces: [] }"),
        ("blocks/base.json5", r#"{ model: "m" }"#),
        (
            "blocks/half.json5",
            r#"{ model: "m", properties: { half: {
                values: ["bottom", "top"],
                place: { from: "face", values: { up: "bottom", down: "top" } },
            } } }"#,
        ),
        (
            "blocks/facing.json5",
            r#"{ model: "m", properties: { facing: {
                values: ["north", "south", "east", "west"], place: "look",
            } } }"#,
        ),
    ]);
    let half = content.block("test:half").unwrap();
    let facing = content.block("test:facing").unwrap();
    let expect = [
        // From above, looking down onto its top.
        (
            "test:half",
            Vec3::new(8.5, 10.5, 8.5),
            Vec3::new(8.6, 9.0, 8.4),
            IVec3::new(8, 9, 8),
            half.state(&[("half", "bottom")]).unwrap(),
        ),
        // From below, looking up at its underside.
        (
            "test:half",
            Vec3::new(8.5, 6.5, 8.5),
            Vec3::new(8.4, 8.0, 8.6),
            IVec3::new(8, 7, 8),
            half.state(&[("half", "top")]).unwrap(),
        ),
        // Onto its top from the east, looking mostly west and down.
        (
            "test:facing",
            Vec3::new(10.5, 9.6, 8.5),
            Vec3::new(8.5, 9.0, 8.4),
            IVec3::new(8, 9, 8),
            facing.state(&[("facing", "west")]).unwrap(),
        ),
    ];
    for (item, from, at, pos, state) in expect {
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, content.default_item(item));
        let (mut app, entity, _) = app_with(content.clone(), hotbar);
        app.world_mut().get_mut::<Chunk>(entity).unwrap().set(
            8,
            8,
            8,
            content.default_state("test:base").unwrap(),
        );
        look_at(&mut app, from, (at - from).normalize());
        click(&mut app, MouseButton::Right);
        let p = pos.as_uvec3();
        let placed = voxel(&app, entity, p.x as usize, p.y as usize, p.z as usize);
        assert_eq!(placed, state, "{item} from {from}");
    }
}

/// A block resting on the side its `on` says is placed against a solid
/// face (a wall's side, a ceiling) and not against what doesn't cover
/// its face; placed into a plant from its side, it lies on what the
/// plant stands on.
#[test]
fn blocks_rest_on_the_face_they_are_placed_against() {
    let content = test_content(&[
        ("models/m.json5", "{ faces: [] }"),
        (
            "models/solid.json5",
            r#"{ faces: [], occludes: ["up", "down", "north", "south", "east", "west"] }"#,
        ),
        ("blocks/wall.json5", r#"{ model: "solid" }"#),
        ("blocks/tuft.json5", r#"{ model: "m", replaceable: true }"#),
        (
            "blocks/lamp.json5",
            r#"{ model: "m",
                 properties: { on: {
                     values: ["down", "up", "north", "south", "east", "west"],
                     place: { from: "face", values: {
                         up: "down", down: "up", north: "south", south: "north", east: "west", west: "east",
                     } },
                 } },
                 support: { side: "{on}", solid: true } }"#,
        ),
    ]);
    let lamp = |on: &str| content.block_state("test:lamp", &[("on", on)]).unwrap();
    let wall = content.default_state("test:wall").unwrap();
    let mut hotbar = Hotbar::default();
    hotbar.assign(0, content.default_item("test:lamp"));
    let (mut app, entity, _) = app_with(content.clone(), hotbar);
    let set = |app: &mut App, x, y, z, state| {
        app.world_mut()
            .get_mut::<Chunk>(entity)
            .unwrap()
            .set(x, y, z, state);
    };
    set(&mut app, 8, 8, 8, wall);
    set(
        &mut app,
        8,
        9,
        8,
        content.default_state("test:tuft").unwrap(),
    );
    let place = |app: &mut App, from: Vec3, at: Vec3| {
        look_at(app, from, (at - from).normalize());
        click(app, MouseButton::Right);
    };
    // Against the wall's south side, with nothing under it.
    place(
        &mut app,
        Vec3::new(8.5, 8.5, 10.5),
        Vec3::new(8.5, 8.5, 9.0),
    );
    assert_eq!(voxel(&app, entity, 8, 8, 9), lamp("north"));
    // Under the wall, hanging from it.
    place(&mut app, Vec3::new(8.5, 6.5, 8.5), Vec3::new(8.5, 8.0, 8.5));
    assert_eq!(voxel(&app, entity, 8, 7, 8), lamp("up"));
    // Against that hanging lamp's south side: it covers nothing.
    place(
        &mut app,
        Vec3::new(8.5, 7.5, 10.5),
        Vec3::new(8.5, 7.5, 9.0),
    );
    assert_eq!(voxel(&app, entity, 8, 7, 9), BlockState::AIR);
    // Into the tuft on the wall, from its east side: on the wall's top.
    place(
        &mut app,
        Vec3::new(10.5, 9.5, 8.5),
        Vec3::new(9.0, 9.5, 8.5),
    );
    assert_eq!(voxel(&app, entity, 8, 9, 8), lamp("down"));
}

/// A block isn't placed where it would overlap a body, such as the
/// player standing there, but a slab fits under one floating above it.
#[test]
fn blocks_arent_placed_into_bodies() {
    let (mut app, left, _) = app();
    let body = app
        .world_mut()
        .spawn(Body::new(DVec3::new(13.5, 1.0, 5.5), SIZE, 0.6))
        .id();
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);
    // Raised half a block, a slab fits under it, but a block doesn't:
    // placed on the floor, from above.
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(13, 0, 5, block("stone"));
    app.world_mut().get_mut::<Body>(body).unwrap().position.y = 1.5;
    let from = Vec3::new(13.5, 3.4, 5.5);
    look_at(&mut app, from, Vec3::new(0.01, -1.0, 0.02).normalize());
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);
    press_key(&mut app, KeyCode::Digit5);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), block("slab(stone)"));
    // Nor does its top half: that would go into the body too.
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), block("slab(stone)"));
}

/// A block with no collision (a torch) goes on the wall of the space the
/// player's in, at the eyes as at the feet, and stays bound by its
/// support. What anything could bump into stays out of the eyes, even
/// where it misses the body, and so does fluid.
#[test]
fn blocks_you_walk_through_go_in_the_space_youre_in() {
    let content = test_content(&[
        ("models/m.json5", "{ faces: [], collision: [] }"),
        // A thin plate on the north side, short of the body.
        (
            "models/plate.json5",
            "{ faces: [], collision: [{ from: [0, 0, 0], to: [1, 1, 0.0625] }] }",
        ),
        (
            "models/solid.json5",
            r#"{ faces: [], occludes: ["up", "down", "north", "south", "east", "west"] }"#,
        ),
        ("blocks/wall.json5", r#"{ model: "solid" }"#),
        ("blocks/post.json5", r#"{ model: "m" }"#),
        ("blocks/plate.json5", r#"{ model: "plate" }"#),
        // Its only collision is a part its neighbours draw.
        (
            "blocks/vine.json5",
            r#"{ model: "m",
                 parts: [{ model: "plate", next: { north: { block: "wall" } } }] }"#,
        ),
        (
            "blocks/torch.json5",
            r#"{ model: "m",
                 properties: { on: {
                     values: ["down", "north", "south", "east", "west"],
                     place: { from: "face", values: {
                         up: "down", north: "south", south: "north", east: "west", west: "east",
                     } },
                 } },
                 support: { side: "{on}", solid: true } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let state = |id: &str| content.default_state(id).unwrap();
    let torch = content
        .block_state("test:torch", &[("on", "north")])
        .unwrap();
    // Standing against a wall two blocks high, eyes in the upper voxel.
    let eyes = Vec3::new(8.5, 8.56, 9.45);
    let place = |id: &str, wall: &str, at: Vec3| {
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, content.default_item(id));
        let (mut app, entity, _) = app_with(content.clone(), hotbar);
        let mut chunk = app.world_mut().get_mut::<Chunk>(entity).unwrap();
        chunk.set(8, 7, 8, state(wall));
        chunk.set(8, 8, 8, state(wall));
        let feet = eyes.as_dvec3() - DVec3::Y * defaria_core::player::EYE_HEIGHT;
        app.world_mut().spawn(Body::new(feet, SIZE, 0.6));
        look_at(&mut app, eyes, (at - eyes).normalize());
        click(&mut app, MouseButton::Right);
        // The feet's voxel, then the eyes': the block and any fluid.
        [7, 8].map(|y| {
            (
                voxel(&app, entity, 8, y as usize, 9),
                fluid(&app, entity, 8, y, 9),
            )
        })
    };
    let level = Vec3::new(8.5, 8.5, 9.0);
    let low = Vec3::new(8.5, 7.5, 9.0);
    let air = (BlockState::AIR, 0);
    let torch = (torch, 0);
    assert_eq!(place("test:torch", "test:wall", level), [air, torch]);
    assert_eq!(place("test:torch", "test:wall", low), [torch, air]);
    // A post isn't solid enough to hold it.
    assert_eq!(place("test:torch", "test:post", level), [air, air]);
    // The plate misses the body, so only the eyes keep it out.
    let plate = (state("test:plate"), 0);
    assert_eq!(place("test:plate", "test:wall", low), [plate, air]);
    let water = (BlockState::AIR, FULL_FLUID);
    assert_eq!(place("fixture:water", "test:wall", low), [water, air]);
    for id in ["test:plate", "test:vine", "fixture:stone", "fixture:water"] {
        assert!(content.default_item(id).is_some(), "{id}");
        assert_eq!(place(id, "test:wall", level), [air, air], "{id}");
    }
}

use defaria_core::content::slab;

/// Puts the item `id` in the first hotbar slot and in hand.
fn hold(app: &mut App, id: &str) {
    let mut hotbar = player(app).0;
    hotbar.assign(0, fixture().default_item(id));
    set_hotbar(app, hotbar);
    press_key(app, KeyCode::Digit1);
}

/// Holds left click, with the tool it needs, until the voxel at `pos`
/// changes.
fn mine_until_changed(app: &mut App, pos: IVec3) {
    let slot = take_its_tool(app);
    let before = world_voxel(app, pos);
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.release_all();
    mouse.clear();
    mouse.press(MouseButton::Left);
    for _ in 0..200 {
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        if world_voxel(app, pos) != before {
            break;
        }
    }
    assert_ne!(world_voxel(app, pos), before, "{pos} didn't change");
    set_active(app, slot);
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    app.update();
}

/// A slab takes the half of its voxel nearest the click: on top of a
/// block it's a bottom half, under one a top half, and on a block's
/// side the half clicked. A vertical slab stands against the block
/// whose side is clicked, wherever on it, and on a floor or a ceiling
/// takes the half clicked.
#[test]
fn slabs_take_the_half_nearest_the_click() {
    let (mut app, left, _) = app();
    let target = IVec3::new(7, 7, 10);
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(7, 7, 10, block("stone"));
    // Places `item` with a click at `aim` on the target's `face` (in
    // the target's coordinates), from three blocks out, and clears it.
    let place = |app: &mut App, item: &str, face: Direction, aim: Vec3| {
        hold(app, item);
        let normal = face.normal();
        let from = (target + normal * 3).as_vec3() + Vec3::new(0.45, 0.5, 0.55);
        let dir = (target.as_vec3() + aim - from).normalize();
        let up = if normal.y == 0 { Vec3::Y } else { Vec3::Z };
        defaria_core::player::tests::put_local_eyes(
            app,
            Transform::from_translation(from).looking_to(dir, up),
        );
        click(app, MouseButton::Right);
        let pos = (target + normal).as_uvec3();
        let (x, y, z) = (pos.x as usize, pos.y as usize, pos.z as usize);
        let placed = voxel(app, left, x, y, z);
        app.world_mut()
            .get_mut::<Chunk>(left)
            .unwrap()
            .set(x, y, z, BlockState::AIR);
        placed
    };
    for (face, aim, half, vertical) in [
        (Direction::Up, Vec3::new(0.5, 1.0, 0.2), "bottom", "north"),
        (Direction::Up, Vec3::new(0.8, 1.0, 0.6), "bottom", "east"),
        (Direction::Down, Vec3::new(0.5, 0.0, 0.85), "top", "south"),
        (Direction::Down, Vec3::new(0.1, 0.0, 0.5), "top", "west"),
        (Direction::North, Vec3::new(0.2, 0.8, 0.0), "top", "south"),
        (
            Direction::North,
            Vec3::new(0.9, 0.2, 0.0),
            "bottom",
            "south",
        ),
        (
            Direction::South,
            Vec3::new(0.5, 0.3, 1.0),
            "bottom",
            "north",
        ),
        (Direction::East, Vec3::new(1.0, 0.7, 0.1), "top", "west"),
        (Direction::West, Vec3::new(0.0, 0.1, 0.5), "bottom", "east"),
    ] {
        let placed = place(&mut app, "fixture:slab(fixture:stone)", face, aim);
        assert_eq!(placed, slab("slab(stone)", half), "{face:?} at {aim}");
        let placed = place(&mut app, "fixture:vertical_slab(fixture:stone)", face, aim);
        assert_eq!(
            placed,
            slab("vertical_slab(stone)", vertical),
            "{face:?} at {aim}"
        );
    }
}

/// Clicking the open side of a slab with another slab in hand fills
/// its other half, with the slab in hand, making one voxel of two
/// halves of different blocks. Mining it breaks the half under the
/// crosshair, leaving the other.
#[test]
fn a_slab_placed_on_a_slabs_open_side_fills_its_other_half() {
    let (mut app, left, _) = app();
    let content = fixture();
    let pos = IVec3::new(13, 1, 5);
    // From the west, against the dirt's west face: a vertical slab
    // standing against it.
    hold(&mut app, "fixture:vertical_slab(fixture:stone)");
    click(&mut app, MouseButton::Right);
    let stone = slab("vertical_slab(stone)", "east");
    assert_eq!(voxel(&app, left, 13, 1, 5), stone);
    // A slab doesn't fit its open side: it goes in front, as against
    // any block.
    hold(&mut app, "fixture:slab(fixture:planks)");
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), stone);
    assert_eq!(voxel(&app, left, 12, 1, 5), block("slab(planks)"));
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(12, 1, 5, BlockState::AIR);
    // A vertical planks slab does.
    hold(&mut app, "fixture:vertical_slab(fixture:planks)");
    click(&mut app, MouseButton::Right);
    let both = content
        .combine(slab("vertical_slab(planks)", "west"), stone)
        .unwrap();
    assert_eq!(block_at(&app, left, 13, 1, 5), both);
    assert_eq!(voxel(&app, left, 12, 1, 5), BlockState::AIR);
    // The planks half is the one in front.
    mine_until_changed(&mut app, pos);
    assert_eq!(voxel(&app, left, 13, 1, 5), stone);
    mine_until_changed(&mut app, pos);
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);

    // A bottom slab on the floor, filled from above.
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(13, 0, 5, block("stone"));
    let from = Vec3::new(13.5, 3.5, 5.5);
    look_at(&mut app, from, Vec3::new(0.01, -1.0, 0.02).normalize());
    hold(&mut app, "fixture:slab(fixture:stone)");
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), slab("slab(stone)", "bottom"));
    hold(&mut app, "fixture:slab(fixture:thatch)");
    click(&mut app, MouseButton::Right);
    let both = content
        .combine(slab("slab(stone)", "bottom"), slab("slab(thatch)", "top"))
        .unwrap();
    assert_eq!(block_at(&app, left, 13, 1, 5), both);
    // Full now, so the next goes on top, as on any block.
    click(&mut app, MouseButton::Right);
    assert_eq!(block_at(&app, left, 13, 1, 5), both);
    assert_eq!(voxel(&app, left, 13, 2, 5), slab("slab(thatch)", "bottom"));
}

/// Clicking a side of a half that it covers places beside it, as
/// against any block: a slab clicked on its side gets a slab next to
/// it, and a vertical slab clicked on its top gets one on top.
#[test]
fn clicking_a_halfs_covered_side_places_beside_it() {
    let (mut app, left, _) = app();
    let bottom = slab("slab(stone)", "bottom");
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(13, 1, 5, bottom);
    look_at(&mut app, Vec3::new(11.5, 1.25, 5.5), Vec3::X);
    hold(&mut app, "fixture:slab(fixture:stone)");
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), bottom);
    assert_eq!(voxel(&app, left, 12, 1, 5), bottom);

    let east = slab("vertical_slab(stone)", "east");
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(13, 1, 5, east);
    look_at(
        &mut app,
        Vec3::new(13.75, 3.5, 5.5),
        Vec3::new(0.01, -1.0, 0.02).normalize(),
    );
    hold(&mut app, "fixture:vertical_slab(fixture:stone)");
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), east);
    // On its top, a floor: in the half clicked, the east.
    assert_eq!(
        voxel(&app, left, 13, 2, 5),
        slab("vertical_slab(stone)", "east")
    );
}

/// A vertical slab placed into a plant from above stands at the side of
/// its voxel you look toward, as there's no side of it you click.
#[test]
fn a_vertical_slab_on_a_plant_faces_the_view() {
    let (mut app, left, _) = app();
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(13, 2, 5, block("tuft"));
    hold(&mut app, "fixture:vertical_slab(fixture:stone)");
    for (from, half) in [
        (Vec3::new(13.5, 4.5, 6.6), "north"),
        (Vec3::new(13.5, 4.5, 4.4), "south"),
        (Vec3::new(14.6, 4.5, 5.5), "west"),
    ] {
        let dir = (Vec3::new(13.5, 2.4, 5.5) - from).normalize();
        look_at(&mut app, from, dir);
        click(&mut app, MouseButton::Right);
        assert_eq!(
            voxel(&app, left, 13, 2, 5),
            slab("vertical_slab(stone)", half),
            "from {from}"
        );
        app.world_mut()
            .get_mut::<Chunk>(left)
            .unwrap()
            .set(13, 2, 5, block("tuft"));
    }
}

/// Aiming over a slab's open half at a plant beyond it builds over the
/// plant, as without the slab, rather than filling the slab.
#[test]
fn a_plant_past_a_half_is_built_over() {
    let (mut app, left, _) = app();
    let bottom = slab("slab(stone)", "bottom");
    let mut chunk = app.world_mut().get_mut::<Chunk>(left).unwrap();
    chunk.set(13, 2, 5, bottom);
    chunk.set(14, 2, 5, block("tuft"));
    look_at(&mut app, Vec3::new(11.5, 2.75, 5.5), Vec3::X);
    hold(&mut app, "fixture:slab(fixture:stone)");
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 2, 5), bottom);
    assert_eq!(voxel(&app, left, 14, 2, 5), bottom);
}

/// Placing against a face with a half just in front of it fills that
/// half's other side: aiming under a top slab at the wall behind it
/// puts a bottom half under it.
#[test]
fn placing_into_a_voxel_with_a_half_fills_the_rest() {
    let (mut app, left, _) = app();
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(13, 1, 5, slab("slab(stone)", "top"));
    let from = Vec3::new(11.5, 1.25, 5.5);
    look_at(&mut app, from, Vec3::X);
    hold(&mut app, "fixture:slab(fixture:planks)");
    click(&mut app, MouseButton::Right);
    let both = fixture()
        .combine(slab("slab(planks)", "bottom"), slab("slab(stone)", "top"))
        .unwrap();
    assert_eq!(block_at(&app, left, 13, 1, 5), both);
    // A full block in hand fills nothing.
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(13, 1, 5, slab("slab(stone)", "top"));
    press_key(&mut app, KeyCode::Digit2);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), slab("slab(stone)", "top"));
}

/// A plant is only placed on a block that supports it: a dead bush
/// isn't placed on dirt, and in survival isn't used up; a daisy is.
#[test]
fn plants_are_placed_only_where_they_stand() {
    let (mut app, left, _) = app();
    let content = fixture();
    let [bush, daisy] =
        ["fixture:dead_bush", "fixture:daisy"].map(|id| content.default_item(id).unwrap());
    let mut players = app
        .world_mut()
        .query_filtered::<(Entity, &mut Inventory), With<LocalPlayer>>();
    let (owner, mut inventory) = players.single_mut(app.world_mut()).unwrap();
    inventory.add(content, defaria_core::inventory::ItemStack::new(bush, 1));
    inventory.add(content, defaria_core::inventory::ItemStack::new(daisy, 1));
    app.world_mut().entity_mut(owner).insert(GameMode::Survival);
    // Over the dirt at (14, 1, 5), looking down.
    look_at(&mut app, Vec3::new(14.5, 3.5, 5.5), Vec3::NEG_Y);
    let mut hotbar = player(&mut app).0;
    hotbar.assign(0, Some(bush));
    hotbar.assign(1, Some(daisy));
    set_hotbar(&mut app, hotbar);
    press_key(&mut app, KeyCode::Digit1);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 14, 2, 5), BlockState::AIR);
    let inventory = app.world().get::<Inventory>(owner).unwrap();
    assert_eq!(inventory.count(bush), 1);
    press_key(&mut app, KeyCode::Digit2);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 14, 2, 5), block("daisy"));
    let inventory = app.world().get::<Inventory>(owner).unwrap();
    assert_eq!(inventory.count(daisy), 0);
}

/// A wire is placed against a solid face, lying on it, and not against
/// another wire, which has none: nothing is placed and none used up.
#[test]
fn wires_are_placed_only_against_solid_faces() {
    let (mut app, left, _) = app();
    let owner = survival_with(&mut app, &["fixture:wire"]);
    let item = fixture().default_item("fixture:wire").unwrap();
    app.world_mut()
        .get_mut::<Inventory>(owner)
        .unwrap()
        .add(fixture(), defaria_core::inventory::ItemStack::new(item, 1));
    let wire = fixture()
        .block_state("fixture:wire", &[("on", "down")])
        .unwrap();
    app.init_resource::<PlacedSeen>()
        .add_systems(Last, see_placed);
    // Down onto the dirt at (14, 1, 5), from high enough that the player
    // doesn't stand in the wire's voxel: on it.
    look_at(&mut app, Vec3::new(14.5, 5.5, 5.5), Vec3::NEG_Y);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 14, 2, 5), wire);
    assert_eq!(count(&app, owner, "fixture:wire"), 1);
    // Down onto that wire: nothing.
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 14, 3, 5), BlockState::AIR);
    assert_eq!(count(&app, owner, "fixture:wire"), 1);
    // At the stone wall's west side, above it: on the wall.
    look_at(&mut app, Vec3::new(13.5, 3.5, 5.5), Vec3::X);
    click(&mut app, MouseButton::Right);
    let on_wall = fixture()
        .block_state("fixture:wire", &[("on", "east")])
        .unwrap();
    assert_eq!(voxel(&app, left, 14, 3, 5), on_wall);
    assert_eq!(count(&app, owner, "fixture:wire"), 0);
    // Quests and scripts are told of the voxels filled, not those the
    // crosshair was on.
    let placed = |y, block| Placed {
        player: owner,
        pos: IVec3::new(14, y, 5),
        block,
    };
    assert_eq!(
        app.world().resource::<PlacedSeen>().0,
        [placed(2, wire), placed(3, on_wall)]
    );
}

/// The player in survival, with `items` in the inventory and on the
/// hotbar from its first slot, the first in hand. The player's entity.
fn survival_with(app: &mut App, items: &[&str]) -> Entity {
    let content = fixture();
    let mut hotbar = player(app).0;
    let mut players = app
        .world_mut()
        .query_filtered::<(Entity, &mut Inventory), With<LocalPlayer>>();
    let (owner, mut inventory) = players.single_mut(app.world_mut()).unwrap();
    for (slot, id) in items.iter().enumerate() {
        let item = content.default_item(id).unwrap();
        inventory.add(content, defaria_core::inventory::ItemStack::new(item, 1));
        hotbar.assign(slot, Some(item));
    }
    app.world_mut().entity_mut(owner).insert(GameMode::Survival);
    set_hotbar(app, hotbar);
    press_key(app, KeyCode::Digit1);
    owner
}

fn count(app: &App, owner: Entity, id: &str) -> u32 {
    let item = fixture().default_item(id).unwrap();
    app.world().get::<Inventory>(owner).unwrap().count(item)
}

/// Every [`Placed`] the server's placing has sent.
#[derive(Resource, Default)]
struct PlacedSeen(Vec<Placed>);

fn see_placed(mut placed: MessageReader<Placed>, mut seen: ResMut<PlacedSeen>) {
    seen.0.extend(placed.read().copied());
}

/// In survival, filling a half uses up the slab placed and gives
/// nothing back; with no slab, nothing is filled.
#[test]
fn filling_a_half_in_survival_uses_up_the_slab_and_gives_nothing() {
    let (mut app, left, _) = app();
    let bottom = slab("slab(stone)", "bottom");
    let set = |app: &mut App, state| {
        app.world_mut()
            .get_mut::<Chunk>(left)
            .unwrap()
            .set(13, 1, 5, state);
    };
    set(&mut app, bottom);
    app.init_resource::<PlacedSeen>()
        .add_systems(Last, see_placed);
    let owner = survival_with(&mut app, &["fixture:slab(fixture:thatch)"]);
    look_at(
        &mut app,
        Vec3::new(13.5, 3.5, 5.5),
        Vec3::new(0.01, -1.0, 0.02).normalize(),
    );
    click(&mut app, MouseButton::Right);
    // What quests and scripts are told: the half added, not both.
    assert_eq!(
        app.world().resource::<PlacedSeen>().0,
        [Placed {
            player: owner,
            pos: IVec3::new(13, 1, 5),
            block: slab("slab(thatch)", "top"),
        }]
    );
    let both = fixture()
        .combine(bottom, slab("slab(thatch)", "top"))
        .unwrap();
    assert_eq!(block_at(&app, left, 13, 1, 5), both);
    assert_eq!(count(&app, owner, "fixture:slab(fixture:thatch)"), 0);
    assert_eq!(count(&app, owner, "fixture:slab(fixture:stone)"), 0);
    // None left: nothing happens.
    set(&mut app, bottom);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), bottom);
}

/// Filling the open half of a slab in water leaves no room for the
/// water, which is pushed out of the voxel.
#[test]
fn filling_a_slab_in_water_pushes_the_water_out() {
    let (mut app, left, _) = app();
    let bottom = slab("slab(stone)", "bottom");
    let mut chunk = app.world_mut().get_mut::<Chunk>(left).unwrap();
    chunk.set(13, 1, 5, bottom);
    chunk.set_fluid_at(
        IVec3::new(13, 1, 5),
        defaria_core::world::VoxelFluid::of(block("water"), FULL_FLUID / 2),
        FULL_FLUID / 2,
    );
    assert_eq!(fluid(&app, left, 13, 1, 5), FULL_FLUID / 2);
    look_at(
        &mut app,
        Vec3::new(13.5, 3.5, 5.5),
        Vec3::new(0.01, -1.0, 0.02).normalize(),
    );
    hold(&mut app, "fixture:slab(fixture:planks)");
    click(&mut app, MouseButton::Right);
    let both = fixture()
        .combine(bottom, slab("slab(planks)", "top"))
        .unwrap();
    assert_eq!(block_at(&app, left, 13, 1, 5), both);
    assert_eq!(fluid(&app, left, 13, 1, 5), 0);
}

/// A tuft in front of the soil at (14, 1, 5), on a soil floor.
fn meadow(app: &mut App, left: Entity) {
    let mut chunk = app.world_mut().get_mut::<Chunk>(left).unwrap();
    for x in 12..15 {
        chunk.set(x, 0, 5, block("soil"));
    }
    chunk.set(13, 1, 5, block("tuft"));
}

/// A block placed against a plant goes into the plant's voxel instead
/// of in front of it, and in survival the plant's item goes into the
/// inventory.
#[test]
fn a_block_placed_against_a_plant_replaces_it() {
    let (mut app, left, _) = app();
    meadow(&mut app, left);
    let owner = survival_with(&mut app, &["fixture:stone"]);
    // Straight at the tuft's middle.
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), block("stone"));
    assert_eq!(voxel(&app, left, 12, 1, 5), BlockState::AIR);
    assert_eq!(count(&app, owner, "fixture:stone"), 0);
    assert_eq!(count(&app, owner, "fixture:tuft"), 1);
}

/// Aimed over a plant's small target, the crosshair picks the block
/// behind it, and a block placed against that goes where the plant
/// stands.
#[test]
fn a_block_placed_beside_another_replaces_the_plant_there() {
    let (mut app, left, _) = app();
    meadow(&mut app, left);
    look_at(&mut app, Vec3::new(11.5, 1.95, 5.5), Vec3::X);
    let mut voxels = bevy::ecs::system::SystemState::<(Res<Content>, Voxels)>::new(app.world_mut());
    let eyes = Transform::from_xyz(11.5, 1.95, 5.5).looking_to(Vec3::X, Vec3::Y);
    let (content, voxels) = voxels.get_mut(app.world_mut()).unwrap();
    let hit = crosshair_target(&eyes.into(), &content, &voxels).unwrap();
    assert_eq!(hit.block, IVec3::new(14, 1, 5), "past the tuft");
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), block("stone"));
    // In creative, building over it gives nothing.
    let mut inventories = app
        .world_mut()
        .query_filtered::<&Inventory, With<LocalPlayer>>();
    let inventory = inventories.single(app.world()).unwrap();
    assert!(inventory.is_empty(), "{inventory:?}");
}

/// A block that isn't replaceable stays: one placed against the soil
/// behind a slab isn't put over the slab, and uses nothing up.
#[test]
fn blocks_that_arent_replaceable_arent_placed_over() {
    let (mut app, left, _) = app();
    meadow(&mut app, left);
    let mut chunk = app.world_mut().get_mut::<Chunk>(left).unwrap();
    chunk.set(13, 1, 5, block("slab(stone)"));
    let owner = survival_with(&mut app, &["fixture:stone"]);
    // Over the slab, at the soil's face behind it.
    look_at(&mut app, Vec3::new(11.5, 1.95, 5.5), Vec3::X);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), block("slab(stone)"));
    assert_eq!(count(&app, owner, "fixture:stone"), 1, "nothing used up");
}

/// A plant placed against the same plant goes beside it, as against
/// any other block, so a row can be planted; a different plant
/// replaces it.
#[test]
fn the_same_plant_goes_beside_a_plant_and_another_replaces_it() {
    let (mut app, left, _) = app();
    meadow(&mut app, left);
    let owner = survival_with(&mut app, &["fixture:tuft", "fixture:daisy"]);
    // At the tuft's west side, from (11.5, 1.5, 5.5).
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), block("tuft"));
    assert_eq!(voxel(&app, left, 12, 1, 5), block("tuft"));
    assert_eq!(count(&app, owner, "fixture:tuft"), 0, "none harvested");
    // The daisy goes into the nearer tuft's voxel.
    press_key(&mut app, KeyCode::Digit2);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 12, 1, 5), block("daisy"));
    assert_eq!(voxel(&app, left, 11, 1, 5), BlockState::AIR);
    assert_eq!(count(&app, owner, "fixture:daisy"), 0);
    assert_eq!(count(&app, owner, "fixture:tuft"), 1);
}

/// A block placed into a plant takes its placed properties from the
/// plant's face that was hit: a log against a tuft's side lies along
/// X; one placed down onto a tuft stands up.
#[test]
fn a_block_placed_into_a_plant_faces_the_side_hit() {
    let (mut app, left, _) = app();
    meadow(&mut app, left);
    let log = fixture().block("fixture:log").unwrap();
    press_key(&mut app, KeyCode::Digit6);
    click(&mut app, MouseButton::Right);
    assert_eq!(
        voxel(&app, left, 13, 1, 5),
        log.state(&[("axis", "x")]).unwrap()
    );
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(12, 1, 5, block("tuft"));
    look_at(&mut app, Vec3::new(12.5, 3.5, 5.5), Vec3::NEG_Y);
    click(&mut app, MouseButton::Right);
    assert_eq!(
        voxel(&app, left, 12, 1, 5),
        log.state(&[("axis", "y")]).unwrap()
    );
}

/// An item that places no block (a tool, or an empty slot) does
/// nothing on right click.
#[test]
fn right_click_with_an_item_that_places_nothing_does_nothing() {
    let (mut app, left, _) = app();
    let pickaxe = fixture().default_item("fixture:pickaxe");
    let mut hotbar = player(&mut app).0;
    hotbar.assign(0, pickaxe);
    hotbar.assign(1, None);
    set_hotbar(&mut app, hotbar);
    click(&mut app, MouseButton::Right);
    press_key(&mut app, KeyCode::Digit2);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);
    assert_eq!(voxel(&app, left, 14, 1, 5), block("soil"));
}

/// [`app`] with the fixture's script index.
fn scripted_app() -> (App, Entity, Entity) {
    scripted(app(), fixture())
}

fn scripted(
    (mut app, left, right): (App, Entity, Entity),
    content: &Content,
) -> (App, Entity, Entity) {
    let ids: Vec<String> = fixture().mods.iter().map(|m| m.id.clone()).collect();
    use defaria_core::script::{ScriptRuntime, ScriptSettings, ScriptSources, Side};
    let runtime = ScriptRuntime::new(
        Side::Server,
        ScriptSources::read(
            &defaria_core::content::assets_dir().join(defaria_core::content::TEST_MODS_DIR),
            defaria_core::content::TEST_MODS_DIR,
            &ids,
        ),
        ScriptSettings::untimed(),
    );
    app.insert_resource(ScriptIndex::new(content, &runtime))
        .add_systems(
            Update,
            (
                use_scripted_block.in_set(UseStep::Block),
                use_scripted_item.in_set(UseStep::Item),
            ),
        );
    (app, left, right)
}

fn drain<M: Message>(app: &mut App) -> Vec<M> {
    app.world_mut()
        .resource_mut::<Messages<M>>()
        .drain()
        .collect()
}

/// Right click on a block whose script takes it uses it rather than
/// placing against it, even with an empty hand; sneaking with a block
/// in hand places.
#[test]
fn right_click_uses_a_scripted_block_instead_of_placing() {
    let (mut app, left, _) = scripted_app();
    let lamp = block("switch_lamp");
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(14, 1, 5, lamp);
    press_key(&mut app, KeyCode::Digit6);
    drain::<BlockUsed>(&mut app);
    click(&mut app, MouseButton::Right);
    let used = drain::<BlockUsed>(&mut app);
    assert_eq!(used.len(), 1);
    assert_eq!(used[0].pos, IVec3::new(14, 1, 5));
    let view = used[0].player.unwrap();
    assert_eq!(
        view.target,
        Some((IVec3::new(14, 1, 5), Some(Direction::West)))
    );
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);

    let mut hotbar = player(&mut app).0;
    let active = player(&mut app).1;
    hotbar.assign(active.0, None);
    set_hotbar(&mut app, hotbar);
    click(&mut app, MouseButton::Right);
    assert_eq!(drain::<BlockUsed>(&mut app).len(), 1);

    press_key(&mut app, KeyCode::Digit1);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::ShiftLeft);
    click(&mut app, MouseButton::Right);
    assert!(drain::<BlockUsed>(&mut app).is_empty());
    assert!(!voxel(&app, left, 13, 1, 5).is_air());
}

/// Right click with an item whose script has `on_use` uses the item.
#[test]
fn right_click_uses_a_scripted_item() {
    let (mut app, left, _) = scripted_app();
    let moss = fixture().default_item("fixture:moss");
    let mut hotbar = player(&mut app).0;
    hotbar.assign(0, moss);
    set_hotbar(&mut app, hotbar);
    press_key(&mut app, KeyCode::Digit1);
    click(&mut app, MouseButton::Right);
    let used = drain::<ItemUsed>(&mut app);
    assert_eq!(used.len(), 1);
    assert_eq!(Some(used[0].item), moss);
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);
}

/// A broken tool with a script isn't used, in survival.
#[test]
fn right_click_doesnt_use_a_broken_tool() {
    let content = test_content(&[(
        "items/trowel.json5",
        r#"{ texture: "fixture:moss", script: "fixture:moss", unique: true,
             tool: { kind: "shovel", damage: 1, durability: 10 } }"#,
    )]);
    let trowel = content.default_item("test:trowel").unwrap();
    let mut inventory = Inventory::new();
    inventory.add(&content, ItemStack::one(trowel));
    let mut hotbar = Hotbar::default();
    hotbar.bind(0, &inventory.entries()[0]);
    let (mut app, ..) = scripted(app_with(content.clone(), hotbar), &content);
    let copy = inventory.entries()[0].data.copy.unwrap();
    for (mode, wear, uses) in [
        (GameMode::Survival, 9999, 1),
        (GameMode::Survival, 10_000, 0),
        (GameMode::Creative, 10_000, 1),
    ] {
        inventory.copy_mut(copy).unwrap().data.wear = wear;
        let mut players = app
            .world_mut()
            .query_filtered::<Entity, With<LocalPlayer>>();
        let player = players.single(app.world()).unwrap();
        (app.world_mut().entity_mut(player)).insert((mode, inventory.clone()));
        press_key(&mut app, KeyCode::Digit1);
        click(&mut app, MouseButton::Right);
        assert_eq!(drain::<ItemUsed>(&mut app).len(), uses, "{mode:?}, {wear}");
    }
}

/// The left chunk's block at x = 0 faces -X, where there's no chunk.
#[test]
fn right_click_never_places_outside_the_world() {
    let (mut app, left, _) = app();
    app.world_mut()
        .get_mut::<Chunk>(left)
        .unwrap()
        .set(0, 1, 8, block("stone"));
    look_at(&mut app, Vec3::new(-2.5, 1.5, 8.5), Vec3::X);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 0, 1, 8), block("stone"));
    assert_eq!(voxel(&app, left, 1, 1, 8), BlockState::AIR);
}

#[test]
fn breaking_on_a_chunk_border_remeshes_the_neighbour() {
    let (mut app, left, right) = app();
    // The right chunk's lone block has its -X face against the left
    // chunk's wall, so it starts with 5 faces.
    assert_eq!(vertices(&app, right), 5 * 4);
    mine_target(&mut app);
    // Breaking (15, 1, 5) uncovers that face.
    mine_target(&mut app);
    assert_eq!(voxel(&app, left, 15, 1, 5), BlockState::AIR);
    assert_eq!(vertices(&app, right), 6 * 4);
}

/// The edit is at the right chunk's x = 0, so the chunk to its -X
/// remeshes, and with nothing left in it the right chunk has no mesh.
#[test]
fn breaking_the_last_block_of_a_chunk_removes_its_mesh() {
    let (mut app, left, right) = app();
    let before = vertices(&app, left);
    look_at(&mut app, Vec3::new(19.5, 1.5, 5.5), Vec3::NEG_X);
    mine_target(&mut app);
    assert_eq!(voxel(&app, right, 0, 1, 5), BlockState::AIR);
    assert_eq!(mesh(&app, right), None);
    // The wall's block at (15, 1, 5) shows its +X face now.
    assert_eq!(vertices(&app, left), before + 4);
}

#[test]
fn clicks_do_nothing_while_the_cursor_is_free() {
    let (mut app, left, _) = app();
    app.world_mut()
        .query::<&mut CursorOptions>()
        .single_mut(app.world_mut())
        .unwrap()
        .grab_mode = CursorGrabMode::None;
    click(&mut app, MouseButton::Left);
    click(&mut app, MouseButton::Right);
    assert_eq!(voxel(&app, left, 14, 1, 5), block("soil"));
    assert_eq!(voxel(&app, left, 13, 1, 5), BlockState::AIR);
}

/// The crosshair hides while a screen is open.
#[test]
fn the_crosshair_hides_while_a_screen_is_open() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<crate::ui::UiTheme>()
        .add_systems(Startup, spawn_crosshair)
        .add_systems(Update, show_crosshair);
    let shown = |app: &mut App| {
        let mut crosshairs = app
            .world_mut()
            .query_filtered::<&Visibility, With<Crosshair>>();
        *crosshairs.single(app.world()).unwrap() == Visibility::Inherited
    };
    app.update();
    assert!(shown(&mut app));
    let screen = app.world_mut().spawn(UiScreen).id();
    app.update();
    assert!(!shown(&mut app));
    app.world_mut().despawn(screen);
    app.update();
    assert!(shown(&mut app));
}

fn world_voxel(app: &mut App, pos: IVec3) -> BlockState {
    let (coord, local) = ChunkCoord::split(pos);
    let mut chunks = app.world_mut().query::<(&ChunkCoord, &Chunk)>();
    chunks
        .iter(app.world())
        .find(|(c, _)| **c == coord)
        .map_or(BlockState::AIR, |(_, chunk)| chunk.at(local))
}
