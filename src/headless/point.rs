//! Finding something on screen by what it says, for a script's `point`: the
//! middle of an item's slot, a button or any words, wherever a layout has
//! put them.

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    ui::{CalculatedClip, UiGlobalTransform},
};
use defaria_client::ui::ItemSlot;
use defaria_core::content::Content;

/// What's on screen and what it's called.
#[derive(SystemParam)]
pub struct Labels<'w, 's> {
    content: Option<Res<'w, Content>>,
    nodes: Query<
        'w,
        's,
        (
            Entity,
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static InheritedVisibility,
            Option<&'static CalculatedClip>,
            AnyOf<(&'static Text, &'static ItemSlot)>,
        ),
    >,
    names: Query<'w, 's, &'static Name>,
    parents: Query<'w, 's, &'static ChildOf>,
}

impl Labels<'_, '_> {
    /// Where the middle of what's called `label` is, in the frame's pixels.
    /// It's what says just that, whatever the case, or else what starts with
    /// it, or has it in it; the first of several. `place: label` looks only
    /// in the node with that `Name`. What's scrolled out of sight doesn't
    /// count. Without any, it's what there is instead.
    pub fn find(&self, label: &str) -> Result<Vec2, Vec<String>> {
        let (place, label) = match label.split_once(": ") {
            Some((place, label)) => (Some(place), label),
            None => (None, label),
        };
        let label = label.to_lowercase();
        let seen: Vec<(String, Vec2)> = (self.nodes.iter())
            .filter_map(|(entity, computed, transform, visible, clip, said)| {
                let middle = transform.translation;
                let seen = visible.get()
                    && computed.size.min_element() > 0.0
                    && clip.is_none_or(|clip| unclipped(clip, middle));
                let there = place.is_none_or(|place| {
                    (self.parents.iter_ancestors(entity)).any(|above| {
                        self.names
                            .get(above)
                            .is_ok_and(|name| name.as_str() == place)
                    })
                });
                let says = match said {
                    (Some(text), _) => text.0.clone(),
                    (None, slot) => (self.content.as_ref()?).item_full_name(slot?.item?)?,
                };
                (seen && there).then_some((says, middle))
            })
            .collect();
        let how_well = |says: &str| {
            let says = says.to_lowercase();
            match () {
                _ if says == label => Some(0),
                _ if says.starts_with(&label) => Some(1),
                _ if says.contains(&label) => Some(2),
                _ => None,
            }
        };
        // Of those that say it as well, the first from the top left.
        (seen.iter())
            .filter_map(|(says, at)| Some((how_well(says)?, at.y as i32, at.x as i32, *at)))
            .min_by_key(|&(well, y, x, _)| (well, y, x))
            .map(|(.., at)| at)
            .ok_or_else(|| seen.into_iter().map(|(says, _)| says).collect())
    }
}

/// Whether a point is inside everything that clips the node it's in.
fn unclipped(clip: &CalculatedClip, point: Vec2) -> bool {
    match clip {
        CalculatedClip::Rects(rects) => (rects.iter()).all(|clip| {
            let point = clip.world_to_clip_local.transform_point2(point);
            clip.rect.contains(point)
        }),
        CalculatedClip::FullyClipped => false,
    }
}
