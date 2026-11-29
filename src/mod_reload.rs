//! Hot reloading mods: when a mod's files change, the game loads its
//! content again and plays on with it, without restarting.
//!
//! [`ModWatcher`] looks at the client's mods folder twice a second. Images
//! and scripts that change reload on their own, through the asset server;
//! anything else (a definition changed, a file added or removed, a mod
//! added) loads the whole [`Content`] again, and [`reload_content`] puts
//! it in place:
//!
//! - At the menu, it simply replaces the client's.
//! - Playing in single player, the world restarts with it, where it is:
//!   the server saves the world and goes, the client swaps the content
//!   in (`content_swap`) and a new server starts on the same world, which
//!   the player rejoins where they were, looking where they looked. Block states are saved by name,
//!   so every block, inventory and machine comes back under the new
//!   numbering (see "Hot reloading mods" in `docs/decisions.md`). A
//!   world kept in memory isn't saved anywhere it could come back from,
//!   so it isn't reloaded.
//! - Playing on someone else's server, the server's mods are in use; the
//!   client's own new content is kept for when it leaves.
//!
//! Content with errors (a typo mid-edit) isn't used: the errors are
//! logged and shown in the chat, and the content in use stays until the
//! files are fixed, so a broken file never drops blocks from a world.
//!
//! Only the windowed game watches ([`WatchMods`]), in dev builds, as only
//! those reload images and scripts as they change; headless runs and tests
//! play the same content throughout, unless a scenario says
//! `reload-mods` ([`reload_mods`]) or a test calls [`reload_content`].

use std::time::Duration;

use bevy::prelude::*;
use defaria_client::{chat::ChatLog, content_swap::swap_content, session::GameState};
use defaria_core::{
    chat::{ChatKind, ChatLine},
    content::{Content, ModsFolder, assets_dir, watch::ModWatcher},
    save::WorldFolder,
};

use crate::integrated::{IntegratedServer, ReloadWith, SinglePlayerContent};

/// How often the mods folder is looked at.
const POLL_INTERVAL: Duration = Duration::from_millis(500);

pub struct ModReloadPlugin;

impl Plugin for ModReloadPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, poll_mods.run_if(resource_exists::<WatchMods>));
    }
}

/// Hot reloads the mods when their files change. Inserted by the
/// windowed game in dev builds.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct WatchMods;

/// The client's mods folder being watched, and when it's next looked at.
#[derive(Resource)]
struct Watching {
    watcher: ModWatcher,
    timer: Timer,
}

fn poll_mods(world: &mut World) {
    if !world.contains_resource::<Watching>() {
        let folder = world
            .get_resource::<ModsFolder>()
            .cloned()
            .unwrap_or_default();
        world.insert_resource(Watching {
            watcher: ModWatcher::new(assets_dir().join(&folder.0)),
            timer: Timer::new(POLL_INTERVAL, TimerMode::Repeating),
        });
        return;
    }
    let delta = world.resource::<Time<Real>>().delta();
    let mut watching = world.resource_mut::<Watching>();
    if !watching.timer.tick(delta).just_finished() || !watching.watcher.poll() {
        return;
    }
    let _ = reload_mods(world);
}

/// Loads the client's mods folder again and plays on with it
/// ([`reload_content`]), unless it has errors: those are logged and shown,
/// and the first is returned, as is why the content couldn't be put in
/// place.
pub fn reload_mods(world: &mut World) -> Result<(), String> {
    let folder = world
        .get_resource::<ModsFolder>()
        .cloned()
        .unwrap_or_default();
    info!("the mods in {} changed: loading them again", folder.0);
    let content = Content::load(&folder.0);
    if let Some(first) = content.errors.first() {
        for error in &content.errors {
            error!("{error}");
        }
        let more = match content.errors.len() - 1 {
            0 => String::new(),
            1 => " (and 1 more error)".into(),
            n => format!(" (and {n} more errors)"),
        };
        let text = format!("Mods not reloaded: {first}{more}");
        notice(world, ChatKind::Refused, text.clone());
        return Err(text);
    }
    reload_content(world, content)
}

/// Puts `content` in place of what the client plays with, as the module
/// docs say: at once at the menu, by restarting the world in single
/// player (in the next frame's state transition), or once the client
/// leaves another's server. A world kept in memory can't be reloaded:
/// that's an error, and nothing changes.
pub fn reload_content(world: &mut World, content: Content) -> Result<(), String> {
    let playing = world
        .get_resource::<State<GameState>>()
        .is_some_and(|state| *state.get() == GameState::Playing);
    if let Some(mut own) = world.get_resource_mut::<SinglePlayerContent>() {
        own.0 = content;
        notice(
            world,
            ChatKind::Notice,
            "Mods reloaded; this server's own are in use until you leave".into(),
        );
    } else if !playing {
        swap_content(world, content);
        info!("mods reloaded");
    } else if world.contains_non_send::<IntegratedServer>() {
        if !world.contains_resource::<WorldFolder>() {
            let text = "Mods changed, but this world isn't saved anywhere, so it can't reload them";
            notice(world, ChatKind::Refused, text.into());
            return Err(text.into());
        }
        info!("restarting the world with the new mods");
        world.insert_resource(ReloadWith(content));
        world
            .resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
    }
    Ok(())
}

/// Shows `text` in the chat, as the server's.
pub(crate) fn notice(world: &mut World, kind: ChatKind, text: String) {
    info!("{text}");
    let now = world.resource::<Time<Real>>().elapsed_secs();
    if let Some(mut log) = world.get_resource_mut::<ChatLog>() {
        log.push(
            ChatLine {
                kind,
                from: None,
                text,
            },
            now,
        );
    }
}
