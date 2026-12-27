//! A wrench panel grants edits only on the particular machine opened,
//! while the player still has a wrench in hand and is within reach.
use super::*;
use crate::wrench::is_wrench;
use defaria_core::{content::BlockState, machine::sides::Sides, player::Eyes};

pub(crate) struct OpenSides {
    pub pos: IVec3,
    pub entity: Entity,
    pub last: Option<(BlockState, Sides)>,
}

impl OpenSides {
    fn valid(
        &self,
        index: &BlockEntities,
        content: &Content,
        eyes: Vec3,
        hotbar: &Hotbar,
        active: ActiveSlot,
    ) -> bool {
        let min = self.pos.as_vec3();
        index.get(self.pos) == Some(self.entity)
            && eyes.distance(eyes.clamp(min, min + Vec3::ONE)) <= content.player_rules().reach
            && is_wrench(content, hotbar, active)
    }
}

pub(super) fn apply(
    players: Query<(&Connection, Eyes, &Hotbar, &ActiveSlot)>,
    content: Res<Content>,
    voxels: Voxels,
    index: Res<BlockEntities>,
    mut settings: Query<&mut Sides>,
) {
    for (connection, eyes, hotbar, active) in &players {
        let Some(open) = &connection.sides else {
            continue;
        };
        if !open.valid(
            &index,
            &content,
            eyes.transform().translation,
            hotbar,
            *active,
        ) {
            continue;
        }
        let Some(machine) = voxels
            .get(open.pos)
            .and_then(|state| content.machine(state))
        else {
            continue;
        };
        let Ok(mut sides) = settings.get_mut(open.entity) else {
            continue;
        };
        for request in &connection.inbox {
            match *request {
                ClientMessage::CloseScreen(pos) if pos == open.pos => break,
                ClientMessage::SetSide { pos, change } if pos == open.pos => {
                    let mut next = sides.clone();
                    match change {
                        Some(change) => {
                            next.set(machine, change);
                        }
                        None => next = Sides::default(),
                    }
                    sides.set_if_neq(next);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn send(
    mut players: Query<(&mut Connection, Eyes, &Hotbar, &ActiveSlot)>,
    content: Res<Content>,
    voxels: Voxels,
    index: Res<BlockEntities>,
    settings: Query<&Sides>,
) {
    for (mut connection, eyes, hotbar, active) in &mut players {
        let Some(open) = &mut connection.sides else {
            continue;
        };
        if open.valid(
            &index,
            &content,
            eyes.transform().translation,
            hotbar,
            *active,
        ) && let Some(state) = voxels.get(open.pos)
            && let Ok(sides) = settings.get(open.entity)
        {
            if !open
                .last
                .as_ref()
                .is_some_and(|(old, last)| *old == state && last == sides)
            {
                open.last = Some((state, sides.clone()));
                connection.send(ServerMessage::Sides {
                    state,
                    settings: sides.clone(),
                });
            }
        } else {
            connection.close_screen();
        }
    }
}
