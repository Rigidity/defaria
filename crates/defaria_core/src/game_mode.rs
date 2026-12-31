//! Creative and survival: whether items are used up.
//!
//! - **Survival**: flight requires equipment (see [`ground_in_survival`]); breaking a block puts its item in the breaker's
//!   inventory (and a block whose item is too heavy to carry won't break),
//!   placing one uses it up (and needs one to place), and what's carried is
//!   capped by weight. A fluid's block (water, lava) isn't placed at all:
//!   that would make fluid from nothing, so fluid comes only from
//!   containers (a bucket, see `fluid_container`) and the terrain. Falls
//!   and other damage take health, and a player with none dies (see
//!   `stats`).
//! - **Creative**: flying (double-tap Space), breaking gives nothing, placing uses nothing up (the
//!   hotbar places its items whether you have any or not), there's no
//!   weight limit, nothing hurts, and the inventory screen has the
//!   catalog of every item.
//!
//! The mode is a component of the player ([`GameMode`]), saved with them;
//! anything without one plays as in creative, the default. The rules for
//! using items up are [`harvest`] and [`use_up`].
//! C switches it while playing (`input::game_mode`), and the server
//! keeps a player's weight limit in step with it
//! (`defaria_server::game_mode`). New players start in
//! survival (`defaria_server::inventory::player::NewPlayerMode`; headless
//! runs and tests, in creative), and a player's mode is saved with them.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    content::{BlockState, Content, ItemState},
    inventory::{Inventory, ItemStack, model::Held},
};

/// Where a player's game mode takes effect; what switches it runs before.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct GameModeSystems;

/// Whether items are used up (survival) or not (creative).
#[derive(
    Component, Reflect, Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
#[serde(rename_all = "lowercase")]
pub enum GameMode {
    #[default]
    Creative,
    Survival,
}

impl GameMode {
    pub fn is_creative(self) -> bool {
        self == Self::Creative
    }
}

/// Recompute flight on both sides, including when equipment is removed.
/// Keep creative permissions separate so equipment cannot grant noclip.
pub fn ground_in_survival(
    content: Option<Res<Content>>,
    mut players: Query<(
        &GameMode,
        &mut crate::player::Player,
        Option<&crate::worn::Worn>,
    )>,
) {
    for (mode, mut player, worn) in &mut players {
        let mut lift = worn
            .zip(content.as_deref())
            .and_then(|(w, c)| crate::portable::lift(c, w));
        // Equipment snapshots can trail unacknowledged movement inputs.
        // After equipping, only the server's per-input debit or a Motion
        // correction may replace the predicted balance.
        if let (Some(current), Some(next)) = (player.lift, lift.as_mut()) {
            next.available = current.available;
        }
        if player.can_fly != mode.is_creative() || player.lift != lift {
            player.can_fly = mode.is_creative();
            player.lift = lift;
        }
    }
}

/// The item a block state is broken into: an item that places the same
/// block, with as many of the same property values as can be (a birch log
/// lying on its side gives a birch log, whatever way it's placed).
pub fn item_for_block(content: &Content, state: BlockState) -> Option<ItemState> {
    let broken = content.state(state);
    if state.is_air() || broken.is_fluid() {
        return None;
    }
    content
        .item_states
        .iter()
        .enumerate()
        .filter_map(|(index, info)| {
            let places = content.state(info.block?);
            (places.block == broken.block).then(|| {
                let same = places
                    .values
                    .iter()
                    .filter(|value| broken.values.contains(value))
                    .count();
                (same, std::cmp::Reverse(index))
            })
        })
        .max()
        .map(|(_, std::cmp::Reverse(index))| ItemState(index as u32))
}

/// Whether someone in `mode` can use what they `held`, using it up from
/// `inventory` if so: in creative always, using nothing; in survival only
/// with it to use. No inventory has nothing to use.
pub fn use_up(mode: GameMode, inventory: Option<&mut Inventory>, held: Held) -> bool {
    if mode.is_creative() {
        return true;
    }
    inventory.is_some_and(|inventory| inventory.remove_held(held))
}

/// What breaking `state` with `held` in hand gives someone in `mode`, if it
/// can be broken: in survival its drops ([`Content::roll_drops_with`],
/// rolled from `rng`, a SplitMix64 state) go into `inventory`, and a block
/// whose drops are too heavy to carry together isn't broken: the error is
/// what was rolled, all of it. Blocks that drop nothing always break.
pub fn harvest(
    mode: GameMode,
    inventory: &mut Inventory,
    content: &Content,
    state: BlockState,
    held: Option<ItemState>,
    rng: &mut u64,
) -> Result<(), Vec<ItemStack>> {
    if mode.is_creative() {
        return Ok(());
    }
    give_all(inventory, content, rolled(content, state, held, rng))
}

/// Puts all of `stacks` in `inventory`, or none, which is the error, if they
/// don't fit together.
pub fn give_all(
    inventory: &mut Inventory,
    content: &Content,
    stacks: Vec<ItemStack>,
) -> Result<(), Vec<ItemStack>> {
    match with_all(inventory, content, &stacks) {
        Some(after) => {
            *inventory = after;
            Ok(())
        }
        None => Err(stacks),
    }
}

/// `inventory` with all of `stacks` in it, if they all fit.
pub fn with_all(
    inventory: &Inventory,
    content: &Content,
    stacks: &[ItemStack],
) -> Option<Inventory> {
    // Added to a copy, as adding works out the room left after each.
    let mut after = inventory.clone();
    (stacks.iter())
        .all(|stack| after.add(content, stack.clone()).is_none())
        .then_some(after)
}

/// Can the miner carry all drops guaranteed by the block and held tool?
pub fn pickup_fits(
    content: &Content,
    inventory: &Inventory,
    state: BlockState,
    held: Option<ItemState>,
) -> bool {
    let stacks: Vec<_> = content
        .guaranteed_drops(state, held)
        .into_iter()
        .map(|(item, count)| ItemStack::new(item, count))
        .collect();
    match stacks.as_slice() {
        [] => true,
        [stack] => inventory.fits(content, stack),
        _ => with_all(inventory, content, &stacks).is_some(),
    }
}

/// What breaking `state` with `held` in hand gives, rolled from `rng`, as
/// stacks.
pub fn rolled(
    content: &Content,
    state: BlockState,
    held: Option<ItemState>,
    rng: &mut u64,
) -> Vec<ItemStack> {
    (content.roll_drops_with(state, held, rng).into_iter())
        .map(|(item, count)| ItemStack::new(item, count))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{block, fixture};
    use crate::player::Player;

    #[test]
    fn lift_follows_worn_equipment() {
        use crate::{inventory::ItemStack, worn::Worn};
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .add_systems(Update, ground_in_survival);
        let pack = fixture().default_item("fixture:flight_pack").unwrap();
        let mut worn = Worn::default();
        let mut stack = ItemStack::new(pack, 1);
        crate::portable::charge(fixture(), &mut stack, 17);
        worn.0.insert("back".into(), stack);
        let id = app
            .world_mut()
            .spawn((Player::default(), GameMode::Survival, worn))
            .id();
        app.update();
        let player = app.world().get::<Player>(id).unwrap();
        assert!(player.lift.is_some() && !player.can_fly);
        let (cost, credit) = player.lift.unwrap().payment(0).unwrap();
        let mut predicted = app.world_mut().get_mut::<Player>(id).unwrap();
        predicted.lift.as_mut().unwrap().available -= cost;
        predicted.lift_credit = credit;
        // No server reply yet. The same worn snapshot must not pay twice.
        app.update();
        let player = app.world().get::<Player>(id).unwrap();
        assert!(player.lift.unwrap().payment(player.lift_credit).is_none());
        app.world_mut().entity_mut(id).remove::<Worn>();
        app.update();
        assert!(app.world().get::<Player>(id).unwrap().lift.is_none());
    }

    /// A player may fly in creative and not in survival, from the moment
    /// it has the mode, and as it switches.
    #[test]
    fn unequipped_survivors_cannot_fly() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_systems(Update, ground_in_survival);
        let survivor = app
            .world_mut()
            .spawn((Player::default(), GameMode::Survival))
            .id();
        let flier = app
            .world_mut()
            .spawn((Player::default(), GameMode::Creative))
            .id();
        app.update();
        let can_fly = |app: &App, entity| app.world().get::<Player>(entity).unwrap().can_fly;
        assert!(!can_fly(&app, survivor));
        assert!(can_fly(&app, flier));
        *app.world_mut().get_mut::<GameMode>(flier).unwrap() = GameMode::Survival;
        *app.world_mut().get_mut::<GameMode>(survivor).unwrap() = GameMode::Creative;
        app.update();
        assert!(!can_fly(&app, flier));
        assert!(can_fly(&app, survivor));
    }

    #[test]
    fn blocks_break_into_their_items() {
        let content = fixture();
        let stone = block("stone");
        assert_eq!(
            item_for_block(content, stone),
            content.default_item("fixture:stone")
        );
        // A log on its side gives the same log as one standing up.
        let log = content.block("fixture:log").unwrap();
        let birch = log
            .state(&[("axis", "x"), ("wood", "fixture:birch")])
            .unwrap();
        let item = item_for_block(content, birch).unwrap();
        let places = content.item_state(item).unwrap().block.unwrap();
        assert_eq!(
            content
                .state(places)
                .values
                .iter()
                .find(|(k, _)| k == "wood"),
            Some(&("wood".to_owned(), "fixture:birch".to_owned()))
        );
        assert_eq!(item_for_block(content, BlockState::AIR), None);
        assert_eq!(
            item_for_block(content, content.default_state("fixture:water").unwrap()),
            None
        );
    }

    #[test]
    fn survival_uses_items_up_and_creative_doesnt() {
        let content = fixture();
        let stone = content.default_item("fixture:stone").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(content, ItemStack::one(stone));
        let held = Held {
            item: stone,
            copy: None,
        };
        assert!(use_up(GameMode::Creative, Some(&mut inventory), held));
        assert!(use_up(GameMode::Creative, None, held));
        assert_eq!(inventory.count(stone), 1);
        assert!(use_up(GameMode::Survival, Some(&mut inventory), held));
        assert!(!use_up(GameMode::Survival, Some(&mut inventory), held));
        assert!(!use_up(GameMode::Survival, None, held));
        assert!(inventory.is_empty());
    }

    /// A block that drops several things gives all of them, or, if they
    /// don't all fit, none, and isn't broken.
    #[test]
    fn several_drops_go_in_together_or_not_at_all() {
        let content = crate::testing::test_content(&[(
            "blocks/pile.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:crate_side" },
                 drops: [{ item: "fixture:stone", count: 2 }, { item: "fixture:glass" }] }"#,
        )]);
        let pile = content.default_state("test:pile").unwrap();
        let stone = content.default_item("fixture:stone").unwrap();
        let glass = content.default_item("fixture:glass").unwrap();
        let weight = |item| crate::inventory::model::item_weight(&content, item);
        // Room for the stones, not the glass as well.
        let mut inventory =
            Inventory::new().with_max_weight(2.0 * weight(stone) + weight(glass) * 0.5);
        assert!(
            harvest(
                GameMode::Survival,
                &mut inventory,
                &content,
                pile,
                None,
                &mut 0
            )
            .is_err()
        );
        assert!(inventory.is_empty());
        let mut inventory = Inventory::new();
        assert!(
            harvest(
                GameMode::Survival,
                &mut inventory,
                &content,
                pile,
                None,
                &mut 0
            )
            .is_ok()
        );
        assert_eq!((inventory.count(stone), inventory.count(glass)), (2, 1));
    }

    #[test]
    fn survival_harvests_what_fits() {
        let content = fixture();
        let stone = block("stone");
        let item = item_for_block(content, stone).unwrap();
        let each = crate::inventory::model::item_weight(content, item);
        let mut inventory = Inventory::new().with_max_weight(each * 1.5);
        assert!(
            harvest(
                GameMode::Creative,
                &mut inventory,
                content,
                stone,
                None,
                &mut 0
            )
            .is_ok()
        );
        assert!(inventory.is_empty());
        assert!(
            harvest(
                GameMode::Survival,
                &mut inventory,
                content,
                stone,
                None,
                &mut 0
            )
            .is_ok()
        );
        assert_eq!(inventory.count(item), 1);
        // Too heavy for a second: the block stays.
        assert!(
            harvest(
                GameMode::Survival,
                &mut inventory,
                content,
                stone,
                None,
                &mut 0
            )
            .is_err()
        );
        assert_eq!(inventory.count(item), 1);
    }
}
