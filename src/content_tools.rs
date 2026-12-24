//! Command-line tools for mods, run as subcommands of the game:
//!
//! - `content-check [--mods FOLDER]` loads a mods folder with the game's
//!   own loader and prints every error it finds, exiting with an error if
//!   there are any (`cargo content-check`).
//! - `content-schema [FOLDER]` writes the JSON Schema of each kind of mod
//!   file into a folder (`cargo content-schema`), `target/schemas` unless
//!   given one: `mod.schema.json` for manifests, and `<kind>.schema.json`
//!   (`blocks.schema.json`) for the files in each folder of a mod.
//!
//! `FOLDER` for `--mods` is a folder of `assets/`, as the game's own
//! `--mods` takes (`test-mods`), or an absolute path.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::ExitCode,
};

use defaria_core::content::{self, Content, DefKind, MODS_DIR, assets_dir, load};

/// Runs the tool `args` name (the subcommand first), if they name one.
pub fn run(args: &[String]) -> Option<ExitCode> {
    let (command, rest) = args.split_first()?;
    match command.as_str() {
        "content-check" => Some(check_command(rest)),
        "content-schema" => Some(schema_command(rest)),
        _ => None,
    }
}

fn check_command(args: &[String]) -> ExitCode {
    let mut folder = MODS_DIR.to_string();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--mods", Some(value)) => folder = value.clone(),
            _ => {
                eprintln!("usage: content-check [--mods FOLDER]");
                return ExitCode::FAILURE;
            }
        }
    }
    let report = check(&folder);
    print!("{}", report.text);
    if report.errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// What checking a mods folder found.
pub struct Report {
    /// How many errors.
    pub errors: usize,
    /// Each error on a line, then a summary.
    pub text: String,
}

/// Loads the mods in `folder` (of `assets/`, or absolute) as the game
/// does, and reports what's wrong with them.
pub fn check(folder: &str) -> Report {
    let (files, mut found) = load::read_mods(&assets_dir().join(folder), folder);
    let scripts = defaria_core::script::load_errors(files.clone());
    let mut content = Content::from_mods(files);
    found.append(&mut content.errors);
    found.extend(scripts);
    found.extend(defaria_core::script::shape::shape_errors(&content));
    let mut text = String::new();
    for error in &found {
        text.push_str(&format!("error: {error}\n"));
    }
    let mods = content.mods.len();
    let errors = found.len();
    text.push_str(&match errors {
        0 => format!("{folder}: {mods} mods, no errors\n"),
        1 => format!("{folder}: {mods} mods, 1 error\n"),
        n => format!("{folder}: {mods} mods, {n} errors\n"),
    });
    Report { errors, text }
}

fn schema_command(args: &[String]) -> ExitCode {
    let folder = match args {
        [] => PathBuf::from("target/schemas"),
        [folder] => PathBuf::from(folder),
        _ => {
            eprintln!("usage: content-schema [FOLDER]");
            return ExitCode::FAILURE;
        }
    };
    match write_schemas(&folder) {
        Ok(written) => {
            let mut out = std::io::stdout();
            for path in written {
                let _ = writeln!(out, "{}", path.display());
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {}: {error}", folder.display());
            ExitCode::FAILURE
        }
    }
}

/// Writes every kind's schema into `folder`, returning the files written.
pub fn write_schemas(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    fs::create_dir_all(folder)?;
    let schemas = std::iter::once(("mod".to_string(), content::manifest_schema())).chain(
        DefKind::ALL
            .into_iter()
            .map(|kind| (kind.folder().to_string(), kind.schema())),
    );
    let mut written = Vec::new();
    for (name, schema) in schemas {
        let path = folder.join(format!("{name}.schema.json"));
        let json = serde_json::to_string_pretty(&schema).expect("schemas are JSON");
        fs::write(&path, json + "\n")?;
        written.push(path);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use defaria_core::content::TEST_MODS_DIR;

    #[test]
    fn the_shipped_mods_check_clean() {
        for folder in [MODS_DIR, TEST_MODS_DIR] {
            let report = check(folder);
            assert_eq!(report.errors, 0, "{}", report.text);
            assert!(report.text.ends_with("no errors\n"), "{}", report.text);
        }
    }

    #[test]
    fn a_broken_mod_reports_its_file() {
        let folder = tempfile_folder("broken");
        let mods = folder.join("mods");
        fs::create_dir_all(mods.join("broken/blocks")).unwrap();
        fs::write(
            mods.join("broken/mod.json5"),
            r#"{ id: "broken", name: "Broken" }"#,
        )
        .unwrap();
        fs::write(mods.join("broken/blocks/thing.json5"), "{ modle: 1 }").unwrap();
        let report = check(mods.to_str().unwrap());
        assert!(report.errors > 0);
        assert!(
            report.text.contains("blocks/thing.json5"),
            "{}",
            report.text
        );
        fs::remove_dir_all(folder).unwrap();
    }

    /// A script that doesn't load is an error, as the editor shows it.
    #[test]
    fn a_broken_script_reports_its_line() {
        let folder = tempfile_folder("script");
        let mods = folder.join("mods");
        fs::create_dir_all(mods.join("broken/scripts")).unwrap();
        fs::write(
            mods.join("broken/mod.json5"),
            r#"{ id: "broken", name: "Broken" }"#,
        )
        .unwrap();
        fs::write(mods.join("broken/scripts/bad.luau"), "local x = = 3\n").unwrap();
        let report = check(mods.to_str().unwrap());
        assert!(report.errors > 0, "{}", report.text);
        assert!(report.text.contains("bad.luau:1"), "{}", report.text);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn schemas_are_written_for_every_kind() {
        let folder = tempfile_folder("schemas");
        let written = write_schemas(&folder).unwrap();
        assert_eq!(written.len(), DefKind::ALL.len() + 1);
        let blocks: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(folder.join("blocks.schema.json")).unwrap())
                .unwrap();
        assert_eq!(blocks["title"], "BlockDef");
        assert!(blocks["properties"]["model"].is_object(), "{blocks:#}");
        fs::remove_dir_all(folder).unwrap();
    }

    fn tempfile_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "defaria-content-tools-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&folder);
        folder
    }
}
