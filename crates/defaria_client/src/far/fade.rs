//! Fading between levels of detail: where finer land comes in over
//! coarser (a chunk over a tile's eighth, a finer tile over a coarser
//! one's, a tile sent again over the old one), the finer fades in and the
//! coarser out over [`FADE_SECONDS`], as a dither: each covers the pixels
//! the other leaves, by the same pattern, so there's never a gap nor both
//! drawn. The shader reads where a mesh is in its fade from its
//! [`MeshTag`] (see `voxel.wesl`), and only the fading copies of the
//! materials dither, so it costs a tag and a material swapped on each mesh
//! fading, and nothing once they're done.

use bevy::{mesh::MeshTag, prelude::*};

use crate::voxel_material::{BlockMaterial, VoxelMaterial};

/// How long finer land takes to fade in over coarser.
pub const FADE_SECONDS: f32 = 0.5;

/// The tag bit saying a mesh fades out rather than in.
pub const FADING_OUT: u32 = 1 << 8;

/// An entity whose meshes (its own and its descendants') are fading in or
/// out, since `start` (in `Time` seconds). Fading out, it's hidden at the
/// end, or with `despawn`, despawned.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    pub start: f32,
    pub out: bool,
    pub despawn: bool,
}

/// A chunk that's faded in once: it doesn't again when it's meshed again.
#[derive(Component, Debug, Clone, Copy)]
pub struct FadedIn;

/// The tag for a mesh `progress` (0 to 1) through its fade, in or `out`:
/// the progress in the low 8 bits, never 0 (no fade), and [`FADING_OUT`].
pub fn tag(progress: f32, out: bool) -> u32 {
    let step = (progress.clamp(0.0, 1.0) * 254.0).round() as u32 + 1;
    step | if out { FADING_OUT } else { 0 }
}

/// Whether a pixel with dither threshold `threshold` (0 to 1) is drawn
/// for a mesh tagged `tag`: as the shader decides. Fading in, the pixels
/// under its progress; fading out, the rest, so a mesh fading in and one
/// fading out at the same progress draw every pixel once.
pub fn drawn(tag: u32, threshold: f32) -> bool {
    if tag & 255 == 0 {
        return true;
    }
    let progress = ((tag & 255) - 1) as f32 / 254.0;
    let out = tag & FADING_OUT != 0;
    (threshold < progress) != out
}

/// Tags each fading entity's meshes with where they are in it, drawn with
/// the fading copies of their materials meanwhile (see
/// `VoxelMaterial::fading`), and ends fades that are done: the tags go,
/// the materials go back, and what faded out is hidden (or despawned).
/// A descendant fading on its own (a tile's eighth, a tile replaced) is
/// left to its own fade.
pub fn advance_fades(
    mut commands: Commands,
    time: Res<Time>,
    fades: Query<(Entity, &Fade)>,
    caves: Query<(), With<crate::net::UnderTheLand>>,
    children: Query<&Children>,
    meshes: Query<&MeshMaterial3d<VoxelMaterial>>,
    block: Option<Res<BlockMaterial>>,
    mut visibility: Query<&mut Visibility>,
) {
    let now = time.elapsed_secs();
    for (entity, fade) in &fades {
        let progress = (now - fade.start) / FADE_SECONDS;
        let done = progress >= 1.0;
        for mesh in own(entity, &children, &fades) {
            let Ok(material) = meshes.get(mesh) else {
                continue;
            };
            let mut mesh = commands.entity(mesh);
            // Fades temporarily share the tag with cave geometry.
            let mut bits = if done { 0 } else { tag(progress, fade.out) };
            if caves.contains(entity) {
                bits |= crate::fog::CAVE;
            }
            if bits == 0 {
                mesh.remove::<MeshTag>();
            } else {
                mesh.insert(MeshTag::new(bits));
            }
            if let Some(swapped) = block.as_ref().and_then(|b| b.swapped(&material.0, !done)) {
                mesh.insert(MeshMaterial3d(swapped));
            }
        }
        if done {
            commands.entity(entity).remove::<Fade>();
            if fade.out && fade.despawn {
                commands.entity(entity).despawn();
            } else if fade.out
                && let Ok(mut visibility) = visibility.get_mut(entity)
            {
                *visibility = Visibility::Hidden;
            }
        }
    }
}

/// `entity` and its descendants but those under (and including) another
/// entity fading on its own.
fn own<T: Component>(
    entity: Entity,
    children: &Query<&Children>,
    fading: &Query<(Entity, &T)>,
) -> Vec<Entity> {
    let mut own = vec![entity];
    let mut next = 0;
    while next < own.len() {
        let at = own[next];
        next += 1;
        for &child in children.get(at).into_iter().flatten() {
            if !fading.contains(child) {
                own.push(child);
            }
        }
    }
    own
}

/// Stops `entity` fading, its meshes drawn whole (tags removed, their
/// materials back).
pub fn stop_fading(
    commands: &mut Commands,
    entity: Entity,
    children: &Query<&Children>,
    meshes: &Query<&MeshMaterial3d<VoxelMaterial>>,
    block: &BlockMaterial,
) {
    commands.entity(entity).remove::<Fade>();
    for mesh in std::iter::once(entity).chain(children.iter_descendants(entity)) {
        let mut commands = commands.entity(mesh);
        commands.remove::<MeshTag>();
        if let Some(plain) = meshes
            .get(mesh)
            .ok()
            .and_then(|m| block.swapped(&m.0, false))
        {
            commands.insert(MeshMaterial3d(plain));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mesh fading in and one fading out at the same point draw every
    /// pixel exactly once, whatever the threshold; at the start the one
    /// fading in draws nothing, at the end everything.
    #[test]
    fn fading_in_and_out_cover_each_pixel_once() {
        for step in 0..=20 {
            let progress = step as f32 / 20.0;
            let (fading_in, fading_out) = (tag(progress, false), tag(progress, true));
            for t in 0..16 {
                let threshold = (t as f32 + 0.5) / 16.0;
                assert!(
                    drawn(fading_in, threshold) != drawn(fading_out, threshold),
                    "{progress} {threshold}"
                );
            }
        }
        let thresholds = (0..16).map(|t| (t as f32 + 0.5) / 16.0);
        assert!(thresholds.clone().all(|t| !drawn(tag(0.0, false), t)));
        assert!(thresholds.clone().all(|t| drawn(tag(1.0, false), t)));
        assert!(thresholds.clone().all(|t| drawn(tag(0.0, true), t)));
        assert!(thresholds.clone().all(|t| drawn(0, t)));
    }

    /// A fade tags its meshes, its descendants' too, as it goes; at the end
    /// the tags go, and one fading out is hidden.
    #[test]
    fn fades_tag_meshes_and_end() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(100),
            ))
            .add_systems(Update, advance_fades);
        app.update();
        let piece = app
            .world_mut()
            .spawn((
                Fade {
                    start: 0.0,
                    out: true,
                    despawn: false,
                },
                Visibility::Inherited,
            ))
            .id();
        let mesh = app
            .world_mut()
            .spawn((MeshMaterial3d::<VoxelMaterial>::default(), ChildOf(piece)))
            .id();
        app.update();
        app.update();
        let cave = app
            .world_mut()
            .spawn((
                crate::net::UnderTheLand,
                MeshMaterial3d::<VoxelMaterial>::default(),
                Fade {
                    start: 0.0,
                    out: false,
                    despawn: false,
                },
            ))
            .id();
        app.update();
        assert_ne!(
            app.world().get::<MeshTag>(cave).unwrap().value & crate::fog::CAVE,
            0
        );
        let tagged = app.world().get::<MeshTag>(mesh).expect("tagged").value;
        assert!(tagged & FADING_OUT != 0 && tagged & 255 > 1);
        for _ in 0..(FADE_SECONDS * 10.0) as usize + 2 {
            app.update();
        }
        assert!(app.world().get::<MeshTag>(mesh).is_none());
        assert_eq!(
            app.world().get::<MeshTag>(cave).unwrap().value,
            crate::fog::CAVE
        );
        assert!(app.world().get::<Fade>(piece).is_none());
        assert_eq!(
            *app.world().get::<Visibility>(piece).unwrap(),
            Visibility::Hidden
        );
    }
}
