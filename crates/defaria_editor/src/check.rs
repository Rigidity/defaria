//! The loader's verdict on the mods as they're being edited: the game's
//! own `Content::from_mods` run in the background over what's on disk,
//! with the open files' unsaved changes in place of their saved text, so
//! errors show as they're made, and the editor never disagrees with the
//! game.

use std::sync::Arc;

use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use defaria_core::{
    content::{
        Content,
        load::{self, MANIFEST},
    },
    script::{ScriptRuntime, ScriptSettings, ScriptSources, Side},
};

use crate::project::{FileRef, Project};

/// The errors the loader finds in `project`'s mods, reading `unsaved`'s
/// text in place of those files'.
pub fn check(project: &Project, unsaved: &[(FileRef, String)]) -> Vec<String> {
    load(project, unsaved).errors
}

/// The content the loader makes of `project`'s mods, reading `unsaved`'s
/// text in place of those files', with its errors and those reading them.
pub fn load(project: &Project, unsaved: &[(FileRef, String)]) -> Content {
    load_with(project, unsaved, &[])
}

/// [`load`], with every image's bytes held in the content (as a mod a
/// server sent has them), `images`' in place of those files', so what
/// draws the content reads the images as they are in the editor.
pub fn load_with(
    project: &Project,
    unsaved: &[(FileRef, String)],
    images: &[(FileRef, Vec<u8>)],
) -> Content {
    let (mut mods, mut errors) = load::read_mods(&project.root, &project.label);
    for module in &mut mods {
        let Some(folder) = module.folder.clone() else {
            continue;
        };
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for path in module.images.clone() {
            let edited = images
                .iter()
                .find(|(file, _)| file.module == name && file.path == path)
                .map(|(_, bytes)| bytes.clone());
            if let Some(bytes) = edited.or_else(|| std::fs::read(folder.join(&path)).ok()) {
                module.image_bytes.insert(path, Arc::from(bytes));
            }
        }
    }
    for (file, text) in unsaved {
        let dir = format!("{}/{}", project.label, file.module);
        let Some(module) = mods.iter_mut().find(|m| m.dir == dir) else {
            continue;
        };
        if file.path == MANIFEST {
            module.manifest = text.clone();
        } else if file.path.ends_with(".luau") {
            module.scripts.insert(file.path.clone(), text.clone());
        } else {
            module.files.insert(file.path.clone(), text.clone());
        }
    }
    let scripts = script_errors(mods.clone());
    let mut content = Content::from_mods(mods);
    errors.append(&mut content.errors);
    errors.extend(scripts);
    content.errors = errors;
    content
}

/// [`load_with`], with a loader that panics (a bug in the game, which the
/// files being edited can find) reported as an error rather than taking
/// the editor down.
fn load_caught(
    project: &Project,
    unsaved: &[(FileRef, String)],
    images: &[(FileRef, Vec<u8>)],
) -> Content {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_with(project, unsaved, images))).unwrap_or_else(|panic| {
        let message = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
            .unwrap_or_default();
        let mut content = Content::from_mods(Vec::new());
        content.errors = vec![format!(
            "the game's loader crashed on these files ({message}): a bug in the game; undo the last change to go on"
        )];
        content
    })
}

/// The errors loading the mods' scripts gives, on either side: each
/// starts with its file and line (`mods/m/scripts/x.luau:3: ...`).
fn script_errors(mods: Vec<load::ModFiles>) -> Vec<String> {
    let ordered = load::order(mods, &mut Vec::new());
    let sources = ScriptSources::from_mods(&ordered);
    let mut errors: Vec<String> = sources.errors.clone();
    if sources.sources.is_empty() {
        return errors;
    }
    for side in [Side::Server, Side::Client] {
        let runtime = ScriptRuntime::new(side, sources.clone(), ScriptSettings::default());
        for error in runtime.load_errors() {
            let text = error.to_string();
            if !errors.contains(&text) {
                errors.push(text);
            }
        }
    }
    errors
}

/// The latest check, and the one running.
#[derive(Default)]
pub struct Checker {
    /// The content (with its errors), and which
    /// [`Editor::generation`](crate::editor::Editor) it's of.
    pub result: Option<(u64, Arc<Content>)>,
    running: Option<(u64, Task<Content>)>,
}

impl Checker {
    /// Starts checking `generation` if it isn't the one checked or being
    /// checked and nothing is running, and takes a finished check's
    /// result. Returns whether a result came in.
    /// `unsaved` is called only when a check starts.
    pub fn update(
        &mut self,
        generation: u64,
        project: &Project,
        unsaved: impl FnOnce() -> (Vec<(FileRef, String)>, Vec<(FileRef, Vec<u8>)>),
    ) -> bool {
        let mut finished = false;
        if let Some((checked, task)) = &mut self.running
            && let Some(content) = block_on(poll_once(task))
        {
            self.result = Some((*checked, Arc::new(content)));
            self.running = None;
            finished = true;
        }
        let current = |g: Option<u64>| g == Some(generation);
        if self.running.is_none() && !current(self.result.as_ref().map(|(g, _)| *g)) {
            let project = project.clone();
            let (unsaved, images) = unsaved();
            let task = AsyncComputeTaskPool::get()
                .spawn(async move { load_caught(&project, &unsaved, &images) });
            self.running = Some((generation, task));
        }
        finished
    }

    /// Whether the latest result is of `generation`.
    pub fn is_current(&self, generation: u64) -> bool {
        self.result.as_ref().is_some_and(|(g, _)| *g == generation)
    }

    pub fn errors(&self) -> &[String] {
        self.result
            .as_ref()
            .map_or(&[], |(_, content)| &content.errors)
    }

    /// The content the latest check made, if one has finished.
    pub fn content(&self) -> Option<&Arc<Content>> {
        self.result.as_ref().map(|(_, content)| content)
    }
}

#[cfg(test)]
mod tests {
    use defaria_core::content::{TEST_MODS_DIR, assets_dir, mods_dir};

    use super::*;

    #[test]
    fn the_shipped_mods_check_clean() {
        for root in [mods_dir(), assets_dir().join(TEST_MODS_DIR)] {
            let errors = check(&Project::scan(&root), &[]);
            assert!(errors.is_empty(), "{errors:#?}");
        }
    }

    /// An image's unsaved bytes are what the content draws with.
    #[test]
    fn unsaved_images_are_held_in_the_content() {
        let project = Project::scan(&assets_dir().join(TEST_MODS_DIR));
        let image = FileRef::new("fixture", "images/stone.png");
        let bytes = crate::image::ImageDoc::blank(image.clone(), 1).png();
        let content = load_with(&project, &[], &[(image, bytes.clone())]);
        let held = content
            .image_bytes("test-mods/fixture/images/stone.png")
            .expect("the image's bytes");
        assert_eq!(&**held, &bytes[..]);
    }

    #[test]
    fn scripts_that_dont_load_are_errors_at_their_line() {
        let project = Project::scan(&assets_dir().join(TEST_MODS_DIR));
        let moss = FileRef::new("fixture", "scripts/moss.luau");
        let errors = check(
            &project,
            &[(moss.clone(), "local x = \n\nlocal = 3\n".into())],
        );
        let error = errors
            .iter()
            .find(|e| project.file_of_error(e) == Some(moss.clone()))
            .unwrap_or_else(|| panic!("{errors:#?}"));
        assert!(
            error.starts_with("test-mods/fixture/scripts/moss.luau:3:"),
            "{error}"
        );
    }

    #[test]
    fn unsaved_text_is_checked_in_place_of_the_files() {
        let project = Project::scan(&assets_dir().join(TEST_MODS_DIR));
        let stone = FileRef::new("fixture", "blocks/stone.json5");
        let errors = check(&project, &[(stone.clone(), "{ modle: 1 }".into())]);
        assert!(!errors.is_empty());
        assert!(
            errors
                .iter()
                .any(|e| project.file_of_error(e) == Some(stone.clone())),
            "{errors:#?}"
        );
    }

    /// A check's result is of the edit it checked: one that finishes
    /// after a further edit isn't taken for that edit's, which is checked
    /// next.
    #[test]
    fn results_are_of_the_edit_they_checked() {
        AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let project = Project::scan(&assets_dir().join(TEST_MODS_DIR));
        let stone = FileRef::new("fixture", "blocks/stone.json5");
        let broken = || {
            (
                vec![(stone.clone(), "{ modle: 1 }".to_string())],
                Vec::new(),
            )
        };
        let mut checker = Checker::default();
        checker.update(1, &project, broken);
        // Edited again (fixed) before the first check is done.
        let start = std::time::Instant::now();
        while !checker.update(2, &project, || (Vec::new(), Vec::new())) {
            assert!(start.elapsed().as_secs() < 60, "no check finished");
        }
        assert!(!checker.is_current(2));
        assert!(checker.is_current(1));
        assert!(!checker.errors().is_empty());
        while !checker.is_current(2) {
            checker.update(2, &project, || (Vec::new(), Vec::new()));
            assert!(
                start.elapsed().as_secs() < 60,
                "the second check never finished"
            );
        }
        assert!(checker.errors().is_empty(), "{:#?}", checker.errors());
    }
}
