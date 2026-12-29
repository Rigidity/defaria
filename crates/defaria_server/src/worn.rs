//! Putting things on and taking them off, as players ask
//! ([`ClientMessage::Wear`]) or by using what's in their hand (right click,
//! [`UseStep::Wear`]), on what they carry and wear now: all of a change or
//! nothing, and they're told why not. The rules, and what gear does, are
//! `defaria_core::worn`. In creative there's always one of anything to put on.

use bevy::{ecs::query::QueryData, prelude::*};

use crate::{
    inventory::PreviouslyCarried,
    server::{Connection, ReceiveSystems},
    stats::Dead,
};
use defaria_core::{
    content::{Content, GameSound},
    effect::SoundAt,
    game_mode::GameMode,
    hotbar::{ActiveSlot, HOTBAR_SLOTS, Hotbar, SlotEdit, held},
    inventory::{Inventory, ItemStack},
    net::{Bind, ClientMessage, ServerMessage},
    physics::Body,
    use_action::{UseAction, UseStep},
    worn::{self, Refused, WearChange, Worn},
};

/// How far above a player's feet putting something on is heard from, in
/// blocks.
const CHEST: f32 = 1.2;

pub struct WornPlugin;

impl Plugin for WornPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Worn>()
            .add_message::<SoundAt>()
            .add_systems(PreUpdate, wear_as_asked.after(ReceiveSystems))
            .add_systems(Update, wear_whats_in_hand.in_set(UseStep::Wear));
    }
}

/// Who's changing what they wear, and what of theirs it changes.
#[derive(QueryData)]
#[query_data(mutable)]
struct Wearer {
    inventory: &'static mut Inventory,
    worn: &'static mut Worn,
    mode: Option<&'static GameMode>,
    carried: Option<&'static mut PreviouslyCarried>,
    body: Option<&'static Body>,
}

impl WearerItem<'_, '_> {
    /// Makes `change`, if it can be, with its sound where they are.
    fn make(
        &mut self,
        content: &Content,
        change: &WearChange,
        sounds: &mut MessageWriter<SoundAt>,
    ) -> Result<(), Refused> {
        let mut given = None;
        if let WearChange::PutOn { stack, .. } = change
            && self.mode.is_some_and(|mode| mode.is_creative())
            && self.inventory.count_kind(stack) == 0
            && content.wear(stack.item).is_some()
        {
            let mut with = self.inventory.clone();
            with.add(content, ItemStack::one(stack.item));
            given = Some(with);
        }
        let carried = given.as_ref().unwrap_or(&self.inventory);
        let (after, now) = worn::change(content, carried, &self.worn, change)?;
        // What came off takes no hotbar slot: it's not new.
        if let Some(carried) = &mut self.carried {
            for stack in self.worn.0.values() {
                carried.had(stack.item);
            }
        }
        *self.inventory = after;
        *self.worn = now;
        if let Some(body) = self.body {
            let at = body.position + bevy::math::DVec3::Y * f64::from(CHEST);
            sounds.write_batch(SoundAt::game(content, GameSound::Wear, at));
        }
        Ok(())
    }
}

/// Shows a player a notice, if there's something to say: with a screen open
/// too, which covers the chat.
fn say(connection: &mut Connection, notice: Option<(String, String)>) {
    if let Some((heading, title)) = notice {
        connection.send(ServerMessage::Notice {
            heading,
            title,
            // What's to be put down now, not what was before.
            replaces: true,
        });
    }
}

fn wear_as_asked(
    content: Res<Content>,
    mut sounds: MessageWriter<SoundAt>,
    mut players: Query<(&mut Connection, Wearer, Option<&mut Hotbar>), Without<Dead>>,
) {
    for (mut connection, mut wearer, mut hotbar) in &mut players {
        // Once a frame at most, however many they ask for.
        let mut why = None;
        for message in connection.inbox() {
            let ClientMessage::Wear(change) = message else {
                continue;
            };
            let bound = match change {
                WearChange::TakeOff { slot, bind } => bind.zip(wearer.worn.0.get(slot).cloned()),
                WearChange::PutOn { .. } => None,
            };
            if bound
                .as_ref()
                .is_some_and(|(bind, _)| bind.slot >= HOTBAR_SLOTS)
            {
                continue;
            }
            match wearer.make(&content, change, &mut sounds) {
                Ok(()) => {
                    if let Some((Bind { slot, saw }, stack)) = bound
                        && let Some(hotbar) = &mut hotbar
                    {
                        let mut slots = [None; HOTBAR_SLOTS];
                        slots[slot] = Some(SlotEdit {
                            saw,
                            item: Some(stack.item),
                            copy: stack.data.copy,
                        });
                        let edited = hotbar.edited(&slots);
                        hotbar.set_if_neq(edited);
                    }
                }
                Err(refused) => why = refused.notice(&content).or(why),
            }
        }
        say(&mut connection, why);
    }
}

/// Using something to wear puts it on, and says what it does: it goes from
/// their hand, with no screen to show where. Shift passes the use on.
fn wear_whats_in_hand(
    content: Res<Content>,
    mut sounds: MessageWriter<SoundAt>,
    mut players: Query<
        (
            &mut UseAction,
            &Hotbar,
            &ActiveSlot,
            Wearer,
            Option<&mut Connection>,
        ),
        Without<Dead>,
    >,
) {
    for (mut action, hotbar, active, mut wearer, connection) in &mut players {
        if action.pending().is_none_or(|using| using.sneak) {
            continue;
        }
        let mode = wearer.mode.copied().unwrap_or_default();
        let Some(held) = held(hotbar, *active, Some(&wearer.inventory), mode) else {
            continue;
        };
        if content.wear(held.item).is_none() {
            continue;
        }
        action.claim();
        let mut stack = ItemStack::one(held.item);
        stack.data.copy = held.copy;
        // Of one that isn't told apart, any: as it is where it's carried.
        if stack.data.copy.is_none()
            && let Some(there) = wearer.inventory.latest(held.item)
        {
            stack = there.clone();
        }
        let change = WearChange::PutOn { stack, slot: None };
        let notice = match wearer.make(&content, &change, &mut sounds) {
            Ok(()) => (content.wear_text(held.item)).zip(content.item_full_name(held.item)),
            Err(refused) => refused.notice(&content),
        };
        if let Some(mut connection) = connection {
            say(&mut connection, notice);
        }
    }
}

#[cfg(test)]
mod tests;
