//! Hot reloading mods: when a mod's files change, the game loads its
//! content again and plays on with it, without restarting.
//!
//! [`ModWatcher`] looks at the client's mods folder twice a second. An image
//! or sound that changes loads again by itself, and so do scripts
//! (`defaria_core::script::reload`; but for those that shape trees, which
//! the terrain keeps);
//! anything else (a definition changed, a file added or removed, a mod
//! added) loads the whole [`Content`] again, and [`reload_content`] puts
//! it in place:
//!
//! - At the menu, it simply replaces the client's.
//! - Playing in single player, the world restarts with it, where it is:
//!   the server saves the world and goes as leaving does, and play starts
//!   again on the same world ([`ReloadWith`], put in place as play
//!   starts, before the server does), which the player rejoins where they
//!   were, looking where they looked. Block states are saved by name, so
//!   every block, inventory and machine comes back under the new
//!   numbering (see "Hot reloading mods" in `docs/decisions.md`).
//! - Playing on someone else's server, the server's mods are in use; the
//!   client's own new content is kept for when it leaves.
//!
//! Content that no longer defines a block or item the old content did (a
//! mod moved away, a file renamed, a branch switched) is put in place,
//! but the chat warns which ones went: the world comes back without them,
//! until they're defined again (`world::KeptVoxel`, `ItemState::MISSING`).
//! (Watching is for modders' dev builds, where that's what they asked for.)
//!
//! What isn't put in place, and why, is said in the chat:
//!
//! - Content with new errors (a typo mid-edit): the content in use stays
//!   until the files are fixed. Errors it already had don't count.
//! - A world kept in memory: it isn't saved anywhere it could come back
//!   from.
//!
//! Only the windowed game watches ([`WatchMods`]), in dev builds, as only
//! those reload images and scripts as they change; headless runs and tests
//! play the same content throughout, unless a scenario says
//! `reload-mods` ([`reload_mods`]) or a test calls [`reload_content`].

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use bevy::{prelude::*, time::common_conditions::on_real_timer};
use defaria_client::{chat::ChatLog, content_swap::swap_content, session::GameState};
use defaria_core::{
    chat::{ChatKind, ChatLine},
    content::{Content, ModsFolder, assets_dir, watch::ModWatcher},
    save::{WorldFolder, WorldUnsaved},
    script::shape::{shape_errors, shape_files},
};

use crate::integrated::{IntegratedServer, SinglePlayerContent, start_server};

/// How often the mods folder is looked at.
const POLL_INTERVAL: Duration = Duration::from_millis(500);
/// How many of the blocks and items a reload removed the chat names.
const NAMED: usize = 3;

pub struct ModReloadPlugin;

impl Plugin for ModReloadPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                start_watching.run_if(resource_added::<WatchMods>),
                poll_mods
                    .run_if(resource_exists::<Watching>)
                    .run_if(on_real_timer(POLL_INTERVAL)),
            )
                .chain(),
        )
        .add_systems(
            OnEnter(GameState::Playing),
            (
                restart_with_new_content.before(start_server),
                tell_of_unsaved.after(start_server),
            ),
        )
        .add_systems(OnEnter(GameState::Menu), swap_at_the_menu);
    }
}

/// Hot reloads the mods when their files change. Inserted by the
/// windowed game in dev builds.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct WatchMods;

/// The client's mods folder, being watched.
#[derive(Resource)]
struct Watching {
    mods: ModWatcher,
    /// The folder the asset server's paths start from.
    assets: PathBuf,
}

/// Play is about to start again with this content (the mods were hot
/// reloaded), in this world; or, if the client goes to the menu instead,
/// the menu takes the content.
#[derive(Resource)]
pub struct ReloadWith {
    pub content: Content,
    pub folder: Option<WorldFolder>,
    /// The ids of the blocks and items the world had that the content
    /// doesn't define: it comes back without them (they're kept in its
    /// save).
    pub removed: Vec<String>,
}

fn start_watching(mut commands: Commands, folder: Option<Res<ModsFolder>>) {
    let folder = folder.map(|folder| folder.clone()).unwrap_or_default();
    let assets = assets_dir();
    let mods = ModWatcher::new(assets.join(folder.0));
    commands.insert_resource(Watching { mods, assets });
}

fn poll_mods(world: &mut World) {
    // The scripts that shape trees are part of the content, not reloaded
    // on their own.
    let shaping: Vec<PathBuf> = (shape_files(own_content(world)).iter())
        .map(|file| assets_dir().join(file))
        .collect();
    let baked = |path: &Path| shaping.iter().any(|file| file == path);
    let mut watching = world.resource_mut::<Watching>();
    let changed = watching.mods.poll(baked);
    // (Mods outside the assets folder have no images the game loads.)
    let assets: Vec<PathBuf> = (changed.assets.iter())
        .filter_map(|file| file.strip_prefix(&watching.assets).ok())
        .map(Path::to_owned)
        .collect();
    for file in assets {
        info!("{} changed: loading it again", file.display());
        world.resource::<AssetServer>().reload(file);
    }
    if changed.content {
        let _ = reload_mods(world);
    }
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
    content.log();
    let own = own_content(world);
    // Files written again as they were (a branch switched and back):
    // nothing to restart for.
    if same_mods(own, &content) {
        info!("the mods are as they were");
        return Ok(());
    }
    let errors = new_errors(own, &content);
    if let Some(first) = errors.first() {
        let more = match errors.len() - 1 {
            0 => String::new(),
            1 => " (and 1 more error)".into(),
            n => format!(" (and {n} more errors)"),
        };
        let text = format!("Mods not reloaded: {first}{more}");
        return refuse(world, text);
    }
    reload_content(world, content)
}

/// The content made from the client's own mods, whatever it's playing.
fn own_content(world: &World) -> &Content {
    (world.get_resource::<SinglePlayerContent>())
        .map(|own| &own.0)
        .unwrap_or_else(|| world.resource::<Content>())
}

/// Whether `a` and `b` were loaded from the same mods, file for file,
/// with the same errors: the same content.
fn same_mods(a: &Content, b: &Content) -> bool {
    let files = |content: &Content| {
        (content.sources.iter())
            .map(|loaded| {
                let files = &loaded.files;
                (
                    files.dir.clone(),
                    files.manifest.clone(),
                    files.files.clone(),
                    files.images.clone(),
                    files.scripts.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    a.errors == b.errors && files(a) == files(b)
}

/// The errors `new` has that `old` hadn't: those of what changed, the
/// scripts that shape trees included. (One
/// the content in use already had, from a file left broken, doesn't stop
/// every other change reloading; a block it left out is still warned of,
/// as removed, if it was there before.)
fn new_errors(old: &Content, new: &Content) -> Vec<String> {
    let all = |content: &Content| {
        let mut errors = content.errors.clone();
        errors.extend(shape_errors(content));
        errors
    };
    let had = all(old);
    (all(new).into_iter())
        .filter(|error| !had.contains(error))
        .collect()
}

/// Puts `content` in place of what the client plays with, as the module
/// docs say: at once at the menu, by restarting the world in single
/// player (in the next frame's state transition), or once the client
/// leaves another's server. What it won't put in place (see the module
/// docs) is an error, and nothing changes.
pub fn reload_content(world: &mut World, content: Content) -> Result<(), String> {
    let playing = world
        .get_resource::<State<GameState>>()
        .is_some_and(|state| *state.get() == GameState::Playing);
    let leaving = world
        .get_resource::<NextState<GameState>>()
        .is_some_and(|next| matches!(next, NextState::Pending(GameState::Menu)));
    if let Some(mut own) = world.get_resource_mut::<SinglePlayerContent>() {
        own.0 = content;
        notice(
            world,
            ChatKind::Notice,
            "Mods reloaded; this server's own are in use until you leave".into(),
        );
        return Ok(());
    }
    if !playing {
        swap_content(world, content);
        info!("mods reloaded");
        return Ok(());
    }
    // On its way to the menu: the menu takes it.
    if leaving {
        world.insert_resource(ReloadWith {
            content,
            folder: None,
            removed: Vec::new(),
        });
        return Ok(());
    }
    if !world.contains_non_send::<IntegratedServer>() {
        return refuse(
            world,
            "Mods changed, but there's no world here to reload".into(),
        );
    }
    let Some(folder) = world.get_resource::<WorldFolder>().cloned() else {
        return refuse(
            world,
            "Mods changed, but this world isn't saved anywhere, so it can't reload them".into(),
        );
    };
    let removed = removed_ids(world.resource::<Content>(), &content);
    info!("restarting the world with the new mods");
    world.insert_resource(ReloadWith {
        content,
        folder: Some(folder),
        removed,
    });
    world
        .resource_mut::<NextState<GameState>>()
        .set(GameState::Playing);
    Ok(())
}

/// The ids of the blocks and items `old` defines and `new` doesn't, in
/// order, each once.
fn removed_ids(old: &Content, new: &Content) -> Vec<String> {
    let kept: std::collections::HashSet<&String> = (new.blocks.iter().map(|block| &block.id))
        .chain(new.items.iter().map(|item| &item.id))
        .collect();
    let blocks = (old.blocks.iter().map(|block| &block.id)).filter(|id| !kept.contains(id));
    let items = (old.items.iter().map(|item| &item.id)).filter(|id| !kept.contains(id));
    let mut removed: Vec<String> = Vec::new();
    for id in blocks.chain(items) {
        if !removed.contains(id) {
            removed.push(id.clone());
        }
    }
    removed
}

/// Play starting again after a reload: the world it was in, and the new
/// content, in place before the server starts.
fn restart_with_new_content(world: &mut World) {
    let Some(ReloadWith {
        content,
        folder,
        removed,
    }) = world.remove_resource::<ReloadWith>()
    else {
        return;
    };
    if let Some(folder) = folder {
        world.insert_resource(folder);
    }
    swap_content(world, content);
    notice(world, ChatKind::Notice, "Mods reloaded".into());
    if !removed.is_empty() {
        warn!("the reloaded mods don't define {}", removed.join(", "));
        notice(world, ChatKind::Refused, removed_warning(&removed));
    }
}

/// Play started again though the world wasn't all saved as it stopped: the
/// chat says so, as there's no menu to. ([`WorldUnsaved`] stays until play
/// stops: if the server can't open the world after all, the menu says both.)
fn tell_of_unsaved(world: &mut World) {
    if !world.contains_non_send::<IntegratedServer>() {
        return;
    }
    if let Some(WorldUnsaved(reason)) = world.get_resource::<WorldUnsaved>() {
        let text = format!(
            "Not all of this world was saved as it restarted ({reason}): some of what changed \
             since the last save is lost"
        );
        notice(world, ChatKind::Refused, text);
    }
}

/// The chat's warning that `removed` (some ids) are missing from the world.
fn removed_warning(removed: &[String]) -> String {
    let mut names = removed[..removed.len().min(NAMED)].join(", ");
    if removed.len() > NAMED {
        names += &format!(" and {} more", removed.len() - NAMED);
    }
    format!("No mod defines {names} any more: they're missing from this world until one does")
}

/// At the menu after all (the player left as the mods reloaded): the
/// menu takes the new content.
fn swap_at_the_menu(world: &mut World) {
    if let Some(reload) = world.remove_resource::<ReloadWith>() {
        swap_content(world, reload.content);
        info!("mods reloaded");
    }
}

/// Shows `text` in the chat as refused, and returns it as the error.
fn refuse(world: &mut World, text: String) -> Result<(), String> {
    notice(world, ChatKind::Refused, text.clone());
    Err(text)
}

/// Shows `text` in the chat, as the server's.
fn notice(world: &mut World, kind: ChatKind, text: String) {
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

#[cfg(test)]
mod tests {
    use defaria_core::testing::test_content;

    use super::*;

    /// An image's bytes, as they load.
    #[derive(Asset, TypePath)]
    struct Bytes(Vec<u8>);

    #[derive(Default, TypePath)]
    struct BytesLoader;

    impl bevy::asset::AssetLoader for BytesLoader {
        type Asset = Bytes;
        type Settings = ();
        type Error = std::io::Error;

        async fn load(
            &self,
            reader: &mut dyn bevy::asset::io::Reader,
            _: &(),
            _: &mut bevy::asset::LoadContext<'_>,
        ) -> std::io::Result<Bytes> {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).await?;
            Ok(Bytes(bytes))
        }

        fn extensions(&self) -> &[&str] {
            &["png"]
        }
    }

    /// An image that changes loads again without Bevy's own file watcher,
    /// which misses changes to a mod that another mods folder links to.
    #[test]
    fn a_changed_image_loads_again() {
        let assets = defaria_core::testing::temp_folder("mod-reload-image");
        let image = assets.join("mods/a/images/stone.png");
        std::fs::create_dir_all(image.parent().unwrap()).unwrap();
        std::fs::write(&image, "old").unwrap();
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin {
                file_path: assets.display().to_string(),
                watch_for_changes_override: Some(false),
                ..default()
            },
        ))
        .init_asset::<Bytes>()
        .init_asset_loader::<BytesLoader>()
        .insert_resource(test_content(&[]))
        .insert_resource(Watching {
            mods: ModWatcher::new(assets.join("mods")),
            assets,
        });
        let handle: Handle<Bytes> =
            (app.world().resource::<AssetServer>()).load("mods/a/images/stone.png");
        let until = |app: &mut App, bytes: &[u8]| {
            let start = std::time::Instant::now();
            loop {
                app.update();
                poll_mods(app.world_mut());
                let loaded = app.world().resource::<Assets<Bytes>>().get(&handle);
                if loaded.is_some_and(|loaded| loaded.0 == bytes) {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(30), "it never loaded");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut app, b"old");
        std::fs::write(&image, "newer").unwrap();
        until(&mut app, b"newer");
    }

    #[test]
    fn removed_blocks_and_items_are_named_once() {
        let old = test_content(&[
            (
                "blocks/gone.json5",
                r#"{ model: "fixture:cube", textures: { all: "fixture:glass" } }"#,
            ),
            ("items/gone.json5", r#"{ texture: "fixture:glass" }"#),
        ]);
        let new = test_content(&[]);
        assert_eq!(removed_ids(&old, &new), vec!["test:gone".to_string()]);
        assert!(removed_ids(&new, &old).is_empty(), "adding removes nothing");
        assert!(removed_ids(&new, &new).is_empty());
    }

    #[test]
    fn the_warning_names_a_few() {
        let ids = |n: usize| (1..=n).map(|i| format!("m:b{i}")).collect::<Vec<_>>();
        assert_eq!(
            removed_warning(&ids(1)),
            "No mod defines m:b1 any more: they're missing from this world until one does"
        );
        assert_eq!(
            removed_warning(&ids(5)),
            "No mod defines m:b1, m:b2, m:b3 and 2 more any more: they're missing from this world until one does"
        );
    }

    /// Only errors the content in use didn't have stop a reload.
    #[test]
    fn errors_already_there_dont_stop_a_reload() {
        let mut old = test_content(&[]);
        let mut new = old.clone();
        old.errors = vec!["a.json5: broken".into()];
        new.errors = vec!["a.json5: broken".into(), "b.json5: broken".into()];
        assert_eq!(new_errors(&old, &new), vec!["b.json5: broken"]);
        assert!(new_errors(&new, &old).is_empty());
    }

    /// The same files make the same content; any file changed, or an
    /// error, doesn't.
    #[test]
    fn the_same_files_are_the_same_mods() {
        let a = test_content(&[]);
        assert!(same_mods(&a, &test_content(&[])));
        let b = test_content(&[(
            "blocks/extra.json5",
            r#"{ model: "fixture:cube", textures: { all: "fixture:glass" } }"#,
        )]);
        assert!(!same_mods(&a, &b));
        let mut errored = a.clone();
        errored.errors.push("broken".into());
        assert!(!same_mods(&a, &errored));
    }
}
