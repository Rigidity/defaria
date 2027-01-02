//! The second click of a double click, which does nothing to what the first
//! one brought there: a page that opened, or what's under the trash panel once
//! that has closed. [`ignore_second_click`] puts something unseen over the
//! inventory for as long as one may come.

use bevy::prelude::*;

use crate::ui::{DRAG_DISTANCE, UiPointer, screen::CloseScreens, scroll::ScrollsFor};

pub struct SecondClickPlugin;

impl Plugin for SecondClickPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<SecondClick>()
            .add_systems(Update, let_clicks_through.in_set(CloseScreens));
    }
}

/// How long after the first click a second one is still part of a double
/// click, in seconds.
pub const DOUBLE_CLICK: f32 = 0.5;

/// Over the whole inventory, unseen, for as long as a second click may follow
/// the first, or one meant for what was there still be on its way.
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
pub struct SecondClick {
    timer: Timer,
    /// Only while the pointer stays where it was: moved, it's for something
    /// else.
    still: bool,
    at: Option<Vec2>,
}

/// Has a second click on the inventory `screen`, or one still on its way, do
/// nothing: what it was meant for has changed under it. With `still`, moving
/// the pointer away lets it through at once, as a page that opened has things
/// to click elsewhere. The wheel scrolls `scrolls` all the same.
pub fn ignore_second_click(
    commands: &mut Commands,
    screen: Entity,
    still: bool,
    scrolls: Option<Entity>,
) {
    let over = Node {
        position_type: PositionType::Absolute,
        width: percent(100),
        height: percent(100),
        ..default()
    };
    let timer = Timer::from_seconds(DOUBLE_CLICK, TimerMode::Once);
    // Over the hotbar too, as the panel was.
    let guard = SecondClick {
        timer,
        still,
        at: None,
    };
    let guard = (guard, over, GlobalZIndex(1));
    // The screen may have closed too: a player who dies has nothing left,
    // and gets the death screen.
    commands
        .entity(screen)
        .queue_silenced(move |mut screen: EntityWorldMut| {
            screen.with_children(|screen| {
                let mut guard = screen.spawn(guard);
                if let Some(scrolls) = scrolls {
                    guard.insert(ScrollsFor(scrolls));
                }
            });
        });
}

/// Whether each guard there is goes as the pointer moves, for the tests of
/// what puts them there.
#[cfg(test)]
pub fn guards(world: &mut World) -> Vec<bool> {
    let mut guards = world.query::<&SecondClick>();
    guards.iter(world).map(|guard| guard.still).collect()
}

fn let_clicks_through(
    time: Res<Time>,
    mut commands: Commands,
    pointer: UiPointer,
    mut guards: Query<(Entity, &mut SecondClick)>,
) {
    let now = pointer.position();
    for (entity, mut guard) in &mut guards {
        let from = guard.at.or(now);
        guard.at = from;
        // Before the pointer's first there, no click of its opened anything.
        let moved = (from.zip(now)).is_none_or(|(from, now)| from.distance(now) > DRAG_DISTANCE);
        if guard.timer.tick(time.delta()).is_finished() || (guard.still && moved) {
            commands.entity(entity).try_despawn();
        }
    }
}
