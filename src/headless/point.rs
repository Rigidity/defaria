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
    /// it, or has it in it; of several an item's slot, and then the first. `place: label` looks only
    /// in the node with that `Name`, if there is one: an item's name may have
    /// a colon in it too. What's scrolled out of sight doesn't
    /// count. Without any, it's what there is instead.
    pub fn find(&self, label: &str) -> Result<Vec2, Vec<String>> {
        let place = |place: &str| self.names.iter().any(|name| name.as_str() == place);
        let (place, label) = match label.split_once(": ") {
            Some((in_it, label)) if place(in_it) => (Some(in_it), label),
            _ => (None, label),
        };
        let label = label.to_lowercase();
        let seen: Vec<(String, bool, Vec2)> = (self.nodes.iter())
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
                let slot = said.0.is_none();
                let says = match said {
                    (Some(text), _) => text.0.clone(),
                    (None, slot) => (self.content.as_ref()?).item_full_name(slot?.item?)?,
                };
                (seen && there).then_some((says, slot, middle))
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
        // Of those that say it as well, a slot, which does more than the name
        // beside it, and then the first from the top left.
        (seen.iter())
            .filter_map(|(says, slot, at)| {
                Some(((how_well(says)?, !slot, at.y as i32, at.x as i32), *at))
            })
            .min_by_key(|&(order, _)| order)
            .map(|(_, at)| at)
            .ok_or_else(|| seen.into_iter().map(|(says, ..)| says).collect())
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

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use defaria_core::content::{ItemState, fixture};

    fn at(y: f32) -> impl Bundle {
        let node = ComputedNode {
            size: Vec2::splat(10.0),
            ..default()
        };
        let middle = UiGlobalTransform::from_translation(Vec2::new(5.0, y));
        (node, middle, InheritedVisibility::VISIBLE)
    }

    fn find(world: &mut World, label: &'static str) -> Option<f32> {
        let found = world.run_system_once(move |labels: Labels| labels.find(label));
        found.unwrap().ok().map(|at| at.y)
    }

    /// What says just the words is before what starts with them or has them
    /// in it, wherever they are, and then it's the first from the top.
    /// What's hidden or scrolled away isn't there.
    #[test]
    fn the_closest_words_are_found() {
        let mut world = World::new();
        let says = |words: &str, y| (Text::new(words), at(y));
        world.spawn(says("An Axe", 10.0));
        world.spawn(says("Axe head", 20.0));
        world.spawn(says("axe", 40.0));
        world.spawn(says("Axe", 30.0));
        assert_eq!(find(&mut world, "Axe"), Some(30.0));
        assert_eq!(find(&mut world, "axe h"), Some(20.0));
        assert_eq!(find(&mut world, "an a"), Some(10.0));
        assert_eq!(find(&mut world, "pick"), None);
        let gone = world.spawn(says("Pick", 50.0)).id();
        assert_eq!(find(&mut world, "pick"), Some(50.0));
        world.entity_mut(gone).insert(CalculatedClip::FullyClipped);
        assert_eq!(find(&mut world, "pick"), None);
        world
            .entity_mut(gone)
            .remove::<CalculatedClip>()
            .insert(InheritedVisibility::HIDDEN);
        assert_eq!(find(&mut world, "pick"), None);
    }

    /// Words before a colon are a place only where something has that name:
    /// the full name of an item has a colon in it as well.
    #[test]
    fn a_place_is_told_from_a_name_with_a_colon() {
        let mut world = World::new();
        world.insert_resource(fixture().clone());
        let pickaxe = fixture().item("fixture:pickaxe").unwrap();
        let of = |wood| {
            let values = [("head", "fixture:stone"), ("handle", wood)];
            let item: ItemState = pickaxe.state(&values).unwrap();
            ItemSlot::item(item)
        };
        world.spawn((of("fixture:birch"), at(10.0)));
        world.spawn((of("fixture:oak"), at(20.0)));
        // Its name over it isn't what's pointed at.
        world.spawn((Text::new("Stone Pickaxe (Handle: Oak)"), at(15.0)));
        world
            .spawn((Name::new("Page"), at(0.0)))
            .with_child((of("fixture:oak"), at(30.0)));
        let oak = "Stone Pickaxe (Handle: Oak)";
        assert_eq!(find(&mut world, oak), Some(20.0));
        let on_page = "Page: Stone Pickaxe (Handle: Oak)";
        assert_eq!(find(&mut world, on_page), Some(30.0));
        assert_eq!(
            find(&mut world, "Page: Stone Pickaxe (Handle: Birch)"),
            None
        );
    }
}
