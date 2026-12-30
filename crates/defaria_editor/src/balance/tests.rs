//! Tests of the balance view on copies of mods: the fixture, whose numbers
//! are the game's own, and a small mod for changes made elsewhere.

use std::{fs, path::PathBuf};

use bevy_egui::egui;
use defaria_core::content::{TEST_MODS_DIR, assets_dir, mods_dir};

use super::{table::Value, *};
use crate::{
    check,
    project::{FileRef, Project},
    ui::{self, EditorUi, View},
};

/// The view over a copy of some mods, checked by the loader as they change.
struct Bench {
    folder: PathBuf,
    editor: Editor,
    balance: Balance,
    content: Option<(u64, Content)>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

impl Bench {
    fn of(name: &str, copy: impl FnOnce(&PathBuf)) -> Bench {
        let folder =
            std::env::temp_dir().join(format!("defaria-balance-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let root = folder.join("mods");
        copy(&root);
        Bench {
            editor: Editor::new(Project::scan(&root)),
            folder,
            balance: Balance::default(),
            content: None,
        }
    }

    /// Two materials, and an axe with a head of either.
    fn demo(name: &str) -> Bench {
        Bench::of(name, |root| {
            for (path, text) in [
                ("mod.json5", r#"{ id: "demo", name: "Demo" }"#),
                (
                    "materials/gold.json5",
                    "// Soft.\n{\n  name: \"Gold\",\n  palette: [\"#806600\", \"#ffcc00\"],\n  hardness: 1.50, // as drawn\n  weight: 5,\n  stats: { tool_damage: 0 },\n}\n",
                ),
                (
                    "materials/tin.json5",
                    "{ name: \"Tin\", palette: [\"#666666\", \"#cccccc\"], hardness: 1, weight: 2 }\n",
                ),
            ] {
                let path = root.join("demo").join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
        })
    }

    fn fixture(name: &str) -> Bench {
        let mut bench = Bench::of(name, |root| {
            crate::headless::copy_folder(&assets_dir().join(TEST_MODS_DIR), root).unwrap();
        });
        bench.check();
        bench
    }

    /// Has the loader read the files as they are now.
    fn check(&mut self) {
        assert_eq!(self.check_for_errors(), Vec::<String>::new());
    }

    fn check_for_errors(&mut self) -> Vec<String> {
        let content = check::load(&self.editor.project, &self.editor.unsaved());
        let errors = content.errors.clone();
        self.content = Some((self.editor.generation, content));
        errors
    }

    fn refresh(&mut self) {
        let refs = RefIndex::build(&self.editor.project, &self.editor.docs);
        let content = (self.content.as_ref()).map(|(generation, content)| (*generation, content));
        self.balance.refresh(&self.editor, content, &refs);
    }

    fn show(&mut self, group: Group) {
        self.balance.show(group, &mut self.editor);
        self.refresh();
    }

    fn cell(&self, row: &RowKey, column: &str) -> &Cell {
        (self.balance.table.cell(row, column))
            .unwrap_or_else(|| panic!("no {column} of {}[{}]", row.file, row.state))
    }

    fn value(&self, row: &RowKey, column: &str) -> &Value {
        match self.cell(row, column) {
            Cell::Number(value) => value,
            cell => panic!("{column} is {cell:?}"),
        }
    }

    fn text(&self, row: &RowKey, column: &str) -> String {
        self.cell(row, column).text()
    }

    fn place(&self, row: &RowKey, column: &str) -> Place {
        Place {
            group: self.balance.group,
            row: row.clone(),
            column: column.into(),
        }
    }

    fn begin(&mut self, row: &RowKey, column: &str, text: &str) {
        let place = self.place(row, column);
        assert!(self.balance.begin(&place), "{column} can't be changed");
        self.balance.active.as_mut().unwrap().text = text.into();
    }

    /// Types in a cell and presses Enter.
    fn set(&mut self, row: &RowKey, column: &str, text: &str) -> bool {
        self.begin(row, column, text);
        let taken = self.balance.commit(&mut self.editor);
        self.refresh();
        taken
    }

    fn path(&self, row: &RowKey) -> PathBuf {
        self.editor.project.path_of(&row.file)
    }

    fn on_disk(&self, row: &RowKey) -> String {
        fs::read_to_string(self.path(row)).unwrap()
    }

    /// Another program writes over some of a file.
    fn outside(&mut self, row: &RowKey, from: &str, to: &str) {
        let text = self.on_disk(row);
        assert!(text.contains(from), "{text}");
        fs::write(self.path(row), text.replacen(from, to, 1)).unwrap();
    }

    fn names(&self) -> Vec<&str> {
        (self.balance.rows().iter())
            .map(|key| key.file.name())
            .collect()
    }
}

fn row(file: &str) -> RowKey {
    RowKey::of(&FileRef::parse(file).unwrap())
}

fn state(file: &str, state: &str) -> RowKey {
    RowKey {
        state: state.into(),
        ..row(file)
    }
}

const GOLD: &str = "demo/materials/gold.json5";
const TIN: &str = "demo/materials/tin.json5";

#[test]
fn every_group_of_the_shipped_mods_has_rows_that_agree_with_their_files() {
    for root in [mods_dir(), assets_dir().join(TEST_MODS_DIR)] {
        // Nothing here writes, so the mods themselves will do.
        let mut bench = Bench {
            folder: std::env::temp_dir().join("defaria-balance-no-such-folder"),
            editor: Editor::new(Project::scan(&root)),
            balance: Balance::default(),
            content: None,
        };
        bench.check();
        bench.show(Group::Materials);
        let materials = std::mem::take(&mut bench.balance.table);
        bench.balance.made_of = None;
        for group in Group::ALL {
            bench.show(group);
            let table = &bench.balance.table;
            assert!(!table.rows.is_empty(), "{group:?}");
            assert!(table.columns.len() > 2, "{group:?}");
            let keys: HashSet<&RowKey> = table.rows.iter().map(|row| &row.key).collect();
            assert_eq!(keys.len(), table.rows.len(), "{group:?} repeats a row");
            for row in &table.rows {
                assert_eq!(row.cells.len(), table.columns.len());
                assert_eq!(row.problem, None, "{}", row.key.file);
                let file = bench.balance.sources.files[&row.key.file]
                    .value
                    .as_ref()
                    .unwrap();
                for (cell, column) in row.cells.iter().zip(&table.columns) {
                    let Cell::Number(value) = cell else {
                        continue;
                    };
                    assert_ne!(
                        value.shown,
                        Shown::Default(None),
                        "{} {}: the loader has read it",
                        row.key.file,
                        column.id
                    );
                    if let (Some(field), Shown::Written(number, _)) = (&value.field, &value.shown) {
                        let Some(Json::Number(written)) = file.at(&field.path) else {
                            panic!("{} {}", row.key.file, column.id);
                        };
                        assert_eq!(written.as_f64(), *number);
                    }
                    // There's a number where it goes when it's clicked.
                    if let Some(from) = &value.from {
                        assert_eq!(from.group, Group::Materials);
                        let source = materials.cell(&from.row, &from.column);
                        assert!(
                            matches!(source, Some(Cell::Number(value)) if value.field.is_some()),
                            "{} {}: {from:?}",
                            row.key.file,
                            column.id
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn tools_have_what_the_game_makes_of_each_material() {
    let mut bench = Bench::fixture("tools");
    bench.show(Group::Tools);
    let copper = state("fixture/items/pickaxe.json5", "head=fixture:copper");
    let iron = state("fixture/items/pickaxe.json5", "head=fixture:iron");
    let (_, content) = bench.content.as_ref().unwrap();
    let item = content.item("fixture:pickaxe").unwrap();
    for (key, head) in [(&copper, "fixture:copper"), (&iron, "fixture:iron")] {
        let made = item
            .state(&[("head", head), ("handle", "fixture:oak")])
            .unwrap();
        let tool = content.tool(made).unwrap();
        for (column, number) in [
            ("tool.damage", f64::from(tool.damage)),
            ("tool.level", f64::from(tool.level)),
            ("tool.interval", f64::from(tool.interval)),
            ("=rate", f64::from(tool.damage) / f64::from(tool.interval)),
        ] {
            assert_eq!(
                bench.cell(key, column).number(false),
                Some(number),
                "{column}"
            );
        }
    }
    // Iron's is its material's stat; copper has none, so it's the tool's own.
    let damage = bench.value(&iron, "tool.damage");
    assert_eq!(damage.shown, Shown::Worked(1.0, 1.0));
    assert_eq!(damage.field, None, "it's an average, not a number here");
    let from = damage.from.clone().unwrap();
    assert_eq!(from.group, Group::Materials);
    assert_eq!(from.row, row("fixture/materials/iron.json5"));
    assert_eq!(from.column, "stats.tool_damage");
    assert_eq!(bench.text(&copper, "tool.damage"), "0.35");
    assert!(bench.value(&copper, "tool.damage").note.contains("not set"));
    // Hits until it breaks, by the wear the game counts in.
    let drill = row("fixture/items/drill.json5");
    assert_eq!(bench.text(&drill, "=hits"), "1800");
    assert_eq!(bench.text(&drill, "=lifetime"), "540");
    assert_eq!(bench.text(&drill, "=rate"), "3");
    assert_eq!(bench.text(&drill, "=hot_rate"), "5.7");
    // The material that gives heat differs from the one that gives damage.
    let saw = state(
        "fixture/items/chainsaw.json5",
        "body=fixture:copper,chain=fixture:iron",
    );
    assert_eq!(bench.text(&saw, "tool.damage"), "0.4");
    assert_eq!(bench.text(&saw, "tool.heat.heating"), "0.16");
    let name = |bench: &Bench, key: &RowKey| bench.balance.table.row(key).unwrap().name.clone();
    assert_eq!(name(&bench, &saw), "Iron Chainsaw (Body: Copper)");
    assert_eq!(
        name(&bench, &iron),
        "Iron Pickaxe",
        "nothing to tell it from"
    );
    let hands = row("fixture/players/human.json5");
    assert_eq!(bench.text(&hands, "tool.damage"), "0.2");
    assert_eq!(bench.text(&hands, "=rate"), "0.8");
    // What it's multiplied by is the saw's own.
    assert_eq!(bench.text(&saw, "tool.damage.base"), "0.4");
    assert!(bench.value(&saw, "tool.damage.base").field.is_some());
    assert_eq!(
        bench.value(&iron, "tool.damage.base").shown,
        Shown::Default(Some((1.0, 1.0)))
    );
    // Where a number says to change it is there.
    for (column, title) in [
        ("tool.damage", "Damage factor"),
        ("tool.durability", "Durability factor"),
    ] {
        let note = &bench.value(&iron, column).note;
        let says = format!("every Pickaxe and nothing else, change its {title}");
        assert!(note.contains(&says), "{note}");
        let table = &bench.balance.table;
        assert!((table.columns.iter()).any(|column| column.title == title));
    }
    assert!(matches!(
        bench.cell(&drill, "tool.damage.base"),
        Cell::Blank(_)
    ));
    // A tool that isn't hot has no heat: neither 0 nor a default.
    assert!(matches!(
        bench.cell(&iron, "tool.heat.heating"),
        Cell::Blank(_)
    ));
}

#[test]
fn machines_and_wires_and_recipes_have_the_games_numbers() {
    let mut bench = Bench::fixture("machines");
    bench.show(Group::Machines);
    let furnace = row("fixture/blocks/electric_furnace.json5");
    assert_eq!(bench.text(&furnace, "machine.energy.capacity"), "10000");
    // 2000 J over 4 s.
    assert_eq!(bench.text(&furnace, "=draw"), "500");
    // `input: 1` is a count, changed where it's written.
    let input = bench.value(&furnace, "machine.slots.input.count");
    assert_eq!(
        input.field.as_ref().unwrap().path,
        crate::value::parse_path("machine.slots.input")
    );
    // Without it, it would have no such slots.
    assert!(!bench.set(&furnace, "machine.slots.input.count", ""));
    bench.balance.active = None;
    // In a short form, there's no speed to set, but the game has one.
    let speed = bench.value(&furnace, "machine.recipes.speed");
    assert_eq!(speed.field, None);
    assert_eq!(speed.shown, Shown::Default(Some((1.0, 1.0))));
    assert!(speed.note.contains("short form"), "{}", speed.note);

    bench.show(Group::Conduits);
    let copper = state("fixture/blocks/wire.json5", "metal=fixture:copper");
    let iron = state("fixture/blocks/wire.json5", "metal=fixture:iron");
    assert_eq!(bench.text(&copper, "conduit.throughput"), "1000 W");
    assert_eq!(bench.text(&iron, "conduit.throughput"), "170 W");
    let from = bench.value(&iron, "conduit.throughput").from.clone();
    assert_eq!(from.unwrap().column, "stats.conductivity");
    let from = bench.value(&iron, "hardness").from.clone().unwrap();
    assert_eq!(from.row, row("fixture/materials/iron.json5"));
    assert_eq!(bench.text(&iron, "conduit.throughput.base"), "1000");
    let note = &bench.value(&iron, "conduit.throughput").note;
    assert!(note.contains("change every Wire and nothing"), "{note}");
    // A block of several materials says what each has.
    bench.show(Group::Blocks);
    let named = |file: &str| row(&format!("fixture/blocks/{file}.json5"));
    let planks = bench.value(&named("planks"), "hardness");
    assert!(matches!(planks.shown, Shown::Worked(low, high) if low < high));
    assert!(
        planks.note.contains("material's hardness"),
        "{}",
        planks.note
    );
    // Though they all have the same, it isn't one of them's.
    let planks = bench.value(&named("planks"), "weight");
    assert_eq!(planks.shown, Shown::Worked(1.0, 1.0));
    assert!(planks.note.contains("the same in each"), "{}", planks.note);
    assert_eq!(planks.from, None);
    assert_eq!(bench.text(&named("gravestone"), "=tool"), "can't be mined");

    bench.show(Group::Recipes);
    let smelt = row("fixture/recipes/smelt_ore.json5");
    assert_eq!(bench.text(&smelt, "time"), "4");
    assert_eq!(bench.text(&smelt, "=energy"), "2000");
    assert_eq!(bench.text(&smelt, "=power"), "500");
    let sticks = row("fixture/recipes/sticks.json5");
    assert_eq!(bench.text(&sticks, "=takes1"), "2 × planks");
    assert_eq!(bench.text(&sticks, "=makes1"), "4 × stick");
    assert!(matches!(bench.cell(&sticks, "=power"), Cell::Blank(_)));
    // One, though its file doesn't say.
    let output = bench.value(&smelt, "=makes1");
    assert_eq!(output.shown, Shown::Default(Some((1.0, 1.0))));
    // More than the game can count.
    assert!(!bench.set(&sticks, "=takes1", "99999999999"));
}

/// What a recipe takes and makes shows though no file writes how many, by the
/// name the game has for just what it asks for.
#[test]
fn recipes_say_which_of_an_item_they_take_and_everything_they_make() {
    let mut bench = Bench::of("entry-names", |root| {
        crate::headless::copy_folder(&assets_dir().join(TEST_MODS_DIR), root).unwrap();
        for (path, inputs, outputs) in [
            (
                "crack",
                r##"{ item: "soil", when: { soil: "sand", turf: "none" } }, { item: "soil" }"##,
                r##"{ item: "ingot", properties: { metal: "iron" } }, { item: "soil" }"##,
            ),
            (
                "pour",
                r##"{ item: "ingot", when: { metal: "{metal}" } }, { item: "ingot", when: { metal: ["iron", "copper"] } }"##,
                r##"{ item: "ingot", properties: { metal: "{metal}" }, count: 2 }"##,
            ),
        ] {
            let materials = if path == "pour" {
                r##"materials: { metal: "#metal" }, "##
            } else {
                ""
            };
            let text = format!(
                "{{ tags: [\"hand\"], {materials}inputs: [{inputs}], outputs: [{outputs}], time: 1 }}\n"
            );
            fs::write(root.join(format!("fixture/recipes/{path}.json5")), text).unwrap();
        }
        // The hungriest is one that does shapes too.
        let grind = root.join("fixture/recipes/smooth_bricks.json5");
        let text = (fs::read_to_string(&grind).unwrap())
            .replace("\"hand\"", "\"smelting\"")
            .replace(
                "\"{rock}\" } }],\n  outputs",
                "\"{rock}\" } }, { energy: 9000 }],\n  outputs",
            );
        fs::write(&grind, text).unwrap();
    });
    bench.check();
    bench.show(Group::Recipes);
    let crack = row("fixture/recipes/crack.json5");
    assert_eq!(bench.text(&crack, "=takes1"), "1 × sand");
    assert_eq!(bench.text(&crack, "=takes2"), "1 × soil", "any soil");
    assert_eq!(bench.text(&crack, "=makes1"), "1 × iron ingot");
    assert_eq!(bench.text(&crack, "=makes2"), "1 × dirt", "its default");
    let pour = row("fixture/recipes/pour.json5");
    assert_eq!(bench.text(&pour, "=takes1"), "1 × ingot");
    assert_eq!(bench.text(&pour, "=takes2"), "1 × ingot");
    assert_eq!(bench.text(&pour, "=makes1"), "2 × ingot");

    bench.show(Group::Machines);
    let furnace = row("fixture/blocks/electric_furnace.json5");
    let draw = bench.value(&furnace, "=draw");
    assert!(draw.note.ends_with("recipe Smooth bricks"), "{}", draw.note);
}

/// A number that differs between states a row is for is a range, not the
/// first one's.
#[test]
fn a_row_of_several_states_has_them_all() {
    let mut bench = Bench::fixture("states");
    let battery = row("fixture/blocks/battery.json5");
    bench.outside(
        &battery,
        "properties: {",
        "properties: { metal: { materials: \"#metal\", default: \"iron\" },",
    );
    bench.outside(
        &battery,
        "capacity: 100000",
        "capacity: { base: 1000, stat: \"hardness\", materials: { metal: 1 } }",
    );
    bench.outside(
        &row("fixture/materials/birch.json5"),
        "weight: 1",
        "weight: 9",
    );
    bench.editor.rescan();
    bench.check();
    bench.show(Group::Machines);
    let capacity = bench.value(&battery, "machine.energy.capacity");
    let Shown::Worked(low, high) = capacity.shown else {
        panic!("{capacity:?}");
    };
    // Gold's and iron's.
    assert_eq!((low.round(), high), (1200.0, 3000.0));
    assert!(capacity.note.contains("its metal material's hardness"));
    assert_eq!(capacity.from, None);
    // A pickaxe's handle makes no difference but to its weight.
    bench.show(Group::Tools);
    let pickaxe = state("fixture/items/pickaxe.json5", "head=fixture:iron");
    let weight = bench.value(&pickaxe, "weight");
    assert!(
        matches!(weight.shown, Shown::Worked(low, high) if low < high),
        "{weight:?}"
    );
    assert_eq!(weight.note.matches("Iron Pickaxe: ").count(), 1);
}

#[test]
fn a_stats_help_names_what_reads_it() {
    let mut bench = Bench::demo("readers");
    bench.outside(&row(GOLD), "tool_damage: 0", "tool_damage: 0, damage: 2");
    // One stat's a tool's damage, and the other only has the name.
    for (file, text) in [
        (
            "demo/items/axe.json5",
            r#"{ name: "Axe", tool: { kind: "axe", damage: { materials: { head: 1 } } } }"#,
        ),
        (
            "demo/blocks/spikes.json5",
            r#"{ name: "Spikes", stats: { damage: { materials: { metal: 1 } } } }"#,
        ),
    ] {
        let path = bench.path(&row(file));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    bench.editor.rescan();
    bench.show(Group::Materials);
    let table = &bench.balance.table;
    let help = |stat: &str| &table.columns[table.column(stat).unwrap()].help;
    assert_eq!(help("stats.tool_damage"), "Read by Axe (damage)");
    assert_eq!(help("stats.damage"), "Read by Spikes (damage)");
}

/// Changing a number and saving it changes what the game plays, and what's
/// worked out from it, and nothing else in the file.
#[test]
fn a_tuning_change_goes_through_the_loader_and_back() {
    let mut bench = Bench::fixture("tuning");
    let iron = row("fixture/materials/iron.json5");
    let pickaxe = state("fixture/items/pickaxe.json5", "head=fixture:iron");
    let before = bench.on_disk(&iron);
    bench.show(Group::Tools);
    assert_eq!(bench.text(&pickaxe, "=rate"), "4");
    bench.show(Group::Materials);
    assert!(bench.set(&iron, "stats.tool_damage", "1.25"));
    assert_eq!(
        bench.value(&iron, "stats.tool_damage").saved.as_deref(),
        Some("1")
    );
    assert_eq!(bench.on_disk(&iron), before, "not saved yet");
    // The loader reads what isn't saved too.
    bench.check();
    bench.show(Group::Tools);
    assert_eq!(bench.text(&pickaxe, "=rate"), "5");

    bench.editor.save_all().unwrap();
    let after = bench.on_disk(&iron);
    assert_eq!(
        after,
        before.replace("tool_damage: 1,", "tool_damage: 1.25,")
    );
    // As the game starts up, from the files alone.
    let content = check::load(&Project::scan(&bench.editor.project.root), &[]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let made = (content.item("fixture:pickaxe").unwrap())
        .state(&[("head", "fixture:iron"), ("handle", "fixture:oak")])
        .unwrap();
    assert_eq!(content.tool(made).unwrap().damage, 1.25);
    bench.show(Group::Materials);
    assert_eq!(bench.value(&iron, "stats.tool_damage").saved, None);
}

#[test]
fn missing_default_and_zero_are_told_apart() {
    let mut bench = Bench::demo("missing");
    bench.check();
    bench.show(Group::Materials);
    let (gold, tin) = (row(GOLD), row(TIN));
    let column = "stats.tool_damage";
    assert_eq!(bench.text(&gold, column), "0");
    assert_eq!(bench.value(&tin, column).shown, Shown::Missing);
    assert_eq!(bench.text(&tin, column), "—");
    // The file has no `stats` at all, and gets them.
    assert!(bench.set(&tin, column, "0"));
    assert_eq!(bench.text(&tin, column), "0");
    assert_eq!(bench.value(&tin, column).saved.as_deref(), Some("not set"));
    // Emptied, it's left out again, not 0.
    assert!(bench.set(&tin, column, " "));
    assert_eq!(bench.value(&tin, column).shown, Shown::Missing);
    // Hardness can't be left out.
    assert!(!bench.set(&tin, "hardness", ""));

    // Nor is what an item had until now a default.
    let mut bench = Bench::fixture("missing-item");
    let pickaxe = row("fixture/items/pickaxe.json5");
    for key in [&pickaxe, &row("fixture/items/axe.json5")] {
        bench.outside(
            key,
            "category: \"tools\"",
            "stats: { fuel: 60 }, category: \"tools\"",
        );
    }
    bench.editor.rescan();
    bench.check();
    bench.show(Group::Items);
    assert_eq!(bench.text(&pickaxe, "stats.fuel"), "60");
    assert!(bench.set(&pickaxe, "stats.fuel", ""));
    assert_eq!(bench.value(&pickaxe, "stats.fuel").shown, Shown::Missing);
}

#[test]
fn an_edit_keeps_comments_and_what_isnt_a_number_isnt_taken() {
    let mut bench = Bench::demo("format");
    bench.show(Group::Materials);
    let gold = row(GOLD);
    let before = bench.on_disk(&gold);
    assert_eq!(bench.text(&gold, "hardness"), "1.5");
    for wrong in ["lots", "1,5", "inf", "nan", "1e60"] {
        assert!(!bench.set(&gold, "hardness", wrong), "{wrong}");
        assert!(bench.balance.active.as_ref().unwrap().error.is_some());
        bench.balance.active = None;
    }
    assert!(!bench.editor.any_dirty());
    assert!(bench.set(&gold, "hardness", "2.25"));
    bench.editor.save_all().unwrap();
    assert_eq!(bench.on_disk(&gold), before.replace("1.50", "2.25"));
    // Typing what was there is no change.
    assert!(bench.set(&gold, "hardness", "2.25"));
    assert!(!bench.editor.any_dirty());
}

#[test]
fn a_file_changed_elsewhere_shows_what_it_says_now() {
    let mut bench = Bench::demo("clean");
    bench.show(Group::Materials);
    let (gold, tin) = (row(GOLD), row(TIN));
    // One that was never opened, and one that was.
    bench.editor.open(&tin.file).unwrap();
    for (key, from) in [(&gold, "1.50"), (&tin, "hardness: 1")] {
        bench.outside(key, from, &from.replace('1', "87"));
    }
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "87.5");
    assert_eq!(bench.text(&tin, "hardness"), "87");
    assert!(bench.editor.conflicts.is_empty());
    // One added, and one deleted.
    let new = row("demo/materials/lead.json5");
    fs::write(bench.path(&new), bench.on_disk(&tin)).unwrap();
    fs::remove_file(bench.path(&tin)).unwrap();
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(bench.names(), ["gold", "lead"]);
}

#[test]
fn independent_changes_follow_disk_until_saved() {
    let mut bench = Bench::demo("merge");
    bench.show(Group::Materials);
    let gold = row(GOLD);
    assert!(bench.set(&gold, "hardness", "3"));
    assert!(bench.set(&gold, "stats.tool_damage", "4"));
    bench.outside(&gold, "weight: 5", "weight : 9 /* from disk */");
    bench.outside(&gold, "Gold", "Gilt");
    let theirs = bench.on_disk(&gold);
    assert!(bench.editor.rescan());
    bench.refresh();
    assert_eq!(bench.text(&gold, "weight"), "9");
    assert_eq!(bench.value(&gold, "weight").saved, None);
    assert_eq!(bench.text(&gold, "hardness"), "3");
    assert_eq!(bench.text(&gold, "stats.tool_damage"), "4");
    assert_eq!(bench.on_disk(&gold), theirs);
    assert_eq!(bench.editor.dirty_files(), std::slice::from_ref(&gold.file));
    assert!(bench.editor.conflicts.is_empty());
    assert!(bench.editor.open(&gold.file).is_ok());
    assert!(bench.editor.undo());
    assert_eq!(
        bench.editor.docs[&gold.file].text(),
        theirs.replace("1.50", "3")
    );
    assert!(bench.editor.redo());
    assert!(bench.balance.undo(&mut bench.editor));
    assert!(bench.balance.redo(&mut bench.editor));
    // A second edit after the scan, just before Save.
    bench.outside(&gold, "weight : 9", "weight : 10");
    let latest = bench.on_disk(&gold);
    bench.editor.save_all().unwrap();
    assert_eq!(
        bench.on_disk(&gold),
        latest
            .replace("1.50", "3")
            .replace("tool_damage: 0", "tool_damage: 4")
    );
    assert!(!bench.editor.any_dirty());
    bench.editor.reload(&gold.file).unwrap();
    bench.refresh();
    assert_eq!(bench.text(&gold, "weight"), "10");
    assert_eq!(bench.text(&gold, "stats.tool_damage"), "4");
}

#[test]
fn choose_each_conflicting_number_without_replacing_the_file() {
    let mut bench = Bench::demo("choose");
    bench.show(Group::Materials);
    let gold = row(GOLD);
    assert!(bench.set(&gold, "hardness", "3"));
    assert!(bench.set(&gold, "weight", "12"));
    assert!(bench.set(&gold, "stats.tool_damage", "4"));
    bench.outside(&gold, "1.50", "7");
    bench.outside(&gold, "weight: 5", "weight: 9");
    bench.outside(&gold, "Gold", "Gilt");
    let theirs = bench.on_disk(&gold);
    assert!(bench.editor.save_all().is_err());
    assert!(bench.editor.keep(&gold.file).is_err());
    assert_eq!(bench.on_disk(&gold), theirs);
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(
        bench.editor.number_conflict(&gold.file).unwrap().path,
        [Step::Key("hardness".into())]
    );
    bench.outside(&gold, "hardness: 7", "hardness: 8");
    assert!(bench.editor.resolve_number(&gold.file, true).is_err());
    bench.editor.rescan();
    assert_eq!(
        bench.editor.number_conflict(&gold.file).unwrap().disk,
        Some(Json::parse("8").unwrap())
    );
    bench.editor.resolve_number(&gold.file, true).unwrap();
    assert!(bench.editor.save_all().is_err());
    assert_eq!(
        bench.editor.number_conflict(&gold.file).unwrap().path,
        [Step::Key("weight".into())]
    );
    bench.editor.resolve_number(&gold.file, false).unwrap();
    assert!(bench.editor.conflicts.is_empty());
    assert!(bench.editor.is_dirty(&gold.file));
    let latest = bench.on_disk(&gold);
    assert_eq!(latest, theirs.replace("hardness: 7", "hardness: 8"));
    bench.editor.save_all().unwrap();
    assert_eq!(
        bench.on_disk(&gold),
        latest
            .replace("hardness: 8", "hardness: 3")
            .replace("tool_damage: 0", "tool_damage: 4")
    );
}

#[test]
fn agreeing_edits_and_optional_fields_survive_rescans() {
    let mut bench = Bench::demo("agree");
    bench.show(Group::Materials);
    let (gold, tin) = (row(GOLD), row(TIN));
    assert!(bench.set(&gold, "hardness", "2.25"));
    bench.outside(&gold, "1.50", "2.250 /* agreed */");
    let theirs = bench.on_disk(&gold);
    bench.editor.rescan();
    assert!(!bench.editor.is_dirty(&gold.file));
    assert_eq!(bench.editor.docs[&gold.file].text(), theirs);
    assert!(bench.set(&tin, "stats.tool_damage", "30"));
    bench.outside(&tin, "weight: 2", "weight: 2, stats: { other: 1 }");
    assert!(bench.set(&gold, "stats.tool_damage", ""));
    bench.outside(&gold, "weight: 5", "weight: 10");
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(bench.text(&tin, "stats.tool_damage"), "30");
    assert_eq!(bench.text(&gold, "stats.tool_damage"), "—");
    assert!(bench.editor.conflicts.is_empty());
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&tin).contains("other: 1"));
    assert!(bench.on_disk(&gold).contains("weight: 10"));
    assert!(!bench.on_disk(&gold).contains("tool_damage"));
}

#[test]
fn a_local_comment_survives_a_numeric_disk_change_and_drafts_stay_put() {
    let mut bench = Bench::demo("mixed");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.editor.open(&gold.file).unwrap();
    let local = bench.editor.docs[&gold.file]
        .text()
        .replace("Soft.", "My comment.");
    bench
        .editor
        .current()
        .unwrap()
        .type_json(local.clone(), 1.0);
    bench.outside(&gold, "weight: 5", "weight: 9");
    bench.editor.rescan();
    assert_eq!(
        bench.editor.docs[&gold.file].text(),
        local.replace("weight: 5", "weight: 9")
    );
    bench.outside(&gold, "Soft.", "Another comment.");
    let disk = bench.on_disk(&gold);
    assert!(bench.editor.save_all().is_err());
    assert_eq!(bench.on_disk(&gold), disk);
    assert!(bench.editor.docs[&gold.file].text().contains("My comment."));
    bench
        .editor
        .current()
        .unwrap()
        .type_json("{broken".into(), 2.0);
    bench.outside(&gold, "weight: 9", "weight: 10");
    bench.editor.rescan();
    assert!(bench.editor.save_all().is_err());
    assert_eq!(bench.editor.docs[&gold.file].text(), "{broken");
    bench.editor.reload(&gold.file).unwrap();
    assert_eq!(bench.editor.docs[&gold.file].text(), bench.on_disk(&gold));
    assert!(bench.editor.undo());
    assert_eq!(bench.editor.docs[&gold.file].text(), "{broken");
}

#[test]
fn either_choice_keeps_a_local_comment_and_an_independent_disk_edit() {
    for mine in [true, false] {
        let mut bench = Bench::demo("choice-comment");
        let gold = row(GOLD);
        bench.show(Group::Materials);
        assert!(bench.set(&gold, "hardness", "3"));
        bench.editor.open(&gold.file).unwrap();
        let doc = bench.editor.current().unwrap();
        let local = doc.text().replace("Soft.", "My comment.");
        assert!(local.contains("My comment."));
        doc.type_json(local.clone(), 1.0);
        bench.outside(&gold, "1.50", "7");
        bench.outside(&gold, "weight: 5", "weight: 9");
        let disk = bench.on_disk(&gold);
        assert!(bench.editor.save_all().is_err());
        assert_eq!(bench.on_disk(&gold), disk);
        let combined = local.replace("weight: 5", "weight: 9");
        assert_eq!(bench.editor.docs[&gold.file].text(), combined);
        bench.editor.resolve_number(&gold.file, mine).unwrap();
        assert_eq!(bench.on_disk(&gold), disk);
        bench.editor.save_all().unwrap();
        let expected = if mine {
            combined
        } else {
            combined.replace("hardness: 3", "hardness: 7")
        };
        assert_eq!(bench.on_disk(&gold), expected);
    }
}

#[test]
fn a_moved_ingredient_is_not_replaced_by_an_unsaved_count() {
    let mut bench = Bench::demo("moved");
    let swap = row("demo/recipes/swap.json5");
    fs::create_dir_all(bench.path(&swap).parent().unwrap()).unwrap();
    fs::write(bench.path(&swap), "{ inputs: [{ item: 'a', count: 2 }, { item: 'b', count: 3 }], outputs: [{ item: 'c' }], time: 1 }").unwrap();
    bench.editor.rescan();
    bench.show(Group::Recipes);
    assert!(bench.set(&swap, "=takes1", "5"));
    bench.outside(&swap, "count: 3", "count: 4");
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(bench.text(&swap, "=takes2"), "4 × b");
    bench.outside(&swap, "item: 'a'", "item: 'd'");
    let theirs = bench.on_disk(&swap);
    assert!(bench.editor.save_all().is_err());
    assert_eq!(bench.on_disk(&swap), theirs);
    assert!(bench.editor.is_dirty(&swap.file));
    assert!(bench.editor.number_conflict(&swap.file).is_none());
    assert!(bench.editor.conflicts.contains_key(&swap.file));
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(bench.balance.differences(&swap.file), ["inputs differs"]);
}

#[test]
fn choosing_disk_restores_its_exact_text_and_reload_clears_a_conflict() {
    let mut bench = Bench::demo("restore");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.outside(&gold, "1.50", "2.500 /* disk */");
    bench.editor.rescan();
    let disk = bench.on_disk(&gold);
    bench.editor.resolve_number(&gold.file, false).unwrap();
    assert_eq!(bench.editor.docs[&gold.file].text(), disk);
    assert!(!bench.editor.is_dirty(&gold.file));
    bench.refresh();
    assert!(bench.set(&gold, "hardness", "4"));
    bench.outside(&gold, "2.500", "7");
    bench.editor.rescan();
    assert!(bench.editor.number_conflict(&gold.file).is_some());
    bench.editor.reload(&gold.file).unwrap();
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "7");
    assert!(bench.editor.conflicts.is_empty());
    bench.editor.open(&gold.file).unwrap();
    assert!(bench.editor.undo());
    assert!(bench.editor.number_conflict(&gold.file).is_some());
    bench.outside(&gold, "weight: 5", "weight: 8");
    assert!(bench.editor.save_all().is_err());
    assert!(bench.editor.number_conflict(&gold.file).is_some());
    assert!(bench.editor.docs[&gold.file].text().contains("weight: 8"));
    assert!(bench.on_disk(&gold).contains("hardness: 7 /* disk */"));
    assert!(bench.editor.redo());
    assert!(!bench.editor.conflicts.contains_key(&gold.file));
    bench.editor.rescan();
    bench.refresh();
    assert!(bench.set(&gold, "weight", "6"));
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("hardness: 7 /* disk */"));
}

#[test]
fn a_conflict_does_not_hide_new_edits_to_other_numbers() {
    let mut bench = Bench::demo("partial");
    let (gold, tin) = (row(GOLD), row(TIN));
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    assert!(bench.set(&tin, "hardness", "9"));
    bench.begin(&gold, "stats.tool_damage", "4");
    bench.outside(&gold, "1.50", "7");
    bench.editor.rescan();
    bench.outside(&gold, "weight: 5", "weight: 8");
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(bench.text(&gold, "weight"), "8");
    assert!(bench.balance.typing());
    assert!(bench.balance.commit(&mut bench.editor));
    assert!(bench.editor.save_all().is_err());
    assert!(!bench.editor.is_dirty(&tin.file));
    assert!(bench.on_disk(&tin).contains("hardness: 9"));
    assert!(bench.editor.number_conflict(&gold.file).is_some());
    bench.editor.resolve_number(&gold.file, false).unwrap();
    bench.editor.save_all().unwrap();
    let saved = bench.on_disk(&gold);
    assert!(saved.contains("hardness: 7"));
    assert!(saved.contains("weight: 8"));
    assert!(saved.contains("tool_damage: 4"));
}

#[test]
fn repeated_baselines_and_unreplayable_redo_cannot_restore_stale_fields() {
    let mut bench = Bench::demo("history");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    for (key, val) in [("weight", "6"), ("weight", "5"), ("hardness", "3")] {
        assert!(bench.set(&gold, key, val));
    }
    bench.editor.open(&gold.file).unwrap();
    let changed = bench.editor.docs[&gold.file]
        .text()
        .replace("Soft.", "Local note.");
    bench.editor.current().unwrap().type_json(changed, 1.0);
    assert!(bench.editor.undo());
    bench.outside(&gold, "Gold", "Gilt");
    bench.editor.rescan();
    assert!(bench.editor.conflicts.is_empty());
    assert!(!bench.editor.redo());
    assert!(bench.editor.undo());
    assert!(bench.editor.undo());
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("Gilt"));
    assert!(bench.on_disk(&gold).contains("weight: 6"));
}

#[test]
fn a_conflicting_redo_cannot_silently_overwrite_disk() {
    let mut bench = Bench::demo("redo-conflict");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    assert!(bench.set(&gold, "weight", "6"));
    bench.editor.open(&gold.file).unwrap();
    assert!(bench.editor.undo());
    bench.outside(&gold, "weight: 5", "weight: 7");
    bench.editor.rescan();
    assert!(!bench.editor.redo());
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("weight: 7"));
}

#[test]
fn restoring_a_removed_number_keeps_its_position_and_spelling() {
    let mut bench = Bench::demo("restore-optional");
    let gold = row(GOLD);
    bench.outside(&gold, "tool_damage: 0", "tool_damage: 0, other: 1");
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "stats.tool_damage", ""));
    bench.outside(&gold, "tool_damage: 0", "tool_damage: 7.00");
    bench.editor.rescan();
    bench.editor.resolve_number(&gold.file, false).unwrap();
    assert_eq!(bench.editor.docs[&gold.file].text(), bench.on_disk(&gold));
    assert!(!bench.editor.any_dirty());
}

#[test]
fn a_pending_choice_cannot_follow_an_index_to_a_different_ingredient() {
    let mut bench = Bench::demo("local-move");
    let swap = row("demo/recipes/swap.json5");
    fs::create_dir_all(bench.path(&swap).parent().unwrap()).unwrap();
    fs::write(
        bench.path(&swap),
        "{ inputs: [{ item: 'a', count: 2 }], outputs: [{ item: 'c' }], time: 1 }",
    )
    .unwrap();
    bench.editor.rescan();
    bench.show(Group::Recipes);
    assert!(bench.set(&swap, "=takes1", "5"));
    bench.outside(&swap, "count: 2", "count: 7");
    bench.editor.rescan();
    assert!(bench.editor.number_conflict(&swap.file).is_some());
    bench.editor.open(&swap.file).unwrap();
    bench
        .editor
        .set(
            &crate::value::parse_path("inputs.0.item"),
            Json::String("d".into()),
        )
        .unwrap();
    assert!(bench.editor.resolve_number(&swap.file, false).is_err());
    assert!(bench.editor.docs[&swap.file].text().contains("count: 5"));
    assert!(bench.editor.save_all().is_err());
    assert!(bench.on_disk(&swap).contains("item: 'a', count: 7"));
}

#[test]
fn undo_after_reloading_another_ingredient_requires_whole_file_review() {
    for conflict in [false, true] {
        let mut bench = Bench::demo("reload-move");
        let swap = row("demo/recipes/swap.json5");
        fs::create_dir_all(bench.path(&swap).parent().unwrap()).unwrap();
        fs::write(
            bench.path(&swap),
            "{ inputs: [{ item: 'a', count: 2 }], outputs: [{ item: 'c' }], time: 1 }",
        )
        .unwrap();
        bench.editor.rescan();
        bench.show(Group::Recipes);
        assert!(bench.set(&swap, "=takes1", "5"));
        if conflict {
            bench.outside(&swap, "count: 2", "count: 7");
            bench.editor.rescan();
            assert!(bench.editor.number_conflict(&swap.file).is_some());
        }
        bench.editor.open(&swap.file).unwrap();
        let original = if conflict {
            "'a', count: 7"
        } else {
            "'a', count: 2"
        };
        bench.outside(&swap, original, "'d', count: 8");
        bench.outside(&swap, "time: 1", "time: 2");
        let disk = bench.on_disk(&swap);
        bench.editor.reload(&swap.file).unwrap();
        assert!(bench.editor.undo());
        bench.editor.rescan();
        assert!(
            bench.editor.docs[&swap.file]
                .text()
                .contains("'a', count: 5")
        );
        assert!(bench.editor.conflicts.contains_key(&swap.file));
        assert!(bench.editor.number_conflict(&swap.file).is_none());
        assert!(bench.editor.resolve_number(&swap.file, false).is_err());
        assert!(bench.editor.save_all().is_err());
        assert_eq!(bench.on_disk(&swap), disk);
        assert!(bench.editor.redo());
        assert_eq!(bench.editor.docs[&swap.file].text(), disk);
    }
}

#[test]
fn equivalent_spellings_are_not_conflicting_edits() {
    let mut bench = Bench::demo("spelling");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "33"));
    bench.outside(&gold, "1.50", "33.00");
    bench.editor.rescan();
    assert_eq!(bench.editor.docs[&gold.file].text(), bench.on_disk(&gold));
    assert!(!bench.editor.any_dirty());
    assert!(bench.set(&gold, "weight", "9"));
    bench.outside(&gold, "weight: 5", "weight: 5.0");
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("weight: 9,"));
    assert!(bench.on_disk(&gold).contains("hardness: 33.00"));
    let hardness = crate::value::parse_path("hardness");
    for (integer, decimal) in [("0", "-0.0"), ("9007199254740993", "9007199254740992.0")] {
        assert!(!table::same_number(
            &gold.file,
            &hardness,
            Some(&Json::parse(integer).unwrap()),
            Some(&Json::parse(decimal).unwrap()),
        ));
    }
    let file = FileRef::new("demo", "recipes/swap.json5");
    let count = crate::value::parse_path("inputs.0.count");
    assert!(!table::same_number(
        &file,
        &count,
        Json::parse("3").ok().as_ref(),
        Json::parse("3.0").ok().as_ref()
    ));
}

#[test]
fn a_clean_reload_after_choosing_disk_keeps_newer_fields_on_undo() {
    let mut bench = Bench::demo("clean-undo");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.outside(&gold, "1.50", "7");
    bench.editor.rescan();
    bench.editor.resolve_number(&gold.file, false).unwrap();
    assert!(!bench.editor.is_dirty(&gold.file));
    bench.outside(&gold, "weight: 5", "weight: 9");
    bench.editor.rescan();
    bench.editor.open(&gold.file).unwrap();
    assert!(bench.editor.undo());
    // Undoing Use disk brings back the unresolved choice as well.
    assert!(bench.editor.save_all().is_err());
    bench.editor.resolve_number(&gold.file, true).unwrap();
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("hardness: 3"));
    assert!(bench.on_disk(&gold).contains("weight: 9"));
}

#[test]
fn typing_the_disk_number_settles_a_choice_and_keeps_the_disk_spelling() {
    let mut bench = Bench::demo("converge");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.outside(&gold, "1.50", "7.00");
    bench.editor.rescan();
    bench.refresh();
    assert!(bench.editor.number_conflict(&gold.file).is_some());
    assert!(bench.set(&gold, "hardness", "7"));
    assert!(!bench.editor.any_dirty());
    assert!(
        bench
            .editor
            .status
            .as_deref()
            .unwrap()
            .ends_with("is now 7")
    );
    assert!(bench.editor.conflicts.is_empty());
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("hardness: 7.00"));
}

#[test]
fn table_undo_restores_the_pending_choice_after_an_unrelated_reload() {
    let mut bench = Bench::demo("table-choice");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.outside(&gold, "1.50", "7");
    bench.editor.rescan();
    bench.refresh();
    assert!(bench.set(&gold, "hardness", "7"));
    assert!(!bench.editor.any_dirty());
    bench.outside(&gold, "weight: 5", "weight: 9");
    let disk = bench.on_disk(&gold);
    assert!(bench.balance.undo(&mut bench.editor));
    assert!(bench.editor.save_all().is_err());
    assert!(bench.editor.number_conflict(&gold.file).is_some());
    assert_eq!(bench.on_disk(&gold), disk);
    assert!(bench.balance.redo(&mut bench.editor));
    assert_eq!(bench.editor.docs[&gold.file].text(), disk);
}

#[test]
fn table_undo_restores_literal_spelling_and_absent_maps_after_a_reload() {
    let mut bench = Bench::demo("table-spelling");
    bench.show(Group::Materials);
    for (file, field, weight) in [
        (GOLD, "hardness", "weight: 5"),
        (TIN, "stats.tool_damage", "weight: 2"),
    ] {
        let key = row(file);
        assert!(bench.set(&key, field, "3"));
        bench.outside(&key, weight, "weight : 9 /* disk */");
        assert!(bench.balance.undo(&mut bench.editor));
        assert_eq!(bench.editor.docs[&key.file].text(), bench.on_disk(&key));
        assert!(!bench.editor.any_dirty());
    }
}

#[test]
fn a_local_note_and_a_disk_spelling_change_both_survive() {
    let mut bench = Bench::demo("spelling-note");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.editor.open(&gold.file).unwrap();
    let here = bench.editor.docs[&gold.file]
        .text()
        .replace("Soft.", "Local note.");
    bench.editor.current().unwrap().type_json(here.clone(), 0.0);
    bench.outside(&gold, "weight: 5", "weight: 5.0");
    bench.editor.save_all().unwrap();
    assert_eq!(
        bench.on_disk(&gold),
        here.replace("weight: 5", "weight: 5.0")
    );
}

#[test]
fn a_moved_entry_with_the_same_count_cannot_settle_a_conflict() {
    let mut bench = Bench::demo("moved-equal");
    let swap = row("demo/recipes/swap.json5");
    fs::create_dir_all(bench.path(&swap).parent().unwrap()).unwrap();
    fs::write(bench.path(&swap), "{ inputs: [{ item: 'a', count: 2 }, { item: 'b', count: 7 }], outputs: [{ item: 'c' }], time: 1 }").unwrap();
    bench.editor.rescan();
    bench.show(Group::Recipes);
    assert!(bench.set(&swap, "=takes1", "5"));
    bench.outside(&swap, "count: 2", "count: 7");
    bench.editor.rescan();
    bench.editor.open(&swap.file).unwrap();
    bench
        .editor
        .set(
            &crate::value::parse_path("inputs"),
            Json::parse("[{item:'b',count:7},{item:'a',count:5}]").unwrap(),
        )
        .unwrap();
    assert!(bench.editor.save_all().is_err());
    assert!(bench.editor.resolve_number(&swap.file, true).is_err());
    assert!(bench.editor.resolve_number(&swap.file, false).is_err());
    bench.outside(&swap, "time: 1", "time: 2");
    bench.editor.rescan();
    assert!(bench.editor.save_all().is_err());
    assert!(bench.on_disk(&swap).contains("item: 'a', count: 7"));
}

#[test]
fn table_redo_after_undoing_a_conflict_guards_the_reloaded_value() {
    for changed_again in [false, true] {
        let mut bench = Bench::demo("redo-reload");
        let gold = row(GOLD);
        bench.show(Group::Materials);
        assert!(bench.set(&gold, "hardness", "3"));
        bench.outside(&gold, "1.50", "7");
        assert!(bench.balance.undo(&mut bench.editor));
        assert!(!bench.editor.conflicts.contains_key(&gold.file));
        assert_eq!(bench.editor.docs[&gold.file].text(), bench.on_disk(&gold));
        if changed_again {
            bench.outside(&gold, "hardness: 7", "hardness: 8");
            assert!(!bench.balance.redo(&mut bench.editor));
            assert_eq!(bench.editor.docs[&gold.file].text(), bench.on_disk(&gold));
        } else {
            assert!(bench.balance.redo(&mut bench.editor));
            assert!(bench.editor.number_conflict(&gold.file).is_some());
            assert!(bench.editor.save_all().is_err());
            assert!(bench.on_disk(&gold).contains("hardness: 7"));
        }
    }
}

#[test]
fn table_redo_cannot_replay_a_pending_choice_after_a_file_page_edit() {
    let mut bench = Bench::demo("redo-file");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.outside(&gold, "1.50", "7");
    assert!(bench.balance.undo(&mut bench.editor));
    bench.editor.open(&gold.file).unwrap();
    bench
        .editor
        .set(
            &crate::value::parse_path("weight"),
            Json::parse("6").unwrap(),
        )
        .unwrap();
    assert!(!bench.balance.redo(&mut bench.editor));
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("hardness: 7"));
    assert!(bench.on_disk(&gold).contains("weight: 6"));
}

#[test]
fn completing_a_json_draft_keeps_the_previous_table_step() {
    let mut bench = Bench::demo("undo-after-draft");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.editor.open(&gold.file).unwrap();
    let doc = bench.editor.current().unwrap();
    let text = doc.text();
    doc.type_json(text.replace("weight: 5", "weight: "), 1.0);
    assert!(doc.has_draft());
    doc.type_json(text.replace("weight: 5", "weight: 6"), 2.0);
    assert!(bench.balance.undo(&mut bench.editor));
    bench.refresh();
    assert_eq!(bench.text(&gold, "weight"), "6");
    assert_eq!(bench.text(&gold, "hardness"), "1.5");
    assert!(bench.balance.redo(&mut bench.editor));
    bench.refresh();
    assert_eq!(bench.text(&gold, "weight"), "6");
    assert_eq!(bench.text(&gold, "hardness"), "3");
}

#[test]
fn table_undo_cannot_revive_a_discarded_or_unresolved_predecessor() {
    for pending in [false, true] {
        let mut bench = Bench::demo("undo-predecessor");
        let gold = row(GOLD);
        bench.show(Group::Materials);
        assert!(bench.set(&gold, "hardness", "3"));
        if !pending {
            assert!(bench.set(&gold, "hardness", "4"));
        }
        bench.outside(&gold, "1.50", "7");
        bench.editor.rescan();
        bench.refresh();
        if pending {
            assert!(bench.set(&gold, "hardness", "4"));
        }
        bench.editor.resolve_number(&gold.file, true).unwrap();
        if pending {
            bench.editor.open(&gold.file).unwrap();
            bench
                .editor
                .set(
                    &crate::value::parse_path("weight"),
                    Json::parse("6").unwrap(),
                )
                .unwrap();
        }
        assert!(!bench.balance.undo(&mut bench.editor));
        assert!(bench.editor.docs[&gold.file].text().contains("hardness: 4"));
        assert!(bench.on_disk(&gold).contains("hardness: 7"));
    }
}

#[test]
fn file_redo_of_a_saved_balance_step_still_accepts_independent_disk_edits() {
    for mixed in [false, true] {
        let mut bench = Bench::demo("saved-redo");
        let gold = row(GOLD);
        bench.show(Group::Materials);
        assert!(bench.set(&gold, "hardness", "3"));
        bench.editor.open(&gold.file).unwrap();
        if mixed {
            bench
                .editor
                .set(
                    &crate::value::parse_path("weight"),
                    Json::parse("6").unwrap(),
                )
                .unwrap();
        }
        bench.editor.save_all().unwrap();
        assert!(bench.editor.undo());
        if mixed {
            assert!(bench.editor.undo());
        }
        bench.editor.save_all().unwrap();
        assert!(bench.editor.redo());
        if mixed {
            assert!(bench.editor.redo());
        }
        bench.outside(&gold, "tool_damage: 0", "tool_damage: 9");
        bench.editor.save_all().unwrap();
        assert!(bench.on_disk(&gold).contains("tool_damage: 9"));
        assert!(bench.on_disk(&gold).contains("hardness: 3"));
    }
}

#[test]
fn undo_of_a_saved_table_edit_survives_revert_over_new_disk_changes() {
    let mut bench = Bench::demo("saved-revert");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.editor.save_all().unwrap();
    bench.editor.open(&gold.file).unwrap();
    assert!(bench.editor.undo());
    bench.outside(&gold, "weight: 5", "weight: 9");
    bench.editor.reload(&gold.file).unwrap();
    assert!(bench.editor.undo());
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("weight: 9"));
    assert!(bench.on_disk(&gold).contains("hardness: 1.50"));
}

#[test]
fn undoing_a_conflict_then_editing_again_starts_from_disk() {
    let mut bench = Bench::demo("undo-branch");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.outside(&gold, "1.50", "7");
    bench.editor.rescan();
    bench.editor.open(&gold.file).unwrap();
    assert!(bench.editor.undo());
    bench.editor.rescan();
    assert!(!bench.editor.any_dirty());
    assert!(bench.editor.redo());
    assert!(bench.editor.save_all().is_err());
    assert!(bench.editor.undo());
    bench.editor.rescan();
    bench.refresh();
    assert!(bench.set(&gold, "hardness", "8"));
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("hardness: 8"));
}

#[test]
fn redo_restores_pending_choices_after_a_dirty_or_clean_rescan() {
    for dirty in [true, false] {
        let mut bench = Bench::demo("pending-redo");
        let gold = row(GOLD);
        bench.show(Group::Materials);
        if dirty {
            assert!(bench.set(&gold, "weight", "6"));
        }
        assert!(bench.set(&gold, "hardness", "3"));
        bench.outside(&gold, "1.50", "7");
        bench.editor.rescan();
        bench.editor.open(&gold.file).unwrap();
        assert!(bench.editor.undo());
        assert_eq!(bench.editor.is_dirty(&gold.file), dirty);
        if !dirty {
            bench.outside(&gold, "weight: 5", "weight: 9");
        }
        bench.editor.rescan();
        assert!(bench.editor.redo());
        assert!(bench.editor.save_all().is_err());
        assert!(bench.editor.number_conflict(&gold.file).is_some());
        assert!(bench.on_disk(&gold).contains("hardness: 7"));
    }
}

#[test]
fn positional_numbers_in_the_form_can_be_resolved_alongside_balance_edits() {
    for mine in [false, true] {
        let mut bench = Bench::demo("positional");
        let lamp = row("demo/blocks/lamp.json5");
        fs::create_dir_all(bench.path(&lamp).parent().unwrap()).unwrap();
        fs::write(
            bench.path(&lamp),
            "{ name: 'Lamp', weight: 1, light: [15, 0, 0] }",
        )
        .unwrap();
        bench.editor.rescan();
        bench.show(Group::Blocks);
        assert!(bench.set(&lamp, "weight", "2"));
        bench.editor.open(&lamp.file).unwrap();
        bench
            .editor
            .set(
                &crate::value::parse_path("light.0"),
                Json::parse("13").unwrap(),
            )
            .unwrap();
        bench.outside(&lamp, "[15", "[12");
        bench.editor.rescan();
        bench.editor.resolve_number(&lamp.file, mine).unwrap();
        bench.editor.save_all().unwrap();
        let expected = if mine { "[13" } else { "[12" };
        assert!(bench.on_disk(&lamp).contains(expected));
        assert!(bench.on_disk(&lamp).contains("weight: 2"));
    }
}

#[test]
fn a_file_page_matching_disk_does_not_block_the_next_edit() {
    let mut bench = Bench::demo("matching-form");
    let gold = row(GOLD);
    bench.show(Group::Materials);
    assert!(bench.set(&gold, "hardness", "3"));
    bench.outside(&gold, "1.50", "7");
    bench.editor.rescan();
    bench.editor.open(&gold.file).unwrap();
    bench
        .editor
        .set(
            &crate::value::parse_path("hardness"),
            Json::parse("7").unwrap(),
        )
        .unwrap();
    bench.editor.rescan();
    bench.refresh();
    assert!(!bench.editor.any_dirty());
    assert!(bench.set(&gold, "hardness", "8"));
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("hardness: 8"));
}

#[test]
fn a_cell_being_typed_in_isnt_taken_over_a_number_that_changed() {
    let mut bench = Bench::demo("active");
    bench.show(Group::Materials);
    let gold = row(GOLD);
    // Another number of the file changing doesn't matter.
    bench.begin(&gold, "hardness", "3");
    bench.outside(&gold, "weight: 5", "weight: 9");
    assert!(bench.balance.commit(&mut bench.editor));
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "3");
    assert_eq!(bench.text(&gold, "weight"), "9");
    bench.editor.save_all().unwrap();

    // The same one does, though nothing has looked at the disk since.
    bench.begin(&gold, "hardness", "4");
    bench.outside(&gold, "hardness: 3", "hardness: 7");
    assert!(!bench.balance.commit(&mut bench.editor));
    bench.refresh();
    let active = bench.balance.active.as_ref().unwrap();
    assert!(active.changed);
    assert_eq!(active.text, "4", "what's typed is kept");
    assert!(!bench.editor.any_dirty());
    // Without what's typed, then with it.
    let place = active.place.clone();
    bench.balance.settle(false, &mut bench.editor);
    assert!(bench.balance.active.is_none());
    assert_eq!(bench.text(&gold, "hardness"), "7");
    assert!(bench.balance.begin(&place));
    bench.balance.active.as_mut().unwrap().text = "4".into();
    bench.outside(&gold, "hardness: 7", "hardness: 8");
    assert!(!bench.balance.commit(&mut bench.editor));
    bench.refresh();
    bench.balance.settle(true, &mut bench.editor);
    bench.refresh();
    assert!(bench.balance.active.is_none());
    assert_eq!(bench.text(&gold, "hardness"), "4");

    // Mine can be what the number was when typing began.
    bench.editor.save_all().unwrap();
    bench.begin(&gold, "hardness", "5");
    bench.outside(&gold, "hardness: 4", "hardness: 7");
    assert!(!bench.balance.commit(&mut bench.editor));
    bench.refresh();
    bench.balance.active.as_mut().unwrap().text = "4".into();
    bench.balance.settle(true, &mut bench.editor);
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "4");

    // Nothing typed yet: it goes on from what's there now.
    bench.editor.save_all().unwrap();
    assert!(bench.balance.begin(&place));
    bench.outside(&gold, "hardness: 4", "hardness: 6");
    bench.editor.rescan();
    bench.refresh();
    let active = bench.balance.active.as_ref().unwrap();
    assert_eq!((active.text.as_str(), active.changed), ("6", false));

    // Its file goes.
    bench.balance.active.as_mut().unwrap().text = "5".into();
    fs::remove_file(bench.path(&gold)).unwrap();
    assert!(!bench.balance.commit(&mut bench.editor));
    bench.refresh();
    assert!(bench.balance.typing());
    assert!(!bench.path(&gold).exists());
}

/// A file's rows come and go with what's in it. What's typed goes with its
/// number, and never into a file unseen.
#[test]
fn a_cell_being_typed_in_whose_row_goes_moves_or_waits() {
    let mut bench = Bench::fixture("lost");
    bench.show(Group::Tools);
    let axe = state("fixture/items/axe.json5", "head=fixture:iron");
    bench.begin(&axe, "tool.interval", "0.9");
    // Alike in every material, it's one row.
    for (from, to) in [
        (
            "damage: { materials: { head: 1 }, default: 0.35 }",
            "damage: 1",
        ),
        ("level: { materials: { head: 1 }, default: 0 }", "level: 1"),
    ] {
        bench.outside(&axe, from, to);
    }
    bench.editor.rescan();
    bench.check();
    bench.refresh();
    let active = bench.balance.active.as_ref().unwrap();
    assert_eq!(active.place.row, row("fixture/items/axe.json5"));
    assert_eq!((active.text.as_str(), active.lost), ("0.9", false));
    // Not a tool any more.
    bench.outside(&axe, "tool: {", "tags: [], description: \"\", tool_was: {");
    bench.editor.rescan();
    bench.refresh();
    assert!(bench.balance.active.as_ref().unwrap().lost);
    assert!(!bench.balance.commit(&mut bench.editor));
    assert!(!bench.editor.any_dirty());
    // One again: what was typed is there, with the keyboard.
    bench.outside(&axe, "tool_was: {", "tool: {");
    bench.editor.rescan();
    bench.refresh();
    let active = bench.balance.active.as_ref().unwrap();
    assert_eq!(
        (active.text.as_str(), active.lost, active.refocus),
        ("0.9", false, true)
    );
    bench.outside(&axe, "tool: {", "tool_was: {");
    bench.editor.rescan();
    bench.refresh();
    assert!(bench.balance.active.as_ref().unwrap().lost);
    bench.balance.settle(false, &mut bench.editor);
    assert!(bench.balance.commit(&mut bench.editor));
}

/// A list's entries have no names, so one that moved isn't taken for the
/// one that was there.
#[test]
fn a_recipes_entry_that_moved_isnt_changed_in_anothers_place() {
    let mut bench = Bench::demo("entries");
    let swap = row("demo/recipes/swap.json5");
    fs::create_dir_all(bench.path(&swap).parent().unwrap()).unwrap();
    fs::write(
        bench.path(&swap),
        r#"{
  tags: ["hand"],
  inputs: [{ item: "a", count: 2 }, { item: "b", count: 3 }],
  outputs: [{ item: "c" }],
  time: 1,
}"#,
    )
    .unwrap();
    bench.editor.rescan();
    bench.show(Group::Recipes);
    assert_eq!(bench.text(&swap, "=takes1"), "2 × a");
    bench.begin(&swap, "=takes1", "5");
    bench.outside(
        &swap,
        r#"{ item: "a", count: 2 }, { item: "b", count: 3 }"#,
        r#"{ item: "b", count: 2 }, { item: "a", count: 2 }"#,
    );
    let theirs = bench.on_disk(&swap);
    // The count there is still 2, but it's of something else.
    assert!(!bench.balance.commit(&mut bench.editor));
    assert_eq!(bench.on_disk(&swap), theirs);
    assert!(!bench.editor.any_dirty());
}

#[test]
fn undo_takes_back_changes_made_here_and_only_those() {
    let mut bench = Bench::demo("undo");
    bench.show(Group::Materials);
    let (gold, tin) = (row(GOLD), row(TIN));
    assert!(bench.set(&gold, "hardness", "2"));
    assert!(bench.set(&tin, "weight", "3"));
    assert!(bench.balance.undo(&mut bench.editor));
    bench.refresh();
    assert_eq!(bench.text(&tin, "weight"), "2");
    assert_eq!(bench.text(&gold, "hardness"), "2");
    assert!(bench.balance.undo(&mut bench.editor));
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "1.5");
    assert!(!bench.editor.any_dirty());
    assert!(!bench.balance.undo(&mut bench.editor));
    assert!(bench.balance.redo(&mut bench.editor));
    assert!(bench.balance.redo(&mut bench.editor));
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "2");
    assert_eq!(bench.text(&tin, "weight"), "3");
    // Gold is changed on its own page since, which isn't undone from here:
    // only its hardness is.
    bench.editor.open(&gold.file).unwrap();
    (bench.editor)
        .set(
            &crate::value::parse_path("weight"),
            Json::parse("7").unwrap(),
        )
        .unwrap();
    assert!(bench.balance.undo(&mut bench.editor), "tin's");
    assert!(bench.balance.undo(&mut bench.editor), "gold's");
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "1.5");
    assert_eq!(bench.text(&gold, "weight"), "7");
    assert!(bench.balance.redo(&mut bench.editor));
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "2");
    assert_eq!(bench.text(&gold, "weight"), "7");
}

/// Agents change the same files between an edit and its undo.
#[test]
fn undo_never_passes_over_a_change_or_takes_back_anothers() {
    let mut bench = Bench::demo("undo-outside");
    bench.show(Group::Materials);
    let (gold, tin) = (row(GOLD), row(TIN));
    assert!(bench.set(&gold, "hardness", "2"));
    assert!(bench.set(&tin, "hardness", "3"));
    bench.editor.save_all().unwrap();
    // Another number of the file: only this one goes back.
    bench.outside(&tin, "weight: 2", "weight: 9");
    assert!(bench.balance.undo(&mut bench.editor));
    bench.refresh();
    assert_eq!(bench.text(&tin, "hardness"), "1");
    assert_eq!(bench.text(&tin, "weight"), "9");
    assert_eq!(bench.text(&gold, "hardness"), "2");
    assert!(bench.balance.redo(&mut bench.editor));
    bench.editor.save_all().unwrap();
    // This number: it's theirs now, and nothing older goes instead.
    bench.outside(&tin, "hardness: 3", "hardness: 5");
    assert!(!bench.balance.undo(&mut bench.editor));
    assert!(
        bench
            .editor
            .status
            .as_ref()
            .unwrap()
            .contains("changed since")
    );
    bench.refresh();
    assert_eq!(bench.text(&tin, "hardness"), "5");
    assert_eq!(bench.text(&gold, "hardness"), "2");
    assert!(bench.balance.undo(&mut bench.editor), "asked again, gold's");
    bench.refresh();
    assert_eq!(bench.text(&gold, "hardness"), "1.5");
    // Not while something's typed that would be lost.
    bench.balance.redo(&mut bench.editor);
    bench.begin(&tin, "weight", "1,5");
    assert_eq!(bench.balance.can_undo_redo(), (false, false));
    assert!(!bench.balance.undo(&mut bench.editor));
    assert!(bench.balance.typing());
}

#[test]
fn rows_sort_by_number_with_missing_ones_last_and_stay_put_when_changed() {
    let mut bench = Bench::demo("sort");
    for (name, hardness) in [("lead", "10"), ("clay", "9")] {
        let new = row(&format!("demo/materials/{name}.json5"));
        let text = format!("{{ palette: [\"#111111\"], hardness: {hardness}, weight: 1 }}\n");
        fs::write(bench.path(&new), text).unwrap();
    }
    bench.editor.rescan();
    bench.show(Group::Materials);
    assert_eq!(
        bench.names(),
        ["clay", "gold", "lead", "tin"],
        "as the files are"
    );
    bench.balance.sort_by("hardness");
    bench.refresh();
    assert_eq!(
        bench.names(),
        ["tin", "gold", "clay", "lead"],
        "9 before 10"
    );
    bench.balance.sort_by("hardness");
    bench.refresh();
    assert_eq!(bench.names(), ["lead", "clay", "gold", "tin"]);
    // Only gold has one, so it's first both ways.
    for _ in 0..2 {
        bench.balance.sort_by("stats.tool_damage");
        bench.refresh();
        assert_eq!(bench.names()[0], "gold");
    }

    bench.balance.sort(Some(("hardness", false)));
    bench.refresh();
    assert!(bench.set(&row(TIN), "hardness", "50"));
    assert_eq!(
        bench.names(),
        ["tin", "gold", "clay", "lead"],
        "it stays put"
    );
    assert!(bench.balance.order.stale);
    // So the cell below is the one that was.
    let below = (bench.balance).next(&bench.place(&row(TIN), "hardness"), Way::Down);
    assert_eq!(below.unwrap().row, row(GOLD));
    // One changed elsewhere stays put too, and a new one comes last.
    bench.outside(&row(GOLD), "1.50", "99");
    let new = row("demo/materials/ash.json5");
    fs::write(
        bench.path(&new),
        "{ palette: [\"#111111\"], hardness: 0, weight: 1 }",
    )
    .unwrap();
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(bench.names(), ["tin", "gold", "clay", "lead", "ash"]);
    bench.balance.sort(Some(("hardness", false)));
    bench.refresh();
    assert_eq!(bench.names(), ["ash", "clay", "lead", "tin", "gold"]);
    assert!(!bench.balance.order.stale);
}

#[test]
fn the_filter_finds_names_files_and_tags_and_keeps_the_cell_typed_in() {
    let mut bench = Bench::fixture("filter");
    bench.show(Group::Materials);
    bench.balance.filter("metal ore");
    bench.refresh();
    let mut metals = bench.names();
    metals.sort();
    assert!(metals.contains(&"copper") && metals.contains(&"iron"));
    assert!(!metals.contains(&"stone"));
    bench.balance.filter("COPPER");
    bench.refresh();
    assert_eq!(bench.names(), ["copper"]);
    // Not by what every file's name ends in.
    bench.balance.filter("json");
    bench.refresh();
    assert_eq!(bench.names(), [""; 0]);
    bench.balance.filter("copper.json5");
    bench.refresh();
    assert_eq!(bench.names(), ["copper"]);
    bench.begin(&row("fixture/materials/copper.json5"), "hardness", "5");
    bench.balance.filter("iron");
    bench.refresh();
    assert_eq!(bench.names(), ["copper", "iron"]);
    // Each group has its own, for going to a number's source and back.
    bench.balance.active = None;
    bench.show(Group::Tools);
    assert!(bench.names().len() > 5);
    bench.show(Group::Materials);
    assert_eq!(bench.names(), ["iron"]);
}

#[test]
fn a_file_that_doesnt_read_says_so_and_comes_back() {
    let mut bench = Bench::demo("broken");
    bench.show(Group::Materials);
    let tin = row(TIN);
    let good = bench.on_disk(&tin);
    fs::write(bench.path(&tin), "{ hardness: ").unwrap();
    bench.editor.rescan();
    bench.refresh();
    assert!(bench.balance.table.row(&tin).unwrap().problem.is_some());
    assert!(!bench.balance.begin(&bench.place(&tin, "hardness")));
    fs::write(bench.path(&tin), good).unwrap();
    bench.editor.rescan();
    bench.refresh();
    assert_eq!(bench.text(&tin, "hardness"), "1");
}

/// What another mod's patch makes of a number is said beside it.
#[test]
fn a_patched_number_says_what_the_game_uses() {
    let mut bench = Bench::demo("patch");
    let root = bench.editor.project.root.clone();
    let patch = root.join("more/patches/demo/materials/tin.json5");
    fs::create_dir_all(patch.parent().unwrap()).unwrap();
    fs::write(
        root.join("more/mod.json5"),
        r#"{ id: "more", name: "More", dependencies: ["demo"] }"#,
    )
    .unwrap();
    fs::write(patch, "{ hardness: 6 }").unwrap();
    bench.editor.rescan();
    bench.check();
    bench.show(Group::Materials);
    let tin = row(TIN);
    assert_eq!(bench.text(&tin, "hardness"), "1");
    assert_eq!(
        bench.value(&tin, "hardness").note,
        "Patched: the game uses 6"
    );
    assert_eq!(bench.balance.table.row(&tin).unwrap().patches.len(), 1);
}

/// A name that's a number is still a name, not a place in a list.
#[test]
fn a_stat_named_by_a_number_has_a_column() {
    let mut bench = Bench::demo("names");
    let gold = row(GOLD);
    bench.outside(&gold, "tool_damage: 0", "\"7\": 4");
    bench.editor.rescan();
    bench.show(Group::Materials);
    assert_eq!(bench.text(&gold, "stats.7"), "4");
    assert!(bench.set(&gold, "stats.7", "5"));
    assert!(bench.set(&row(TIN), "stats.7", "6"));
    bench.editor.save_all().unwrap();
    assert!(bench.on_disk(&gold).contains("\"7\": 5"));
    bench.check();
    bench.refresh();
    let (_, content) = bench.content.as_ref().unwrap();
    let tin = content.materials.get("demo:tin").unwrap();
    assert_eq!(tin.stats.get("7"), Some(&6.0));
}

/// A default the loader hasn't said isn't one the file doesn't have.
#[test]
fn a_file_the_loader_refuses_keeps_its_defaults_apart_from_whats_not_set() {
    let mut bench = Bench::fixture("refused");
    let stone = row("fixture/blocks/stone.json5");
    bench.show(Group::Blocks);
    assert_eq!(bench.text(&stone, "light_filter"), "0");
    // The hardest ore in it needs level 2, and plain stone none.
    assert_eq!(bench.text(&stone, "=tool"), "pickaxe 0 – 2");
    let text = bench.on_disk(&stone);
    let end = text.rfind('}').unwrap();
    fs::write(
        bench.path(&stone),
        format!("{}  light: \"bright\",\n}}\n", &text[..end]),
    )
    .unwrap();
    bench.editor.rescan();
    assert!(!bench.check_for_errors().is_empty());
    bench.refresh();
    assert_eq!(
        bench.value(&stone, "light_filter").shown,
        Shown::Default(None)
    );
}

#[test]
fn numbers_worked_out_have_no_more_figures_than_they_should() {
    for (value, text) in [
        (0.0, "0"),
        (-0.0, "0"),
        (0.1f32.into(), "0.1"),
        (1.0 / 3.0, "0.3333"),
        (12345.6, "12346"),
        (170.0, "170"),
        (-2.5, "-2.5"),
        (0.000123456, "0.0001235"),
    ] {
        assert_eq!(table::tidy(value), text);
    }
}

/// Draws a frame of the whole editor, with these keys pressed.
fn frame(ctx: &egui::Context, editor: &mut Editor, state: &mut EditorUi, keys: &[egui::Event]) {
    frame_in(ctx, editor, state, keys, true);
}

/// A frame of a window that's the one in use, or not (`focused`).
fn frame_in(
    ctx: &egui::Context,
    editor: &mut Editor,
    state: &mut EditorUi,
    keys: &[egui::Event],
    focused: bool,
) -> Vec<egui::epaint::ClippedShape> {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Default::default(),
            egui::vec2(1280.0, 800.0),
        )),
        events: keys.to_vec(),
        focused,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| ui::draw(ui.ctx(), editor, state, 0.0));
    output.textures_delta.clear();
    output.shapes
}

/// Where some text is drawn.
fn find_text(
    ctx: &egui::Context,
    editor: &mut Editor,
    state: &mut EditorUi,
    text: &str,
) -> egui::Pos2 {
    let shapes = frame_in(ctx, editor, state, &[], true);
    (shapes.iter())
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                Some(shape.pos + shape.galley.size() / 2.0)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("`{text}` isn't shown"))
}

fn press(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// Drawn, typed in and saved with the keyboard.
#[test]
fn typing_moves_between_cells_and_nothing_typed_is_lost() {
    let mut bench = Bench::demo("typing");
    let ctx = egui::Context::default();
    let mut state = EditorUi::default();
    state.view = View::Balance;
    let (gold, tin) = (row(GOLD), row(TIN));
    let none = egui::Modifiers::NONE;
    let text = |text: &str| egui::Event::Text(text.into());
    let editor = &mut bench.editor;
    for _ in 0..3 {
        frame(&ctx, editor, &mut state, &[]);
    }
    let place = |row: &RowKey, column: &str| Place {
        group: Group::Materials,
        row: row.clone(),
        column: column.into(),
    };
    let shown = |state: &EditorUi, row: &RowKey, column: &str| state.balance.text(row, column);
    assert!(state.balance.rect(&gold, "hardness").is_some());
    assert!(state.balance.begin(&place(&gold, "hardness")));
    // It's all selected, so typing replaces it.
    frame(&ctx, editor, &mut state, &[]);
    frame(&ctx, editor, &mut state, &[]);
    frame(&ctx, editor, &mut state, &[text("4")]);
    frame(&ctx, editor, &mut state, &[press(egui::Key::Enter, none)]);
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(shown(&state, &gold, "hardness").as_deref(), Some("4"));
    let active = state.balance.active.as_ref().expect("the one below");
    assert_eq!(active.place, place(&tin, "hardness"));
    frame(&ctx, editor, &mut state, &[text("6")]);
    frame(&ctx, editor, &mut state, &[press(egui::Key::Tab, none)]);
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(shown(&state, &tin, "hardness").as_deref(), Some("6"));
    let active = state.balance.active.as_ref().expect("the one to the right");
    assert_eq!(active.place, place(&tin, "weight"));
    // And back, where what isn't taken stays to be typed over.
    let back = press(egui::Key::Tab, egui::Modifiers::SHIFT);
    frame(&ctx, editor, &mut state, std::slice::from_ref(&back));
    frame(&ctx, editor, &mut state, &[]);
    let active = state.balance.active.as_ref().expect("the one to the left");
    assert_eq!(active.place, place(&tin, "hardness"));
    // There's none further left, or below, so it stays there.
    for key in [back.clone(), press(egui::Key::Enter, none)] {
        frame(&ctx, editor, &mut state, &[text("6.5"), key]);
        for _ in 0..3 {
            frame(&ctx, editor, &mut state, &[]);
        }
        let active = state.balance.active.as_ref().expect("the same one");
        assert_eq!(active.place, place(&tin, "hardness"));
        assert_eq!(shown(&state, &tin, "hardness").as_deref(), Some("6.5"));
    }
    frame(&ctx, editor, &mut state, &[text("1,5")]);
    frame(&ctx, editor, &mut state, &[back]);
    frame(&ctx, editor, &mut state, &[]);
    frame(&ctx, editor, &mut state, &[text("7")]);
    let active = state.balance.active.as_ref().expect("the same one");
    assert_eq!(active.place, place(&tin, "hardness"));
    assert_eq!(active.text, "7");
    frame(&ctx, editor, &mut state, &[press(egui::Key::Tab, none)]);
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(shown(&state, &tin, "hardness").as_deref(), Some("7"));
    // Escape leaves it as it was, and nothing's said of it any more.
    frame(&ctx, editor, &mut state, &[text("1,5")]);
    frame(&ctx, editor, &mut state, &[press(egui::Key::Tab, none)]);
    let status = editor.status.clone().unwrap();
    assert!(status.contains("isn't a number"), "{status}");
    frame(&ctx, editor, &mut state, &[]);
    frame(&ctx, editor, &mut state, &[press(egui::Key::Escape, none)]);
    frame(&ctx, editor, &mut state, &[]);
    assert!(state.balance.active.is_none());
    assert_eq!(shown(&state, &tin, "weight").as_deref(), Some("2"));
    assert_eq!(editor.status, None);

    // As fast as it's typed, too: the keys come a frame after another.
    assert!(state.balance.begin(&place(&tin, "hardness")));
    let tab = press(egui::Key::Tab, none);
    let back = press(egui::Key::Tab, egui::Modifiers::SHIFT);
    for event in [text("3"), tab, text("5"), back, text("7")] {
        frame(&ctx, editor, &mut state, &[event]);
    }
    assert_eq!(shown(&state, &tin, "weight").as_deref(), Some("5"));
    let active = state.balance.active.as_ref().expect("back at the first");
    assert_eq!(active.place, place(&tin, "hardness"));
    assert_eq!((active.began.as_str(), active.text.as_str()), ("3", "7"));
    frame(&ctx, editor, &mut state, &[press(egui::Key::Enter, none)]);
    frame(&ctx, editor, &mut state, &[press(egui::Key::Escape, none)]);
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(shown(&state, &tin, "hardness").as_deref(), Some("7"));

    // Or all in one slow frame, or two.
    let tab = press(egui::Key::Tab, none);
    let enter = press(egui::Key::Enter, none);
    let back = press(egui::Key::Tab, egui::Modifiers::SHIFT);
    for (at, keys) in [1, 3, 5].into_iter().enumerate() {
        assert!(state.balance.begin(&place(&gold, "hardness")));
        for _ in 0..at {
            frame(&ctx, editor, &mut state, &[]);
        }
        let typed = [
            text("31"),
            enter.clone(),
            text("32"),
            tab.clone(),
            text("33"),
            back.clone(),
            text("34"),
        ];
        let (first, then) = typed.split_at(keys);
        frame(&ctx, editor, &mut state, first);
        frame(&ctx, editor, &mut state, then);
        for _ in 0..4 {
            frame(&ctx, editor, &mut state, &[]);
        }
        assert_eq!(shown(&state, &gold, "hardness").as_deref(), Some("31"));
        assert_eq!(shown(&state, &tin, "weight").as_deref(), Some("33"));
        let active = state.balance.active.as_ref().expect("back at tin's first");
        assert_eq!(active.place, place(&tin, "hardness"));
        assert_eq!((active.began.as_str(), active.text.as_str()), ("32", "34"));
        frame(&ctx, editor, &mut state, &[press(egui::Key::Escape, none)]);
        assert!(state.balance.active.is_none());
        for _ in 0..3 {
            assert!(state.balance.undo(editor));
        }
        frame(&ctx, editor, &mut state, &[]);
    }

    // With Escape after, which is for the next cell, and with what's for
    // the next one when this one's is refused.
    for (keys, hardness, left) in [
        (
            vec![text("31"), enter.clone(), press(egui::Key::Escape, none)],
            "31",
            None,
        ),
        (
            vec![text("32"), tab.clone(), press(egui::Key::Escape, none)],
            "32",
            None,
        ),
        (
            vec![text("1,5"), tab.clone(), text("33"), tab.clone()],
            "32",
            Some("1,5"),
        ),
        (vec![tab.clone(), egui::Event::Cut], "32", Some("")),
    ] {
        assert!(state.balance.begin(&place(&gold, "hardness")));
        for _ in 0..3 {
            frame(&ctx, editor, &mut state, &[]);
        }
        frame(&ctx, editor, &mut state, &keys);
        frame(&ctx, editor, &mut state, &[]);
        assert_eq!(shown(&state, &gold, "hardness").as_deref(), Some(hardness));
        let active = state.balance.active.take();
        assert_eq!(
            active.map(|active| active.text).as_deref(),
            left,
            "{keys:?}"
        );
        frame(&ctx, editor, &mut state, &[]);
    }
    assert!(state.balance.undo(editor));
    assert!(state.balance.undo(editor));

    // A row that's only shown while it's typed in goes with it, and the
    // search stays.
    assert!(state.balance.begin(&place(&gold, "hardness")));
    frame(&ctx, editor, &mut state, &[]);
    state.balance.filter("tin");
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(state.balance.rows().len(), 2);
    frame(&ctx, editor, &mut state, &[text("35"), enter]);
    frame(&ctx, editor, &mut state, &[]);
    assert!(state.balance.active.is_none());
    assert_eq!(state.balance.filtered(), "tin");
    assert_eq!(state.balance.rows(), std::slice::from_ref(&tin));
    state.balance.filter("");
    assert!(state.balance.undo(editor));
    frame(&ctx, editor, &mut state, &[]);

    // Why a number was refused goes with it, though it was typed over, but
    // not why saving failed.
    assert!(state.balance.begin(&place(&gold, "hardness")));
    frame(&ctx, editor, &mut state, &[]);
    frame(&ctx, editor, &mut state, &[text("1,5"), tab]);
    frame(&ctx, editor, &mut state, &[text("2")]);
    assert!(editor.status.is_some());
    frame(&ctx, editor, &mut state, &[press(egui::Key::Escape, none)]);
    assert_eq!(editor.status, None);
    editor.status = Some("the disk is full".into());
    state.balance.show(Group::Tools, editor);
    state.balance.show(Group::Materials, editor);
    assert_eq!(editor.status.take().as_deref(), Some("the disk is full"));
    frame(&ctx, editor, &mut state, &[]);

    // Saving takes what's being typed first.
    assert!(state.balance.begin(&place(&tin, "weight")));
    frame(&ctx, editor, &mut state, &[]);
    frame(&ctx, editor, &mut state, &[text("8")]);
    // With what's typed in the same frame, or for the next cell.
    let save = press(egui::Key::S, egui::Modifiers::COMMAND);
    let typed = [text("4"), back, text("17"), save.clone()];
    frame(&ctx, editor, &mut state, &typed);
    frame(&ctx, editor, &mut state, &[]);
    frame(&ctx, editor, &mut state, &[]);
    assert!(!editor.any_dirty());
    assert_eq!(shown(&state, &tin, "weight").as_deref(), Some("84"));
    assert_eq!(shown(&state, &tin, "hardness").as_deref(), Some("17"));
    assert!(state.balance.begin(&place(&tin, "weight")));
    frame(&ctx, editor, &mut state, &[]);
    frame(&ctx, editor, &mut state, &[text("8"), save]);
    assert!(!editor.any_dirty());
    frame(&ctx, editor, &mut state, &[]);
    let on_disk = |editor: &Editor, row: &RowKey| {
        fs::read_to_string(editor.project.path_of(&row.file)).unwrap()
    };
    assert!(on_disk(editor, &gold).contains("hardness: 4"));
    assert!(on_disk(editor, &tin).contains("hardness: 17, weight: 8"));

    // So does leaving for the files, unless it can't be taken.
    assert!(state.balance.begin(&place(&tin, "weight")));
    state.balance.active.as_mut().unwrap().text = "heavy".into();
    state.view = View::Files;
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(state.view, View::Balance);
    assert!(state.balance.typing());
    state.balance.active.as_mut().unwrap().text = "12".into();
    state.view = View::Files;
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(state.view, View::Files);
    assert_eq!(editor.dirty_files(), std::slice::from_ref(&tin.file));
}

fn click(ctx: &egui::Context, editor: &mut Editor, state: &mut EditorUi, at: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(ctx, editor, state, &[egui::Event::PointerMoved(at)]);
    frame(ctx, editor, state, &[button(true)]);
    frame(ctx, editor, state, &[button(false)]);
    frame(ctx, editor, state, &[]);
}

/// A cell whose file stops reading isn't drawn, and has the keyboard again
/// once it does, unless something else has it: though its window wasn't in
/// use meanwhile, as when something else changes the file.
#[test]
fn a_cell_that_comes_back_has_the_keyboard_it_had() {
    let mut bench = Bench::demo("comes-back");
    let ctx = egui::Context::default();
    let mut state = EditorUi::default();
    state.view = View::Balance;
    let gold = row(GOLD);
    let path = bench.path(&gold);
    let text = bench.on_disk(&gold);
    let editor = &mut bench.editor;
    let typed = |text: &str| egui::Event::Text(text.into());
    for _ in 0..3 {
        frame(&ctx, editor, &mut state, &[]);
    }
    let at = state.balance.rect(&gold, "hardness").unwrap().center();
    click(&ctx, editor, &mut state, at);
    frame(&ctx, editor, &mut state, &[typed("6")]);
    let search = egui::Id::new("balance search");
    for (used, elsewhere, then) in [
        (false, false, "65"),
        (true, false, "655"),
        (true, true, "655"),
    ] {
        frame_in(&ctx, editor, &mut state, &[], used);
        fs::write(&path, "{ half").unwrap();
        editor.rescan();
        frame_in(&ctx, editor, &mut state, &[], used);
        assert!(state.balance.active.as_ref().unwrap().lost);
        if elsewhere {
            ctx.memory_mut(|memory| memory.request_focus(search));
        }
        frame_in(&ctx, editor, &mut state, &[], used);
        fs::write(&path, &text).unwrap();
        editor.rescan();
        frame_in(&ctx, editor, &mut state, &[], used);
        frame(&ctx, editor, &mut state, &[typed("5")]);
        let active = state.balance.active.as_ref().unwrap();
        assert_eq!((active.text.as_str(), active.lost), (then, false));
    }
}

/// Settling a number that changed while it was typed in goes on in its cell.
#[test]
fn typing_goes_on_after_choosing_whose_number_to_use() {
    let mut bench = Bench::demo("chosen");
    let ctx = egui::Context::default();
    let mut state = EditorUi::default();
    state.view = View::Balance;
    let gold = row(GOLD);
    let path = bench.path(&gold);
    let editor = &mut bench.editor;
    let text = |text: &str| egui::Event::Text(text.into());
    for _ in 0..3 {
        frame(&ctx, editor, &mut state, &[]);
    }
    for (button, typed, outside, then) in
        [("Use mine", "81", "6", "81"), ("Drop mine", "82", "7", "7")]
    {
        let at = state.balance.rect(&gold, "weight").unwrap().center();
        click(&ctx, editor, &mut state, at);
        frame(&ctx, editor, &mut state, &[text(typed)]);
        fs::write(&path, format!("{{ name: \"Gold\", weight: {outside} }}")).unwrap();
        editor.rescan();
        frame(&ctx, editor, &mut state, &[]);
        let at = find_text(&ctx, editor, &mut state, button);
        click(&ctx, editor, &mut state, at);
        let active = state.balance.active.as_ref().expect(button);
        assert_eq!(active.place.row, gold);
        assert_eq!(active.place.column, "weight");
        assert_eq!((active.began.as_str(), active.text.as_str()), (then, then));
        frame(&ctx, editor, &mut state, &[text("9")]);
        let active = state.balance.active.as_ref().expect(button);
        assert_eq!(active.text, "9", "typed over all of it");
        let escape = press(egui::Key::Escape, egui::Modifiers::NONE);
        frame(&ctx, editor, &mut state, &[escape]);
        editor.save_all().unwrap();
        frame(&ctx, editor, &mut state, &[]);
    }
}

/// But not if the row was only shown while it was typed in.
#[test]
fn a_row_the_search_leaves_out_goes_once_its_number_is_chosen() {
    let mut bench = Bench::demo("chosen-hidden");
    let ctx = egui::Context::default();
    let mut state = EditorUi::default();
    state.view = View::Balance;
    let (gold, tin) = (row(GOLD), row(TIN));
    let path = bench.path(&gold);
    let editor = &mut bench.editor;
    for _ in 0..3 {
        frame(&ctx, editor, &mut state, &[]);
    }
    let at = state.balance.rect(&gold, "weight").unwrap().center();
    click(&ctx, editor, &mut state, at);
    frame(&ctx, editor, &mut state, &[egui::Event::Text("81".into())]);
    fs::write(&path, "{ name: \"Gold\", weight: 6 }").unwrap();
    editor.rescan();
    state.balance.filter("tin");
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(state.balance.rows().len(), 2);
    let at = find_text(&ctx, editor, &mut state, "Use mine");
    click(&ctx, editor, &mut state, at);
    assert!(state.balance.active.is_none());
    assert_eq!(state.balance.rows(), std::slice::from_ref(&tin));
    assert_eq!(state.balance.filtered(), "tin");
    let weight = state.balance.text(&gold, "weight");
    assert_eq!(weight.as_deref(), Some("81"));
}

/// Clicking another cell takes what's typed and goes there, whichever is
/// drawn first, but not away from what can't be taken.
#[test]
fn clicking_another_cell_takes_whats_typed() {
    let mut bench = Bench::demo("clicking");
    let ctx = egui::Context::default();
    let mut state = EditorUi::default();
    state.view = View::Balance;
    let editor = &mut bench.editor;
    for _ in 0..3 {
        frame(&ctx, editor, &mut state, &[]);
    }
    let cells = [
        (row(GOLD), "weight"),
        (row(TIN), "hardness"),
        (row(GOLD), "hardness"),
        (row(TIN), "weight"),
    ];
    for (i, (key, column)) in cells.iter().enumerate() {
        let at = state.balance.rect(key, column).unwrap().center();
        click(&ctx, editor, &mut state, at);
        let active = state.balance.active.as_ref().unwrap();
        assert_eq!(
            (&active.place.row, &active.place.column[..]),
            (key, *column)
        );
        let typed = egui::Event::Text(format!("{}", 60 + i));
        frame(&ctx, editor, &mut state, &[typed]);
    }
    for (i, (key, column)) in cells[..3].iter().enumerate() {
        assert_eq!(state.balance.text(key, column), Some(format!("{}", 60 + i)));
    }
    state.balance.active.as_mut().unwrap().text = "1,5".into();
    let at = state
        .balance
        .rect(&cells[0].0, cells[0].1)
        .unwrap()
        .center();
    click(&ctx, editor, &mut state, at);
    let active = state.balance.active.as_ref().unwrap();
    assert_eq!(
        (&active.place.row, active.text.as_str()),
        (&cells[3].0, "1,5")
    );
    // What's typed next isn't meant for it.
    let seven = egui::Event::Text("7".into());
    frame(&ctx, editor, &mut state, std::slice::from_ref(&seven));
    assert_eq!(state.balance.active.as_ref().unwrap().text, "1,5");
    // Clicked, it has the keyboard, and keeps it when Enter's refused.
    let at = state.balance.rect(&cells[3].0, "hardness").unwrap();
    let at = egui::pos2(at.right() + 20.0, at.center().y);
    click(&ctx, editor, &mut state, at);
    let enter = press(egui::Key::Enter, egui::Modifiers::NONE);
    frame(&ctx, editor, &mut state, &[enter]);
    frame(&ctx, editor, &mut state, &[seven]);
    assert_eq!(state.balance.active.as_ref().unwrap().text, "7");
    // Escape leaves it, wherever the last click was.
    state.balance.active.as_mut().unwrap().text = "1,5".into();
    click(&ctx, editor, &mut state, egui::pos2(1200.0, 500.0));
    assert!(state.balance.active.is_some());
    // But not when it's to leave the search field.
    let search = egui::Id::new("balance search");
    ctx.memory_mut(|memory| memory.request_focus(search));
    frame(&ctx, editor, &mut state, &[]);
    let escape = press(egui::Key::Escape, egui::Modifiers::NONE);
    frame(&ctx, editor, &mut state, &[escape]);
    frame(&ctx, editor, &mut state, &[]);
    assert_eq!(state.balance.active.as_ref().unwrap().text, "1,5");
    // Nor to close a menu.
    click(&ctx, editor, &mut state, egui::pos2(20.0, 12.0));
    assert!(egui::Popup::is_any_open(&ctx));
    let escape = press(egui::Key::Escape, egui::Modifiers::NONE);
    frame(&ctx, editor, &mut state, &[escape]);
    frame(&ctx, editor, &mut state, &[]);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert_eq!(state.balance.active.as_ref().unwrap().text, "1,5");
    let escape = press(egui::Key::Escape, egui::Modifiers::NONE);
    frame(&ctx, editor, &mut state, &[escape]);
    frame(&ctx, editor, &mut state, &[]);
    assert!(state.balance.active.is_none());
}

#[test]
fn interval_alone_distinguishes_tools_and_its_factor_round_trips() {
    let mut bench = Bench::fixture("interval");
    let file = "fixture/items/shovel.json5";
    let iron = state(file, "head=fixture:iron");
    let stone = state(file, "head=fixture:stone");
    bench.outside(
        &iron,
        "damage: { materials: { head: 1 }, default: 0.35 }",
        "damage: 1",
    );
    bench.outside(
        &iron,
        "level: { materials: { head: 1 }, default: 0 }",
        "level: 1",
    );
    bench.outside(&iron, "default: 0.25", "default: 0.5");
    bench.check();
    bench.show(Group::Tools);
    assert_eq!(bench.text(&stone, "tool.interval"), "0.5");
    let interval = bench.value(&iron, "tool.interval");
    assert_eq!(interval.shown, Shown::Worked(0.25, 0.25));
    assert!(interval.field.is_none());
    assert_eq!(
        interval.from.as_ref().unwrap().column,
        "stats.tool_interval"
    );
    assert!(bench.set(&iron, "tool.interval.base", "2"));
    bench.check();
    bench.refresh();
    assert_eq!(bench.text(&iron, "=rate"), "2");
    assert_eq!(bench.text(&stone, "=rate"), "1");
    bench.editor.save_all().unwrap();
    let content = check::load(&Project::scan(&bench.editor.project.root), &[]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let shovel = content.default_item("fixture:shovel").unwrap();
    assert_eq!(content.tool(shovel).unwrap().interval, 0.5);
}

#[test]
fn an_optional_tip_can_change_only_a_nondefault_heads_interval() {
    let mut bench = Bench::fixture("tip");
    let file = "fixture/items/shovel.json5";
    let shovel = row(file);
    bench.outside(
        &shovel,
        "properties: {",
        r#"properties: { tip: { materials: ["iron"], optional: true },"#,
    );
    bench.outside(
        &shovel,
        "interval: { materials: { head: 1 }, default: 0.25 }",
        "interval: { materials: { head: 1, tip: 1 }, default: 0.75 }",
    );
    bench.check();
    bench.show(Group::Tools);
    let bare = state(file, "head=fixture:stone,tip=none");
    let tipped = state(file, "head=fixture:stone,tip=fixture:iron");
    assert_eq!(bench.text(&bare, "tool.interval"), "0.75");
    assert_eq!(bench.text(&tipped, "tool.interval"), "0.5");
}
