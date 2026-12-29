use super::*;
use defaria_core::{
    content::{ItemState, fixture},
    inventory::ItemStack,
};

fn item(id: &str, values: &[(&str, &str)]) -> ItemState {
    fixture().item(id).unwrap().state(values).unwrap()
}

/// A player's asked for change is made on what they carry; one that can't
/// be, or that a dead player asks for, changes nothing; nor does one to a
/// tool that's hot.
#[test]
fn players_change_their_own_tools() {
    let content = fixture();
    let iron = [("metal", "fixture:iron")];
    let saw = item("fixture:chainsaw", &[("chain", "fixture:copper")]);
    let chain = item("fixture:saw_chain", &iron);
    let mut app = App::new();
    app.insert_resource(content.clone())
        .add_plugins(ToolPartsPlugin);
    let mut inventory = Inventory::new();
    inventory.add(content, ItemStack::one(saw));
    inventory.add(content, ItemStack::one(chain));
    let tool = inventory.latest(saw).unwrap().data.copy.unwrap();
    let with = inventory.latest(chain).unwrap().clone();
    let swap = PartsChange::Swap {
        tool,
        part: 1,
        with,
    };
    let mut player = |dead: bool, heat: f32| {
        let (_, server) = defaria_core::net::link();
        let mut connection = Connection::new(server);
        // Asked twice: the chain's gone the second time.
        connection.set_inbox(vec![ClientMessage::ChangeParts(swap.clone()); 2]);
        let mut heats = ToolHeats::default();
        heats.add(content, saw, heat);
        let mut player = (app.world_mut()).spawn((connection, inventory.clone(), heats));
        if dead {
            player.insert(Dead("They fell".into()));
        }
        player.id()
    };
    let (alive, dead, hot) = (player(false, 0.0), player(true, 0.0), player(false, 0.2));
    app.update();
    let carries = |player| app.world().get::<Inventory>(player).unwrap();
    assert_eq!(*carries(dead), inventory);
    assert_eq!(*carries(hot), inventory);
    let after = carries(alive);
    let iron_saw = item("fixture:chainsaw", &[("chain", "fixture:iron")]);
    assert_eq!(after.copy(tool).unwrap().item, iron_saw);
    let off = item("fixture:saw_chain", &[("metal", "fixture:copper")]);
    assert_eq!((after.count(off), after.count(chain)), (1, 0));
    assert_eq!(after.entries().len(), 2);
}
