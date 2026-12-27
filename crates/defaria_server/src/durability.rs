//! Tools wearing out as players mine with them (see
//! `defaria_core::durability` for the rules): each hit that damages a
//! block needing the tool in a survival player's hand wears it
//! ([`HitLanded`]), and one worn through breaks.

use bevy::prelude::*;

use crate::mining::HitLanded;
use defaria_core::{
    content::{Content, GameSound, ItemState},
    durability::{Wore, most, wear},
    effect::SoundAt,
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
                    .in_set(DurabilitySystems)
                    .after(MiningSystems),
            );
    }
}

/// Where hits wear the tools they're made with.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct DurabilitySystems;

/// A player's tool wore through and is gone.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolBroke {
    pub player: Entity,
    pub item: ItemState,
}

/// A tool breaking is heard where its player is.
fn sound_broken_tools(
    content: Res<Content>,
    mut broke: MessageReader<ToolBroke>,
    players: Query<&Body>,
    mut sounds: MessageWriter<SoundAt>,
) {
    for broke in broke.read() {
        if let Ok(body) = players.get(broke.player) {
            let at = body.position.as_vec3() + Vec3::Y;
            sounds.write_batch(SoundAt::item(
                &content,
                broke.item,
                GameSound::ToolBreak,
                at,
            ));
        }
    }
}

/// Wears the tool each hit was made with.
fn wear_tools(
    content: Res<Content>,
    mut landed: MessageReader<HitLanded>,
    mut players: Query<&mut Inventory>,
    mut broke: MessageWriter<ToolBroke>,
) {
    for &HitLanded {
        player,
        item,
        copy,
        wear: amount,
        ..
    } in landed.read()
    {
        let (Some(item), Some(copy), Ok(mut inventory)) = (item, copy, players.get_mut(player))
        else {
            continue;
        };
        // (Left alone if it doesn't wear, so it isn't sent again.)
        if amount > 0
            && most(&content, item).is_some()
            && wear(&content, &mut inventory, copy, amount) == Some(Wore::Broke)
        {
            broke.write(ToolBroke { player, item });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::{
        content::fixture,
        durability::WEAR_PER_USE,
        hotbar::{ActiveSlot, Hotbar},
        inventory::ItemStack,
    };

    /// Hits with a stone pickaxe in survival until it's worn out: it wears
    /// by what each hit costs and is gone with the last. (Creative hits
    /// send no [`HitLanded`]: see `mining`.)
    #[test]
    fn hits_wear_the_tool_in_hand_until_it_breaks() {
        let content = fixture();
        let item = fixture()
            .item("fixture:pickaxe")
            .unwrap()
            .state(&[("head", "fixture:stone")])
            .unwrap();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .add_message::<HitLanded>()
            .add_plugins(DurabilityPlugin);
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(item));
        let copy = inventory.entries()[0].data.copy;
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(item));
        let player = app
            .world_mut()
            .spawn((inventory, hotbar, ActiveSlot(0)))
            .id();
        let hit = |app: &mut App, wear: u32| {
            app.world_mut().write_message(HitLanded {
                player,
                item: Some(item),
                copy,
                wear,
                seconds: 0.25,
            });
            app.update();
        };
        let wear_of = |app: &App| {
            let inventory = app.world().get::<Inventory>(player).unwrap();
            inventory.latest(item).map(|stack| stack.data.wear)
        };
        hit(&mut app, WEAR_PER_USE);
        hit(&mut app, WEAR_PER_USE / 4);
        assert_eq!(wear_of(&app), Some(WEAR_PER_USE * 5 / 4));
        let most = most(content, item).unwrap();
        assert_eq!(most, 390 * WEAR_PER_USE);
        hit(&mut app, most - WEAR_PER_USE * 5 / 4 - 1);
        assert_eq!(wear_of(&app), Some(most - 1));
        hit(&mut app, 1);
        assert_eq!(wear_of(&app), None);
        let broke: Vec<ToolBroke> = app
            .world_mut()
            .resource_mut::<Messages<ToolBroke>>()
            .drain()
            .collect();
        assert_eq!(broke, [ToolBroke { player, item }]);
    }

    /// A tool breaking is heard where its player is: its own sound for it,
    /// or the one every tool has.
    #[test]
    fn a_tool_breaks_with_its_own_sound() {
        let content = fixture();
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(content.clone())
            .add_message::<HitLanded>()
            .add_plugins(DurabilityPlugin);
        let feet = bevy::math::DVec3::new(1.0, 2.0, 3.0);
        let body = Body::new(feet, bevy::math::DVec3::ONE, 0.0);
        let player = app.world_mut().spawn(body).id();
        for item in ["fixture:drill", "fixture:axe"] {
            let item = content.default_item(item).unwrap();
            app.world_mut().write_message(ToolBroke { player, item });
        }
        app.update();
        let heard: Vec<SoundAt> = (app.world_mut())
            .resource_mut::<Messages<SoundAt>>()
            .drain()
            .collect();
        let own = content.sound("fixture:glass").unwrap();
        let every = content.game_sound(GameSound::ToolBreak).unwrap();
        assert_ne!(own, every);
        let at = Vec3::new(1.0, 3.0, 3.0);
        assert_eq!(heard, [own, every].map(|sound| SoundAt { at, sound }));
    }
}
