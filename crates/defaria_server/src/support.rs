//! Blocks that need support: plants stand on what their block's `support`
//! lists, and blocks hung on a side rest on what's there (see
//! `docs/modding.md`); they break when it goes.
//!
//! - Placing one is refused where the block on the side it rests on
//!   doesn't support it (in `block_edit`), so nothing is used up.
//! - After every edit ([`VoxelChanged`], from the player, scripts, fluids,
//!   a scenario's `fill`), the edited voxel and the six around it are
//!   checked, and every block whose state was updated in place and the
//!   six around it ([`PropertiesUpdated`]: a script's `set_state`, a machine
//!   turning on): a block there that needs support and doesn't have it
//!   is broken, and so is anything resting on it in turn. That's the same
//!   frame for edits made in `Update`, and across chunk borders, as long
//!   as both chunks are loaded. A block whose support is in a chunk that
//!   isn't loaded is left alone, as is one resting on a block no loaded
//!   mod defines, which is there again once its mod is.
//! - Broken this way, it gives nothing, except that a player mining the
//!   block it rests on in survival gets its item too (in `mining`,
//!   through [`unsupported`]), one whose block says
//!   `drops_unsupported` leaves what it drops lying where it was, and one
//!   with something in it lies there with that ([`drop_resting`]).
//!
//! The terrain only grows plants where they're supported, so loading
//! chunks checks nothing.

use bevy::{platform::collections::HashSet, prelude::*};

use crate::{
    block_edit::{BlockEditSystems, DropRng},
    connections::ConnectionSystems,
    dropped_item::{drop_item, drop_resting},
    packed::PlacedContents,
};
use defaria_core::{
    content::{BlockState, Content, Direction},
    game_mode::rolled,
    inventory::ItemStack,
    mining::MiningSystems,
    world::{KeptVoxel, PropertiesUpdated, RemeshChunks, VoxelChanged, Voxels},
};

pub struct SupportPlugin;

impl Plugin for SupportPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Unchecked>()
            .init_resource::<DropRng>()
            .init_resource::<PlacedContents>()
            .add_systems(
                Update,
                (note_edits, break_unsupported)
                    .chain()
                    .in_set(SupportSystems)
                    .after(BlockEditSystems)
                    .after(MiningSystems)
                    .before(ConnectionSystems)
                    .before(RemeshChunks),
            );
    }
}

/// Where blocks that lost their support break: after this frame's edits,
/// before connections are updated and chunks remeshed, so the break shows
/// on the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SupportSystems;

/// Voxels that may hold a block that lost its support.
#[derive(Resource, Debug, Default)]
struct Unchecked(HashSet<IVec3>);

/// The six voxels around `pos`.
pub fn around(pos: IVec3) -> impl Iterator<Item = IVec3> {
    Direction::ALL
        .into_iter()
        .map(move |side| pos + side.normal())
}

/// Each edited voxel (a plant placed where it can't stand) and the six
/// around it (resting on what changed), and each voxel whose state changed
/// in place (grass turned to sand by a script's `set`, or a block turned
/// to rest on another side) and the six around it.
fn note_edits(
    mut changes: MessageReader<VoxelChanged>,
    mut updates: MessageReader<PropertiesUpdated>,
    mut unchecked: ResMut<Unchecked>,
) {
    for change in changes.read() {
        unchecked.0.insert(change.pos);
        unchecked.0.extend(around(change.pos));
    }
    for update in updates.read() {
        // Itself too: the side it rests on can come from its own state.
        unchecked.0.insert(update.pos);
        unchecked.0.extend(around(update.pos));
    }
}

/// The block at `pos`, if it needs support and the block on the side it
/// rests on doesn't give it. `None` while either isn't loaded, or what it
/// rests on is a block no loaded mod defines
/// ([`KeptVoxel`]).
pub fn unsupported(content: &Content, voxels: &Voxels, pos: IVec3) -> Option<BlockState> {
    let block = voxels.get(pos)?;
    let side = content.support_side(block)?;
    let under = pos + side.normal();
    let on = voxels.get(under)?;
    if voxels.kept(under).is_some_and(KeptVoxel::has_block) {
        return None;
    }
    (!content.supports(block, on)).then_some(block)
}

/// Leaves `drops`, what the block `state` at `pos` gives, lying there, if it
/// `drops_unsupported`; otherwise they're lost, and not even rolled.
pub fn leave_drops(
    content: &Content,
    state: BlockState,
    drops: impl FnOnce() -> Vec<ItemStack>,
    pos: IVec3,
    commands: &mut Commands,
) {
    if !content.block_of(state).drops_unsupported {
        return;
    }
    for stack in drops() {
        drop_item(commands, stack, pos.as_dvec3() + 0.5, default());
    }
}

/// Breaks every noted block that lost its support, and what stood on it.
fn break_unsupported(
    mut unchecked: ResMut<Unchecked>,
    content: Res<Content>,
    mut voxels: Voxels,
    mut rng: ResMut<DropRng>,
    placed: Res<PlacedContents>,
    mut commands: Commands,
) {
    if unchecked.0.is_empty() {
        return;
    }
    // In a fixed order, so runs repeat.
    let mut queue: Vec<IVec3> = unchecked.0.drain().collect();
    queue.sort_unstable_by_key(|pos| std::cmp::Reverse(pos.to_array()));
    while let Some(pos) = queue.pop() {
        if let Some(state) = unsupported(&content, &voxels, pos) {
            voxels.set(pos, BlockState::AIR);
            // One placed this frame with something in it drops as the item it
            // was (`follow_block_changes`), and gives no other.
            if !placed.0.contains_key(&pos) {
                let mut drops = || rolled(&content, state, None, &mut rng.0);
                if content.block_of(state).has_block_entity() {
                    drop_resting(&mut commands, &content, pos, state, drops(), None);
                } else {
                    leave_drops(&content, state, drops, pos, &mut commands);
                }
            }
            queue.extend(around(pos));
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use defaria_core::{
        content::{block, fixture, grass, sand, test_mod},
        physics::Body,
        world::{CHUNK_SIZE, Chunk, ChunkCoord, ChunkMap, FluidChanged, PropertiesUpdated},
    };

    /// The chunk at the origin and the one above it, empty, with the
    /// support systems.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SupportPlugin))
            .insert_resource(fixture().clone())
            .init_resource::<ChunkMap>()
            .init_resource::<defaria_core::day::WorldTime>()
            .add_message::<VoxelChanged>()
            .add_message::<PropertiesUpdated>()
            .add_message::<FluidChanged>()
            .add_message::<defaria_core::world::DamageChanged>();
        for coord in [IVec3::ZERO, IVec3::Y] {
            let entity = app
                .world_mut()
                .spawn((ChunkCoord(coord), Chunk::default()))
                .id();
            app.world_mut()
                .resource_mut::<ChunkMap>()
                .insert(ChunkCoord(coord), entity);
        }
        app
    }

    /// Edits voxels as a player or a script would, then runs a frame.
    fn edit(app: &mut App, edits: &[(IVec3, BlockState)]) {
        let edits = edits.to_vec();
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| {
                for &(pos, state) in &edits {
                    voxels.set(pos, state);
                }
            })
            .unwrap();
        app.update();
    }

    fn at(app: &mut App, pos: IVec3) -> BlockState {
        app.world_mut()
            .run_system_once(move |voxels: Voxels| voxels.get(pos).unwrap())
            .unwrap()
    }

    #[test]
    fn plants_break_when_their_support_goes() {
        let mut app = app();
        let ground = IVec3::new(3, 4, 3);
        let tuft = ground + IVec3::Y;
        edit(&mut app, &[(ground, grass()), (tuft, block("tuft"))]);
        assert_eq!(at(&mut app, tuft), block("tuft"));
        // Grass to bare dirt still holds it.
        let dirt = defaria_core::content::block_with(
            "soil",
            &[("soil", "fixture:dirt"), ("turf", "none")],
        );
        edit(&mut app, &[(ground, dirt)]);
        assert_eq!(at(&mut app, tuft), block("tuft"));
        // Sand doesn't.
        edit(&mut app, &[(ground, sand())]);
        assert_eq!(at(&mut app, tuft), BlockState::AIR);
    }

    /// What rests on a block no loaded mod defines, which shows as air,
    /// stays through edits beside it; building something there that doesn't
    /// hold it breaks it. One on a fluid none defines breaks.
    #[test]
    fn what_rests_on_a_missing_block_stays() {
        let slime = Some(("gone:slime".to_owned(), 500));
        let block_only = vec!["gone:ground".to_owned()];
        for (block, fluid, stays) in [(block_only, None, true), (vec![], slime, false)] {
            rests_on_missing(
                KeptVoxel {
                    block,
                    fluid,
                    ..default()
                },
                stays,
            );
        }
    }

    fn rests_on_missing(missing: KeptVoxel, stays: bool) {
        let mut app = app();
        let ground = IVec3::new(3, 4, 3);
        let tuft = ground + IVec3::Y;
        edit(&mut app, &[(ground, grass()), (tuft, block("tuft"))]);
        app.world_mut()
            .run_system_once(move |mut chunks: Query<(&ChunkCoord, &mut Chunk)>| {
                let (_, mut chunk) = (chunks.iter_mut())
                    .find(|(coord, _)| coord.0 == IVec3::ZERO)
                    .unwrap();
                chunk.set_at(ground, BlockState::AIR);
                chunk.keep_at(ground, missing.clone());
            })
            .unwrap();
        for side in [IVec3::X, IVec3::Y] {
            edit(&mut app, &[(tuft + side, block("stone"))]);
            edit(&mut app, &[(tuft + side, BlockState::AIR)]);
            assert_eq!(at(&mut app, tuft) == block("tuft"), stays);
        }
        edit(&mut app, &[(ground, sand())]);
        assert_eq!(at(&mut app, tuft), BlockState::AIR);
    }

    /// A block resting on a side breaks when what holds it there goes,
    /// whatever goes on its other sides.
    #[test]
    fn blocks_rest_on_their_side() {
        let content = test_mod(&[
            (
                "blocks/wall.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            (
                "blocks/sign.json5",
                r#"{ model: "quad", textures: { all: "a" },
                     support: { side: "north", blocks: [{ block: "wall" }] } }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let wall = content.default_state("test:wall").unwrap();
        let sign = content.default_state("test:sign").unwrap();
        let mut app = app();
        app.insert_resource(content);
        let pos = IVec3::new(3, 4, 3);
        let north = pos - IVec3::Z;
        edit(&mut app, &[(north, wall), (pos, sign)]);
        edit(&mut app, &[(pos - IVec3::Y, wall)]);
        edit(&mut app, &[(pos - IVec3::Y, BlockState::AIR)]);
        assert_eq!(at(&mut app, pos), sign);
        edit(&mut app, &[(north, BlockState::AIR)]);
        assert_eq!(at(&mut app, pos), BlockState::AIR);
        // Put where nothing holds it: it breaks at once.
        edit(&mut app, &[(pos, sign)]);
        assert_eq!(at(&mut app, pos), BlockState::AIR);
    }

    /// One that says so leaves what it drops lying where it was, once; one
    /// that doesn't leaves nothing.
    #[test]
    fn some_drop_what_they_give_when_their_support_goes() {
        use crate::dropped_item::DroppedItem;
        let look = r#"model: "fixture:cube", textures: { all: "fixture:crate_side" }"#;
        let support = r#"support: { blocks: [{ block: "fixture:stone" }] }"#;
        let content = defaria_core::testing::test_content(&[
            (
                "blocks/lamp.json5",
                &format!("{{ {look}, {support}, drops_unsupported: true }}"),
            ),
            ("blocks/weed.json5", &format!("{{ {look}, {support} }}")),
        ]);
        let lamp = content.default_state("test:lamp").unwrap();
        let weed = content.default_state("test:weed").unwrap();
        let item = content.default_item("test:lamp").unwrap();
        let mut app = app();
        app.insert_resource(content);
        let (pos, other) = (IVec3::new(3, 4, 3), IVec3::new(7, 4, 3));
        let stone = block("stone");
        edit(
            &mut app,
            &[
                (pos - IVec3::Y, stone),
                (pos, lamp),
                (other - IVec3::Y, stone),
                (other, weed),
            ],
        );
        edit(
            &mut app,
            &[
                (pos - IVec3::Y, BlockState::AIR),
                (other - IVec3::Y, BlockState::AIR),
            ],
        );
        app.update();
        assert_eq!(at(&mut app, pos), BlockState::AIR);
        assert_eq!(at(&mut app, other), BlockState::AIR);
        let mut items = app.world_mut().query::<(&DroppedItem, &Body)>();
        let lying: Vec<_> = (items.iter(app.world()))
            .map(|(dropped, body)| (dropped.stack.item, dropped.stack.count, body.position))
            .collect();
        assert_eq!(lying, [(item, 1, pos.as_dvec3() + 0.5)]);
    }

    /// What rests sideways on a block that breaks breaks with it, on the
    /// same frame: a row of signs, each on the one north of it.
    #[test]
    fn blocks_resting_sideways_break_together() {
        let content = test_mod(&[
            (
                "blocks/wall.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            (
                "blocks/sign.json5",
                r#"{ model: "quad", textures: { all: "a" },
                     support: { side: "north", blocks: [{ block: "wall" }, { block: "sign" }] } }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let wall = content.default_state("test:wall").unwrap();
        let sign = content.default_state("test:sign").unwrap();
        let mut app = app();
        app.insert_resource(content);
        let pos = IVec3::new(3, 4, 3);
        let row: Vec<_> = (1..4).map(|z| (pos + IVec3::Z * z, sign)).collect();
        edit(&mut app, &[&[(pos, wall)][..], &row[..]].concat());
        assert_eq!(at(&mut app, pos + IVec3::Z * 3), sign);
        edit(&mut app, &[(pos, BlockState::AIR)]);
        for (at_pos, _) in row {
            assert_eq!(at(&mut app, at_pos), BlockState::AIR, "{at_pos}");
        }
    }

    /// A wire rests on the solid face on the side it lies on: on a wall it
    /// stays while the wall does, whatever goes under it, and breaks when
    /// the wall goes; one put against no solid face breaks at once.
    #[test]
    fn wires_break_when_their_face_goes() {
        let mut app = app();
        let wire = |on: &str| {
            fixture()
                .block_state("fixture:wire", &[("on", on)])
                .unwrap()
        };
        let wall = IVec3::new(3, 4, 3);
        let on_wall = wall + IVec3::Z;
        edit(
            &mut app,
            &[(wall, block("stone")), (on_wall, wire("north"))],
        );
        assert_eq!(at(&mut app, on_wall), wire("north"));
        edit(&mut app, &[(on_wall - IVec3::Y, block("stone"))]);
        edit(&mut app, &[(on_wall - IVec3::Y, BlockState::AIR)]);
        assert_eq!(at(&mut app, on_wall), wire("north"));
        edit(&mut app, &[(wall, BlockState::AIR)]);
        assert_eq!(at(&mut app, on_wall), BlockState::AIR);
        // Against air, or another wire: no solid face.
        let floating = IVec3::new(6, 8, 6);
        edit(&mut app, &[(floating, wire("down"))]);
        assert_eq!(at(&mut app, floating), BlockState::AIR);
        edit(
            &mut app,
            &[
                (floating, wire("up")),
                (floating + IVec3::Y, block("stone")),
            ],
        );
        edit(&mut app, &[(floating - IVec3::Y, wire("up"))]);
        assert_eq!(at(&mut app, floating), wire("up"));
        assert_eq!(at(&mut app, floating - IVec3::Y), BlockState::AIR);
    }

    /// A block turned in place to rest on another side is checked there:
    /// turned to hang from nothing, it breaks.
    #[test]
    fn a_block_turned_in_place_is_checked() {
        let content = test_mod(&[
            (
                "models/solid.json5",
                r#"{ faces: [], occludes: ["up", "down", "north", "south", "east", "west"] }"#,
            ),
            ("blocks/wall.json5", r#"{ model: "solid" }"#),
            (
                "blocks/lamp.json5",
                r#"{ model: "quad", textures: { all: "a" },
                     properties: { on: ["down", "up"] },
                     support: { side: "{on}", solid: true } }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let wall = content.default_state("test:wall").unwrap();
        let lamp = |on: &str| content.block_state("test:lamp", &[("on", on)]).unwrap();
        let (down, up) = (lamp("down"), lamp("up"));
        let mut app = app();
        app.insert_resource(content);
        let pos = IVec3::new(3, 4, 3);
        edit(&mut app, &[(pos - IVec3::Y, wall), (pos, down)]);
        assert_eq!(at(&mut app, pos), down);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.update(pos, up))
            .unwrap();
        app.update();
        assert_eq!(at(&mut app, pos), BlockState::AIR);
    }

    /// A support changed in place (a script's `set_state`, or `set` to
    /// another state of the same block) is checked too.
    #[test]
    fn support_updated_in_place_is_checked() {
        let mut app = app();
        let ground = IVec3::new(3, 4, 3);
        let tuft = ground + IVec3::Y;
        edit(&mut app, &[(ground, grass()), (tuft, block("tuft"))]);
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.update(ground, sand()))
            .unwrap();
        app.update();
        assert_eq!(at(&mut app, ground), sand());
        assert_eq!(at(&mut app, tuft), BlockState::AIR);
    }

    /// What stands on a plant that breaks breaks with it, on the same frame.
    #[test]
    fn plants_on_plants_break_together() {
        let content = test_mod(&[
            (
                "blocks/ground.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            (
                "blocks/stalk.json5",
                r#"{ model: "quad", textures: { all: "a" },
                     support: [{ block: "ground" }, { block: "stalk" }] }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{:?}", content.errors);
        let ground = content.default_state("test:ground").unwrap();
        let stalk = content.default_state("test:stalk").unwrap();
        let mut app = app();
        app.insert_resource(content);
        let pos = IVec3::new(3, 2, 3);
        let stack: Vec<_> = (1..5).map(|y| (pos + IVec3::Y * y, stalk)).collect();
        edit(&mut app, &[&[(pos, ground)][..], &stack[..]].concat());
        assert_eq!(at(&mut app, pos + IVec3::Y * 4), stalk);
        edit(&mut app, &[(pos, BlockState::AIR)]);
        for (at_pos, _) in stack {
            assert_eq!(at(&mut app, at_pos), BlockState::AIR, "{at_pos}");
        }
    }

    #[test]
    fn broken_ground_takes_the_plant_on_the_same_frame() {
        let mut app = app();
        let ground = IVec3::new(3, 4, 3);
        edit(
            &mut app,
            &[(ground, grass()), (ground + IVec3::Y, block("daisy"))],
        );
        edit(&mut app, &[(ground, BlockState::AIR)]);
        assert_eq!(at(&mut app, ground + IVec3::Y), BlockState::AIR);
    }

    #[test]
    fn plants_break_across_chunk_borders() {
        let mut app = app();
        // The top of the lower chunk, and the bottom of the one above.
        let ground = IVec3::new(7, CHUNK_SIZE as i32 - 1, 7);
        let plant = ground + IVec3::Y;
        edit(&mut app, &[(ground, grass()), (plant, block("fern"))]);
        assert_eq!(at(&mut app, plant), block("fern"));
        edit(&mut app, &[(ground, BlockState::AIR)]);
        assert_eq!(at(&mut app, plant), BlockState::AIR);
    }

    #[test]
    fn a_plant_set_where_it_cant_stand_breaks() {
        let mut app = app();
        let stone = IVec3::new(2, 2, 2);
        let sand_pos = IVec3::new(5, 2, 2);
        edit(
            &mut app,
            &[
                (stone, block("stone")),
                (stone + IVec3::Y, block("tuft")),
                (stone + IVec3::new(1, 1, 0), block("mushroom")),
                (stone + IVec3::new(1, 0, 0), block("stone")),
                (sand_pos, sand()),
                (sand_pos + IVec3::Y, block("dead_bush")),
                (IVec3::new(9, 9, 9), block("daisy")), // in mid-air
            ],
        );
        assert_eq!(at(&mut app, stone + IVec3::Y), BlockState::AIR);
        assert_eq!(at(&mut app, stone + IVec3::new(1, 1, 0)), block("mushroom"));
        assert_eq!(at(&mut app, sand_pos + IVec3::Y), block("dead_bush"));
        assert_eq!(at(&mut app, IVec3::new(9, 9, 9)), BlockState::AIR);
    }

    /// A plant whose support is in a chunk that isn't loaded stays put.
    #[test]
    fn plants_over_unloaded_chunks_are_left_alone() {
        let mut app = app();
        let plant = IVec3::new(4, 0, 4); // the chunk below isn't loaded
        edit(&mut app, &[(plant, block("tulip"))]);
        assert_eq!(at(&mut app, plant), block("tulip"));
    }

    /// Blocks without a `support` stand anywhere.
    #[test]
    fn other_blocks_need_no_support() {
        let mut app = app();
        let pos = IVec3::new(4, 8, 4);
        edit(
            &mut app,
            &[(pos, block("stone")), (pos + IVec3::Y, block("log"))],
        );
        assert_eq!(at(&mut app, pos), block("stone"));
        assert_eq!(at(&mut app, pos + IVec3::Y), block("log"));
    }
}
