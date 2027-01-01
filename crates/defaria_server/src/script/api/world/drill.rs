//! The only reach a machine gets beyond neighbouring blocks: a single
//! powered cut, down through clear air. The shaft itself is the cursor.
//! Recheck it on every attempt, even if another machine shares the shaft.

use super::*;
use defaria_core::content::{Drill, ItemState};

impl Call<'_, '_, '_> {
    pub(in crate::script::api) fn drill(
        &mut self,
        lua: &Lua,
        pos: IVec3,
        entity: Entity,
    ) -> mlua::Result<&'static str> {
        if !std::mem::take(&mut self.may_drill) {
            return Err(mlua::Error::runtime("use `drill` only once per `on_tick`"));
        }
        let Some((machine, drill)) = self
            .voxels
            .get(pos)
            .and_then(|state| self.content.machine(state))
            .and_then(|machine| Some((machine, machine.drill.as_ref()?)))
        else {
            return Err(mlua::Error::runtime("the machine has no `drill`"));
        };
        let Ok((Some(mut energy), _, Some(slots), ..)) = self.machines.get_mut(entity) else {
            return Err(mlua::Error::runtime(
                "the machine is missing its energy or slots",
            ));
        };
        if energy.stored < drill.energy {
            return Ok("power");
        }
        // Charge for the whole shaft before searching or moving anything.
        let width = 2 * drill.radius + 1;
        charge_steps(lua, (width * width * drill.depth) as u64)?;
        let (at, state, item) = match target(self.content, self.voxels, self.frozen, pos, drill) {
            Ok(target) => target,
            Err(reason) => return Ok(reason),
        };
        let stack = ItemStack::new(item, 1);
        let Some(mut output) = slots.filter_map_unchanged(|s| s.0.get_mut(drill.slots)) else {
            return Err(mlua::Error::runtime(
                "the drill is missing its output slot group",
            ));
        };
        if !self.content.slot_group_takes(machine, drill.slots, item)
            || output.room_for(self.content, &stack) == 0
        {
            return Ok("full");
        }
        // The chunk, slot and buffer are borrowed together. No script,
        // fallible call or deferred change between removal and payment.
        if !crate::mining::remove_mined(self.content, self.voxels, at, state, BlockState::AIR) {
            return Ok("unloaded");
        }
        let left = output.insert(self.content, stack);
        debug_assert!(left.is_none());
        energy.drain(drill.energy);
        if let Some(report) = self.report.as_deref_mut() {
            report.used += drill.energy;
        }
        self.effects.write(BlockEffect {
            pos: at,
            state,
            kind: BlockEffectKind::Broken,
        });
        self.drop_scheduled(at);
        Ok("mined")
    }
}

/// The shallowest accessible block, resolving ties north to south then
/// west to east. A blocked column never lets the bit reach through it.
fn target(
    content: &Content,
    voxels: &Voxels,
    frozen: Option<&FrozenChunks>,
    origin: IVec3,
    drill: &Drill,
) -> Result<(IVec3, BlockState, ItemState), &'static str> {
    // The shaft and a detail just above it need the same checks.
    let cell = |at| {
        let (coord, local) = ChunkCoord::split(at);
        let chunk = voxels
            .chunk(coord)
            .filter(|_| !frozen.is_some_and(|chunks| chunks.contains(coord.0)))?;
        Some((chunk, local))
    };
    let mut found = None;
    let mut nearest = drill.depth + 1;
    let mut blocked = false;
    let mut unloaded = false;
    for z in -drill.radius..=drill.radius {
        for x in -drill.radius..=drill.radius {
            'column: for depth in 1..nearest {
                let at = origin + IVec3::new(x, -depth, z);
                let Some((chunk, local)) = cell(at) else {
                    unloaded = true;
                    break;
                };
                if chunk.kept_at(local).is_some() || chunk.fluid_at(local).is_some() {
                    blocked = true;
                    break;
                }
                let VoxelBlock::One(state) = chunk.block_at(local) else {
                    blocked = true;
                    break;
                };
                if state.is_air() || content.state(state).surface_detail {
                    continue;
                }
                let Some(&item) = drill.targets.get(&state) else {
                    blocked = true;
                    break;
                };
                // Never undermine a wire, plant or other resting block.
                // Leave room for a neighbour in an unloaded chunk too.
                for neighbour in around(at) {
                    let Some(next) = voxels.get(neighbour) else {
                        unloaded = true;
                        break 'column;
                    };
                    // Above the first layer this mark can be level with
                    // the drill itself, outside the shaft we just checked.
                    if neighbour == at + IVec3::Y && content.state(next).surface_detail {
                        let Some((above, here)) = cell(neighbour) else {
                            unloaded = true;
                            break 'column;
                        };
                        if above.fluid_at(here).is_none() && above.kept_at(here).is_none() {
                            continue;
                        }
                    }
                    if content
                        .support_side(next)
                        .is_some_and(|side| neighbour + side.normal() == at)
                    {
                        blocked = true;
                        break 'column;
                    }
                }
                found = Some((at, state, item));
                nearest = depth;
                break;
            }
        }
    }
    found.ok_or(if unloaded {
        "unloaded"
    } else if blocked {
        "blocked"
    } else {
        "empty"
    })
}
