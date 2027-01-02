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

/// A file that shares only some of what it makes with another keeps a row
/// of its own, or its recipe would be on no page. A row counts the recipes
/// on its page.
#[test]
fn every_known_recipe_is_on_some_rows_page() {
    let content = defaria_core::testing::test_content(&[
        (
            "recipes/a.json5",
            r##"{ tags: "testing", materials: { wood: "#wood" }, inputs: [{ item: "fixture:stone" }],
                  outputs: [{ item: "fixture:planks", properties: { wood: "{wood}" } }], time: 1 }"##,
        ),
        (
            "recipes/b.json5",
            r#"{ tags: "testing", inputs: [{ item: "fixture:glass" }],
                 outputs: [{ item: "fixture:planks", properties: { wood: "fixture:spruce" } }], time: 1 }"#,
        ),
    ]);
    let known: BTreeSet<String> = (content.recipes.iter())
        .map(|recipe| recipe.id.clone())
        .filter(|id| id.starts_with("test:"))
        .collect();
    let known = Known::Only(&known);
    let (groups, ..) = book(&content, known, &|_| false, &ItemQuery::default());
    let [(_, rows)] = groups.as_slice() else {
        panic!("{:?}", ids(&groups));
    };
    assert_ne!(rows[0].recipe.makes(), rows[1].recipe.makes());
    let mut shown = Vec::new();
    for entry in rows {
        let page = on_its_page(&content, entry.recipe, known);
        let page: Vec<&str> = page.iter().map(|(way, _)| way.template()).collect();
        shown.push((entry.recipe.template(), entry.recipes, entry.more, page));
    }
    assert_eq!(
        shown,
        [
            ("test:a", 1, 2, vec!["test:a"]),
            ("test:b", 2, 0, vec!["test:b", "test:a"]),
        ]
    );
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
fn searching_matches_fluid_inputs_and_outputs_by_name() {
    let mut content = defaria_core::testing::test_content(&[(
        "recipes/flow.json5",
        r#"{ tags: "testing", inputs: [{ fluid: "fixture:water", amount: 1 }],
              outputs: [{ fluid: "fixture:lava", amount: 1 }], time: 1 }"#,
    )]);
    let water = content.default_state("fixture:water").unwrap();
    content.states[water.0 as usize].name = "Clear Spring".to_owned();
    let known = BTreeSet::from(["test:flow".to_owned()]);
    let finds = |text: &str| {
        let (groups, ..) = book(
            &content,
            Known::Only(&known),
            &|_| false,
            &ItemQuery::parse(text),
        );
        ids(&groups)
            .into_iter()
            .flat_map(|(_, ids)| ids)
            .collect::<Vec<_>>()
    };
    // The fixture's recipe burning lava isn't known.
    assert_eq!(finds("LaV"), ["test:flow"]);
    assert_eq!(finds("SPRING clear"), ["test:flow"]);
    for text in [
        "water",
        "spring lava",
        "lava category:tools",
        "spring material:wood",
    ] {
        assert!(finds(text).is_empty(), "{text}");
    }
}

#[test]
fn groups_and_rows_read_well() {
    assert_eq!(group_name("hand"), "By hand");
    assert_eq!(group_name("smelting"), "Smelting");
    assert_eq!(group_name("fuel_burning"), "Fuel burning");
    let content = fixture();
    let ways = ways(content, content.recipe(STICKS).unwrap());
    let part = |icon: &str, count: u32, text: &str| {
        let item = (content.item(icon).unwrap()).state(&[("wood", "fixture:oak")]);
        Part {
            text: text.to_owned(),
            items: Vec::from_iter(item),
            count: Some(count),
            ..default()
        }
    };
    // By hand, and in what makes what's made by hand.
    assert_eq!(ways.len(), 2);
    assert!(ways[0].machines.is_empty());
    assert_eq!(ways[1].machines, ["Assembler"]);
    assert_eq!(ways[0].gives, [part("fixture:stick", 4, "4 Oak Stick")]);
    assert_eq!(ways[0].takes, [part("fixture:planks", 2, "2 Oak Planks")]);
}

/// A count that's all there is to say is a number; what's up to chance, or
/// isn't used up, is said.
#[test]
fn counts_are_said_when_theres_more_to_them() {
    let content = defaria_core::testing::test_content(&[(
        "recipes/sort.json5",
        r#"{ tags: "hand", time: 1,
             inputs: [{ item: "fixture:stone", count: 100 }, { item: "fixture:bucket", keep: true }],
             outputs: [
                 { item: "fixture:glass", count: 100 },
                 { item: "fixture:lamp", count: [1, 3] },
                 { item: "fixture:crate", chance: 0.25 },
                 { item: "fixture:stone", count: 2, chance: 0.5 },
             ] }"#,
    )]);
    let ways = ways(&content, content.recipe("test:sort").unwrap());
    let said = |parts: &[Part]| -> Vec<(Option<u32>, String)> {
        (parts.iter())
            .map(|part| (part.count, part.note.clone()))
            .collect()
    };
    let number = |count| (Some(count), String::new());
    let note = |note: &str| (None, note.to_owned());
    assert_eq!(said(&ways[0].takes), [number(100), note("1, kept")]);
    assert_eq!(
        said(&ways[0].gives),
        [number(100), note("1-3"), note("25%"), note("2, 50%")]
    );
}

/// Whether `way` is one of the machine called `name`.
fn by(way: &&Way, name: &str) -> bool {
    way.machines.iter().any(|machine| machine == name)
}

fn takes(way: &Way) -> Vec<&str> {
    way.takes.iter().map(|part| part.text.as_str()).collect()
}

/// A recipe that a fire and a powered machine both make says what each
/// takes.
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
    let ways = ways(content, &recipe);
    let forge = ways.iter().find(|way| by(way, "Forge")).unwrap();
    assert_eq!(takes(forge), ["1 Sand", "Hot fuel"]);
    assert_eq!(forge.time, "6 s");
    let electric = ways.iter().find(|way| by(way, "Electric Furnace")).unwrap();
    assert_eq!(takes(electric), ["1 Sand", "1.5 kJ"]);
    assert_eq!(electric.time, "3 s");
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
    assert!(!ways(content, &recipe).iter().any(|way| by(&way, "Forge")));
    recipe
        .inputs
        .retain(|input| !matches!(input, RecipeInput::Energy(_)));
    recipe.outputs = vec![RecipeOutput::Energy(10)];
    let ways = ways(content, &recipe);
    let forge = ways.iter().find(|way| by(way, "Forge")).unwrap();
    let gives: Vec<&str> = forge.gives.iter().map(|part| part.text.as_str()).collect();
    assert_eq!(gives, ["stored heat"]);
}

/// Two recipes for the same item are one row of their group, and either's
/// page has every way that's known to make it, whoever makes it so.
#[test]
fn an_item_is_one_row_with_every_way_on_its_page() {
    let recipe = |tag: &str, takes: &str, count: u32| {
        format!(
            r#"{{ tags: "{tag}", inputs: [{{ item: "fixture:{takes}" }}],
                  outputs: [{{ item: "fixture:bucket", count: {count} }}], time: 1 }}"#
        )
    };
    let (a, b, c) = (
        recipe("hand", "stone", 1),
        recipe("hand", "lamp", 5),
        recipe("smelting", "glass", 1),
    );
    let content = defaria_core::testing::test_content(&[
        ("recipes/a.json5", &a),
        ("recipes/b.json5", &b),
        ("recipes/c.json5", &c),
    ]);
    let known: BTreeSet<String> = ["test:a", "test:b", "test:c"].map(str::to_owned).into();
    let new = |id: &str| id == "test:b";
    let (groups, count, _) = book(&content, Known::Only(&known), &new, &ItemQuery::default());
    assert_eq!(count, 3);
    assert_eq!(groups.len(), 2, "by hand, and smelted");
    let [by_hand] = groups[0].1.as_slice() else {
        panic!("{:?}", ids(&groups));
    };
    assert_eq!((by_hand.recipe.id.as_str(), by_hand.recipes), ("test:a", 2));
    assert_eq!((by_hand.more, by_hand.new), (0, true));
    assert_eq!(groups[1].1[0].recipes, 1);

    let page = |id: &str, known| -> Vec<String> {
        let recipe = content.recipe(id).unwrap();
        let page = on_its_page(&content, recipe, known);
        page.iter().map(|(recipe, _)| recipe.id.clone()).collect()
    };
    let all = Known::Only(&known);
    assert_eq!(page("test:a", all), ["test:a", "test:b", "test:c"]);
    assert_eq!(page("test:c", all), ["test:c", "test:a", "test:b"]);
    // Not what they don't know.
    let two = ["test:a".to_owned(), "test:c".to_owned()].into();
    assert_eq!(page("test:a", Known::Only(&two)), ["test:a", "test:c"]);
}

/// What's picked stays, as its item's row becomes another recipe's.
#[test]
fn the_pick_follows_its_item_to_another_row() {
    let recipe = |takes: &str| {
        format!(
            r#"{{ tags: "hand", inputs: [{{ item: "fixture:{takes}" }}],
                  outputs: [{{ item: "fixture:bucket" }}], time: 1 }}"#
        )
    };
    let content = defaria_core::testing::test_content(&[
        ("recipes/a.json5", &recipe("stone")),
        ("recipes/b.json5", &recipe("lamp")),
    ]);
    let known = |ids: &[&str]| KnownByServer(Some(ids.iter().map(|id| id.to_string()).collect()));
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(content)
        .init_resource::<UiTheme>()
        .init_resource::<BookSeen>()
        .insert_resource(PickedEntry(Some("test:b".to_owned())))
        .insert_resource(known(&[STICKS, "test:b"]))
        .add_systems(Update, fill_book);
    app.world_mut().spawn(RecipeBook::default());
    app.world_mut().spawn((BookList, ListFilter::default()));
    app.update();
    let picked = |app: &App| app.world().resource::<PickedEntry>().0.clone();
    assert_eq!(picked(&app).as_deref(), Some("test:b"));
    app.insert_resource(known(&[STICKS, "test:a", "test:b"]));
    app.update();
    assert_eq!(picked(&app).as_deref(), Some("test:a"));
}

#[test]
fn repair_search_matches_only_known_repairs_of_the_named_item() {
    let content = fixture();
    let query = ItemQuery::parse("pickaxe REPAIR material:stone");
    let (groups, ..) = book(content, Known::All, &|_| false, &query);
    assert_eq!(
        ids(&groups),
        [(
            "hand".into(),
            vec!["fixture:repair_pickaxe[rock=fixture:stone]".into()]
        )]
    );
    let known = [STICKS.to_owned()].into();
    let (groups, ..) = book(content, Known::Only(&known), &|_| false, &query);
    assert!(groups.is_empty());
}
