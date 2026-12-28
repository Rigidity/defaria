//! Whether using food (an item with `food`, `content::Food`) eats it,
//! which both sides go by: the server starts eating
//! (`defaria_server::food`), and a client doesn't predict placing a block
//! that's food too (`block_edit::claimed_before_placing`).

use crate::{
    content::{Content, Food, ItemState},
    game_mode::GameMode,
    stats::Stats,
    use_action::Use,
};

/// The food `using` starts eating with `item` in hand, if it does: in
/// survival, while some stat it feeds isn't full. Shift passes the use on
/// (to place a block that's food too). Whether the player has one to eat
/// is the caller's to check.
pub fn eaten_by<'c>(
    content: &'c Content,
    using: &Use,
    item: ItemState,
    mode: GameMode,
    stats: &Stats,
) -> Option<&'c Food> {
    let food = content.item_of(item)?.food.as_ref()?;
    (!using.sneak && !mode.is_creative() && could_eat(stats, food)).then_some(food)
}

/// Whether eating `food` would bring back any of `stats`: some stat it
/// feeds isn't full.
fn could_eat(stats: &Stats, food: &Food) -> bool {
    (food.feeds.iter()).any(|(id, amount)| {
        *amount > 0.0 && stats.get(id).is_some_and(|stat| stat.value < stat.max)
    })
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;

    use super::*;
    use crate::content::fixture;

    const HUNGER: &str = "fixture:hunger";

    /// Food is eaten in survival by a player who could do with it, and
    /// otherwise, or with Shift, the use goes on to placing. What isn't
    /// food never is.
    #[test]
    fn food_is_eaten_only_when_it_would_feed() {
        let content = fixture();
        let ration = content.default_item("fixture:ration").unwrap();
        let stone = content.default_item("fixture:stone").unwrap();
        let eats = |item, hunger, mode, sneak| {
            let using = Use {
                eyes: Transform::default(),
                target: None,
                sneak,
                on_item: false,
            };
            let mut stats = Stats::new(content);
            stats.get_mut(HUNGER).unwrap().value = hunger;
            eaten_by(content, &using, item, mode, &stats).is_some()
        };
        assert!(eats(ration, 50.0, GameMode::Survival, false));
        assert!(!eats(ration, 100.0, GameMode::Survival, false), "full");
        assert!(!eats(ration, 50.0, GameMode::Creative, false), "creative");
        assert!(!eats(ration, 50.0, GameMode::Survival, true), "sneaking");
        assert!(!eats(stone, 50.0, GameMode::Survival, false), "not food");
    }
}
