//! Players' saved state: what they carry, their hotbar and the slot in
//! hand, what they wear, their game mode, their stats, their quests and where they were, kept by their id
//! (`PlayerId`) in the world's `players/<id>.json5`.
//!
//! A player who joins gets what they had when they were last saved: from
//! this run, if they left since the server started (kept in memory, so a
//! world kept in memory keeps its players too), or from their file. A
//! player new to the world starts in survival, with what
//! `defaria_core::inventory::player` says, on the ground where new players
//! start (`spawn`).
//! Every player is saved with the chunks and at no other time: every
//! [`autosave_seconds`](defaria_core::streaming::StreamingSettings::autosave_seconds),
//! when the server stops, and soon after anyone leaves ([`SaveNow`]), who
//! waits for it ([`PlayersWaiting`]). Were the server killed with only one
//! side of what a player did saved, what they'd put in a crate would be
//! lost, and what they'd taken doubled. A player without an id (a test's)
//! starts new and isn't saved.

use std::path::PathBuf;

use bevy::{platform::collections::HashMap, prelude::*};

use defaria_core::inventory::{
    Inventory, ItemStack,
    model::is_unique,
    player::new_player,
    saved::{restore, saved_name},
};

use crate::{
    crafting::{CraftingQueue, give_back},
    respawn_point::{CheckAir, CheckingRespawnPoint, RespawnElsewhere, RespawnPoint},
    save::player::{
        self as file, PLAYER_FORMAT, PlayerFile, SavedFluid, SavedLook, SavedPosition, SavedStack,
    },
    script::storage::PlayerScriptData,
    spawn::{PlaceOnGround, put_player},
    stats::Dead,
    streaming::{BeforeChunkSave, ChunksSaving, SaveNow, SaveOnExit, WorldSource},
    warnings::Warnings,
};
use defaria_core::{
    clue::ClueLog,
    content::Content,
    fluid::FluidAmount,
    game_mode::GameMode,
    hotbar::{ActiveSlot, HOTBAR_SLOTS, Hotbar},
    identity::PlayerId,
    physics::Body,
    player::{Look, Player},
    quest::QuestLog,
    recipe_knowledge::RecipeKnowledge,
    save::{WorldFiles, WorldFolder},
    stats::Stats,
    worn::Worn,
};

pub struct PlayerInventoryPlugin;

impl Plugin for PlayerInventoryPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LeftPlayers>()
            .init_resource::<PlayersWaiting>()
            // `streaming`'s and `planet`'s, for apps without them.
            .init_resource::<ChunksSaving>()
            .init_resource::<SaveNow>()
            .init_resource::<NewPlayerMode>()
            .init_resource::<WorldFiles>()
            .add_observer(equip_new_player)
            .add_observer(save_leaving_player)
            .add_systems(Update, save_players.after(BeforeChunkSave))
            .add_systems(SaveOnExit, save_players.after(BeforeChunkSave));
    }
}

/// The game mode a player with no file starts in: survival, but in
/// headless runs and tests, whose scenarios fly the camera about, creative.
/// (A player's mode is saved in their file, and they come back in it.)
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPlayerMode(pub GameMode);

impl Default for NewPlayerMode {
    fn default() -> Self {
        Self(GameMode::Survival)
    }
}

/// The players who left since the server started, as they were saved:
/// who they are when they come back, before their files (which a world in
/// memory hasn't got).
#[derive(Resource, Debug, Default)]
pub struct LeftPlayers(pub HashMap<PlayerId, LeftPlayer>);

/// A player who left, or is on their way from another planet.
#[derive(Debug, Clone, PartialEq)]
pub struct LeftPlayer {
    pub file: PlayerFile,
    /// Whether they're a [`KeepSavedPlayer`], and still are here.
    pub keep_saved: bool,
}

/// The files of the players who left this planet since its last save, held
/// ([`WorldFiles::hold`]) until its next, which has what they did here in
/// it.
#[derive(Resource, Debug, Default)]
pub struct PlayersWaiting(Vec<PathBuf>);

impl PlayersWaiting {
    /// Has player `id` saved with the chunks, as `saved`, in the world in
    /// `folder` (if it has one).
    pub fn save(
        &mut self,
        files: &WorldFiles,
        folder: Option<&WorldFolder>,
        id: PlayerId,
        saved: &PlayerFile,
    ) {
        if let Some(folder) = folder {
            let path = file::path(&folder.0, id);
            files.hold(path.clone());
            file::write(files, &folder.0, id, saved);
            self.0.push(path);
        }
    }
}

/// A player whose file couldn't be read: they play as a new player, on
/// every planet they go to until they leave, and their file isn't saved
/// over (it may be from a newer build, or only unreadable for now, and
/// still hold their things).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct KeepSavedPlayer;

/// What a player whose file can't be read is told as they join.
const UNREADABLE: &str = "What this world saved of you can't be read, so you start as a new player. \
     It's left as it is, and what you carry from here on isn't saved.";

/// Gives each player what they had as they appear: what they had when
/// they were last saved, or a new player's.
fn equip_new_player(
    add: On<Add<Player>>,
    ids: Query<(&PlayerId, Option<&Name>)>,
    content: Res<Content>,
    (folder, files): (Option<Res<WorldFolder>>, Res<WorldFiles>),
    source: Option<Res<WorldSource>>,
    left: Res<LeftPlayers>,
    mode: Res<NewPlayerMode>,
    mut warnings: Option<ResMut<Warnings>>,
    mut commands: Commands,
) {
    let entity = add.entity;
    let planets = WhichPlanet::new(&content, source.as_deref());
    let saved = match ids.get(entity) {
        Ok((id, name)) => match left.0.get(id) {
            Some(left) => {
                if left.keep_saved {
                    commands.entity(entity).insert(KeepSavedPlayer);
                }
                Some(left.file.clone())
            }
            // It may be waiting to be written, by a planet that's stopped.
            None => folder.and_then(|folder| match file::read_latest(&files, &folder.0, *id) {
                Ok(saved) => saved,
                Err(error) => {
                    let name = name.map_or("a player", Name::as_str);
                    error!("{error}; {name} starts as a new player, and isn't saved over it");
                    commands.entity(entity).insert(KeepSavedPlayer);
                    if let Some(warnings) = &mut warnings {
                        warnings.tell(*id, UNREADABLE.into());
                    }
                    None
                }
            }),
        },
        Err(_) => None,
    };
    let Some(saved) = saved else {
        let (inventory, hotbar) = new_player(&content);
        commands.entity(entity).insert_if_new((
            inventory,
            hotbar,
            ActiveSlot::default(),
            mode.0,
            PlaceOnGround,
            PlayerScriptData::default(),
            crate::location::Visits::default(),
        ));
        return;
    };
    let (mut inventory, hotbar, active) = load(&saved, &content);
    let worn = load_worn(&saved, &content, &mut inventory);
    let stats = Stats::with_values(&saved.stats, &content);
    let mut player = commands.entity(entity);
    player.insert_if_new((
        inventory,
        hotbar,
        active,
        saved.game_mode,
        PlayerScriptData(saved.script_data.clone()),
    ));
    // Over the empty logs every player is given (`quest`, `clue`), the empty
    // knowledge (`recipe_knowledge`) and the nothing they wear.
    player.insert((
        saved.quests.clone(),
        saved.recipes.clone(),
        saved.clues.clone(),
        saved.visits.clone(),
        worn,
    ));
    // A respawn point counts only on its own planet.
    let respawn = match saved.respawn {
        Some(point) if planets.here(&saved.respawn_planet) => Some(point),
        Some(point) => {
            player.insert(RespawnElsewhere {
                planet: planets.named(&saved.respawn_planet),
                point: IVec3::from_array(point),
            });
            None
        }
        None => None,
    };
    if let Some(point) = respawn {
        player.insert(RespawnPoint(IVec3::from_array(point)));
    }
    if stats.is_dead() {
        let name = ids.get(entity).ok().and_then(|(_, name)| name);
        player.insert(Dead::saved(name));
    }
    // Over the starting stats every player is given (`stats`).
    player.insert(stats);
    // Where they were counts only on the planet they were on: arriving on
    // another, they start where new players do.
    let position = saved.position.filter(|_| planets.here(&saved.planet));
    match position {
        Some(position) => {
            player.queue(move |mut entity: EntityWorldMut| {
                put_at(&mut entity, position);
            });
        }
        // Saved while respawning at their respawn point, waiting for its
        // chunk: they go on doing so.
        None => match respawn
            .filter(|_| saved.checking_air == Some(CheckAir::Bed) || saved.format < 20)
        {
            Some(point) => {
                let point = RespawnPoint(IVec3::from_array(point));
                player
                    .queue(move |mut entity: EntityWorldMut| {
                        put_player(&mut entity, point.feet(), false, None);
                    })
                    .insert((PlaceOnGround, CheckingRespawnPoint, CheckAir::Bed));
            }
            None => {
                player.insert(PlaceOnGround);
                if saved.checking_air.is_some() {
                    player.insert(CheckAir::Start);
                }
            }
        },
    }
}

/// The planet this server plays and the one its world starts on, which a
/// player's file names none of before format 13.
struct WhichPlanet {
    this: Option<String>,
    start: Option<String>,
}

impl WhichPlanet {
    fn new(content: &Content, source: Option<&WorldSource>) -> Self {
        let this = content.planet().map(|planet| planet.id.clone());
        let start = source
            .and_then(|source| source.start.clone())
            .or_else(|| this.clone());
        Self { this, start }
    }

    /// Whether a file's `planet` (or `respawn_planet`) is this one.
    fn here(&self, planet: &Option<String>) -> bool {
        planet.as_ref().or(self.start.as_ref()) == self.this.as_ref()
    }

    /// The planet a file's `planet` names, by id.
    fn named(&self, planet: &Option<String>) -> String {
        planet
            .clone()
            .or_else(|| self.start.clone())
            .unwrap_or_default()
    }
}

/// Puts a player where `position` says, at once.
fn put_at(entity: &mut EntityWorldMut, position: SavedPosition) {
    let feet = bevy::math::DVec3::from_array(position.feet);
    if !feet.is_finite() {
        warn!("a saved player was at {feet}; they start where new players do");
        entity.insert(PlaceOnGround);
        return;
    }
    let look = position.look.and_then(SavedLook::look);
    put_player(entity, feet, position.flying, look);
}

/// The most copies of a unique item one saved entry may stand for: more is
/// a mistake in a file edited by hand.
const MAX_COPIES: u32 = 10_000;

/// One saved stack. A copy of a unique item is saved on its own, but copies
/// alike are counted together while its mod is gone, and there are at most
/// [`MAX_COPIES`] in one.
fn load_stack(content: &Content, stack: &SavedStack, what: &str) -> ItemStack {
    let fluid = stack.fluid.as_ref().map(|held| FluidAmount {
        fluid: held.fluid.clone(),
        amount: held.amount,
    });
    let (item, data) = restore(
        content,
        &stack.item,
        fluid,
        stack.data.clone(),
        stack.wear,
        stack.packed.as_ref(),
        what,
    );
    let mut count = stack.count;
    if data.packed.is_some() {
        count = count.min(1);
    } else if is_unique(content, item) && count > MAX_COPIES {
        warn!(
            "{what} has {count} of unique `{}`; keeping {MAX_COPIES}",
            stack.item
        );
        count = MAX_COPIES;
    }
    ItemStack { item, data, count }
}

fn save_stack(content: &Content, stack: &ItemStack) -> Option<SavedStack> {
    Some(SavedStack {
        item: saved_name(content, stack)?,
        count: stack.count,
        fluid: stack.data.fluid.as_ref().map(|held| SavedFluid {
            fluid: held.fluid.clone(),
            amount: held.amount,
        }),
        data: stack.data.table.clone(),
        wear: stack.data.wear,
        packed: stack.data.packed.as_ref().map(|packed| packed.save()),
    })
}

/// Flight records must preserve each worn item, even if the destination
/// puts it back in the pack because its slot is different.
pub(crate) fn keeps_worn(saved: &PlayerFile, content: &Content) -> bool {
    saved.worn.values().all(|stack| {
        stack.count == 1
            && save_stack(content, &load_stack(content, stack, "what a player wears")).as_ref()
                == Some(stack)
    })
}

/// What `saved` wears. What isn't worn there now (its mod, or the planet's
/// player, has changed) goes in `inventory`, which has no limit yet.
fn load_worn(saved: &PlayerFile, content: &Content, inventory: &mut Inventory) -> Worn {
    let one = |stack: &SavedStack| ItemStack {
        count: 1,
        ..load_stack(content, stack, "what a player wears")
    };
    let worn = saved.worn.iter().filter(|(_, stack)| stack.count > 0);
    let mut worn = Worn(
        worn.map(|(slot, stack)| (slot.clone(), one(stack)))
            .collect(),
    );
    for stack in worn.take_misplaced(content) {
        inventory.add(content, stack);
    }
    worn
}

/// What `saved` holds. Items no loaded mod defines are kept as they were
/// saved ([`restore`]), but the hotbar forgets them.
pub fn load(saved: &PlayerFile, content: &Content) -> (Inventory, Hotbar, ActiveSlot) {
    let mut inventory = Inventory::new();
    // The copy each saved stack of a unique item became, for the hotbar.
    let mut copies = Vec::with_capacity(saved.inventory.len());
    for stack in &saved.inventory {
        let stack = load_stack(content, stack, "the saved inventory");
        let (item, count) = (stack.item, stack.count);
        // Saved, so it fitted: the limit only applies from here on.
        inventory.add(content, stack);
        let copy = (inventory.entries().last())
            .filter(|stack| stack.item == item && stack.data.copy.is_some() && count > 0);
        copies.push(copy.cloned());
    }
    let mut hotbar = Hotbar::default();
    for (slot, name) in saved.hotbar.iter().take(HOTBAR_SLOTS).enumerate() {
        hotbar.0[slot] = (name.as_deref()).and_then(|name| content.saved_item(name));
        let copy = (saved.hotbar_copies.get(slot).copied().flatten())
            .and_then(|index| copies.get(index)?.as_ref());
        if let Some(stack) = copy
            && hotbar.0[slot] == Some(stack.item)
        {
            hotbar.bind(slot, stack);
        }
    }
    let active = ActiveSlot(saved.active_slot.min(HOTBAR_SLOTS - 1));
    (inventory, hotbar, active)
}

/// What a player's file saves for this inventory, hotbar, active slot and
/// game mode (with no name or position: [`saved_player`] adds them).
pub fn save(
    inventory: &Inventory,
    hotbar: &Hotbar,
    active: ActiveSlot,
    mode: GameMode,
    content: &Content,
) -> PlayerFile {
    // The number of each entry saved, for the hotbar to name copies by.
    let mut copies = Vec::with_capacity(inventory.entries().len());
    let stacks = inventory
        .entries()
        .iter()
        .filter_map(|stack| save_stack(content, stack).inspect(|_| copies.push(stack.data.copy)));
    let stacks: Vec<SavedStack> = stacks.collect();
    let names = (hotbar.0.iter()).map(|item| item.and_then(|item| content.saved_item_name(item)));
    let mut hotbar_copies: Vec<Option<usize>> = (0..HOTBAR_SLOTS)
        .map(|slot| {
            let copy = hotbar.copy(slot)?;
            copies.iter().position(|&saved| saved == Some(copy))
        })
        .collect();
    if hotbar_copies.iter().all(Option::is_none) {
        hotbar_copies.clear();
    }
    PlayerFile {
        format: PLAYER_FORMAT,
        name: String::new(),
        planet: None,
        position: None,
        game_mode: mode,
        active_slot: active.0,
        hotbar: names.collect(),
        hotbar_copies,
        inventory: stacks,
        worn: default(),
        stats: default(),
        script_data: default(),
        quests: default(),
        respawn: None,
        respawn_planet: None,
        recipes: default(),
        checking_air: None,
        visits: default(),
        clues: default(),
    }
}

/// What's saved of a player.
pub(crate) type Saved<'a> = (
    &'a PlayerId,
    Option<&'a Name>,
    &'a Inventory,
    &'a Hotbar,
    &'a ActiveSlot,
    &'a GameMode,
    Option<(&'a Body, &'a Player, &'a Look)>,
    Option<&'a CraftingQueue>,
    Option<&'a Stats>,
    (Option<&'a PlaceOnGround>, Option<&'a CheckAir>),
    Option<&'a PlayerScriptData>,
    Option<&'a QuestLog>,
    (Option<&'a RespawnPoint>, Option<&'a RespawnElsewhere>),
    Option<&'a RecipeKnowledge>,
    (
        Option<&'a ClueLog>,
        Option<&'a crate::location::Visits>,
        Option<&'a Worn>,
    ),
);

/// A player's file, as they are now.
pub(crate) fn saved_player(
    (
        _,
        name,
        inventory,
        hotbar,
        active,
        mode,
        body,
        crafting,
        stats,
        (placing, checking_air),
        script_data,
        quests,
        (respawn, elsewhere),
        recipes,
        (clues, visits, worn),
    ): Saved,
    content: &Content,
) -> PlayerFile {
    let planet = content.planet().map(|planet| planet.id.clone());
    let (respawn, respawn_planet) = match (respawn, elsewhere) {
        (Some(point), _) => (Some(point.0.to_array()), planet.clone()),
        (None, Some(elsewhere)) => (
            Some(elsewhere.point.to_array()),
            Some(elsewhere.planet.clone()),
        ),
        (None, None) => (None, None),
    };
    // What's queued isn't saved: what it took is, as if it were cancelled.
    let mut inventory = inventory.clone();
    if let Some(crafting) = crafting {
        give_back(content, &mut inventory, &crafting.refund());
    }
    PlayerFile {
        name: name
            .map(|name| name.as_str().to_owned())
            .unwrap_or_default(),
        // Still waiting for the ground, they wait again when they're back.
        position: body
            .filter(|_| placing.is_none() && checking_air.is_none())
            .map(|(body, player, look)| SavedPosition {
                feet: body.position.to_array(),
                flying: player.flying,
                look: Some((*look).into()),
            }),
        stats: stats.map(Stats::values).unwrap_or_default(),
        script_data: script_data.map(|data| data.0.clone()).unwrap_or_default(),
        quests: quests.cloned().unwrap_or_default(),
        planet,
        respawn,
        respawn_planet,
        recipes: recipes.cloned().unwrap_or_default(),
        checking_air: checking_air.map(|stage| match stage {
            CheckAir::Bed => CheckAir::Bed,
            CheckAir::Start | CheckAir::Leaving => CheckAir::Start,
        }),
        visits: visits.cloned().unwrap_or_default(),
        clues: clues.cloned().unwrap_or_default(),
        worn: (worn.iter().flat_map(|worn| &worn.0))
            .filter_map(|(slot, stack)| Some((slot.clone(), save_stack(content, stack)?)))
            .collect(),
        ..save(&inventory, hotbar, *active, *mode, content)
    }
}

/// A player who leaves is kept as they went, for when they come back this
/// run, and saved so with the world, soon. But for a [`KeepSavedPlayer`],
/// whose file is tried again when they're back.
fn save_leaving_player(
    remove: On<Remove<PlayerId>>,
    players: Query<(Saved, Has<KeepSavedPlayer>)>,
    content: Res<Content>,
    folder: Option<Res<WorldFolder>>,
    files: Res<WorldFiles>,
    mut left: ResMut<LeftPlayers>,
    mut waiting: ResMut<PlayersWaiting>,
    mut save_now: ResMut<SaveNow>,
) {
    let Ok((player, keep_saved)) = players.get(remove.entity) else {
        return;
    };
    let id = *player.0;
    if keep_saved {
        // What they came from another planet with, if they did.
        left.0.remove(&id);
        return;
    }
    let file = saved_player(player, &content);
    waiting.save(&files, folder.as_deref(), id, &file);
    let left_player = LeftPlayer {
        file,
        keep_saved: false,
    };
    left.0.insert(id, left_player);
    save_now.ask(SaveNow::Soon);
}

/// Saves every player, and those who've left, with the loaded chunks.
fn save_players(
    saving: Res<ChunksSaving>,
    mut waiting: ResMut<PlayersWaiting>,
    folder: Option<Res<WorldFolder>>,
    files: Res<WorldFiles>,
    content: Res<Content>,
    players: Query<Saved, Without<KeepSavedPlayer>>,
) {
    if !saving.loaded {
        return;
    }
    for path in waiting.0.drain(..) {
        files.release(&path);
    }
    // Only to disk: those playing aren't looked up in memory, and are kept
    // there as they leave.
    let Some(folder) = folder else {
        return;
    };
    for player in &players {
        let id = *player.0;
        let saved = saved_player(player, &content);
        file::write(&files, &folder.0, id, &saved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        save::WorldStore,
        streaming::plan_exit_save,
        testing::{finish_saving, planet_folder},
    };
    use std::time::Duration;

    use bevy::{ecs::system::RunSystemOnce, math::DVec3, time::TimeUpdateStrategy};
    use defaria_core::{
        content::{block, fixture},
        player::{Look, player},
        streaming::StreamingSettings,
        testing::temp_folder,
        world::{ChunkCoord, Voxels},
        worn::max_weight,
    };

    /// An app with players' saves and nothing else, in the world in
    /// `folder` (in memory without).
    fn app(folder: Option<std::path::PathBuf>) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(fixture().clone())
            .add_plugins(crate::inventory::InventoryPlugin);
        if let Some(folder) = folder {
            app.insert_resource(WorldFolder(folder))
                .insert_resource(WorldFiles::at_once());
        }
        app
    }

    /// A player joining, as the server spawns them: their id (if any) with
    /// the rest.
    fn join(app: &mut App, id: Option<PlayerId>) -> Entity {
        let body = player(DVec3::new(1.0, 2.0, 3.0), Look::default());
        let entity = match id {
            Some(id) => app.world_mut().spawn((id, body)).id(),
            None => app.world_mut().spawn(body).id(),
        };
        app.world_mut().flush();
        entity
    }

    /// A frame that saves the world, as `streaming` has it.
    fn save_world(app: &mut App) {
        app.world_mut().resource_mut::<ChunksSaving>().loaded = true;
        app.update();
        app.world_mut().resource_mut::<ChunksSaving>().loaded = false;
    }

    #[test]
    fn only_new_kinds_fill_gaps_in_arrival_order() {
        let mut app = app(None);
        let player = join(&mut app, None);
        let content = fixture();
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let stone_pick = content
            .item("fixture:pickaxe")
            .unwrap()
            .state(&[("head", "fixture:stone")])
            .unwrap();
        let axe = content.default_item("fixture:axe").unwrap();
        let mut expected = new_player(content).1;
        let mut bar = app.world_mut().get_mut::<Hotbar>(player).unwrap();
        bar.assign(0, Some(axe)); // Reserved even at zero.
        for i in [1, 3, 5] {
            bar.assign(i, None);
        }
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.add(content, ItemStack::new(pickaxe, 2));
        inventory.add(content, ItemStack::one(stone_pick));
        app.update();
        expected.assign(0, Some(axe));
        expected.assign(1, Some(pickaxe));
        expected.assign(3, Some(stone_pick));
        expected.assign(5, None);
        let kinds = |app: &App| app.world().get::<Hotbar>(player).unwrap().0;
        assert_eq!(kinds(&app), expected.0);
        assert_eq!(app.world().get::<ActiveSlot>(player), Some(&ActiveSlot(0)));
        // Getting the reserved item leaves it in its slot, without a duplicate.
        app.world_mut()
            .get_mut::<Inventory>(player)
            .unwrap()
            .add(content, ItemStack::one(axe));
        app.update();
        assert_eq!(kinds(&app), expected.0);
    }

    /// The hotbar can't name items no mod defines, so they don't fill it.
    #[test]
    fn missing_items_dont_go_on_the_hotbar() {
        let mut app = app(None);
        let player = join(&mut app, None);
        app.world_mut()
            .get_mut::<Hotbar>(player)
            .unwrap()
            .assign(3, None);
        let before = app.world().get::<Hotbar>(player).unwrap().clone();
        let (item, data) = restore(fixture(), "gone:gem", None, None, 0, None, "a test");
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        inventory.add(
            fixture(),
            ItemStack {
                item,
                data,
                count: 2,
            },
        );
        app.update();
        assert_eq!(app.world().get::<Hotbar>(player), Some(&before));
    }

    #[test]
    fn a_cleared_slot_stays_clear_until_out_and_reacquired_even_across_a_save() {
        let mut app = app(None);
        let id = PlayerId([4; 32]);
        let first = join(&mut app, Some(id));
        let item = fixture().default_item("fixture:pickaxe").unwrap();
        let give = |app: &mut App, player| {
            app.world_mut()
                .get_mut::<Inventory>(player)
                .unwrap()
                .add(fixture(), ItemStack::one(item));
            app.update();
        };
        let kit = new_player(fixture()).1;
        give(&mut app, first);
        assert_eq!(app.world().get::<Hotbar>(first), Some(&kit), "full");
        app.world_mut()
            .get_mut::<Hotbar>(first)
            .unwrap()
            .assign(0, None);
        give(&mut app, first);
        assert_eq!(app.world().get::<Hotbar>(first).unwrap().0[0], None);
        app.world_mut()
            .get_mut::<Inventory>(first)
            .unwrap()
            .remove(item, 2);
        app.update();
        give(&mut app, first);
        assert_eq!(app.world().get::<Hotbar>(first).unwrap().0[0], Some(item));
        app.world_mut()
            .get_mut::<Hotbar>(first)
            .unwrap()
            .assign(0, None);
        // Returning a worn copy in the same frame is still the same kind.
        let mut inventory = app.world_mut().get_mut::<Inventory>(first).unwrap();
        assert!(inventory.remove(item, 1));
        let mut worn = ItemStack::one(item);
        worn.data.wear = 1000;
        inventory.add(fixture(), worn);
        app.update();
        assert_eq!(app.world().get::<Hotbar>(first).unwrap().0[0], None);

        app.world_mut().despawn(first);
        let again = join(&mut app, Some(id));
        app.update();
        assert_eq!(app.world().get::<Hotbar>(again).unwrap().0[0], None);
        give(&mut app, again);
        assert_eq!(app.world().get::<Inventory>(again).unwrap().count(item), 2);
        assert_eq!(app.world().get::<Hotbar>(again).unwrap().0[0], None);
    }

    /// A player keeps their respawn point when they leave, and one who
    /// left while respawning at it (waiting for its chunk) goes on doing so
    /// when they're back, rather than starting where new players do.
    #[test]
    fn a_respawn_point_is_kept_and_respawning_at_it_goes_on() {
        let mut app = app(None);
        let id = PlayerId([7; 32]);
        let point = IVec3::new(40, 12, -3);
        let first = join(&mut app, Some(id));
        let world = app.world_mut();
        world.entity_mut(first).remove::<PlaceOnGround>();
        world.entity_mut(first).insert(RespawnPoint(point));
        world.despawn(first);
        let again = join(&mut app, Some(id));
        app.update();
        let world = app.world();
        assert_eq!(world.get::<RespawnPoint>(again), Some(&RespawnPoint(point)));
        assert!(world.get::<CheckingRespawnPoint>(again).is_none());
        assert_eq!(
            world.get::<Body>(again).unwrap().position,
            DVec3::new(1.0, 2.0, 3.0),
            "where they were"
        );

        // Leaving while respawning at it.
        let world = app.world_mut();
        world
            .entity_mut(again)
            .insert((PlaceOnGround, CheckingRespawnPoint, CheckAir::Bed));
        world.despawn(again);
        let back = join(&mut app, Some(id));
        app.update();
        let world = app.world();
        assert!(world.get::<CheckingRespawnPoint>(back).is_some());
        assert!(world.get::<PlaceOnGround>(back).is_some());
        assert_eq!(
            world.get::<Body>(back).unwrap().position,
            RespawnPoint(point).feet()
        );
    }

    #[test]
    fn rejoining_during_fallback_resumes_the_check_but_normal_travel_does_not() {
        for stage in [Some(CheckAir::Start), Some(CheckAir::Leaving), None] {
            let mut app = app(None);
            let id = PlayerId([5; 32]);
            let first = join(&mut app, Some(id));
            let mut entity = app.world_mut().entity_mut(first);
            entity.insert(PlaceOnGround);
            if let Some(check) = stage {
                entity.insert(check);
            } else {
                entity.insert(RespawnPoint(IVec3::X));
            }
            entity.despawn();
            let again = join(&mut app, Some(id));
            app.update();
            assert_eq!(
                app.world().get::<CheckAir>(again).copied(),
                stage.map(|_| CheckAir::Start)
            );
            assert!(app.world().get::<CheckingRespawnPoint>(again).is_none());
        }
    }

    /// A file saying the player's on another planet, with their respawn
    /// point there: they start where new players do, and the point
    /// doesn't count here, but is kept; leaving saves them as on this
    /// planet, with their point still on the other.
    #[test]
    fn a_player_from_another_planet_starts_anew_here() {
        let mut app = app(None);
        let id = PlayerId([5; 32]);
        let here = fixture().planet().unwrap().id.clone();
        let file = PlayerFile {
            planet: Some("fixture:elsewhere".into()),
            position: Some(SavedPosition {
                feet: [7.0, 8.0, 9.0],
                flying: false,
                look: None,
            }),
            respawn: Some([1, 2, 3]),
            respawn_planet: Some("fixture:elsewhere".into()),
            ..save(
                &Inventory::new(),
                &Hotbar::default(),
                ActiveSlot(0),
                GameMode::Creative,
                fixture(),
            )
        };
        app.world_mut().resource_mut::<LeftPlayers>().0.insert(
            id,
            LeftPlayer {
                file,
                keep_saved: false,
            },
        );
        let player = join(&mut app, Some(id));
        app.update();
        let world = app.world();
        assert!(world.get::<PlaceOnGround>(player).is_some());
        assert!(world.get::<RespawnPoint>(player).is_none());
        assert_eq!(
            world.get::<RespawnElsewhere>(player),
            Some(&RespawnElsewhere {
                planet: "fixture:elsewhere".into(),
                point: IVec3::new(1, 2, 3),
            })
        );
        let world = app.world_mut();
        world.entity_mut(player).remove::<PlaceOnGround>();
        world.despawn(player);
        let saved = app.world().resource::<LeftPlayers>().0[&id].file.clone();
        assert_eq!(saved.planet, Some(here));
        assert_eq!(saved.respawn, Some([1, 2, 3]));
        assert_eq!(saved.respawn_planet.as_deref(), Some("fixture:elsewhere"));
    }

    /// One whose file is still waiting to be written, as it was by a planet
    /// that's stopped since, comes back as it has them, not as the disk does.
    #[test]
    fn a_player_comes_back_as_the_file_waiting_to_be_written_has_them() {
        let folder = temp_folder("players-waiting");
        let mut app = app(Some(folder.clone()));
        let id = PlayerId([6; 32]);
        let saved = |slot| {
            save(
                &Inventory::new(),
                &Hotbar::default(),
                ActiveSlot(slot),
                GameMode::Creative,
                fixture(),
            )
        };
        file::write(&WorldFiles::at_once(), &folder, id, &saved(4));
        let files = WorldFiles::default();
        file::write(&files, &folder, id, &saved(7));
        app.insert_resource(files);
        let player = join(&mut app, Some(id));
        assert_eq!(app.world().get::<ActiveSlot>(player), Some(&ActiveSlot(7)));
    }

    /// One whose file can't be read, come from another planet, plays with
    /// what they came with, and still isn't saved over it. Once they've
    /// left, their file is tried again.
    #[test]
    fn a_player_come_from_another_planet_keeps_an_unreadable_file() {
        let folder = temp_folder("players-unreadable-arrives");
        let mut app = app(Some(folder.clone()));
        let id = PlayerId([6; 32]);
        let path = file::path(&folder, id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ format: 99 }").unwrap();
        let mode = GameMode::Creative;
        let file = save(
            &Inventory::new(),
            &Hotbar::default(),
            ActiveSlot(4),
            mode,
            fixture(),
        );
        let arriving = LeftPlayer {
            file: file.clone(),
            keep_saved: true,
        };
        (app.world_mut().resource_mut::<LeftPlayers>().0).insert(id, arriving);
        let player = join(&mut app, Some(id));
        let world = app.world_mut();
        assert!(world.get::<KeepSavedPlayer>(player).is_some());
        assert_eq!(world.get::<ActiveSlot>(player), Some(&ActiveSlot(4)));
        world.despawn(player);
        world.flush();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ format: 99 }");
        assert!(world.resource::<LeftPlayers>().0.is_empty());

        file::write(
            &WorldFiles::at_once(),
            &folder,
            id,
            &PlayerFile {
                active_slot: 7,
                ..file
            },
        );
        let player = join(&mut app, Some(id));
        assert!(app.world().get::<KeepSavedPlayer>(player).is_none());
        assert_eq!(app.world().get::<ActiveSlot>(player), Some(&ActiveSlot(7)));
    }

    /// A player who leaves is kept, and comes back as they were: what they
    /// carried, their game mode and where they were; written to the
    /// world's folder too, with the world. Another player starts new.
    #[test]
    fn a_player_who_leaves_comes_back_as_they_were() {
        let folder = temp_folder("players-leave");
        for folder in [None, Some(folder.clone())] {
            let mut app = app(folder.clone());
            let content = fixture();
            let lamp = content.default_item("fixture:lamp").unwrap();
            let id = PlayerId([9; 32]);
            let first = join(&mut app, Some(id));
            let world = app.world_mut();
            world
                .get_mut::<Inventory>(first)
                .unwrap()
                .add(content, ItemStack::new(lamp, 5));
            *world.get_mut::<GameMode>(first).unwrap() = GameMode::Survival;
            world
                .get_mut::<Body>(first)
                .unwrap()
                .teleport(DVec3::new(10.0, -20.0, 30.5));
            world.get_mut::<Player>(first).unwrap().flying = true;
            // Put on the ground (or one still waiting for it would come
            // back to wait again, with no position saved).
            world.entity_mut(first).remove::<PlaceOnGround>();
            world.entity_mut(first).insert(Stats::with_values(
                &[(defaria_core::stats::HEALTH.to_string(), 37.0)].into(),
                defaria_core::content::fixture(),
            ));
            let clues = ClueLog(["fixture:plaque".to_string()].into());
            world.entity_mut(first).insert(clues.clone());
            let had = world.get::<Inventory>(first).unwrap().count(lamp);
            world.despawn(first);
            assert!(
                world.resource::<LeftPlayers>().0.contains_key(&id),
                "kept as they left"
            );
            if let Some(folder) = &folder {
                app.update();
                let saved = file::read(folder, id).unwrap();
                assert_eq!(saved, None, "not before the world is");
                save_world(&mut app);
                let saved = file::read(folder, id).unwrap().unwrap();
                assert_eq!(saved.game_mode, GameMode::Survival);
                assert_eq!(saved.clues, clues);
            }

            let again = join(&mut app, Some(id));
            let world = app.world();
            assert_eq!(world.get::<Inventory>(again).unwrap().count(lamp), had);
            assert_eq!(world.get::<GameMode>(again), Some(&GameMode::Survival));
            assert_eq!(
                world.get::<Body>(again).unwrap().position,
                DVec3::new(10.0, -20.0, 30.5)
            );
            assert_eq!(
                world.get::<Transform>(again).unwrap().translation,
                Vec3::new(10.0, -20.0, 30.5)
            );
            assert!(world.get::<Player>(again).unwrap().flying);
            assert_eq!(world.get::<Stats>(again).unwrap().health(), 37.0);
            assert_eq!(world.get::<ClueLog>(again), Some(&clues));

            assert!(
                world.get::<PlaceOnGround>(again).is_none(),
                "where they were"
            );
            assert!(world.get::<Dead>(again).is_none());

            // One who leaves still waiting for the ground waits again.
            let waiting = PlayerId([5; 32]);
            let leaving = join(&mut app, Some(waiting));
            app.world_mut().despawn(leaving);
            let back = join(&mut app, Some(waiting));
            assert!(app.world().get::<PlaceOnGround>(back).is_some());

            let someone = join(&mut app, Some(PlayerId([8; 32])));
            let nobody = join(&mut app, None);
            for new in [someone, nobody] {
                let world = app.world();
                assert_eq!(world.get::<GameMode>(new), Some(&GameMode::Survival));
                assert_eq!(world.get::<Body>(new).unwrap().position.x, 1.0);
                assert!(world.get::<PlaceOnGround>(new).is_some(), "to the ground");
            }
        }
    }

    /// A player who left dead joins dead, and full of everything else.
    #[test]
    fn a_player_who_left_dead_joins_dead() {
        let mut app = app(None);
        let id = PlayerId([6; 32]);
        let first = join(&mut app, Some(id));
        let world = app.world_mut();
        world.entity_mut(first).insert(Stats::with_values(
            &[(defaria_core::stats::HEALTH.to_string(), 0.0)].into(),
            defaria_core::content::fixture(),
        ));
        world.despawn(first);
        let again = join(&mut app, Some(id));
        let world = app.world();
        assert_eq!(world.get::<Stats>(again).unwrap().health(), 0.0);
        assert!(world.get::<Dead>(again).is_some());
    }

    /// A player who leaves while crafting is saved with what their queue
    /// took given back, and the queue isn't kept.
    #[test]
    fn a_player_who_leaves_crafting_keeps_what_it_took() {
        let mut app = app(None);
        let content = fixture();
        let log = content
            .item("fixture:log")
            .unwrap()
            .state(&[("wood", "fixture:oak")])
            .unwrap();
        let id = PlayerId([7; 32]);
        let first = join(&mut app, Some(id));
        let world = app.world_mut();
        let mut inventory = world.get::<Inventory>(first).unwrap().clone();
        let had = inventory.count(log);
        let mut queue = crate::crafting::CraftingQueue::default();
        let planks = "fixture:planks[wood=fixture:oak]";
        assert_eq!(queue.request(content, &mut inventory, planks, 3), 3);
        assert_eq!(inventory.count(log), had - 3);
        world.entity_mut(first).insert((inventory, queue));
        world.despawn(first);
        let again = join(&mut app, Some(id));
        let world = app.world();
        assert_eq!(world.get::<Inventory>(again).unwrap().count(log), had);
    }

    /// A partially finished random batch saves the delivered roll and
    /// refunds just the unmade units.
    #[test]
    fn leaving_after_one_roll_keeps_it_and_refunds_the_rest() {
        let mut app = app(None);
        let content = defaria_core::testing::test_content(&[(
            "recipes/split.json5",
            r#"{ tags: "hand", inputs: [{ item: "fixture:stone" }],
                 outputs: [{ item: "fixture:glass", count: [1, 2] }], time: 0.05 }"#,
        )]);
        let stone = content.default_item("fixture:stone").unwrap();
        let glass = content.default_item("fixture:glass").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(&content, ItemStack::new(stone, 5));
        let mut queue = CraftingQueue::default();
        assert_eq!(queue.request(&content, &mut inventory, "test:split", 5), 5);
        assert!(queue.tick(&content, &mut inventory, &mut Vec::new(), &mut 0));
        let delivered = inventory.count(glass);
        assert!((1..=2).contains(&delivered));

        app.insert_resource(content);
        let id = PlayerId([7; 32]);
        let first = join(&mut app, Some(id));
        app.world_mut().entity_mut(first).insert((inventory, queue));
        app.world_mut().despawn(first);
        let again = join(&mut app, Some(id));
        let saved = app.world().get::<Inventory>(again).unwrap();
        assert_eq!(saved.count(stone), 4);
        assert_eq!(saved.count(glass), delivered);
    }

    /// In a world on disk, every player is saved when the server stops.
    #[test]
    fn everyone_is_saved_when_the_server_stops() {
        let folder = temp_folder("players-stop");
        let mut app = app(Some(folder.clone()));
        let ids = [PlayerId([1; 32]), PlayerId([2; 32])];
        for id in ids {
            join(&mut app, Some(id));
        }
        // As `streaming` has it.
        app.add_systems(SaveOnExit, plan_exit_save.before(BeforeChunkSave));
        app.world_mut().write_message(AppExit::Success);
        app.world_mut().run_schedule(SaveOnExit);
        for id in ids {
            assert!(file::read(&folder, id).unwrap().is_some(), "{id}");
        }
    }

    /// The world around [`crate::testing::HOME`] with players' saves, in
    /// `folder`, which saves by itself only much later.
    fn playing(folder: &std::path::Path) -> App {
        let mut app = crate::testing::world_app(fixture().clone())
            .plugins(crate::inventory::InventoryPlugin)
            .folder(Some(folder))
            .build();
        app.world_mut()
            .resource_mut::<StreamingSettings>()
            .autosave_seconds = 1000.0;
        // So this is just after a save, however long the disk takes.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        *app.world_mut().resource_mut::<SaveNow>() = SaveNow::Now;
        app.update();
        finish_saving(&mut app);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            100,
        )));
        app
    }

    /// A player who leaves has the world saved with them, and those still
    /// playing: no sooner and no later, or what they moved between them and
    /// the world would be in both or neither. But not right after the last
    /// save, so players coming and going don't keep the server saving. Pausing
    /// the game doesn't put it off.
    #[test]
    fn a_player_who_leaves_is_saved_with_the_world() {
        let folder = temp_folder("players-leave-world");
        let mut app = playing(&folder);
        let ids = [PlayerId([1; 32]), PlayerId([2; 32])];
        let leaving = join(&mut app, Some(ids[0]));
        let staying = join(&mut app, Some(ids[1]));
        app.update();
        // What both did since the last autosave.
        let at = IVec3::new(8, 40, 8);
        let glass = block("glass");
        app.world_mut()
            .run_system_once(move |mut voxels: Voxels| voxels.set(at, glass))
            .unwrap();
        for player in [leaving, staying] {
            *app.world_mut().get_mut::<ActiveSlot>(player).unwrap() = ActiveSlot(5);
        }
        app.update();
        assert!(
            ids.iter()
                .all(|&id| file::read(&folder, id).unwrap().is_none())
        );
        app.world_mut().despawn(leaving);
        // A second, of the five.
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(*app.world().resource::<SaveNow>(), SaveNow::Soon);
        assert!(
            ids.iter()
                .all(|&id| file::read(&folder, id).unwrap().is_none())
        );
        app.world_mut().resource_mut::<Time<Virtual>>().pause();
        // The other four, and a frame to spare.
        for _ in 0..41 {
            app.update();
        }
        assert_eq!(*app.world().resource::<SaveNow>(), SaveNow::No);
        finish_saving(&mut app);
        for id in ids {
            assert_eq!(file::read(&folder, id).unwrap().unwrap().active_slot, 5);
        }
        let store = WorldStore::new(Some(&planet_folder(&folder)), fixture());
        let (chunk, local) = ChunkCoord::split(at);
        let (saved, _) = store.load(chunk.0).expect("the chunk was saved");
        assert_eq!(saved.at(local), glass);
    }

    /// One who left and is back when the world is saved is saved as they are
    /// now, not as they left. One who left waits for the save after one
    /// that's under way.
    #[test]
    fn a_player_back_before_the_save_is_saved_as_they_are() {
        let folder = temp_folder("players-back");
        let mut app = playing(&folder);
        let id = PlayerId([1; 32]);
        let player = join(&mut app, Some(id));
        *app.world_mut().get_mut::<ActiveSlot>(player).unwrap() = ActiveSlot(5);
        app.world_mut().despawn(player);
        let player = join(&mut app, Some(id));
        assert_eq!(app.world().get::<ActiveSlot>(player), Some(&ActiveSlot(5)));
        *app.world_mut().get_mut::<ActiveSlot>(player).unwrap() = ActiveSlot(6);
        finish_saving(&mut app);
        let slot = || file::read(&folder, id).unwrap().unwrap().active_slot;
        assert_eq!(slot(), 6);
        // Sees that it's written, so the next can start.
        app.update();
        *app.world_mut().resource_mut::<SaveNow>() = SaveNow::Now;
        app.update();
        assert_eq!(*app.world().resource::<SaveNow>(), SaveNow::No, "it did");
        *app.world_mut().get_mut::<ActiveSlot>(player).unwrap() = ActiveSlot(7);
        app.world_mut().despawn(player);
        app.update();
        assert_eq!(slot(), 6);
        assert_eq!(*app.world().resource::<SaveNow>(), SaveNow::Soon);
        finish_saving(&mut app);
        assert_eq!(slot(), 7);
    }

    #[test]
    fn saving_and_loading_round_trips() {
        let content = fixture();
        let (mut inventory, mut hotbar) = new_player(content);
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        inventory.add(content, ItemStack::new(pickaxe, 2));
        hotbar.assign(0, None);
        hotbar.assign(3, Some(pickaxe));
        let saved = save(
            &inventory,
            &hotbar,
            ActiveSlot(4),
            GameMode::Survival,
            content,
        );
        assert_eq!(saved.game_mode, GameMode::Survival);
        assert_eq!(load(&saved, content), (inventory, hotbar, ActiveSlot(4)));
    }

    /// Slots naming one of several tools alike name the same ones once
    /// they're loaded, among entries the file leaves out or counts
    /// together. A file from before that, or one naming nothing that's
    /// there, still names the kind.
    #[test]
    fn slots_keep_the_copies_they_name() {
        let content = fixture();
        let stone = content.default_item("fixture:stone").unwrap();
        let pickaxe = content.default_item("fixture:pickaxe").unwrap();
        let mut inventory = Inventory::new();
        for wear in [1000, 2000, 3000] {
            inventory.add(content, ItemStack::new(stone, 1));
            let mut worn = ItemStack::one(pickaxe);
            worn.data.wear = wear;
            inventory.add(content, worn);
        }
        let mut hotbar = Hotbar::default();
        let worn = |inventory: &Inventory, wear| {
            let mut entries = inventory.entries().iter();
            entries
                .find(|stack| stack.data.wear == wear)
                .unwrap()
                .clone()
        };
        hotbar.bind(2, &worn(&inventory, 1000));
        hotbar.bind(5, &worn(&inventory, 3000));
        let active = ActiveSlot(2);
        let mut saved = save(&inventory, &hotbar, active, GameMode::Survival, content);
        let wear_in = |saved: &PlayerFile, slot| {
            let (inventory, hotbar, _) = load(saved, content);
            assert_eq!(hotbar.0[slot], Some(pickaxe));
            let held = hotbar.held(ActiveSlot(slot), &inventory);
            (hotbar.copy(slot).is_some(), held.unwrap().data.wear)
        };
        assert_eq!(wear_in(&saved, 2), (true, 1000));
        assert_eq!(wear_in(&saved, 5), (true, 3000));
        // One before them naming the kind alone stays, to take up another.
        let mut beside = hotbar.clone();
        beside.0[0] = Some(pickaxe);
        let beside = save(&inventory, &beside, active, GameMode::Survival, content);
        assert_eq!(wear_in(&beside, 0), (false, 2000));
        assert_eq!(wear_in(&beside, 2), (true, 1000));
        saved.hotbar_copies = vec![None, None, Some(99), None, None, Some(0)];
        assert_eq!(wear_in(&saved, 2), (false, 3000));
        assert_eq!(wear_in(&saved, 5), (false, 3000), "that's a stone");
        saved.hotbar_copies.clear();
        assert_eq!(wear_in(&saved, 2), (false, 3000));
    }

    #[test]
    fn loading_keeps_items_no_mod_defines() {
        let content = fixture();
        let saved = PlayerFile {
            format: PLAYER_FORMAT,
            name: String::new(),
            planet: None,
            position: None,
            game_mode: GameMode::Creative,
            active_slot: 40,
            hotbar: vec![Some("gone:thing".into()), Some("fixture:lamp".into())],
            inventory: vec![
                SavedStack {
                    item: "gone:thing".into(),
                    count: 3,
                    fluid: None,
                    data: None,
                    wear: 0,
                    packed: None,
                },
                SavedStack {
                    item: "fixture:lamp".into(),
                    count: 99_999,
                    fluid: None,
                    data: None,
                    wear: 0,
                    packed: None,
                },
            ],
            stats: default(),
            script_data: default(),
            quests: default(),
            respawn: None,
            respawn_planet: None,
            recipes: default(),
            checking_air: None,
            visits: default(),
            clues: default(),
            hotbar_copies: default(),
            worn: default(),
        };
        let (inventory, hotbar, active) = load(&saved, content);
        assert_eq!(active, ActiveSlot(HOTBAR_SLOTS - 1));
        let lamp = content.default_item("fixture:lamp").unwrap();
        assert_eq!(inventory.count(lamp), 99_999);
        assert_eq!(inventory.entries().len(), 2);
        assert_eq!(hotbar.0[..2], [None, Some(lamp)]);
        // Saved again as it was, count and all.
        let again = save(&inventory, &hotbar, active, GameMode::Creative, content);
        assert_eq!(again.inventory, saved.inventory);
    }

    /// A unique item saved as many in one entry (copies alike, counted
    /// together while its mod was gone) loads as an entry each.
    #[test]
    fn a_unique_item_loads_one_per_entry() {
        let content = fixture();
        let saved = PlayerFile {
            inventory: vec![SavedStack {
                item: (content.default_item("fixture:pickaxe"))
                    .and_then(|pickaxe| content.saved_item_name(pickaxe))
                    .unwrap(),
                count: 5,
                fluid: None,
                data: None,
                wear: 0,
                packed: None,
            }],
            ..save(
                &Inventory::new(),
                &Hotbar::default(),
                ActiveSlot(0),
                GameMode::Creative,
                content,
            )
        };
        let (inventory, ..) = load(&saved, content);
        assert_eq!(inventory.entries().len(), 5);
        assert!(inventory.entries().iter().all(|stack| stack.count == 1));
    }

    /// What comes off goes back with what they carry without taking a place
    /// in the hotbar, as it's nothing new.
    #[test]
    fn what_comes_off_takes_no_hotbar_slot() {
        use crate::{server::Connection, worn::WornPlugin};
        use defaria_core::{
            net::{ClientMessage, link},
            use_action::UseActionPlugin,
            worn::WearChange,
        };
        let cap = fixture().default_item("fixture:lamp_cap").unwrap();
        let mut app = app(None);
        app.add_plugins((UseActionPlugin, WornPlugin));
        let player = join(&mut app, None);
        let (_client, server) = link();
        (app.world_mut().entity_mut(player)).insert((GameMode::Survival, Connection::new(server)));
        app.update();
        let mut inventory = app.world_mut().get_mut::<Inventory>(player).unwrap();
        assert_eq!(inventory.add(fixture(), ItemStack::one(cap)), None);
        app.update();
        let mut hotbar = app.world_mut().get_mut::<Hotbar>(player).unwrap();
        for slot in 0..9 {
            hotbar.assign(slot, None);
        }
        app.update();
        let on = WearChange::PutOn {
            stack: ItemStack::one(cap),
            slot: None,
        };
        let off = WearChange::TakeOff {
            bind: None,
            slot: "head".into(),
        };
        for (change, carried) in [(on, 0), (off, 1)] {
            let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
            connection.set_inbox(vec![ClientMessage::Wear(change)]);
            app.update();
            let mut connection = app.world_mut().get_mut::<Connection>(player).unwrap();
            connection.set_inbox(vec![]);
            app.update();
            let inventory = app.world().get::<Inventory>(player).unwrap();
            assert_eq!(inventory.count(cap), carried);
        }
        let hotbar = app.world().get::<Hotbar>(player).unwrap();
        assert_eq!(hotbar.0, [None; 9]);
    }

    /// What's worn is saved in its slot, with its data. What isn't worn there
    /// any more is carried instead, and what no mod defines stays on, doing
    /// nothing.
    #[test]
    fn what_they_wear_is_saved_in_its_slot() {
        let content = fixture();
        let folder = temp_folder("players-worn");
        let id = PlayerId([7; 32]);
        let one = |id: &str| SavedStack {
            item: id.into(),
            count: 1,
            fluid: None,
            data: None,
            wear: 0,
            packed: None,
        };
        let satchel = SavedStack {
            data: Some([("dye".to_owned(), defaria_core::block_entity::Value::Int(3))].into()),
            ..one("fixture:satchel")
        };
        let saved = PlayerFile {
            worn: [
                ("back".to_owned(), satchel),
                ("belt".to_owned(), one("gone:pouch")),
                ("head".to_owned(), one("fixture:stone")),
                ("tail".to_owned(), one("fixture:lamp_cap")),
            ]
            .into(),
            ..save(
                &Inventory::new(),
                &Hotbar::default(),
                ActiveSlot(0),
                GameMode::Survival,
                content,
            )
        };
        file::write(&WorldFiles::at_once(), &folder, id, &saved);
        let mut app = app(Some(folder.clone()));
        let player = join(&mut app, Some(id));
        let world = app.world();
        let worn = world.get::<Worn>(player).unwrap();
        assert_eq!(worn.0.keys().collect::<Vec<_>>(), ["back", "belt"]);
        assert_eq!(
            worn.0["back"].item,
            content.default_item("fixture:satchel").unwrap()
        );
        assert_eq!(worn.0["belt"].data.missing.as_deref(), Some("gone:pouch"));
        assert_eq!(
            max_weight(content, worn),
            content.player_rules().max_weight + 40.0
        );
        let inventory = world.get::<Inventory>(player).unwrap();
        for id in ["fixture:stone", "fixture:lamp_cap"] {
            assert_eq!(
                inventory.count(content.default_item(id).unwrap()),
                1,
                "{id}"
            );
        }
        save_world(&mut app);
        let again = file::read(&folder, id).unwrap().unwrap();
        let kept = ["back", "belt"].map(|slot| (slot.to_owned(), saved.worn[slot].clone()));
        assert_eq!(again.worn, kept.into());
    }

    /// Someone who leaves while they respawn, and comes back to a server
    /// started since, goes on where they were with all they had: what they
    /// wear, what they carry and where they've been.
    #[test]
    fn leaving_mid_respawn_keeps_gear_and_discoveries() {
        let content = fixture();
        let satchel = ItemStack::one(content.default_item("fixture:satchel").unwrap());
        let stone = content.default_item("fixture:stone").unwrap();
        let point = IVec3::new(40, 12, -3);
        let visits: crate::location::Visits = json5::from_str(
            r#"{ planets: ["fixture:home"], regions: [["fixture:home", "fixture:desert"]],
                 last_planet: "fixture:home" }"#,
        )
        .unwrap();
        for (leaving, back) in [
            (CheckAir::Bed, CheckAir::Bed),
            (CheckAir::Start, CheckAir::Start),
            (CheckAir::Leaving, CheckAir::Start),
        ] {
            let folder = temp_folder(&format!("players-mid-respawn-{leaving:?}"));
            let id = PlayerId([7; 32]);
            let mut before = app(Some(folder.clone()));
            let player = join(&mut before, Some(id));
            let mut entity = before.world_mut().entity_mut(player);
            entity.insert((
                Worn([("back".to_owned(), satchel.clone())].into()),
                visits.clone(),
                RespawnPoint(point),
                PlaceOnGround,
                leaving,
            ));
            let mut inventory = entity.get_mut::<Inventory>().unwrap();
            inventory.add(content, ItemStack::new(stone, 12));
            let carried = inventory.count(stone);
            save_world(&mut before);
            drop(before);

            let saved = file::read(&folder, id).unwrap().unwrap();
            assert_eq!(saved.format, file::PLAYER_FORMAT);
            assert_eq!(saved.checking_air, Some(back));
            let mut after = app(Some(folder));
            let player = join(&mut after, Some(id));
            let world = after.world();
            assert_eq!(world.get::<CheckAir>(player), Some(&back));
            assert_eq!(
                world.get::<CheckingRespawnPoint>(player).is_some(),
                back == CheckAir::Bed
            );
            assert_eq!(world.get::<Worn>(player).unwrap().0["back"], satchel);
            assert_eq!(world.get::<crate::location::Visits>(player), Some(&visits));
            assert_eq!(
                world.get::<Inventory>(player).unwrap().count(stone),
                carried
            );
        }
    }
}
