//! Models: their slots, faces and collision boxes, and rotating them.

use std::collections::BTreeMap;

use bevy::prelude::*;

use super::Def;
use crate::content::{
    BlockBox, Direction, Model, ModelFace, Vertex,
    schema::{BoxDef, ModelDef},
};

pub(super) fn model(def: &Def<ModelDef>) -> Result<Model, String> {
    let model = &def.def;
    if let Some(boxes) = &model.boxes {
        return box_model(def, boxes);
    }
    check_slots(&model.slots)?;
    let faces = model
        .faces
        .iter()
        .enumerate()
        .map(|(i, face)| {
            let vertices: Vec<Vertex> = face
                .vertices
                .iter()
                .map(|v| Vertex {
                    pos: Vec3::from(v.pos),
                    uv: Vec2::from(v.uv),
                })
                .collect();
            let normal = check_face(&face.texture, &vertices, &model.slots)
                .map_err(|error| format!("face {}: {error}", i + 1))?;
            Ok(ModelFace {
                slot: face.texture.clone(),
                cull: face.cull,
                vertices,
                normal,
            })
        })
        .collect::<Result<Vec<ModelFace>, String>>()?;
    let collision = match &model.collision {
        Some(boxes) => block_boxes(boxes, "collision")?,
        None => around_faces(&faces).into_iter().collect(),
    };
    let target = target(model, &collision)?;
    Ok(Model {
        id: def.id.clone(),
        slots: model.slots.clone(),
        occludes: model.occludes.clone(),
        collision,
        target,
        faces,
        boxes: None,
    })
}

/// Checks that every slot's fallback is a slot, and that following them
/// ends.
fn check_slots(slots: &BTreeMap<String, Option<String>>) -> Result<(), String> {
    for (slot, fallback) in slots {
        if let Some(fallback) = fallback
            && !slots.contains_key(fallback)
        {
            return Err(format!(
                "slot `{slot}` falls back to `{fallback}`, which isn't a slot"
            ));
        }
        // Following the fallbacks must end, not go round in a circle.
        let mut at = slot;
        let mut steps = 0;
        while let Some(Some(next)) = slots.get(at) {
            at = next;
            steps += 1;
            if steps > slots.len() {
                return Err(format!("slot `{slot}`'s fallbacks go round in a circle"));
            }
        }
    }
    Ok(())
}

/// A model's `target` boxes: given, or else `collision`.
fn target(model: &ModelDef, collision: &[BlockBox]) -> Result<Vec<BlockBox>, String> {
    match &model.target {
        Some(boxes) if boxes.is_empty() => {
            Err("`target` is empty; leave it out to pick the collision boxes".into())
        }
        Some(boxes) => block_boxes(boxes, "target"),
        None => Ok(collision.to_vec()),
    }
}

/// The slots of a model made of boxes when it gives none: a full block's,
/// `all` filling every face, `side` the four sides and `end` the top and
/// bottom, each face's slot being the side it faces.
fn box_slots() -> BTreeMap<String, Option<String>> {
    let mut slots = BTreeMap::from([
        ("all".to_string(), None),
        ("side".to_string(), Some("all".to_string())),
        ("end".to_string(), Some("all".to_string())),
    ]);
    for side in Direction::ALL {
        let fallback = if side.normal().y == 0 { "side" } else { "end" };
        slots.insert(side.name().into(), Some(fallback.into()));
    }
    slots
}

/// A model made of `boxes`: their faces, the sides they cover, and
/// boxes to bump into and aim at (the boxes themselves, unless it gives
/// its own).
fn box_model(def: &Def<ModelDef>, boxes: &[BoxDef]) -> Result<Model, String> {
    let model = &def.def;
    if !model.faces.is_empty() {
        return Err("a model has `faces` or `boxes`, not both".into());
    }
    if !model.occludes.is_empty() {
        return Err(
            "a model made of `boxes` covers the sides they fill; leave out `occludes`".into(),
        );
    }
    if boxes.is_empty() {
        return Err("`boxes` is empty".into());
    }
    let slots = if model.slots.is_empty() {
        box_slots()
    } else {
        model.slots.clone()
    };
    check_slots(&slots)?;
    if let Some(side) = Direction::ALL
        .into_iter()
        .find(|side| !slots.contains_key(side.name()))
    {
        return Err(format!(
            "a model made of `boxes` needs a slot for each side; it has none for `{}`",
            side.name()
        ));
    }
    let boxes = block_boxes(boxes, "")?;
    let collision = match &model.collision {
        Some(given) => block_boxes(given, "collision")?,
        None => boxes.clone(),
    };
    let target = target(model, &collision)?;
    Ok(made_of_boxes(
        def.id.clone(),
        slots,
        boxes,
        collision,
        target,
    ))
}

/// The model `id` with these slots, made of `boxes`: their faces and
/// the sides they cover.
fn made_of_boxes(
    id: String,
    slots: BTreeMap<String, Option<String>>,
    boxes: Vec<BlockBox>,
    collision: Vec<BlockBox>,
    target: Vec<BlockBox>,
) -> Model {
    let occludes = Direction::ALL
        .into_iter()
        .filter(|&side| covers(&boxes, side))
        .collect();
    Model {
        id,
        slots,
        occludes,
        collision,
        target,
        faces: box_faces(&boxes),
        boxes: Some(boxes),
    }
}

/// `model` turned by `rotation`, if it's made of boxes: its boxes turned,
/// and its faces made again from them, so they're textured as a full
/// block's would be where they are now, each in the slot of the side it
/// faces now. `None` for a model with faces of its own, which turn with
/// their textures.
pub(super) fn turned(model: &Model, degrees: [i32; 3]) -> Result<Option<Model>, String> {
    let Some(boxes) = &model.boxes else {
        return Ok(None);
    };
    let rotation = rotation(degrees)?;
    let turn = |b: &BlockBox| {
        let [a, c] = [b.min, b.max].map(|p| rotation * (p - Vec3::splat(0.5)) + Vec3::splat(0.5));
        BlockBox {
            min: a.min(c),
            max: a.max(c),
        }
    };
    Ok(Some(made_of_boxes(
        model.id.clone(),
        model.slots.clone(),
        boxes.iter().map(turn).collect(),
        model.collision.iter().map(turn).collect(),
        model.target.iter().map(turn).collect(),
    )))
}

/// A rectangle in a face's texture coordinates: `min` to `max`.
#[derive(Debug, Clone, Copy)]
struct Rect {
    min: Vec2,
    max: Vec2,
}

impl Rect {
    fn is_empty(self) -> bool {
        self.max.cmple(self.min + 1e-5).any()
    }

    /// What's left of `self` with `cut` taken out: up to four rectangles.
    fn minus(self, cut: Rect) -> Vec<Rect> {
        let overlap = Rect {
            min: self.min.max(cut.min),
            max: self.max.min(cut.max),
        };
        if overlap.is_empty() {
            return vec![self];
        }
        let pieces = [
            // Left and right of the cut, all the way up.
            Rect {
                min: self.min,
                max: Vec2::new(overlap.min.x, self.max.y),
            },
            Rect {
                min: Vec2::new(overlap.max.x, self.min.y),
                max: self.max,
            },
            // Below and above it, between those.
            Rect {
                min: Vec2::new(overlap.min.x, self.min.y),
                max: Vec2::new(overlap.max.x, overlap.min.y),
            },
            Rect {
                min: Vec2::new(overlap.min.x, overlap.max.y),
                max: Vec2::new(overlap.max.x, self.max.y),
            },
        ];
        pieces
            .into_iter()
            .filter(|piece| !piece.is_empty())
            .collect()
    }
}

/// Where the point at texture coordinates `uv` on the plane of `side` at
/// `depth` along its axis is, as a full block's faces map them (see
/// `models/cube.json5`).
fn point_at(side: Direction, depth: f32, uv: Vec2) -> Vec3 {
    let Vec2 { x: u, y: v } = uv;
    match side {
        Direction::East => Vec3::new(depth, 1.0 - v, 1.0 - u),
        Direction::West => Vec3::new(depth, 1.0 - v, u),
        Direction::Up => Vec3::new(u, depth, v),
        Direction::Down => Vec3::new(u, depth, 1.0 - v),
        Direction::South => Vec3::new(u, 1.0 - v, depth),
        Direction::North => Vec3::new(1.0 - u, 1.0 - v, depth),
    }
}

/// The texture coordinates of `pos` on a face toward `side`; undoes
/// [`point_at`].
fn uv_at(side: Direction, pos: Vec3) -> Vec2 {
    match side {
        Direction::East => Vec2::new(1.0 - pos.z, 1.0 - pos.y),
        Direction::West => Vec2::new(pos.z, 1.0 - pos.y),
        Direction::Up => Vec2::new(pos.x, pos.z),
        Direction::Down => Vec2::new(pos.x, 1.0 - pos.z),
        Direction::South => Vec2::new(pos.x, 1.0 - pos.y),
        Direction::North => Vec2::new(1.0 - pos.x, 1.0 - pos.y),
    }
}

/// The index of the axis `side` is on, and whether it points up that axis.
fn axis_of(side: Direction) -> (usize, bool) {
    let normal = side.normal();
    let axis = (0..3).find(|&i| normal[i] != 0).unwrap();
    (axis, normal[axis] > 0)
}

/// `b`'s face toward `side`: how far along the side's axis it is, and its
/// rectangle in texture coordinates.
fn face_of(b: &BlockBox, side: Direction) -> (f32, Rect) {
    let (axis, up) = axis_of(side);
    let depth = if up { b.max[axis] } else { b.min[axis] };
    let [a, c] = [b.min, b.max].map(|p| uv_at(side, p));
    (
        depth,
        Rect {
            min: a.min(c),
            max: a.max(c),
        },
    )
}

/// Every box's faces but where another box covers them: each a quad
/// toward its side, in that side's slot, culled against the neighbour
/// there if it's on the block's edge.
fn box_faces(boxes: &[BlockBox]) -> Vec<ModelFace> {
    let mut faces = Vec::new();
    for (i, b) in boxes.iter().enumerate() {
        for side in Direction::ALL {
            let (axis, up) = axis_of(side);
            let (depth, rect) = face_of(b, side);
            // What's left once every box just past the face is taken out.
            let mut left = vec![rect];
            for (j, other) in boxes.iter().enumerate() {
                let past = if up {
                    other.min[axis] <= depth && depth < other.max[axis]
                } else {
                    other.min[axis] < depth && depth <= other.max[axis]
                };
                if i == j || !past {
                    continue;
                }
                let (_, cut) = face_of(other, side);
                left = left
                    .into_iter()
                    .flat_map(|piece| piece.minus(cut))
                    .collect();
            }
            let on_edge = depth == if up { 1.0 } else { 0.0 };
            for piece in left {
                // Counter-clockwise from the front: bottom left, bottom
                // right, top right, top left of the texture.
                let corners = [
                    Vec2::new(piece.min.x, piece.max.y),
                    piece.max,
                    Vec2::new(piece.max.x, piece.min.y),
                    piece.min,
                ];
                faces.push(ModelFace {
                    slot: side.name().into(),
                    cull: on_edge.then_some(side),
                    normal: side.normal().as_vec3(),
                    vertices: corners
                        .map(|uv| Vertex {
                            pos: point_at(side, depth, uv),
                            uv,
                        })
                        .to_vec(),
                });
            }
        }
    }
    faces
}

/// Whether `boxes` cover the whole of the block's `side`.
fn covers(boxes: &[BlockBox], side: Direction) -> bool {
    let (_, up) = axis_of(side);
    let edge = if up { 1.0 } else { 0.0 };
    let mut left = vec![Rect {
        min: Vec2::ZERO,
        max: Vec2::ONE,
    }];
    for b in boxes {
        let (depth, rect) = face_of(b, side);
        if depth == edge {
            left = left
                .into_iter()
                .flat_map(|piece| piece.minus(rect))
                .collect();
        }
    }
    left.is_empty()
}

/// A model's `collision` or `target` boxes, checked.
fn block_boxes(boxes: &[BoxDef], what: &str) -> Result<Vec<BlockBox>, String> {
    boxes
        .iter()
        .enumerate()
        .map(|(i, b)| {
            block_box(Vec3::from(b.from), Vec3::from(b.to)).map_err(|error| {
                let what = if what.is_empty() {
                    String::new()
                } else {
                    format!("{what} ")
                };
                format!("{what}box {}: {error}", i + 1)
            })
        })
        .collect()
}

/// The box between two opposite corners, which must be inside the block
/// and apart on every axis.
fn block_box(from: Vec3, to: Vec3) -> Result<BlockBox, String> {
    let (min, max) = (from.min(to), from.max(to));
    if !(min.is_finite() && max.is_finite()) {
        return Err("a corner has a number that isn't finite".into());
    }
    if min.cmplt(Vec3::ZERO).any() || max.cmpgt(Vec3::ONE).any() {
        return Err("it must be inside the block, from [0, 0, 0] to [1, 1, 1]".into());
    }
    if min.cmpge(max).any() {
        return Err("it's flat: its corners must differ on every axis".into());
    }
    Ok(BlockBox { min, max })
}

/// The box around every face, if they have one that isn't flat and is
/// inside the block, for a model that doesn't give its `collision`.
fn around_faces(faces: &[ModelFace]) -> Option<BlockBox> {
    let mut points = faces
        .iter()
        .flat_map(|face| face.vertices.iter().map(|v| v.pos));
    let first = points.next()?;
    let (min, max) = points.fold((first, first), |(min, max), p| (min.min(p), max.max(p)));
    block_box(min.max(Vec3::ZERO), max.min(Vec3::ONE)).ok()
}

/// Checks a face and returns its normal: the face of a triangle, or of a
/// quad's first three corners, which run counter-clockwise around it.
fn check_face(
    slot: &str,
    vertices: &[Vertex],
    slots: &BTreeMap<String, Option<String>>,
) -> Result<Vec3, String> {
    if !slots.contains_key(slot) {
        return Err(format!("`{slot}` isn't one of the model's slots"));
    }
    if !(3..=4).contains(&vertices.len()) {
        return Err(format!(
            "a face has 3 or 4 vertices, not {}",
            vertices.len()
        ));
    }
    if let Some(i) = vertices
        .iter()
        .position(|v| !v.pos.is_finite() || !v.uv.is_finite())
    {
        return Err(format!("vertex {} has a number that isn't finite", i + 1));
    }
    let [a, b, c] = [0, 1, 2].map(|i| vertices[i].pos);
    let normal = (b - a).cross(c - a).normalize_or_zero();
    if normal == Vec3::ZERO {
        return Err("its first three vertices lie on a line".into());
    }
    Ok(normal)
}

/// A rotation of `degrees` about X, then Y, then Z, each a multiple of 90.
/// Built from exact quarter turns, so whole and half coordinates stay
/// exact.
pub(in crate::content) fn rotation(degrees: [i32; 3]) -> Result<Mat3, String> {
    let quarter_turns = [
        // About X: Y goes to Z, Z to -Y.
        Mat3::from_cols(Vec3::X, Vec3::Z, Vec3::NEG_Y),
        // About Y: Z goes to X, X to -Z.
        Mat3::from_cols(Vec3::NEG_Z, Vec3::Y, Vec3::X),
        // About Z: X goes to Y, Y to -X.
        Mat3::from_cols(Vec3::Y, Vec3::NEG_X, Vec3::Z),
    ];
    let mut out = Mat3::IDENTITY;
    for (axis, d) in degrees.into_iter().enumerate() {
        if d % 90 != 0 {
            return Err(format!("`rotate` takes multiples of 90 degrees, not {d}"));
        }
        for _ in 0..d.rem_euclid(360) / 90 {
            out = quarter_turns[axis] * out;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{bake::test_util::*, test_mod as content};

    /// A model's collision is the box around its faces unless it gives its
    /// own boxes, and it turns with the block.
    #[test]
    fn collision_is_the_box_around_the_faces_or_given() {
        let content = content(&[
            // QUAD is flat, so there's nothing to bump into by default.
            (
                "blocks/flat.json5",
                r#"{ model: "quad", textures: { all: "a" } }"#,
            ),
            (
                "models/post.json5",
                r#"{ collision: [{ from: [0.75, 0, 0.25], to: [0.25, 1, 0.75] }], faces: [] }"#,
            ),
            ("models/ghost.json5", r#"{ collision: [], faces: [] }"#),
            ("blocks/post.json5", r#"{ model: "post" }"#),
            (
                "blocks/lying_post.json5",
                r#"{ model: "post", rotate: [0, 0, 90] }"#,
            ),
            ("blocks/ghost.json5", r#"{ model: "ghost" }"#),
        ]);
        assert!(content.errors.is_empty(), "{}", errors(&content));
        let collision = |id: &str| {
            let state = content.default_state(&format!("test:{id}")).unwrap();
            content.state(state).collision.clone()
        };
        assert_eq!(collision("flat"), []);
        assert_eq!(collision("ghost"), []);
        // Corners in either order.
        let post = BlockBox {
            min: Vec3::new(0.25, 0.0, 0.25),
            max: Vec3::new(0.75, 1.0, 0.75),
        };
        assert_eq!(collision("post"), [post]);
        assert_eq!(
            collision("lying_post"),
            [BlockBox {
                min: Vec3::new(0.0, 0.25, 0.25),
                max: Vec3::new(1.0, 0.75, 0.75),
            }]
        );
        let base = crate::content::fixture();
        let slab = base.default_state("fixture:slab(fixture:stone)").unwrap();
        assert_eq!(
            base.state(slab).collision,
            [BlockBox {
                min: Vec3::ZERO,
                max: Vec3::new(1.0, 0.5, 1.0),
            }]
        );
        let stone = base.default_state("fixture:stone").unwrap();
        assert_eq!(base.state(stone).collision, [BlockBox::FULL]);
    }

    #[test]
    fn surface_details_have_no_placement_item_and_cannot_hold_up_other_blocks() {
        let [model, block] = [
            ("models/mark.json5", "{ collision: [], faces: [] }"),
            (
                "blocks/mark.json5",
                r#"{ model: "mark", surface_detail: true, replaceable: true, item: false, fluid_room: 1, support: { solid: true } }"#,
            ),
        ];
        let with_item = content(&[
            model,
            block,
            ("items/token.json5", r#"{ texture: "a", block: "mark" }"#),
        ]);
        assert!(
            errors(&with_item).contains("can't place a surface detail"),
            "{}",
            errors(&with_item)
        );
        let base = content(&[
            model,
            block,
            (
                "blocks/other.json5",
                r#"{ model: "quad", textures: { all: "a" }, support: "mark" }"#,
            ),
        ]);
        assert!(base.errors.is_empty(), "{}", errors(&base));
        let other = base.default_state("test:other").unwrap();
        let mark = base.default_state("test:mark").unwrap();
        assert!(!base.supports(other, mark));
    }

    #[test]
    fn only_replaceable_details_without_boxes_can_skip_targeting() {
        let base = crate::content::fixture();
        let trace = base.default_state("fixture:trace").unwrap();
        let state = base.state(trace);
        assert!(
            state.surface_detail
                && state.replaceable
                && state.collision.is_empty()
                && state.target.is_empty()
        );
        assert!(base.roll_drops(trace, &mut 0).is_empty());
        for settings in [
            "item: false, fluid_room: 1",
            "item: false, fluid_room: 0.5, support: { solid: true }",
            "fluid_room: 1, support: { solid: true }",
            r#"item: false, fluid_room: 1, support: { solid: true }, drops: [{ item: "token" }]"#,
        ] {
            let block = format!(
                r#"{{ model: "detail", surface_detail: true, replaceable: true, {settings} }}"#
            );
            let bad = content(&[
                ("models/detail.json5", "{ collision: [], faces: [] }"),
                ("blocks/detail.json5", &block),
                ("items/token.json5", r#"{ texture: "a" }"#),
            ]);
            assert!(
                errors(&bad).contains("`surface_detail: true`"),
                "{}",
                errors(&bad)
            );
        }
        for (model, block) in [
            ("collision: []", r#"model: "detail""#),
            (
                r#"collision: [], occludes: ["up"]"#,
                r#"model: "detail", replaceable: true"#,
            ),
            (
                "collision: []",
                r#"model: "detail", replaceable: true, block_entity: {}"#,
            ),
            (
                "collision: []",
                r#"model: "detail", replaceable: true, script: "react""#,
            ),
            (
                "collision: [{ from: [0,0,0], to: [1,1,1] }]",
                r#"model: "detail", replaceable: true"#,
            ),
            (
                "collision: [], target: [{ from: [0,0,0], to: [1,1,1] }]",
                r#"model: "detail", replaceable: true"#,
            ),
            (
                "collision: []",
                r#"replaceable: true, parts: [{ model: "detail", next: { down: { block: "detail" } } }]"#,
            ),
        ] {
            let content = content(&[
                ("models/detail.json5", &format!("{{ {model}, faces: [] }}")),
                (
                    "blocks/detail.json5",
                    &format!(
                        "{{ {block}, surface_detail: true, item: false, fluid_room: 1, support: {{ solid: true }} }}"
                    ),
                ),
            ]);
            assert!(
                errors(&content).contains("`surface_detail: true`"),
                "{}",
                errors(&content)
            );
        }
    }

    /// The crosshair picks a model's `target` boxes, turned with the
    /// block, or else its collision boxes, or else the whole block; a
    /// fluid nothing. An empty `target` is an error.
    #[test]
    fn target_is_given_or_the_collision_or_the_whole_block() {
        let content = content(&[
            (
                "models/sprout.json5",
                r#"{ collision: [], target: [{ from: [0.25, 0, 0.25], to: [0.75, 0.5, 0.75] }], faces: [] }"#,
            ),
            (
                "models/post.json5",
                r#"{ collision: [{ from: [0.25, 0, 0.25], to: [0.75, 1, 0.75] }], faces: [] }"#,
            ),
            ("models/ghost.json5", r#"{ collision: [], faces: [] }"#),
            ("models/empty.json5", r#"{ target: [], faces: [] }"#),
            ("blocks/sprout.json5", r#"{ model: "sprout" }"#),
            (
                "blocks/hanging_sprout.json5",
                r#"{ model: "sprout", rotate: [180, 0, 0] }"#,
            ),
            ("blocks/post.json5", r#"{ model: "post" }"#),
            ("blocks/ghost.json5", r#"{ model: "ghost" }"#),
        ]);
        let target = |id: &str| {
            let state = content.default_state(&format!("test:{id}")).unwrap();
            content.state(state).target.clone()
        };
        let sprout = BlockBox {
            min: Vec3::new(0.25, 0.0, 0.25),
            max: Vec3::new(0.75, 0.5, 0.75),
        };
        assert_eq!(target("sprout"), [sprout]);
        assert_eq!(
            target("hanging_sprout"),
            [BlockBox {
                min: Vec3::new(0.25, 0.5, 0.25),
                max: Vec3::new(0.75, 1.0, 0.75),
            }]
        );
        assert_eq!(
            target("post"),
            [BlockBox {
                max: Vec3::new(0.75, 1.0, 0.75),
                ..sprout
            }]
        );
        assert_eq!(target("ghost"), [BlockBox::FULL]);
        assert!(
            errors(&content).contains("`target` is empty"),
            "{}",
            errors(&content)
        );
        let base = crate::content::fixture();
        let water = base.default_state("fixture:water").unwrap();
        assert_eq!(base.state(water).target, []);
        assert_eq!(base.state(crate::content::BlockState::AIR).target, []);
        // The fixture's plants are picked by a box smaller than their
        // block.
        let tuft = base.state(base.default_state("fixture:tuft").unwrap());
        assert!(tuft.collision.is_empty());
        assert_eq!(
            tuft.target,
            [BlockBox {
                min: Vec3::new(0.125, 0.0, 0.125),
                max: Vec3::splat(0.875),
            }]
        );
        // The mushroom's is as low as it is.
        let mushroom = base.state(base.default_state("fixture:mushroom").unwrap());
        assert_eq!(mushroom.target[0].max.y, 0.6875);
    }

    /// Air and blocks marked `replaceable` (the fixture's plants) are
    /// replaced by placing; other blocks aren't. (Fluids sit beside a
    /// voxel's block, which is air where there's only fluid.)
    #[test]
    fn replaceable_blocks_are_air_fluids_and_those_marked() {
        let base = crate::content::fixture();
        let replaceable = |id: &str| base.state(base.default_state(id).unwrap()).replaceable;
        assert!(base.state(crate::content::BlockState::AIR).replaceable);
        for id in [
            "tuft",
            "daisy",
            "bluebell",
            "tulip",
            "fern",
            "dead_bush",
            "mushroom",
        ] {
            assert!(replaceable(&format!("fixture:{id}")), "{id}");
        }
        for id in ["stone", "slab(stone)", "soil", "glass", "pipe", "water"] {
            assert!(
                !replaceable(&crate::content::qualify(id, "fixture").unwrap()),
                "{id}"
            );
        }
    }

    #[test]
    fn rotations_are_exact_quarter_turns() {
        let turn = rotation([90, 0, 0]).unwrap();
        assert_eq!(turn * Vec3::Y, Vec3::Z);
        assert_eq!(rotation([0, 90, 0]).unwrap() * Vec3::Z, Vec3::X);
        assert_eq!(rotation([0, 0, 90]).unwrap() * Vec3::X, Vec3::Y);
        assert_eq!(rotation([0, 0, -90]).unwrap() * Vec3::Y, Vec3::X);
        // X first, then Z: Y goes to Z, which Z leaves alone.
        assert_eq!(rotation([90, 0, 90]).unwrap() * Vec3::Y, Vec3::Z);
        assert_eq!(rotation([0, 360, 0]).unwrap(), Mat3::IDENTITY);
        assert!(rotation([45, 0, 0]).is_err());
    }

    /// A slab with a step on its north half, as stairs are.
    const STEP: &str = r#"{ boxes: [
        { from: [0, 0, 0], to: [1, 0.5, 1] },
        { from: [0, 0.5, 0], to: [1, 1, 0.5] },
    ] }"#;

    /// A model made of boxes has each box's faces but where another box
    /// covers them, culled on the block's edge and not inside it; it
    /// covers the sides its boxes fill, and bumps into its boxes.
    #[test]
    fn boxes_make_their_faces_but_where_they_touch() {
        let content = content(&[
            ("models/step.json5", STEP),
            (
                "blocks/step.json5",
                r#"{ model: "step", textures: { all: "a" } }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{}", errors(&content));
        let model = &content.models["test:step"];
        // The slab's six faces, its top only south of the step; the
        // step's five, its bottom on the slab.
        assert_eq!(model.faces.len(), 11);
        let inside: Vec<_> = model.faces.iter().filter(|f| f.cull.is_none()).collect();
        assert_eq!(
            inside.len(),
            2,
            "the slab's open top and the step's south face"
        );
        for face in &inside {
            let at = face.vertices[0].pos;
            assert!(at.y == 0.5 || at.z == 0.5, "{at}");
        }
        let top = model
            .faces
            .iter()
            .find(|f| f.normal == Vec3::Y && f.cull.is_none())
            .unwrap();
        assert!(
            top.vertices.iter().all(|v| v.pos.z >= 0.5),
            "south of the step"
        );
        assert_eq!(model.occludes, [Direction::Down, Direction::North]);
        let block = content.state(content.default_state("test:step").unwrap());
        assert_eq!(block.collision.len(), 2);
        assert!(block.occludes(Direction::North) && !block.occludes(Direction::East));
    }

    /// A model of boxes shows the part of its texture a full block's
    /// face would where each face is, however the block turns it, and
    /// each face takes the slot of the side it faces once turned, so a
    /// turned stair lines up with the blocks beside it.
    #[test]
    fn turned_boxes_keep_their_textures_lined_up() {
        let content = content(&[
            ("models/step.json5", STEP),
            (
                "blocks/step.json5",
                r#"{ model: "step", textures: { all: "a", north: "b" },
                     properties: { turn: ["0", "90", "180", "x"] },
                     variants: [
                         { when: { turn: "90" }, rotate: [0, 90, 0] },
                         { when: { turn: "180" }, rotate: [0, 180, 0] },
                         { when: { turn: "x" }, rotate: [90, 0, 0] },
                     ] }"#,
            ),
        ]);
        assert!(content.errors.is_empty(), "{}", errors(&content));
        let b = content.texture("test:b").unwrap();
        for turn in ["0", "90", "180", "x"] {
            let state = content.block_state("test:step", &[("turn", turn)]).unwrap();
            let state = content.state(state);
            for face in &state.faces {
                let side = Direction::from_normal(face.normal.as_ivec3()).unwrap();
                for vertex in &face.vertices {
                    assert_eq!(vertex.uv, uv_at(side, vertex.pos), "{turn}: {side:?}");
                }
                assert_eq!(
                    face.layer == b,
                    side == Direction::North,
                    "{turn}: {side:?}"
                );
            }
            assert_eq!(state.parts[0].rotate, [0; 3], "nothing left to turn");
        }
        // Turned a quarter, the step is on the west half.
        let west = content.block_state("test:step", &[("turn", "90")]).unwrap();
        let state = content.state(west);
        assert!(state.occludes(Direction::West) && !state.occludes(Direction::North));
        assert!(state.collision.contains(&BlockBox {
            min: Vec3::new(0.0, 0.5, 0.0),
            max: Vec3::new(0.5, 1.0, 1.0),
        }));
    }

    #[test]
    fn a_model_of_boxes_is_checked() {
        for (model, error) in [
            (
                r#"{ boxes: [{ from: [0, 0, 0], to: [1, 1, 1] }], faces: [{ texture: "all",
                   vertices: [{ pos: [0, 0, 0], uv: [0, 0] }, { pos: [1, 0, 0], uv: [0, 0] },
                   { pos: [1, 1, 0], uv: [0, 0] }] }] }"#,
                "`faces` or `boxes`, not both",
            ),
            (
                r#"{ boxes: [{ from: [0, 0, 0], to: [1, 1, 1] }], occludes: ["up"] }"#,
                "leave out `occludes`",
            ),
            (
                r#"{ boxes: [{ from: [0, 0, 0], to: [1, 1, 1] }], slots: { all: null } }"#,
                "it has none for `up`",
            ),
            (r#"{ boxes: [] }"#, "`boxes` is empty"),
            (
                r#"{ boxes: [{ from: [0, 0, 0], to: [1, 0, 1] }] }"#,
                "box 1: it's flat",
            ),
        ] {
            let content = content(&[("models/m.json5", model)]);
            assert_eq!(content.errors.len(), 1, "{model}");
            assert!(content.errors[0].contains(error), "{}", content.errors[0]);
        }
    }
}
