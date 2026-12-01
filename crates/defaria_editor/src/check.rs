//! The loader's verdict on the mods as they're being edited: the game's
//! own `Content::from_mods` run in the background over what's on disk,
//! with the open files' unsaved changes in place of their saved text, so
//! errors show as they're made, and the editor never disagrees with the
//! game.

use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use defaria_core::content::{
    Content,
    load::{self, MANIFEST},
};

use crate::project::{FileRef, Project};

/// The errors the loader finds in `project`'s mods, reading `unsaved`'s
/// text in place of those files'.
pub fn check(project: &Project, unsaved: &[(FileRef, String)]) -> Vec<String> {
    let (mut mods, mut errors) = load::read_mods(&project.root, &project.label);
    for (file, text) in unsaved {
        let dir = format!("{}/{}", project.label, file.module);
        let Some(module) = mods.iter_mut().find(|m| m.dir == dir) else {
            continue;
        };
        if file.path == MANIFEST {
            module.manifest = text.clone();
        } else {
            module.files.insert(file.path.clone(), text.clone());
        }
    }
    let content = Content::from_mods(mods);
    errors.extend(content.errors);
    errors
}

/// [`check`], with a loader that panics (a bug in the game, which the
/// files being edited can find) reported as an error rather than taking
/// the editor down.
fn check_caught(project: &Project, unsaved: &[(FileRef, String)]) -> Vec<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(project, unsaved))).unwrap_or_else(|panic| {
        let message = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
            .unwrap_or_default();
        vec![format!(
            "the game's loader crashed on these files ({message}): a bug in the game; undo the last change to go on"
        )]
    })
}

/// The latest check, and the one running.
#[derive(Default)]
pub struct Checker {
    /// The errors, and which [`Editor::generation`](crate::editor::Editor)
    /// they're of.
    pub result: Option<(u64, Vec<String>)>,
    running: Option<(u64, Task<Vec<String>>)>,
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
        unsaved: impl FnOnce() -> Vec<(FileRef, String)>,
    ) -> bool {
        let mut finished = false;
        if let Some((checked, task)) = &mut self.running
            && let Some(errors) = block_on(poll_once(task))
        {
            self.result = Some((*checked, errors));
            self.running = None;
            finished = true;
        }
        let current = |g: Option<u64>| g == Some(generation);
        if self.running.is_none() && !current(self.result.as_ref().map(|(g, _)| *g)) {
            let project = project.clone();
            let unsaved = unsaved();
            let task =
                AsyncComputeTaskPool::get().spawn(async move { check_caught(&project, &unsaved) });
            self.running = Some((generation, task));
        }
        finished
    }

    /// Whether the latest result is of `generation`.
    pub fn is_current(&self, generation: u64) -> bool {
        self.result.as_ref().is_some_and(|(g, _)| *g == generation)
    }

    pub fn errors(&self) -> &[String] {
        self.result.as_ref().map_or(&[], |(_, errors)| errors)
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
        let broken = || vec![(stone.clone(), "{ modle: 1 }".to_string())];
        let mut checker = Checker::default();
        checker.update(1, &project, broken);
        // Edited again (fixed) before the first check is done.
        let start = std::time::Instant::now();
        while !checker.update(2, &project, Vec::new) {
            assert!(start.elapsed().as_secs() < 60, "no check finished");
        }
        assert!(!checker.is_current(2));
        assert!(checker.is_current(1));
        assert!(!checker.errors().is_empty());
        while !checker.is_current(2) {
            checker.update(2, &project, Vec::new);
            assert!(
                start.elapsed().as_secs() < 60,
                "the second check never finished"
            );
        }
        assert!(checker.errors().is_empty(), "{:#?}", checker.errors());
    }
}
