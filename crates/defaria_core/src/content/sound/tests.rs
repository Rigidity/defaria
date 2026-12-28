use super::*;
use crate::content::{BlockState, GameSound, test_mod};

/// A test mod with sounds, a material and blocks that name them.
fn sounding(extra: &[(&str, &str)]) -> Content {
    let mut files = vec![
        ("sounds/rock_1.ogg", "OggS rock one"),
        ("sounds/rock_2.ogg", "OggS rock two"),
        (
            "sounds/rock.json5",
            r#"{ files: ["rock_1", "rock_2"], volume: 0.8, pitch: 0.2, gap: 0.5 }"#,
        ),
        ("sounds/silent.json5", r#"{ files: [] }"#),
        ("sounds/thud.json5", r#"{}"#),
        (
            "materials/granite.json5",
            r##"{ palette: ["#000000", "#ffffff"], hardness: 1, weight: 1000, sounds: { all: "rock", step: "silent" } }"##,
        ),
        (
            "blocks/plain.json5",
            r#"{ model: "quad", textures: { all: "a" } }"#,
        ),
        (
            "blocks/own.json5",
            r#"{ model: "quad", textures: { all: "a" }, sounds: { break: "thud" } }"#,
        ),
        (
            "blocks/carved.json5",
            r#"{
                model: "quad",
                textures: { all: "a" },
                properties: { stone: { materials: ["granite", "grey"] } },
                sounds: { place: "thud" },
            }"#,
        ),
    ];
    files.extend_from_slice(extra);
    test_mod(&files)
}

fn state(content: &Content, id: &str, values: &[(&str, &str)]) -> BlockState {
    content.block_state(&format!("test:{id}"), values).unwrap()
}

/// Sounds load with their variants' asset paths, volume, pitch and gap;
/// left out, full volume, a little pitch and no gap, and no files at all is a
/// sound that plays nothing.
#[test]
fn sounds_load_their_variants() {
    let content = sounding(&[]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let rock = &content.sounds[content.sound("test:rock").unwrap() as usize];
    assert_eq!(
        rock.files,
        ["mods/test/sounds/rock_1.ogg", "mods/test/sounds/rock_2.ogg"]
    );
    assert_eq!((rock.volume, rock.pitch, rock.gap), (0.8, 0.2, 0.5));
    let thud = &content.sounds[content.sound("test:thud").unwrap() as usize];
    assert!(thud.files.is_empty());
    assert_eq!((thud.volume, thud.pitch, thud.gap), (1.0, 0.1, 0.0));
    assert_eq!(
        content
            .sound_bytes("mods/test/sounds/rock_1.ogg")
            .map(|b| &b[..4]),
        Some(&b"OggS"[..])
    );
}

/// A block's sounds are its own, then its materials' for what it leaves
/// out; `all` fills what a material names no sound for.
#[test]
fn blocks_sound_like_themselves_then_their_materials() {
    let content = sounding(&[]);
    let sound = |id: &str| content.sound(&format!("test:{id}"));
    let plain = content.state(state(&content, "plain", &[])).sounds;
    assert_eq!(plain, BlockSounds::default());
    let own = content.state(state(&content, "own", &[])).sounds;
    assert_eq!(own.get(BlockSound::Break), sound("thud"));
    assert_eq!(own.get(BlockSound::Step), None);
    let granite = content
        .state(state(&content, "carved", &[("stone", "test:granite")]))
        .sounds;
    assert_eq!(granite.get(BlockSound::Place), sound("thud"));
    assert_eq!(granite.get(BlockSound::Break), sound("rock"));
    assert_eq!(granite.get(BlockSound::Hit), sound("rock"));
    assert_eq!(granite.get(BlockSound::Step), sound("silent"));
    // Grey names no sounds: only the block's own.
    let grey = content
        .state(state(&content, "carved", &[("stone", "test:grey")]))
        .sounds;
    assert_eq!(grey.get(BlockSound::Place), sound("thud"));
    assert_eq!(grey.get(BlockSound::Break), None);
}

/// A tank doesn't sound like the fluid it shows, though the fluid's
/// material has sounds.
#[test]
fn a_tank_doesnt_sound_like_its_fluid() {
    let content = sounding(&[
        (
            "blocks/granite.json5",
            r##"{ textures: { all: "a" },
                 fluid: { rate: 1, speed: 1, fall: 1, film: 0.25, ripple: 0.01, move_speed: 0.5,
                          view: { color: "#1d3f73", distance: 14 } } }"##,
        ),
        (
            "blocks/tank.json5",
            r#"{ model: "quad", textures: { all: "a" }, properties: { of: { fluids: "granite" } } }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:?}", content.errors);
    let tank = state(&content, "tank", &[("of", "test:granite")]);
    assert_eq!(content.state(tank).sounds, BlockSounds::default());
}

/// Mistakes are reported: a missing variant (the rest still play), a
/// volume, pitch or gap out of range, and a block or material naming a sound
/// that isn't there.
#[test]
fn sound_mistakes_are_reported() {
    let content = sounding(&[
        ("sounds/gone.json5", r#"{ files: ["rock_1", "nowhere"] }"#),
        ("sounds/loud.json5", r#"{ volume: 2 }"#),
        ("sounds/wobbly.json5", r#"{ pitch: 0.9 }"#),
        ("sounds/early.json5", r#"{ gap: -1 }"#),
        ("sounds/never.json5", r#"{ gap: Infinity }"#),
        (
            "blocks/odd.json5",
            r#"{ model: "quad", textures: { all: "a" }, sounds: { hit: "nothing" } }"#,
        ),
    ]);
    let errors = content.errors.join("\n");
    for expected in [
        "gone.json5: there's no mods/test/sounds/nowhere.ogg",
        "loud.json5: `volume` is 2",
        "wobbly.json5: `pitch` is 0.9",
        "early.json5: `gap` is -1",
        "never.json5: `gap` is inf",
        "odd.json5: `sounds.hit`: no sound `test:nothing`",
    ] {
        assert!(errors.contains(expected), "{expected}\n{errors}");
    }
    let gone = &content.sounds[content.sound("test:gone").unwrap() as usize];
    assert_eq!(gone.files, ["mods/test/sounds/rock_1.ogg"]);
    assert!(content.sound("test:loud").is_none());
    assert!(content.block("test:odd").is_none());
}

/// A sound's `plays` makes it the sound of those game events; with two,
/// the later one's; an event no sound plays is silent; and the test mods
/// have one for each.
#[test]
fn sounds_play_for_game_events() {
    let content = sounding(&[
        (
            "sounds/click.json5",
            r#"{ files: [], plays: ["click", "pickup"] }"#,
        ),
        (
            "sounds/zz_pickup.json5",
            r#"{ files: [], plays: ["pickup"] }"#,
        ),
    ]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    let click = content.sound("test:click");
    assert!(click.is_some());
    assert_eq!(content.game_sound(GameSound::Click), click);
    assert_eq!(
        content.game_sound(GameSound::Pickup),
        content.sound("test:zz_pickup")
    );
    assert_eq!(content.game_sound(GameSound::Eat), None);

    let fixture = crate::content::fixture();
    for event in [
        GameSound::Click,
        GameSound::Pickup,
        GameSound::Drop,
        GameSound::Eat,
        GameSound::ToolBreak,
        GameSound::Blocked,
        GameSound::Overheat,
        GameSound::Wear,
    ] {
        assert!(fixture.game_sound(event).is_some(), "{event:?}");
    }
    let wrong = sounding(&[("sounds/odd.json5", r#"{ plays: ["sneeze"] }"#)]);
    assert!(!wrong.errors.is_empty());
}

/// What loops: a machine's `sound` in its active state only, and a
/// fluid's; a machine's `sound` needs an `active_state`, and each must
/// name a sound that's there.
#[test]
fn machines_and_fluids_name_their_loops() {
    let content = sounding(&[
        (
            "blocks/engine.json5",
            r#"{ model: "quad", textures: { all: "a" }, properties: { on: ["false", "true"] },
                machine: { active_state: { on: "true" }, sound: "rock" } }"#,
        ),
        (
            "blocks/mute.json5",
            r#"{ textures: { all: "a" }, machine: { sound: "rock" } }"#,
        ),
        (
            "blocks/wrong.json5",
            r#"{ model: "quad", textures: { all: "a" }, properties: { on: ["false", "true"] },
                machine: { active_state: { on: "true" }, sound: "nothing" } }"#,
        ),
        (
            "blocks/goo.json5",
            r##"{ textures: { all: "a" }, fluid: { rate: 4, speed: 1, fall: 1, film: 0.25,
                ripple: 0.05, move_speed: 0.5, view: { color: "#000000", distance: 2 },
                sound: "thud" } }"##,
        ),
        (
            "blocks/sludge.json5",
            r##"{ textures: { all: "a" }, fluid: { rate: 4, speed: 1, fall: 1, film: 0.25,
                ripple: 0.05, move_speed: 0.5, view: { color: "#000000", distance: 2 },
                sound: "nothing" } }"##,
        ),
    ]);
    let rock = content.sound("test:rock");
    assert!(
        content.block("test:engine").is_some(),
        "{:?}",
        content.errors
    );
    let on = state(&content, "engine", &[("on", "true")]);
    let off = state(&content, "engine", &[("on", "false")]);
    assert_eq!(content.running_sound(on), rock);
    assert_eq!(content.running_sound(off), None);
    let goo = content.state(state(&content, "goo", &[])).fluid.as_ref();
    assert_eq!(goo.unwrap().sound, content.sound("test:thud"));
    let errors = content.errors.join("\n");
    for expected in [
        "mute.json5: a machine's `sound` plays while it works, so it needs an `active_state`",
        "wrong.json5: `machine.sound`: no sound `test:nothing`",
        "sludge.json5: `fluid.sound`: no sound `test:nothing`",
    ] {
        assert!(errors.contains(expected), "{expected}\n{errors}");
    }
}

/// The test mods' planet loops its rain and wind.
#[test]
fn planets_name_their_rain_and_ambience() {
    let content = crate::content::fixture();
    let planet = content.planet().unwrap();
    let weather = planet.weather.as_ref().unwrap();
    assert_eq!(weather.sound, content.sound("fixture:rain"));
    assert_eq!(planet.ambience.len(), 1);
    assert_eq!(
        Some(planet.ambience[0].sound),
        content.sound("fixture:wind")
    );
    assert_eq!(planet.ambience[0].when.above, Some(40.0));
}

/// An item's own sounds play in place of the ones every item has, which
/// play for what it leaves out; each must be there, and for something the
/// item does.
#[test]
fn items_have_sounds_of_their_own() {
    let food = r#"food: { feeds: { health: 5 } }"#;
    let tool = r#"tool: { kind: "pickaxe", damage: 1, durability: 10 }"#;
    let plays = r#"{ files: [], plays: ["eat", "tool_break", "overheat"] }"#;
    let content = sounding(&[
        ("sounds/all.json5", plays),
        ("items/bread.json5", &format!("{{ {food} }}")),
        (
            "items/soup.json5",
            &format!(r#"{{ {food}, sounds: {{ eat: "thud" }} }}"#),
        ),
        (
            "items/pick.json5",
            &format!(r#"{{ {tool}, unique: true, sounds: {{ break: "rock" }} }}"#),
        ),
        // A block's own item, too.
        (
            "items/plain.json5",
            &format!(r#"{{ {food}, sounds: {{ eat: "thud" }} }}"#),
        ),
    ]);
    assert!(content.errors.is_empty(), "{:#?}", content.errors);
    for (item, event, sound) in [
        ("bread", GameSound::Eat, "all"),
        ("soup", GameSound::Eat, "thud"),
        ("plain", GameSound::Eat, "thud"),
        ("soup", GameSound::ToolBreak, "all"),
        ("pick", GameSound::ToolBreak, "rock"),
        ("pick", GameSound::Overheat, "all"),
    ] {
        let state = content.default_item(&format!("test:{item}")).unwrap();
        assert_eq!(
            content.item_sound(state, event),
            content.sound(&format!("test:{sound}")),
            "{item} {event:?}"
        );
    }

    for (does, sounds, error) in [
        (food, r#"eat: "nope""#, "`sounds.eat`: no sound `test:nope`"),
        (
            tool,
            r#"eat: "thud""#,
            "`sounds.eat` is only for an item with `food`",
        ),
        // One that never wears.
        (
            r#"tool: { kind: "pickaxe", damage: 1 }"#,
            r#"break: "thud""#,
            "`sounds.break` is only for an item with a `tool` that has `durability`",
        ),
        (
            tool,
            r#"overheat: "thud""#,
            "`sounds.overheat` is only for an item with a `tool` that has `heat`",
        ),
    ] {
        let text = format!("{{ {does}, unique: true, sounds: {{ {sounds} }} }}");
        let content = sounding(&[("items/odd.json5", &text)]);
        assert!(
            (content.errors.iter()).any(|e| e.contains("items/odd.json5: ") && e.contains(error)),
            "{text}: {:#?}",
            content.errors
        );
    }
}
