//! The cables strung through the air between conduits that hold them (a
//! conduit's `spans`), such as power poles, as everyone sees them
//! ([`ServerMessage::Cables`]). `defaria_server`'s `network::spans` strings
//! them and its `server::cables` says where they are, and
//! `defaria_client`'s `cables` draws them.
//!
//! [`ServerMessage::Cables`]: crate::net::ServerMessage::Cables

use bevy::{math::DVec3, prelude::*};

use crate::{
    block_edit::{WorldRay, raycast},
    content::{BlockBox, BlockState, Content, Spans},
};

/// Why no cable can be strung between two conduits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refused {
    /// One of them holds no cables, or they're of networks that don't join.
    DontJoin,
    /// They're this far apart, and it only reaches so far.
    TooFar { apart: f32, reach: u32 },
    /// The one here holds as many as it can.
    Full { pos: IVec3, most: u32 },
    /// This block's in the way.
    InTheWay(IVec3, BlockState),
}

/// Whether a cable can be strung between two conduits, each where it is and
/// its state, which hold as many as `strung` says already. What `voxel`
/// doesn't know isn't known to be in the way.
pub fn can_string(
    content: &Content,
    voxel: impl Fn(IVec3) -> Option<BlockState>,
    strung: impl Fn(IVec3) -> usize,
    [(a, here), (b, there)]: [(IVec3, BlockState); 2],
) -> Result<(), Refused> {
    let (Some(one), Some(other)) = (content.conduit(here), content.conduit(there)) else {
        return Err(Refused::DontJoin);
    };
    let (Some(here), Some(there)) = (one.spans, other.spans) else {
        return Err(Refused::DontJoin);
    };
    if a == b || !one.joins(other) {
        return Err(Refused::DontJoin);
    }
    let (from, to) = (here.hangs_at(a), there.hangs_at(b));
    let apart = from.distance(to) as f32;
    let reach = here.reach_to(&there);
    if apart > reach as f32 {
        return Err(Refused::TooFar { apart, reach });
    }
    for (pos, Spans { most, .. }) in [(a, here), (b, there)] {
        if strung(pos) >= most as usize {
            return Err(Refused::Full { pos, most });
        }
    }
    match in_the_way(content, &voxel, (a, from), (b, to)) {
        Some(pos) => Err(Refused::InTheWay(
            pos,
            voxel(pos).unwrap_or(BlockState::AIR),
        )),
        None => Ok(()),
    }
}

/// What's in the way of a cable strung straight between the conduits at
/// `a` and `b`, which hang cables at `from` and `to`. What `voxel` doesn't
/// know isn't, nor what isn't a full, opaque block: cables go through
/// leaves and past slabs.
fn in_the_way(
    content: &Content,
    voxel: impl Fn(IVec3) -> Option<BlockState>,
    (a, from): (IVec3, DVec3),
    (b, to): (IVec3, DVec3),
) -> Option<IVec3> {
    let direction = Dir3::new((to - from).as_vec3()).ok()?;
    let solid = |pos: IVec3| {
        let solid = pos != a
            && pos != b
            && voxel(pos).is_some_and(|state| content.state(state).is_opaque());
        if solid { &[BlockBox::FULL][..] } else { &[] }
    };
    let ray = WorldRay::new(from, direction);
    raycast(ray, from.distance(to) as f32, solid).map(|hit| hit.block)
}

/// A cable between two conduits that hold them, with the states they're in:
/// one may be in land the client doesn't have.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Cable {
    pub ends: [(IVec3, BlockState); 2],
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::{block, slab},
        testing::test_content,
    };

    /// A cable between poles that differ goes only as far as both reach,
    /// holds as many as each does, and only joins what's of one network.
    #[test]
    fn poles_that_differ_reach_as_far_as_both_do() {
        let pole = |spans: &str, group: &str| {
            format!(
                r#"{{
                    name: "Pole", model: "fixture:cube", textures: {{ all: "fixture:crate_side" }},
                    properties: {{ connect: {{ connections: true }} }},
                    conduit: {{ network: "fixture:electric", capacity: 0, throughput: 100{group},
                               spans: {{ {spans}, texture: "fixture:crate_side" }} }},
                }}"#
            )
        };
        let files = [
            ("blocks/far.json5", pole("reach: 20, most: 5", "")),
            ("blocks/near.json5", pole("reach: 8, most: 2", "")),
            ("blocks/red.json5", pole("reach: 20", r#", group: "red""#)),
        ];
        let content = test_content(&files.each_ref().map(|(path, file)| (*path, &file[..])));
        let state = |id: &str| content.default_state(id).unwrap();
        let [far, near, red] = ["test:far", "test:near", "test:red"].map(state);
        let can = |strung: usize, apart: i32, a: BlockState, b: BlockState| {
            let ends = [(IVec3::ZERO, a), (IVec3::X * apart, b)];
            can_string(&content, |_| Some(BlockState::AIR), |_| strung, ends)
        };
        assert_eq!(can(0, 20, far, far), Ok(()));
        for (a, b) in [(far, near), (near, far)] {
            assert_eq!(can(1, 8, a, b), Ok(()));
            let too_far = Refused::TooFar {
                apart: 9.0,
                reach: 8,
            };
            assert_eq!(can(0, 9, a, b), Err(too_far));
            assert!(matches!(
                can(2, 8, a, b),
                Err(Refused::Full { most: 2, .. })
            ));
        }
        let stone = state("fixture:stone");
        for other in [red, stone] {
            assert_eq!(can(0, 8, far, other), Err(Refused::DontJoin));
        }
    }

    /// Only a full block that can't be seen through is in the way.
    #[test]
    fn cables_go_through_leaves_and_past_slabs() {
        let content = crate::content::fixture();
        let (pole, stone) = (block("power_pole"), block("stone"));
        let ends = [(IVec3::ZERO, pole), (IVec3::X * 6, pole)];
        let among = |state: BlockState| can_string(content, |_| Some(state), |_| 0, ends);
        for state in [
            block("leaves"),
            block("glass"),
            slab("slab(planks)", "bottom"),
            slab("slab(planks)", "top"),
        ] {
            assert_eq!(among(state), Ok(()), "{state:?}");
        }
        assert_eq!(among(stone), Err(Refused::InTheWay(IVec3::X, stone)));
    }
}
