//! Tools wearing out as players mine with them (see
//! `defaria_core::durability` for the rules): each block a survival
//! player mines that takes any time to break wears the tool in their hand
//! by one, and one worn through breaks.

use bevy::prelude::*;

use crate::mining::BlockMined;
use defaria_core::{
    content::{Content, GameSound, ItemState},
    durability::{Wore, wear},
    effect::SoundAt,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::Inventory,
    mining::MiningSystems,
    physics::Body,
};

pub struct DurabilityPlugin;

impl Plugin for DurabilityPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<ToolBroke>()
            .add_message::<SoundAt>()
            .add_systems(
                Update,
                (wear_tools, sound_broken_tools)
                    .chain()
                    .after(MiningSystems),
            );
    }
}

/// A player's tool wore through and is gone.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolBroke {
    pub player: Entity,
    pub item: ItemState,
}

/// A tool breaking is heard where its player is.
fn sound_broken_tools(
    mut broke: MessageReader<ToolBroke>,
    players: Query<&Body>,
    mut sounds: MessageWriter<SoundAt>,
) {
    for broke in broke.read() {
        if let Ok(body) = players.get(broke.player) {
            sounds.write(SoundAt {
                at: body.position.as_vec3() + Vec3::Y,
                sound: GameSound::ToolBreak,
            });
        }
    }
}

/// Wears the tool in hand of each survival player who mined a block.
fn wear_tools(
    content: Res<Content>,
    mut mined: MessageReader<BlockMined>,
    mut players: Query<(&Hotbar, &ActiveSlot, &mut Inventory, &GameMode)>,
    mut broke: MessageWriter<ToolBroke>,
) {
    for event in mined.read() {
        // Something that breaks at once (a flower) costs nothing.
        if content.state(event.old).hardness <= 0.0 {
            continue;
        }
        let Ok((hotbar, active, mut inventory, mode)) = players.get_mut(event.player) else {
            continue;
        };
        if mode.is_creative() {
            continue;
        }
        let Some(item) = hotbar.item(*active) else {
            continue;
        };
        if content
            .tool(item)
            .and_then(|tool| tool.durability)
            .is_none()
        {
            continue;
        }
        if wear(&content, &mut inventory, item, 1) == Some(Wore::Broke) {
            broke.write(ToolBroke {
                player: event.player,
                item,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{
        content::{block, fixture},
        durability::most,
        inventory::ItemStack,
    };

    /// Mines a stone pickaxe's durability worth of blocks in survival: it
    /// wears with each and is gone with the last; in creative it doesn't
    /// wear.
    #[test]
    fn mining_wears_the_tool_in_hand_until_it_breaks() {
        let content = fixture();
        let item = fixture()
            .item("fixture:pickaxe")
            .unwrap()
            .state(&[("head", "fixture:stone")])
            .unwrap();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .add_message::<BlockMined>()
            .add_plugins(DurabilityPlugin);
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(item));
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(item));
        let player = app
            .world_mut()
            .spawn((inventory, hotbar, ActiveSlot(0), GameMode::Survival))
            .id();
        let stone = block("stone");
        let mine = |app: &mut App, n: u32| {
            for _ in 0..n {
                app.world_mut().write_message(BlockMined {
                    player,
                    pos: IVec3::ZERO,
                    old: stone,
                });
                app.update();
            }
        };
        let wear_of = |app: &App| {
            let inventory = app.world().get::<Inventory>(player).unwrap();
            inventory.in_hand(item).map(|stack| stack.data.wear)
        };
        mine(&mut app, 3);
        assert_eq!(wear_of(&app), Some(3));
        // Breaking something with no hardness costs nothing.
        app.world_mut().write_message(BlockMined {
            player,
            pos: IVec3::ZERO,
            old: defaria_core::content::BlockState::AIR,
        });
        app.update();
        assert_eq!(wear_of(&app), Some(3));
        // Creative: no wear.
        app.world_mut()
            .entity_mut(player)
            .insert(GameMode::Creative);
        mine(&mut app, 2);
        assert_eq!(wear_of(&app), Some(3));
        app.world_mut()
            .entity_mut(player)
            .insert(GameMode::Survival);
        let most = most(content, item).unwrap();
        mine(&mut app, most - 4);
        assert_eq!(wear_of(&app), Some(most - 1));
        mine(&mut app, 1);
        assert_eq!(wear_of(&app), None);
        let broke: Vec<ToolBroke> = app
            .world_mut()
            .resource_mut::<Messages<ToolBroke>>()
            .drain()
            .collect();
        assert_eq!(broke, [ToolBroke { player, item }]);
    }
}
