//! Eating: an item with `food` (`content::Food`) in hand, used (right
//! click, [`UseStep::Food`]) by a survival player who could do with what
//! it feeds, starts being eaten ([`Eating`]). Held for the food's time,
//! one is eaten: taken from the inventory, each stat it feeds comes back
//! by its amount, and the player is left with what it `leaves`. Letting
//! go, putting it out of hand, dying or going creative stops it, and
//! nothing is eaten. Another one takes another click.

use bevy::prelude::*;

use crate::{crafting::give_back, stats::Dead};
use defaria_core::{
    content::{Content, Food, GameSound, ItemState},
    effect::SoundAt,
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar},
    inventory::{Inventory, model::Held},
    physics::Body,
    stats::Stats,
    use_action::{HoldingUse, UseAction, UseStep, UseSystems},
};

/// How far above a player's feet its eating is heard from, in blocks.
const MOUTH: f32 = 1.5;

pub struct FoodPlugin;

impl Plugin for FoodPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Eating>()
            .add_message::<SoundAt>()
            .add_message::<Eaten>()
            .add_systems(Update, start_eating.in_set(UseStep::Food))
            .add_systems(Update, eat.in_set(EatSystems).after(UseSystems));
    }
}

/// Where food being eaten goes down.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct EatSystems;

/// A player eating, and how long it has.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct Eating {
    /// The food being eaten.
    pub item: ItemState,
    /// Seconds it's been eaten for.
    pub elapsed: f32,
}

/// A player ate one of `item`.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Eaten {
    pub player: Entity,
    pub item: ItemState,
}

/// Whether eating `food` would bring back any of `stats`: some stat it
/// feeds isn't full.
fn could_eat(stats: &Stats, food: &Food) -> bool {
    (food.feeds.iter()).any(|(id, amount)| {
        *amount > 0.0 && stats.get(id).is_some_and(|stat| stat.value < stat.max)
    })
}

/// Food in hand, used, starts being eaten, if the player could do with
/// it. Shift passes the use on (to place a block that's food too).
fn start_eating(
    mut commands: Commands,
    content: Res<Content>,
    mut players: Query<
        (
            Entity,
            &mut UseAction,
            &Hotbar,
            &ActiveSlot,
            &Inventory,
            &Stats,
            Option<&GameMode>,
        ),
        Without<Dead>,
    >,
) {
    for (entity, mut action, hotbar, active, inventory, stats, mode) in &mut players {
        let Some(using) = action.pending() else {
            continue;
        };
        let Some(item) = hotbar.item(*active) else {
            continue;
        };
        let Some(food) = content.item_of(item).and_then(|item| item.food.as_ref()) else {
            continue;
        };
        let survival = mode.is_some_and(|mode| !mode.is_creative());
        if using.sneak
            || !survival
            || hotbar.count(active.0, inventory) == 0
            || !could_eat(stats, food)
        {
            continue;
        }
        action.claim();
        commands
            .entity(entity)
            .insert(Eating { item, elapsed: 0.0 });
    }
}

/// Eating goes on while the player holds the use button with the food in
/// hand, and after the food's time eats one.
fn eat(
    mut commands: Commands,
    time: Res<Time>,
    content: Res<Content>,
    mut sounds: MessageWriter<SoundAt>,
    mut eaten: MessageWriter<Eaten>,
    mut players: Query<(
        Entity,
        Option<&Body>,
        &mut Eating,
        &HoldingUse,
        &Hotbar,
        &ActiveSlot,
        &mut Inventory,
        &mut Stats,
        Option<&GameMode>,
        Has<Dead>,
    )>,
) {
    for (entity, body, mut eating, holding, hotbar, active, mut inventory, mut stats, mode, dead) in
        &mut players
    {
        let food = content
            .item_of(eating.item)
            .and_then(|item| item.food.as_ref());
        let survival = mode.is_some_and(|mode| !mode.is_creative());
        let going_on = holding.0 && hotbar.item(*active) == Some(eating.item) && survival && !dead;
        let Some(food) = food.filter(|_| going_on) else {
            commands.entity(entity).remove::<Eating>();
            continue;
        };
        eating.elapsed += time.delta_secs();
        if eating.elapsed < food.time {
            continue;
        }
        commands.entity(entity).remove::<Eating>();
        let held = hotbar.held(*active, &inventory).map(Held::from);
        if held.is_some_and(|held| inventory.remove_held(held)) {
            if let Some(body) = body {
                let at = body.position + bevy::math::DVec3::Y * f64::from(MOUTH);
                sounds.write_batch(SoundAt::item(&content, eating.item, GameSound::Eat, at));
            }
            for (id, amount) in &food.feeds {
                if let Some(stat) = stats.get_mut(id) {
                    stat.change(*amount);
                }
            }
            // Whatever the weight limit: it was part of what they carried.
            if let Some(leaves) = food.leaves {
                give_back(&content, &mut inventory, &vec![(leaves, 1)]);
            }
            eaten.write(Eaten {
                player: entity,
                item: eating.item,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use defaria_core::{
        block_edit::Hit,
        content::fixture,
        inventory::ItemStack,
        use_action::{Use, UseActionPlugin},
    };

    const HUNGER: &str = "fixture:hunger";

    /// A survival player with five rations in hand, at `hunger`.
    fn app(hunger: f32) -> (App, Entity, ItemState) {
        let mut app = App::new();
        let content = fixture().clone();
        let ration = content.default_item("fixture:ration").unwrap();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .insert_resource(content.clone())
            .add_plugins((UseActionPlugin, FoodPlugin));
        let mut inventory = Inventory::new();
        assert!(inventory.add(&content, ItemStack::new(ration, 5)).is_none());
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(ration));
        let mut stats = Stats::new(&content);
        stats.get_mut(HUNGER).unwrap().value = hunger;
        let player = app
            .world_mut()
            .spawn((
                UseAction::default(),
                hotbar,
                ActiveSlot::default(),
                inventory,
                stats,
                GameMode::Survival,
            ))
            .id();
        app.update();
        (app, player, ration)
    }

    /// A click with the button held from then on.
    fn click(app: &mut App, player: Entity, sneak: bool) {
        let using = Use {
            eyes: Transform::default().into(),
            target: None::<Hit>,
            sneak,
            on_item: false,
        };
        let mut entity = app.world_mut().entity_mut(player);
        entity.insert((UseAction(Some(using)), HoldingUse(true)));
    }

    fn hunger(app: &App, player: Entity) -> f32 {
        app.world()
            .get::<Stats>(player)
            .unwrap()
            .get(HUNGER)
            .unwrap()
            .value
    }

    fn rations(app: &App, player: Entity, ration: ItemState) -> u32 {
        app.world().get::<Inventory>(player).unwrap().count(ration)
    }

    fn run(app: &mut App, seconds: f32) {
        for _ in 0..(seconds / 0.1).round() as usize {
            app.update();
        }
    }

    /// Every [`Eaten`] so far.
    #[derive(Resource, Default)]
    struct Heard(Vec<Eaten>);

    /// Held for its time (the fixture's ration: 1.5 seconds), one is eaten
    /// and feeds hunger (30), kept within its most, and is heard of; then
    /// it takes another click.
    #[test]
    fn holding_eats_one() {
        let (mut app, player, ration) = app(50.0);
        let hear = |mut eaten: MessageReader<Eaten>, mut heard: ResMut<Heard>| {
            heard.0.extend(eaten.read());
        };
        app.init_resource::<Heard>().add_systems(Last, hear);
        click(&mut app, player, false);
        app.update();
        assert!(
            app.world().get::<UseAction>(player).unwrap().0.is_none(),
            "claimed"
        );
        run(&mut app, 1.2);
        assert_eq!(
            (hunger(&app, player), rations(&app, player, ration)),
            (50.0, 5)
        );
        run(&mut app, 0.4);
        assert_eq!(
            (hunger(&app, player), rations(&app, player, ration)),
            (80.0, 4)
        );
        assert!(app.world().get::<Eating>(player).is_none());
        run(&mut app, 2.0);
        assert_eq!(rations(&app, player, ration), 4, "one a click");

        click(&mut app, player, false);
        run(&mut app, 1.6);
        assert_eq!(
            (hunger(&app, player), rations(&app, player, ration)),
            (100.0, 3)
        );
        let item = ration;
        assert_eq!(
            app.world().resource::<Heard>().0,
            [Eaten { player, item }; 2]
        );
    }

    /// Eating a food that `leaves` something gives it, whatever the weight
    /// limit, with the food's own sound rather than every food's.
    #[test]
    fn eating_leaves_whats_left_and_sounds_like_itself() {
        let (mut app, player, _) = app(50.0);
        let content = fixture();
        let skewer = content.default_item("fixture:skewer").unwrap();
        let stick = content.default_item("fixture:stick").unwrap();
        #[derive(Resource, Default)]
        struct Sounds(Vec<u32>);
        let hear = |mut sounds: MessageReader<SoundAt>, mut heard: ResMut<Sounds>| {
            heard.0.extend(sounds.read().map(|sound| sound.sound));
        };
        app.init_resource::<Sounds>().add_systems(Last, hear);
        let mut entity = app.world_mut().entity_mut(player);
        entity.insert(Body::new(
            bevy::math::DVec3::ZERO,
            bevy::math::DVec3::ONE,
            0.0,
        ));
        let mut inventory = entity.get_mut::<Inventory>().unwrap();
        assert!(inventory.add(content, ItemStack::new(skewer, 2)).is_none());
        // Not even room for what it weighs now.
        inventory.max_weight = Some(0.0);
        (entity.get_mut::<Hotbar>().unwrap()).assign(0, Some(skewer));
        for left in [1, 0] {
            click(&mut app, player, false);
            run(&mut app, 0.7);
            let inventory = app.world().get::<Inventory>(player).unwrap();
            assert_eq!(inventory.count(skewer), left);
            assert_eq!(inventory.count(stick), 2 - left);
            assert_eq!(inventory.max_weight, Some(0.0));
        }
        let wood = content.sound("fixture:wood").unwrap();
        assert_ne!(content.game_sound(GameSound::Eat), Some(wood));
        assert_eq!(app.world().resource::<Sounds>().0, [wood; 2]);
    }

    /// Letting go, or changing what's in hand, stops it, and nothing is
    /// eaten.
    #[test]
    fn letting_go_stops_it() {
        let (mut app, player, ration) = app(50.0);
        click(&mut app, player, false);
        run(&mut app, 1.0);
        app.world_mut().entity_mut(player).insert(HoldingUse(false));
        run(&mut app, 2.0);
        assert_eq!(
            (hunger(&app, player), rations(&app, player, ration)),
            (50.0, 5)
        );
        assert!(app.world().get::<Eating>(player).is_none());

        click(&mut app, player, false);
        run(&mut app, 1.0);
        *app.world_mut().get_mut::<ActiveSlot>(player).unwrap() = ActiveSlot(1);
        run(&mut app, 1.0);
        assert_eq!(
            (hunger(&app, player), rations(&app, player, ration)),
            (50.0, 5)
        );
    }

    /// Full, in creative or with Shift, the use isn't eating's.
    #[test]
    fn nothing_to_eat_for() {
        for (hunger_at, mode, sneak) in [
            (100.0, GameMode::Survival, false),
            (50.0, GameMode::Creative, false),
            (50.0, GameMode::Survival, true),
        ] {
            let (mut app, player, ration) = app(hunger_at);
            *app.world_mut().get_mut::<GameMode>(player).unwrap() = mode;
            click(&mut app, player, sneak);
            app.update();
            assert!(
                app.world().get::<UseAction>(player).unwrap().0.is_some(),
                "passed on"
            );
            run(&mut app, 2.0);
            assert_eq!(rations(&app, player, ration), 5);
            assert_eq!(hunger(&app, player), hunger_at);
        }
    }
}
