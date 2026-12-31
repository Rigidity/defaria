//! The names of the hooks the engine calls, on either side, in one
//! place: what each side's systems call scripts by, and what the runtime
//! checks a script's `on_*` functions against as it loads, so a misspelt
//! hook (`on_tik`) is warned about rather than never called.
//!
//! A new hook gets its name here, and a place in [`ALL`].

/// A block's: a player used it (right click on it). An item's: a player
/// used it in hand and the click didn't use the block it's on.
pub const ON_USE: &str = "on_use";
/// A watering can transferred fluid to this plot.
pub const ON_WATERED: &str = "on_watered";
/// A block was put in its voxel.
pub const ON_PLACED: &str = "on_placed";
/// A block was replaced by another (air, when broken).
pub const ON_BROKEN: &str = "on_broken";
/// A player's hit is about to land on a block: its own script's, then the
/// item in hand's. What it returns is how much damage it does.
pub const ON_HIT: &str = "on_hit";
/// [`ON_HIT`] for any block (a main script's).
pub const ON_BLOCK_HIT: &str = "on_block_hit";
/// A player is about to fell a tree: its own script's. What it returns
/// says what comes down, or that nothing does.
pub const ON_FELL: &str = "on_fell";
/// [`ON_FELL`] for any tree (a main script's).
pub const ON_TREE_FELL: &str = "on_tree_fell";
/// Where a tree's logs and leaves go: a form's that names a script. The
/// one hook that runs apart from the rest (see [`super::shape`]).
pub const ON_SHAPE: &str = "on_shape";
/// The block on one face of a block changed.
pub const ON_NEIGHBOUR_CHANGED: &str = "on_neighbour_changed";
/// A block's random tick.
pub const ON_RANDOM_TICK: &str = "on_random_tick";
/// A block's scheduled tick (`block:schedule(ticks)`) came due.
pub const ON_SCHEDULED: &str = "on_scheduled";
/// A machine's network tick.
pub const ON_TICK: &str = "on_tick";
/// A recipe machine finished a recipe.
pub const ON_RECIPE_FINISHED: &str = "on_recipe_finished";
/// A machine's chunk loaded after missing time: it's handed the seconds.
pub const ON_CATCH_UP: &str = "on_catch_up";
/// A player joined (a mod's main script's, on the server).
pub const ON_PLAYER_JOINED: &str = "on_player_joined";
/// A player left (a main script's).
pub const ON_PLAYER_LEFT: &str = "on_player_left";
/// A player died (a main script's).
pub const ON_PLAYER_DIED: &str = "on_player_died";
/// A player is about to be hurt (a main script's): what it returns is
/// how much.
pub const ON_DAMAGE: &str = "on_damage";
/// A player mined a block (a main script's).
pub const ON_BLOCK_MINED: &str = "on_block_mined";
/// A player placed a block (a main script's).
pub const ON_BLOCK_PLACED: &str = "on_block_placed";
/// A player made something by hand (a main script's).
pub const ON_CRAFTED: &str = "on_crafted";
/// A player's tool wore through (a main script's).
pub const ON_TOOL_BROKE: &str = "on_tool_broke";
/// A player ate something (a main script's).
pub const ON_ITEM_EATEN: &str = "on_item_eaten";
/// A player who died came back (a main script's).
pub const ON_PLAYER_RESPAWNED: &str = "on_player_respawned";
/// A player said something (a main script's): `false` drops it.
pub const ON_CHAT: &str = "on_chat";
/// A player finished a quest (a main script's).
pub const ON_QUEST_DONE: &str = "on_quest_done";
/// A player found a clue they hadn't before (a main script's).
pub const ON_CLUE_FOUND: &str = "on_clue_found";
/// A ship left the launch site or landed (main scripts).
pub const ON_SHIP_LAUNCHED: &str = "on_ship_launched";
pub const ON_SHIP_LANDED: &str = "on_ship_landed";
/// A client joined a world (the client's).
pub const ON_JOIN: &str = "on_join";
/// The same mod's scripts on the other side sent a message (both sides').
pub const ON_MESSAGE: &str = "on_message";

/// Every hook the engine calls, on either side.
pub const ALL: &[&str] = &[
    ON_USE,
    ON_WATERED,
    ON_PLACED,
    ON_BROKEN,
    ON_HIT,
    ON_BLOCK_HIT,
    ON_FELL,
    ON_TREE_FELL,
    ON_SHAPE,
    ON_NEIGHBOUR_CHANGED,
    ON_RANDOM_TICK,
    ON_SCHEDULED,
    ON_TICK,
    ON_RECIPE_FINISHED,
    ON_CATCH_UP,
    ON_PLAYER_JOINED,
    ON_PLAYER_LEFT,
    ON_PLAYER_DIED,
    ON_DAMAGE,
    ON_BLOCK_MINED,
    ON_CHAT,
    ON_QUEST_DONE,
    ON_CLUE_FOUND,
    ON_SHIP_LAUNCHED,
    ON_SHIP_LANDED,
    ON_BLOCK_PLACED,
    ON_CRAFTED,
    ON_TOOL_BROKE,
    ON_ITEM_EATEN,
    ON_PLAYER_RESPAWNED,
    ON_JOIN,
    ON_MESSAGE,
];

/// The mod-wide hooks, which only a mod's main script has.
pub const MAIN: &[&str] = &[
    ON_PLAYER_JOINED,
    ON_PLAYER_LEFT,
    ON_PLAYER_DIED,
    ON_PLAYER_RESPAWNED,
    ON_BLOCK_HIT,
    ON_TREE_FELL,
    ON_BLOCK_MINED,
    ON_BLOCK_PLACED,
    ON_CRAFTED,
    ON_TOOL_BROKE,
    ON_ITEM_EATEN,
    ON_DAMAGE,
    ON_CHAT,
    ON_QUEST_DONE,
    ON_CLUE_FOUND,
    ON_SHIP_LAUNCHED,
    ON_SHIP_LANDED,
];

/// Whether `name` is a hook the engine calls.
pub fn is_hook(name: &str) -> bool {
    ALL.contains(&name)
}

/// The most edits a name may be from a hook's for a warning to suggest
/// that hook: further off, it's more likely a helper than a misspelling.
const NEAR: usize = 3;

/// The hook whose name is nearest `name` (by edits: letters added,
/// removed or changed), if one is near enough to be what was meant, for
/// a warning about a misspelt one.
pub fn nearest(name: &str) -> Option<&'static str> {
    ALL.iter()
        .map(|&hook| (edits(name, hook), hook))
        .min()
        .filter(|&(edits, _)| edits <= NEAR)
        .map(|(_, hook)| hook)
}

/// The Levenshtein distance between `a` and `b`, by characters.
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(ca != *cb));
            diagonal = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_edits() {
        assert_eq!(edits("", ""), 0);
        assert_eq!(edits("on_tick", "on_tick"), 0);
        assert_eq!(edits("on_tik", "on_tick"), 1);
        assert_eq!(edits("on_used", "on_use"), 1);
        assert_eq!(edits("kitten", "sitting"), 3);
    }

    #[test]
    fn finds_the_nearest_hook() {
        assert_eq!(nearest("on_used"), Some(ON_USE));
        assert_eq!(nearest("on_tik"), Some(ON_TICK));
        assert_eq!(nearest("on_place"), Some(ON_PLACED));
        assert_eq!(nearest("on_neighbor_changed"), Some(ON_NEIGHBOUR_CHANGED));
        assert_eq!(nearest("on_mesage"), Some(ON_MESSAGE));
        // Nothing like a hook: a helper, not a misspelling.
        assert_eq!(nearest("on_ground"), None);
    }

    #[test]
    fn knows_every_hook_and_nothing_else() {
        for hook in ALL {
            assert!(is_hook(hook));
            assert!(hook.starts_with("on_"));
        }
        for hook in MAIN {
            assert!(is_hook(hook), "{hook}");
        }
        assert!(!is_hook("on_used"));
        assert!(!is_hook("use"));
    }
}
