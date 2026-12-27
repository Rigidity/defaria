//! Tools wearing out through the real game: mining in survival wears the
//! pickaxe in hand, the hotbar shows it, and a worn-through one is gone.

use bevy::prelude::*;
use defaria_client::{hotbar_ui::HotbarSlot, ui::ItemSlot};
use defaria_core::{
    content::{BlockState, block, fixture},
    durability::{WEAR_PER_USE, most},
    inventory::Inventory,
    player::Player,
};

use crate::headless::{Script, run_more, settle, test_game};

/// The first hotbar slot as the client shows it.
fn first_slot(app: &mut App) -> ItemSlot {
    let mut slots = app.world_mut().query::<(&HotbarSlot, &ItemSlot)>();
    let (_, slot) = (slots.iter(app.world()))
        .find(|(slot, _)| slot.0 == 0)
        .unwrap();
    slot.clone()
}

/// The server's copy of the player's inventory, to read or change.
fn server_inventory(app: &mut App) -> Mut<'_, Inventory> {
    let server = crate::headless::server(app);
    let mut players = server.query_filtered::<&mut Inventory, With<Player>>();
    players.single_mut(server).unwrap()
}

fn voxel(app: &mut App, pos: IVec3) -> BlockState {
    app.world_mut()
        .run_system_cached_with(
            |pos: In<IVec3>, voxels: defaria_core::world::Voxels| voxels.get(*pos),
            pos,
        )
        .unwrap()
        .unwrap()
}

#[test]
fn mining_wears_the_pickaxe_until_it_breaks() {
    let script = Script::parse(
        "camera 40.5 122.56 41.5 0 -65.2\nsettle\nfill 40 120 41 40 120 41 stone\nwait 2",
    )
    .unwrap();
    let mut app = test_game(script);
    settle(&mut app);
    let pickaxe = fixture().default_item("fixture:pickaxe").unwrap();
    let most = most(fixture(), pickaxe).unwrap();
    let at = IVec3::new(40, 120, 40);
    run_more(
        &mut app,
        "give pickaxe 1\nhotbar 1 pickaxe\nfill 40 120 40 40 120 40 stone\nwait 2\n\
         hold MouseLeft 1\nwait 1\nhold KeyC 1\nwait 2",
    );
    let shown = first_slot(&mut app).durability.unwrap();
    assert_eq!((shown.left, shown.most), (most, most));

    run_more(&mut app, "hold MouseLeft 90\nwait 3");
    assert!(voxel(&mut app, at).is_air());
    assert_eq!(
        server_inventory(&mut app)
            .latest(pickaxe)
            .unwrap()
            .data
            .wear,
        // Two hits of 1, of the stone's hardness of 1.5.
        2 * WEAR_PER_USE
    );
    let shown = first_slot(&mut app).durability.unwrap();
    assert_eq!(
        shown.left,
        most - 2 * WEAR_PER_USE,
        "the client sees the wear"
    );
    let log = app.world().resource::<defaria_client::sound::SoundLog>();
    assert_eq!(log.count("fixture:tool_break"), 0, "wearing is quiet");

    // One hit left: it breaks with the next, the block still standing.
    {
        let mut inventory = server_inventory(&mut app);
        let copy = inventory.latest(pickaxe).unwrap().data.copy.unwrap();
        inventory.copy_mut(copy).unwrap().data.wear = most - WEAR_PER_USE;
    }
    run_more(
        &mut app,
        "fill 40 120 40 40 120 40 stone\nwait 2\nhold MouseLeft 90\nwait 3",
    );
    assert_eq!(voxel(&mut app, at), block("stone"));
    assert_eq!(server_inventory(&mut app).count(pickaxe), 0);
    let log = app.world().resource::<defaria_client::sound::SoundLog>();
    assert_eq!(log.count("fixture:tool_break"), 1, "breaking sounds");
    let slot = first_slot(&mut app);
    assert!(slot.dimmed && slot.durability.is_none(), "{slot:?}");
}
