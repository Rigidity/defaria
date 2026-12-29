//! Hot reloading scripts in dev builds: every script file also loads
//! through the asset server, which loads one again when it changes
//! ([`load_changed_files`]), and the scripts reload with its new text.
//!
//! Only files in mod folders on disk are watched, as the runtime has
//! them: those it loaded at startup, and those of the content it loaded
//! since (a new script, once the mods are hot reloaded:
//! `defaria::mod_reload`). A mod a server sent never changes.

use std::{path::PathBuf, time::Duration};

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    platform::collections::HashMap,
    prelude::*,
    time::common_conditions::on_real_timer,
};

use super::{ScriptRuntime, ScriptsReloaded};
use crate::content::{
    assets_dir,
    watch::{Stamp, stamp},
};

/// How often the files are looked at.
const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// A script file's text.
#[derive(Asset, TypePath, Debug)]
pub struct ScriptAsset(pub String);

#[derive(Default, TypePath)]
struct ScriptAssetLoader;

impl AssetLoader for ScriptAssetLoader {
    type Asset = ScriptAsset;
    type Settings = ();
    type Error = std::io::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> Result<ScriptAsset, std::io::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        String::from_utf8(bytes)
            .map(ScriptAsset)
            .map_err(std::io::Error::other)
    }

    fn extensions(&self) -> &[&str] {
        &[super::source::EXTENSION]
    }
}

/// The script files being watched, by asset, with their asset paths.
#[derive(Resource)]
struct WatchedScripts {
    /// The folder the asset paths start from.
    dir: PathBuf,
    files: HashMap<AssetId<ScriptAsset>, String>,
    handles: Vec<Handle<ScriptAsset>>,
    /// The files watched, each once, with how they are.
    watched: HashMap<String, WatchedFile>,
}

impl Default for WatchedScripts {
    fn default() -> Self {
        Self {
            dir: assets_dir(),
            files: default(),
            handles: default(),
            watched: default(),
        }
    }
}

struct WatchedFile {
    /// As it last loaded.
    loaded: Option<Stamp>,
    /// As the last look found it.
    seen: Option<Stamp>,
}

impl WatchedFile {
    /// Whether to load it again now that it's `now`: it's changed, and has
    /// stayed as it is since the last look, so it's written in full.
    fn look(&mut self, now: Option<Stamp>) -> bool {
        let still = now == self.seen;
        self.seen = now;
        if !still || now.is_none() || now == self.loaded {
            return false;
        }
        self.loaded = now;
        true
    }
}

impl WatchedScripts {
    fn watch(&mut self, handle: Handle<ScriptAsset>, file: String) {
        let now = stamp(&self.dir.join(&file));
        let (loaded, seen) = (now, now);
        self.watched
            .insert(file.clone(), WatchedFile { loaded, seen });
        self.files.insert(handle.id(), file);
        self.handles.push(handle);
    }
}

pub(super) fn plugin(app: &mut App) {
    app.init_asset::<ScriptAsset>()
        .register_asset_loader(ScriptAssetLoader)
        .init_resource::<WatchedScripts>()
        .add_systems(Startup, watch_scripts)
        // A runtime put in place of another (other content: `content_swap`)
        // may have scripts the last didn't.
        .add_systems(
            Update,
            watch_scripts
                .run_if(resource_added::<ScriptRuntime>)
                .before(reload_changed_scripts),
        )
        .add_systems(Update, reload_changed_scripts)
        .add_systems(
            Update,
            load_changed_files
                .run_if(|server: Res<AssetServer>| server.watching_for_changes())
                .run_if(on_real_timer(POLL_INTERVAL)),
        );
}

/// Loads each watched file that has changed again. (Bevy's own file watcher
/// misses some: see `content::watch`.)
fn load_changed_files(server: Res<AssetServer>, mut watched: ResMut<WatchedScripts>) {
    let WatchedScripts { dir, watched, .. } = &mut *watched;
    for (file, watched) in watched {
        if watched.look(stamp(&dir.join(file))) {
            server.reload(file.clone());
        }
    }
}

fn watch_scripts(
    server: Res<AssetServer>,
    runtime: Res<ScriptRuntime>,
    mut watched: ResMut<WatchedScripts>,
) {
    for source in runtime.sources().sources.values().filter(|s| s.on_disk) {
        if !watched.watched.contains_key(&source.file) {
            watched.watch(server.load(source.file.clone()), source.file.clone());
        }
    }
}

/// Reloads every script when a watched one's text changes. The first
/// load of each (`Added`) is the text already loaded, so only `Modified`
/// counts.
fn reload_changed_scripts(
    mut events: MessageReader<AssetEvent<ScriptAsset>>,
    assets: Res<Assets<ScriptAsset>>,
    watched: Res<WatchedScripts>,
    mut runtime: ResMut<ScriptRuntime>,
    mut reloaded: MessageWriter<ScriptsReloaded>,
) {
    let mut sources = None;
    for event in events.read() {
        let AssetEvent::Modified { id } = event else {
            continue;
        };
        let (Some(file), Some(asset)) = (watched.files.get(id), assets.get(*id)) else {
            continue;
        };
        let sources = sources.get_or_insert_with(|| runtime.sources().clone());
        let unchanged = sources
            .sources
            .values()
            .any(|source| &source.file == file && source.text == asset.0);
        if !unchanged {
            info!("{file} changed: reloading the scripts");
            sources.set_text(file, asset.0.clone());
        }
    }
    if let Some(sources) = sources
        && &sources != runtime.sources()
    {
        runtime.reload(Some(sources));
        reloaded.write(ScriptsReloaded {
            generation: runtime.generation(),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::script::{Caller, ScriptRuntimePlugin, ScriptSettings, Side, tests::fixture};

    /// Changing a watched script's text reloads the scripts: the new
    /// hook runs, and a caller an earlier error disabled works again.
    #[test]
    fn changing_a_script_reloads_it() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            ScriptRuntimePlugin { side: Side::Server },
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        app.insert_resource(ScriptSettings::untimed())
            .insert_resource(ScriptRuntime::new(
                Side::Server,
                fixture(),
                ScriptSettings::untimed(),
            ));
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/script-mods/scripted/scripts/answer.luau");
        let original = std::fs::read_to_string(&file).unwrap();
        let handle = app
            .world_mut()
            .resource_mut::<Assets<ScriptAsset>>()
            .add(ScriptAsset(original));
        app.world_mut()
            .resource_mut::<WatchedScripts>()
            .watch(handle.clone(), "mods/scripted/scripts/answer.luau".into());
        app.update();

        let caller = Caller::Other(1);
        let mut runtime = app.world_mut().resource_mut::<ScriptRuntime>();
        let generation = runtime.generation();
        assert_eq!(
            runtime.call_with::<_, i32>(caller, "scripted:answer", "on_answer", ()),
            Ok(Some(42))
        );
        // Disable the caller.
        assert!(
            runtime
                .call_with::<_, ()>(caller, "scripted:nowhere", "on_answer", ())
                .is_err()
        );
        assert!(runtime.is_disabled(caller));

        app.world_mut()
            .resource_mut::<Assets<ScriptAsset>>()
            .get_mut(&handle)
            .unwrap()
            .0 = "function on_answer() return 7 end".into();
        // Asset events go out at the end of a frame, so they're read on the
        // next.
        app.update();
        app.update();

        let mut runtime = app.world_mut().resource_mut::<ScriptRuntime>();
        assert_eq!(runtime.generation(), generation + 1);
        assert!(!runtime.is_disabled(caller));
        assert_eq!(
            runtime.call_with::<_, i32>(caller, "scripted:answer", "on_answer", ()),
            Ok(Some(7))
        );
        let reloaded = app.world().resource::<Messages<ScriptsReloaded>>();
        assert!(!reloaded.is_empty());
    }

    /// A file loads again once, when it's changed and stopped changing; not
    /// while it's gone.
    #[test]
    fn a_changed_file_loads_again_once() {
        let at = |size| Some((None, size));
        let mut file = WatchedFile {
            loaded: at(1),
            seen: at(1),
        };
        let looks = [at(1), at(2), at(3), at(3), at(3), None, None, at(3), at(3)];
        let loads = looks.map(|now| file.look(now));
        assert_eq!(
            loads,
            [false, false, false, true, false, false, false, false, false]
        );
    }

    /// A script file that changes loads again without Bevy's own file
    /// watcher, which has none to watch here: it looks for the folder as
    /// the app is built, before it's made.
    #[test]
    fn a_changed_file_loads_again() {
        let dir = crate::testing::temp_folder("script-reload-file").join("assets");
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin {
                file_path: dir.display().to_string(),
                watch_for_changes_override: Some(true),
                ..default()
            },
            ScriptRuntimePlugin { side: Side::Server },
        ))
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(ScriptRuntime::new(
            Side::Server,
            default(),
            ScriptSettings::untimed(),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.luau"), "return 1").unwrap();
        let handle = app.world().resource::<AssetServer>().load("a.luau");
        let mut watched = app.world_mut().resource_mut::<WatchedScripts>();
        watched.dir = dir.clone();
        watched.watch(handle.clone(), "a.luau".into());
        let until = |app: &mut App, text: &str| {
            let start = std::time::Instant::now();
            loop {
                app.update();
                let loaded = app.world().resource::<Assets<ScriptAsset>>().get(&handle);
                if loaded.is_some_and(|loaded| loaded.0 == text) {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(30), "it never loaded");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut app, "return 1");
        std::fs::write(dir.join("a.luau"), "return 10").unwrap();
        until(&mut app, "return 10");
    }

    /// A runtime put in place of another (other content) has its scripts
    /// watched too, the ones the last had once each.
    #[test]
    fn a_new_runtimes_scripts_are_watched() {
        let read = |mods: &[&str]| {
            crate::script::ScriptSources::read(
                &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/script-mods"),
                crate::content::MODS_DIR,
                &mods.iter().map(|m| m.to_string()).collect::<Vec<_>>(),
            )
        };
        let runtime =
            |mods: &[&str]| ScriptRuntime::new(Side::Server, read(mods), ScriptSettings::untimed());
        let files = |mods: &[&str]| {
            let sources = read(mods);
            let mut files: Vec<String> = sources.sources.values().map(|s| s.file.clone()).collect();
            files.sort();
            files
        };
        let watched = |app: &App| {
            let watched = app.world().resource::<WatchedScripts>();
            let mut files: Vec<String> = watched.files.values().cloned().collect();
            files.sort();
            assert_eq!(watched.handles.len(), files.len(), "each watched once");
            files
        };
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            ScriptRuntimePlugin { side: Side::Server },
        ))
        .insert_resource(ScriptSettings::untimed())
        .insert_resource(runtime(&["scripted"]));
        app.update();
        assert!(!files(&["scripted"]).is_empty());
        assert_eq!(watched(&app), files(&["scripted"]));

        // Put in place as `content_swap` does: removed, then inserted.
        app.world_mut().remove_resource::<ScriptRuntime>();
        app.world_mut()
            .insert_resource(runtime(&["scripted", "other"]));
        app.update();
        assert!(files(&["scripted", "other"]).len() > files(&["scripted"]).len());
        assert_eq!(watched(&app), files(&["scripted", "other"]));
    }
}
