//! Structures: baking the fixture's hut, turning, and saving one again.

use super::*;
use crate::content::{Feature, block_with, fixture, schema::StructurePartDef};

fn hut() -> &'static Structure {
    fixture().structure("fixture:hut").unwrap()
}

/// The hut: 5 by 4 by 5, every voxel set (air too), its corners logs,
/// its door open and its crate inside, and its feature sinks it a layer.
#[test]
fn the_hut_bakes() {
    let hut = hut();
    assert_eq!(hut.size, IVec3::new(5, 4, 5));
    assert_eq!(hut.blocks.len(), 100);
    let at = |pos: IVec3| hut.blocks.iter().find(|(p, _)| *p == pos).unwrap().1;
    let log_y = block_with("log", &[("wood", "fixture:oak"), ("axis", "y")]);
    assert_eq!(at(IVec3::new(0, 1, 0)), log_y);
    assert_eq!(at(IVec3::new(2, 1, 4)), BlockState::AIR, "the door");
    assert_eq!(at(IVec3::new(2, 1, 2)), block_with("crate", &[]));
    match fixture().feature("fixture:hut") {
        Some(Feature::Structure(feature)) => {
            assert_eq!(feature.sink, 1);
            assert!(feature.turn);
            assert_eq!(*feature.structure, *hut);
        }
        other => panic!("{other:?}"),
    }
}

/// A quarter turn takes north to east: the door on the south side goes
/// to the west, and logs lying east to west lie north to south.
#[test]
fn turning_turns_places_and_states() {
    let hut = hut();
    assert_eq!(hut.turned_pos(IVec3::new(2, 1, 4), 1), IVec3::new(0, 1, 2));
    assert_eq!(hut.turned_pos(IVec3::new(2, 1, 4), 2), IVec3::new(2, 1, 0));
    assert_eq!(hut.turned_pos(IVec3::new(2, 1, 4), 3), IVec3::new(4, 1, 2));
    for turns in 0..4 {
        assert_eq!(
            hut.turned_pos(hut.turned_pos(IVec3::new(1, 0, 3), turns), (4 - turns) % 4),
            IVec3::new(1, 0, 3),
            "{turns}"
        );
    }
    let log = |axis| block_with("log", &[("wood", "fixture:oak"), ("axis", axis)]);
    let content = fixture();
    assert_eq!(content.turned(log("x"), 1), log("z"));
    assert_eq!(content.turned(log("x"), 2), log("x"));
    assert_eq!(content.turned(log("y"), 1), log("y"));
    // Any side-valued property turns: a vertical slab's half.
    let slab = |half| block_with("vertical_slab(stone)", &[("half", half)]);
    assert_eq!(content.turned(slab("north"), 1), slab("east"));
    assert_eq!(content.turned(slab("west"), 2), slab("east"));
    let roof = &hut.turned[1];
    assert!(
        roof.iter()
            .filter(|(pos, _)| pos.y == 3)
            .all(|(_, state)| *state == log("z"))
    );
    assert_eq!(roof.len(), hut.blocks.len());
}

/// Saving a box writes a structure file that bakes back to the same
/// blocks and block entity data.
#[test]
fn saved_structures_bake_back() {
    let content = fixture();
    let hut = hut();
    let mut entity = BlockEntityData {
        kind: "fixture:crate".into(),
        parts: default(),
    };
    entity.parts.insert(
        "data".into(),
        SavedPart {
            version: 2,
            value: Value::Table(BTreeMap::from([
                ("name".into(), Value::Text("a \"box\"".into())),
                ("n".into(), Value::Float(1.0)),
                (
                    "list".into(),
                    Value::List(vec![Value::Int(-3), Value::Bool(true)]),
                ),
            ])),
        },
    );
    let crate_at = IVec3::new(2, 1, 2);
    let state = |pos: IVec3| hut.blocks.iter().find(|(p, _)| *p == pos).unwrap().1;
    let text = write_structure(content, hut.size, state, |pos| {
        (pos == crate_at).then(|| entity.clone())
    })
    .unwrap();
    let def: StructureDef = json5::from_str(&text).unwrap();
    let again = bake_structure("fixture:again", &def, "fixture", content).unwrap();
    assert_eq!(again.size, hut.size);
    let mut a = again.blocks.clone();
    let mut b = hut.blocks.clone();
    a.sort_by_key(|(p, _)| p.to_array());
    b.sort_by_key(|(p, _)| p.to_array());
    assert_eq!(a, b);
    assert_eq!(again.block_entities, vec![(crate_at, entity)]);
}

/// Mistakes in a structure file are errors that say what's wrong.
#[test]
fn bad_structures_are_errors() {
    let content = fixture();
    let def = |key: &[(&str, &str)], layers: &[&[&str]]| StructureDef {
        key: key
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        layers: layers
            .iter()
            .map(|rows| rows.iter().map(|row| row.to_string()).collect())
            .collect(),
        block_entities: vec![],
    };
    let bake = |def: StructureDef| bake_structure("fixture:bad", &def, "fixture", content);
    assert!(bake(def(&[("s", "stone")], &[&["s s"]])).is_ok());
    for (bad, says) in [
        (def(&[("s", "stone")], &[&["sq"]]), "`q` isn't in `key`"),
        (def(&[("ss", "stone")], &[&["s"]]), "isn't one character"),
        (def(&[(" ", "stone")], &[&["s"]]), "a space"),
        (def(&[("s", "nothing")], &[&["s"]]), "no block"),
        (def(&[("s", "stone")], &[]), "size"),
        (def(&[("s", "stone")], &[&[&"s".repeat(49)]]), "size"),
    ] {
        let error = bake(bad).unwrap_err();
        assert!(error.contains(says), "{error}");
    }
    let mut misplaced = def(&[("s", "stone")], &[&["s "]]);
    misplaced
        .block_entities
        .push(crate::content::schema::StructureBlockEntityDef {
            at: [1, 0, 0],
            parts: BTreeMap::from([(
                "data".into(),
                StructurePartDef {
                    version: 1,
                    value: Value::Int(1),
                },
            )]),
        });
    assert!(bake(misplaced).unwrap_err().contains("nothing is set"));
}
