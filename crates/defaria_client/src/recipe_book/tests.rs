use super::*;
use defaria_core::content::fixture;

const STICKS: &str = "fixture:sticks[wood=fixture:oak]";

fn ids(groups: &[(String, Vec<Entry>)]) -> Vec<(String, Vec<String>)> {
    groups
        .iter()
        .map(|(name, entries)| {
            let ids = entries.iter().map(|e| e.recipe.id.clone()).collect();
            (name.clone(), ids)
        })
        .collect()
}

/// Known recipes are grouped by who makes them, by hand first, one row a
/// recipe file with how many more of it are known; the count is of
/// files.
#[test]
fn the_book_groups_what_is_known() {
    let content = fixture();
    let none = |_: &str| false;
    let all = ItemQuery::default();
    let (groups, known, total) = book(content, Known::All, &none, &all);
    assert_eq!(known, total);
    assert_eq!(group_name(&groups[0].0), "By hand");
    assert!(
        groups
            .iter()
            .any(|(name, _)| group_name(name) == "Smelting"),
        "{:?}",
        ids(&groups)
    );
    let sticks: BTreeSet<String> = [STICKS.to_owned()].into();
    let (groups, known, total) = book(content, Known::Only(&sticks), &none, &all);
    assert_eq!((known, total > 1), (1, true));
    assert_eq!(ids(&groups), [(HAND.to_owned(), vec![STICKS.to_owned()])]);
    assert_eq!(groups[0].1[0].more, 0);
    // Two woods' sticks: one row, one more.
    let two: BTreeSet<String> = [
        STICKS.to_owned(),
        "fixture:sticks[wood=fixture:birch]".to_owned(),
    ]
    .into();
    let (groups, known, _) = book(content, Known::Only(&two), &none, &all);
    assert_eq!((known, groups[0].1.len(), groups[0].1[0].more), (1, 1, 1));
    // Marked new if any of it is.
    let (groups, ..) = book(content, Known::Only(&two), &|id| id == STICKS, &all);
    assert!(groups[0].1[0].new);
}

/// Searching keeps recipes taking or giving a matching item.
#[test]
fn searching_narrows_the_book() {
    let content = fixture();
    let none = |_: &str| false;
    let (groups, ..) = book(content, Known::All, &none, &ItemQuery::parse("stick"));
    let shown: Vec<String> = groups
        .iter()
        .flat_map(|(_, e)| e.iter().map(|e| e.recipe.template().to_owned()))
        .collect();
    assert!(shown.iter().any(|id| id == "fixture:sticks"));
    assert!(
        shown.iter().any(|id| id == "fixture:rock_pickaxe"),
        "takes sticks"
    );
    assert!(
        !shown.iter().any(|id| id == "fixture:smelt_sand"),
        "{shown:?}"
    );
    let (groups, ..) = book(
        content,
        Known::All,
        &none,
        &ItemQuery::parse("nothing-like-this"),
    );
    assert!(groups.is_empty());
}

#[test]
fn groups_and_rows_read_well() {
    assert_eq!(group_name("hand"), "By hand");
    assert_eq!(group_name("smelting"), "Smelting");
    assert_eq!(group_name("fuel_burning"), "Fuel burning");
    let content = fixture();
    let text = row_text(content, content.recipe(STICKS).unwrap(), None);
    assert!(
        text.starts_with("4 Oak Stick from 2 Oak Planks ("),
        "{text}"
    );
}

#[test]
fn shared_smelting_recipes_distinguish_fire_from_power() {
    let content = fixture();
    let mut recipe = content.recipe("fixture:smelt_sand").unwrap().clone();
    recipe
        .inputs
        .retain(|input| !matches!(input, RecipeInput::Energy(_)));
    recipe
        .inputs
        .extend([RecipeInput::Energy(500), RecipeInput::Energy(1000)]);
    let rows = descriptions(content, &recipe, "smelting");
    assert!(
        rows.iter()
            .all(|row| row.matches(" J").count() <= 1 && row.matches("fuel").count() <= 1)
    );
    recipe.tags.push("another".into());
    assert_eq!(descriptions(content, &recipe, "another").len(), 1);
    let forge = rows.iter().find(|row| row.starts_with("Forge")).unwrap();
    assert!(
        forge.contains("hot fuel") && forge.ends_with("(6 s)"),
        "{forge}"
    );
    assert!(!forge.contains(" J") && !forge.contains(" W"));
    assert!(
        rows.iter()
            .any(|row| row.contains("1500 J") && row.ends_with("(3 s)")),
        "{rows:?}"
    );
}

#[test]
fn a_burner_with_an_electrical_port_still_shows_power() {
    use crate::machine_screen::fuel_only;
    let content = fixture();
    let machine = |name| {
        content
            .machine(content.default_state(name).unwrap())
            .unwrap()
    };
    let mut forge = machine("fixture:forge").clone();
    assert!(fuel_only(content, &forge));
    forge.ports.extend(
        machine("fixture:combustion_generator")
            .ports
            .iter()
            .cloned(),
    );
    assert!(!fuel_only(content, &forge));
}

#[test]
fn the_book_checks_the_buffer_and_names_stored_heat() {
    let content = fixture();
    let mut recipe = content.recipe("fixture:smelt_sand").unwrap().clone();
    recipe.ticks = 1;
    let rows = descriptions(content, &recipe, "smelting");
    assert!(rows.iter().all(|row| !row.starts_with("Forge")));
    recipe
        .inputs
        .retain(|input| !matches!(input, RecipeInput::Energy(_)));
    recipe.outputs = vec![RecipeOutput::Energy(10)];
    let rows = descriptions(content, &recipe, "smelting");
    assert!(
        rows.iter().any(|row| row.starts_with("Forge")
            && row.contains("stored heat")
            && !row.contains(" J")),
        "{rows:?}"
    );
}
