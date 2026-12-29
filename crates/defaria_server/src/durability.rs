//! Tools wearing out as players mine with them (see
//! `defaria_core::durability` for the rules): each hit that damages a
//! block needing the tool in a survival player's hand wears it
//! ([`HitLanded`]), and one worn through breaks, and stays broken until
//! it's repaired.

use bevy::prelude::*;

use crate::mining::HitLanded;
use defaria_core::{
    content::{Content, GameSound, ItemState},
    durability::{Wore, durability, most, wear, wear_units},
    effect::SoundAt,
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
                    .in_set(DurabilitySystems)
                    .after(MiningSystems),
            );
    }
}

/// Where hits wear the tools they're made with.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct DurabilitySystems;

/// A player's tool wore through: it's broken.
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
            let at = body.position + bevy::math::DVec3::Y;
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

/// Wears the tool in hand by `amount`, if it's one that wears, and says so
/// if that broke it. Its copy, or `None` if there's none that wears (which
/// leaves the inventory unchanged, so it isn't sent again).
pub fn wear_held(
    content: &Content,
    player: Entity,
    (hotbar, active): (&Hotbar, ActiveSlot),
    inventory: &mut Mut<Inventory>,
    amount: u32,
) -> Option<(u64, Option<ToolBroke>)> {
    let held = hotbar.held(active, inventory)?;
    let (item, copy) = (held.item, held.data.copy?);
    most(content, item)?;
    let broke = amount > 0 && wear(content, inventory, copy, amount) == Some(Wore::Broke);
    Some((copy, broke.then_some(ToolBroke { player, item })))
}

/// Wears the tool in `player`'s hand by `uses`, as hits do: the `wear`
/// command. What to answer.
pub fn wear_in_hand(world: &mut World, player: Entity, uses: f32) -> Result<String, String> {
    world.resource_scope(|world, content: Mut<Content>| {
        let mut players = world.query::<(&Hotbar, &ActiveSlot, &mut Inventory)>();
        let Ok((hotbar, &active, mut inventory)) = players.get_mut(world, player) else {
            return Err("there's no player to wear a tool of".into());
        };
        let amount = wear_units(uses);
        let worn = wear_held(&content, player, (hotbar, active), &mut inventory, amount);
        let (copy, broke) = worn.ok_or("what's in hand doesn't wear")?;
        let stack = inventory.copy(copy).ok_or("the tool's gone")?;
        let (left, most) = durability(&content, stack).map_or((0, 0), |left| left.uses());
        if let Some(broke) = broke {
            world.write_message(broke);
        }
        Ok(format!("{left} of {most} uses left"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::time::TimeUpdateStrategy;
    use defaria_core::{content::fixture, durability::WEAR_PER_USE, inventory::ItemStack};

    /// The `wear` command wears what's in hand, no further than broken,
    /// and has it break as a hit does.
    #[test]
    fn the_wear_command_wears_whats_in_hand() {
        let content = fixture();
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let mut world = World::new();
        world.insert_resource(content.clone());
        world.init_resource::<Messages<ToolBroke>>();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(pickaxe));
        let mut hotbar = Hotbar::default();
        hotbar.bind(0, &inventory.entries()[0]);
        let player = world.spawn((hotbar, ActiveSlot(0), inventory)).id();
        let whole = most(content, pickaxe).unwrap() / WEAR_PER_USE;
        let says = wear_in_hand(&mut world, player, 1.5).unwrap();
        assert_eq!(says, format!("{} of {whole} uses left", whole - 1));
        let says = wear_in_hand(&mut world, player, 1e9).unwrap();
        assert_eq!(says, format!("0 of {whole} uses left"));
        wear_in_hand(&mut world, player, 1.0).unwrap();
        let broke = world.resource_mut::<Messages<ToolBroke>>().drain().count();
        assert_eq!(broke, 1);
        world.entity_mut(player).insert(ActiveSlot(1));
        assert!(wear_in_hand(&mut world, player, 1.0).is_err());
    }

    /// Hits with a stone pickaxe in survival until it's worn out: it wears
    /// by what each hit costs, breaks with the last, once, and stays.
    /// (Creative hits send no [`HitLanded`]: see `mining`.)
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
        let step = app.world().resource::<Time<Fixed>>().timestep();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(step));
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
            // Read each hit's messages now. After two more fixed steps
            // Bevy can drop the break message.
            app.world_mut()
                .resource_mut::<Messages<ToolBroke>>()
                .drain()
                .collect::<Vec<_>>()
        };
        let wear_of = |app: &App| {
            let inventory = app.world().get::<Inventory>(player).unwrap();
            inventory.latest(item).map(|stack| stack.data.wear)
        };
        assert!(hit(&mut app, WEAR_PER_USE).is_empty());
        assert_eq!(wear_of(&app), Some(WEAR_PER_USE));
        assert!(hit(&mut app, WEAR_PER_USE / 4).is_empty());
        assert_eq!(wear_of(&app), Some(WEAR_PER_USE * 5 / 4));
        let most = most(content, item).unwrap();
        assert_eq!(most, 390 * WEAR_PER_USE);
        assert!(hit(&mut app, most - WEAR_PER_USE * 5 / 4 - 1).is_empty());
        assert_eq!(wear_of(&app), Some(most - 1));
        assert_eq!(hit(&mut app, WEAR_PER_USE), [ToolBroke { player, item }]);
        assert_eq!(wear_of(&app), Some(most));
        for _ in 0..2 {
            assert!(hit(&mut app, WEAR_PER_USE).is_empty());
            assert_eq!(wear_of(&app), Some(most));
        }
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
        assert_eq!(
            heard,
            [own, every].map(|sound| SoundAt {
                at: at.as_dvec3(),
                sound
            })
        );
    }
}
