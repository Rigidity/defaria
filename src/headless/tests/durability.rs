//! Tools wearing out through the real game: mining in survival wears the
//! pickaxe in hand, the hotbar shows it, and a worn-through one stays,
//! broken, until it's mended.

use bevy::prelude::*;
use defaria_client::{hotbar_ui::HotbarSlot, mining_hint::MiningHint, ui::ItemSlot};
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
fn mining_wears_the_pickaxe_until_it_breaks_and_stays() {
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

    // One hit left: it breaks with the next, the block still standing, and
    // stays in hand, doing nothing.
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
    let wear = |app: &mut App| server_inventory(app).latest(pickaxe).unwrap().data.wear;
    assert_eq!(wear(&mut app), most);
    let log = app.world().resource::<defaria_client::sound::SoundLog>();
    assert_eq!(log.count("fixture:tool_break"), 1, "breaking sounds");
    let slot = first_slot(&mut app);
    assert!(slot.durability.unwrap().is_broken(), "{slot:?}");
    let mut hints = app.world_mut().query::<(&MiningHint, &Text)>();
    let (_, hint) = hints.single(app.world()).unwrap();
    assert_eq!(hint.0, "Your pickaxe is broken: mend it");

    // Mended a little, it breaks the block it couldn't.
    {
        let mut inventory = server_inventory(&mut app);
        let copy = inventory.latest(pickaxe).unwrap().data.copy.unwrap();
        inventory.copy_mut(copy).unwrap().data.wear = most / 2;
    }
    run_more(&mut app, "wait 2\nhold MouseLeft 90\nwait 3");
    assert!(voxel(&mut app, at).is_air());
    assert!(wear(&mut app) > most / 2);
}
