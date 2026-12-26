//! The local player's own hand in first person, and what it holds. The
//! hand and arm are the boxes the planet's player gives them
//! (`hand.look` in `players/`, `content::HandLook`), a block in hand is a
//! small copy of its model, and an item its tile extruded a pixel deep,
//! held by the end nearest its bottom left corner, where a tool's handle
//! is, or by its bottom if it stands `upright_in_hand` ([`mesh`]).
//!
//! The hand is where the view is ([`HandOf`] an [`EyeView`]) but not its
//! child: its transforms are from the eyes, and it's drawn from them
//! ([`material`]), so it stays put on screen as the view turns, bobs and
//! moves, however far out in the world that is. The [`Hand`] is the arm,
//! and the [`Wrist`] under it the hand itself and what it holds, which
//! turns further than the arm as it swings. It's drawn small and close,
//! everything within [`MAX_REACH`] of the eyes, which is inside the
//! player's own body: the body keeps walls and ceilings at least that far
//! away, so the hand never reaches into one, with no pass of its own to
//! draw it in. (Flying through blocks, it's inside them anyway.) What's
//! behind the eyes, the end of the arm, may be further: it's never seen.
//!
//! It's lit as other things that aren't chunks are ([`lit_color`]): by
//! the light where the eyes are, and at least by the light the held item
//! gives off, so a torch in hand lights the hand in a cave.
//!
//! Mining swings it, once a hit: over and over while the button's held,
//! and once a click, each swing as long as the time between hits
//! (`tool_heat::pace`). A tool held to the block (`ToolStats::steady`, a
//! drill) shakes there instead. One that heats up shakes and glows as its
//! look says (`content::HeatLook`). Using (right click) swings it once. The
//! rest pose and the swing are [`POSE`]'s, to retune together.

pub mod material;
pub mod mesh;

use std::f32::consts::{FRAC_PI_4, PI};

use bevy::{
    camera::visibility::NoFrustumCulling,
    light::{NotShadowCaster, NotShadowReceiver},
    prelude::*,
};

use material::HandMaterial;
use mesh::Handle;

use crate::{fly_camera::EyeView, lighting::lit_color, voxel_material::BlockTiles};
use defaria_core::{
    content::{Content, ItemState},
    game_mode::GameMode,
    hotbar::{ActiveSlot, Hotbar, held_item, item_light},
    inventory::Inventory,
    light::{ChunkLight, Light, SKY, SkyLight},
    mining::Mining,
    player::LocalPlayer,
    tool_heat::{ToolHeats, pace},
    use_action::HoldingUse,
    world::{ChunkCoord, ChunkMap},
};

/// Where the hand rests and how it swings: every number of its look, in
/// one place to retune by eye. Positions are in blocks from the eyes:
/// x right, y up, z back (the view looks down −Z). Everything stays
/// within [`MAX_REACH`] of the eyes, swing included (a test checks), so
/// it's inside the body whichever way the player looks: scale the whole
/// pose up or down together, which looks the same from the eyes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandPose {
    /// Where the hand's grip (the middle of the fist) rests.
    pub rest: Vec3,
    /// How the hand and arm are turned at rest: yaw, pitch and roll, in
    /// radians.
    pub rest_turn: Vec3,
    /// Where the hand turns against the arm, from the grip, in pixels of a
    /// held item.
    pub wrist: Vec3,
    /// How big a held item's tile is drawn, in blocks across. The hand's
    /// own boxes are in sixteenths of it.
    pub item_size: f32,
    /// How far up an item is held, from the end of its handle, of its
    /// length.
    pub item_grip: f32,
    /// How far above the middle of the grip one that lies on the hand is,
    /// in its pixels.
    pub item_rest: f32,
    /// How far an item's front is turned forward from facing the player,
    /// and how far its top then leans forward and in towards the middle of
    /// the screen, in radians.
    pub item_facing: f32,
    pub item_lean: Vec2,
    /// How big a held block is drawn, in blocks across, where its middle
    /// is from the grip, and how far it's turned.
    pub block_size: f32,
    pub block_offset: Vec3,
    pub block_turn: f32,
    /// Of the room a small block leaves in a full one's, how much is under
    /// it, and how much further back than the middle it is.
    pub block_lift: f32,
    pub block_back: f32,
    /// How long a swing from using something takes, in seconds. (Mining's
    /// take as long as the tool's hits.)
    pub swing_seconds: f32,
    /// How far the swing reaches at its deepest, and how far it tips the
    /// arm forward and turns it inward, in radians.
    pub swing_reach: Vec3,
    pub swing_tip: f32,
    pub swing_twist: f32,
    /// How much further than the arm it tips and turns the hand.
    pub wrist_tip: f32,
    pub wrist_twist: f32,
    /// Where a tool held to the block is, from rest, and how far it's
    /// tipped forward, in radians.
    pub steady_reach: Vec3,
    pub steady_tip: f32,
    /// How far it shakes each way, if it doesn't heat up; one that does,
    /// so many times that (`HeatLook::shake`).
    pub shake: f32,
}

/// The furthest any of the hand in front of the eyes may reach from them,
/// in blocks: less than the body's least room around them, above the eyes
/// when it stands (0.19) or swims flat (0.2), less a little for the view's
/// sway.
pub const MAX_REACH: f32 = 0.17;

/// The hand's pose.
pub const POSE: HandPose = HandPose {
    rest: Vec3::new(0.068, -0.052, -0.095),
    rest_turn: Vec3::new(0.42, 0.3, 0.0),
    wrist: Vec3::new(0.0, 0.0, 4.0),
    item_size: 0.0587,
    item_grip: 0.15,
    item_rest: 2.2,
    item_facing: 0.95,
    item_lean: Vec2::new(0.3, 0.1),
    block_size: 0.034,
    block_offset: Vec3::new(-0.004, 0.016, -0.012),
    block_turn: 0.35,
    block_lift: 0.35,
    block_back: 0.25,
    swing_seconds: 0.25,
    swing_reach: Vec3::new(-0.03, 0.004, -0.005),
    swing_tip: 0.2,
    swing_twist: 0.12,
    wrist_tip: 0.6,
    wrist_twist: 0.1,
    steady_reach: Vec3::new(-0.01, -0.001, 0.005),
    steady_tip: 0.04,
    shake: 0.00088,
};

pub struct HandPlugin;

impl Plugin for HandPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Hand>()
            .register_type::<Wrist>()
            .register_type::<HeldModel>()
            .register_type::<Swing>()
            .add_observer(give_the_view_a_hand)
            .add_systems(
                Update,
                (
                    (swing, start_swings).chain(),
                    (shape_the_hand, hold_the_item, show_the_hand).chain(),
                    light_the_hand,
                ),
            );
    }
}

/// The arm, with its [`Limb`] and the [`Wrist`] under it. Its transform,
/// and so its children's, is from the eyes of the view it's [`HandOf`], not
/// in the world.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
#[require(Transform, Visibility, Swing)]
pub struct Hand;

/// The [`EyeView`] a [`Hand`] is drawn in, and goes with.
#[derive(Component, Debug)]
#[relationship(relationship_target = ViewHand)]
pub struct HandOf(pub Entity);

/// The [`Hand`] drawn in an [`EyeView`].
#[derive(Component, Debug)]
#[relationship_target(relationship = HandOf, linked_spawn)]
pub struct ViewHand(Entity);

/// The hand, turning at the end of the arm: a child of the [`Hand`], with
/// its own [`Limb`] and the [`HeldModel`] under it.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
#[require(Transform, Visibility)]
pub struct Wrist;

/// The boxes of the arm or the hand, drawn: which of the look's.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum Limb {
    Arm,
    Hand,
}

/// What the hand holds, drawn: the item it was built for, if any, and
/// whether it's been built at all.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
pub struct HeldModel {
    pub item: Option<ItemState>,
    built: bool,
}

/// The hand's swing: how far through the current one it is, in seconds,
/// if it's swinging.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct Swing {
    pub elapsed: Option<f32>,
    /// How long the current one takes, in seconds.
    pub seconds: f32,
    /// Whether the use button was held last frame, to swing as it's
    /// pressed.
    pub using: bool,
    /// Seconds a tool held to the block still shakes for, unless it hits
    /// again, and how hard, of how hard one that doesn't heat up does.
    pub shaking: f32,
    pub shake: f32,
}

/// Gives the local player's view a hand, as the view is made.
fn give_the_view_a_hand(add: On<Add<EyeView>>, mut commands: Commands) {
    let part = || {
        (
            Transform::default(),
            Visibility::Hidden,
            NotShadowCaster,
            NotShadowReceiver,
            Pickable::IGNORE,
            // The camera would look for it in the world.
            NoFrustumCulling,
        )
    };
    let Posed { arm, wrist } = rest();
    commands.spawn((
        Name::new("Arm"),
        Hand,
        arm,
        HandOf(add.entity),
        children![
            (Name::new("Arm Boxes"), Limb::Arm, part()),
            (
                Name::new("Hand"),
                Wrist,
                wrist,
                children![
                    (Name::new("Hand Boxes"), Limb::Hand, part()),
                    (Name::new("Held Model"), HeldModel::default(), part()),
                ],
            ),
        ],
    ));
}

/// Where the arm is, from the eyes, and how the hand is turned at the end
/// of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Posed {
    pub arm: Transform,
    pub wrist: Transform,
}

/// The hand at rest.
fn rest() -> Posed {
    let [yaw, pitch, roll] = POSE.rest_turn.to_array();
    Posed {
        arm: Transform::from_translation(POSE.rest).with_rotation(Quat::from_euler(
            EulerRot::YXZ,
            yaw,
            pitch,
            roll,
        )),
        wrist: Transform::IDENTITY,
    }
}

/// The hand `t` of the way through a swing (0 to 1): out along
/// [`HandPose::swing_reach`] and tipped forward, the hand further than the
/// arm, deepest half way, and back.
pub fn swung(t: f32) -> Posed {
    let Posed { arm, .. } = rest();
    // Out quickly, back more slowly.
    let depth = (PI * t.clamp(0.0, 1.0).powf(0.7)).sin();
    let turned = |tip: f32, twist: f32| {
        Quat::from_rotation_x(-tip * depth) * Quat::from_rotation_y(twist * depth)
    };
    let bend = turned(POSE.wrist_tip, POSE.wrist_twist);
    // About the wrist, which stays where it is.
    let wrist = POSE.wrist * POSE.item_size / 16.0;
    Posed {
        arm: Transform {
            translation: arm.translation + POSE.swing_reach * depth,
            rotation: arm.rotation * turned(POSE.swing_tip, POSE.swing_twist),
            ..arm
        },
        wrist: Transform::from_translation(wrist - bend * wrist).with_rotation(bend),
    }
}

/// The hand holding a tool to the block, `now` seconds in: shaking, so
/// many times as `hard` as one that doesn't heat up.
pub fn held_to_it(hard: f32, now: f32) -> Posed {
    let Posed { arm, wrist } = rest();
    let jolt = Vec3::new((now * 97.0).sin(), (now * 83.0).cos(), (now * 131.0).sin());
    Posed {
        arm: Transform {
            translation: arm.translation + POSE.steady_reach + jolt * POSE.shake * hard,
            rotation: arm.rotation * Quat::from_rotation_x(-POSE.steady_tip),
            ..arm
        },
        wrist,
    }
}

/// Where a block held is, from the grip, if what's drawn of it goes `from`
/// one corner `to` the other (a full block from -0.5 to 0.5). A smaller one
/// is moved within the full block's room to lie on the hand, not where it
/// would in the world, out past the knuckles or down in the fist.
fn block_held(from: Vec3, to: Vec3) -> Transform {
    let size = to - from;
    let spare = Vec3::ONE - size;
    let middle = Vec3::new(
        0.0,
        -0.5 + size.y / 2.0 + spare.y * POSE.block_lift,
        spare.z * POSE.block_back,
    );
    let turn = Quat::from_rotation_y(POSE.block_turn);
    let moved = turn * (middle - (from + to) / 2.0) * POSE.block_size;
    Transform::from_translation(POSE.block_offset + moved)
        .with_rotation(turn)
        .with_scale(Vec3::splat(POSE.block_size))
}

/// Where an item held is, from the grip, if its handle is where `handle`
/// says ([`mesh::handle`]): the rising diagonal of its tile upright, or the
/// tile itself, its right side turned forward, and the middle of its handle
/// in the grip.
fn item_held(handle: Handle) -> Transform {
    let turn = Quat::from_rotation_z(POSE.item_lean.y)
        * Quat::from_rotation_x(-POSE.item_lean.x)
        * Quat::from_rotation_y(POSE.item_facing)
        * Quat::from_rotation_z(if handle.upright { 0.0 } else { FRAC_PI_4 });
    let along = match handle.rests {
        true => handle.end - POSE.item_rest,
        false => handle.end + POSE.item_grip * handle.length,
    };
    let grip = match handle.upright {
        true => Vec2::new(8.0 + handle.aside, along),
        false => Vec2::new(along + handle.aside, along - handle.aside),
    };
    let grip = grip / 16.0 - 0.5;
    let grip = grip.extend(0.0);
    Transform::from_translation(turn * -grip * POSE.item_size)
        .with_rotation(turn)
        .with_scale(Vec3::splat(POSE.item_size))
}

/// Swings the hand in time with the local player's hits (counted here as
/// the server counts them, [`Mining`]), and when it presses the use
/// button, if it isn't swinging already.
fn start_swings(
    time: Res<Time>,
    content: Res<Content>,
    mut players: Query<
        (
            &mut Mining,
            Option<&HoldingUse>,
            Option<(&Hotbar, &ActiveSlot)>,
            Option<&Inventory>,
            Option<&GameMode>,
            Option<&ToolHeats>,
        ),
        With<LocalPlayer>,
    >,
    mut hands: Query<(&mut Swing, &mut Transform, &Children), With<Hand>>,
    mut wrists: Query<&mut Transform, (With<Wrist>, Without<Hand>)>,
) {
    let Some((mut mining, using, hotbar, inventory, mode, heats)) = players.iter_mut().next()
    else {
        return;
    };
    let creative = mode.is_some_and(|mode| mode.is_creative());
    let mut now = *mining;
    let mut hit = None;
    let mut shakes = None;
    if now.strikes(time.delta_secs(), creative) {
        let mode = mode.copied().unwrap_or_default();
        let item = hotbar.and_then(|(hotbar, active)| held_item(hotbar, *active, inventory, mode));
        let steady = (item.and_then(|item| content.tool(item))).is_some_and(|tool| tool.steady);
        match pace(&content, item, heats, creative) {
            None => now.waits(),
            Some(pace) => {
                now.struck(pace.seconds);
                if steady {
                    let look = item.and_then(|item| content.heat_look(item));
                    let hard = look.map_or(1.0, |look| look.shake_at(pace.heat));
                    shakes = Some((pace.seconds, hard));
                } else {
                    // What's gone of the wait already, past the last one's
                    // end.
                    hit = Some((pace.seconds, (pace.seconds - now.wait).max(0.0)));
                }
            }
        }
    }
    mining.set_if_neq(now);
    let using = using.is_some_and(|using| using.0);
    for (mut swing, mut arm, children) in &mut hands {
        let mut pose = |posed: Posed| put(posed, &mut arm, children, &mut wrists);
        let pressed = using && !swing.using;
        swing.using = using;
        if let Some((seconds, hard)) = shakes {
            // Until the next, and a little more, so it goes on through.
            (swing.shaking, swing.shake) = (seconds + 0.05, hard);
            if swing.elapsed.is_none() {
                pose(held_to_it(swing.shake, time.elapsed_secs()));
            }
        }
        let used = (pressed && swing.elapsed.is_none()).then_some((POSE.swing_seconds, 0.0));
        let Some((seconds, elapsed)) = hit.or(used) else {
            continue;
        };
        swing.seconds = seconds;
        swing.elapsed = Some(elapsed);
        pose(swung(elapsed / seconds));
    }
}

/// Puts a hand in a pose: its arm, and the wrist among its `children`.
fn put(
    posed: Posed,
    arm: &mut Transform,
    children: &Children,
    wrists: &mut Query<&mut Transform, (With<Wrist>, Without<Hand>)>,
) {
    *arm = posed.arm;
    for child in children {
        if let Ok(mut wrist) = wrists.get_mut(*child) {
            *wrist = posed.wrist;
        }
    }
}

/// Moves each swing on, and puts the hand where it is in it, or holds it
/// to the block.
fn swing(
    time: Res<Time>,
    mut hands: Query<(&mut Swing, &mut Transform, &Children), With<Hand>>,
    mut wrists: Query<&mut Transform, (With<Wrist>, Without<Hand>)>,
) {
    for (mut swing, mut arm, children) in &mut hands {
        let mut pose = |posed: Posed| put(posed, &mut arm, children, &mut wrists);
        let Some(elapsed) = swing.elapsed else {
            if swing.shaking > 0.0 {
                swing.shaking -= time.delta_secs();
                pose(match swing.shaking > 0.0 {
                    true => held_to_it(swing.shake, time.elapsed_secs()),
                    false => rest(),
                });
            }
            continue;
        };
        let elapsed = elapsed + time.delta_secs();
        if elapsed >= swing.seconds {
            swing.elapsed = None;
            pose(rest());
        } else {
            swing.elapsed = Some(elapsed);
            pose(swung(elapsed / swing.seconds));
        }
    }
}

/// Builds the hand and arm from the boxes the planet's player gives them,
/// again when the content changes.
fn shape_the_hand(
    content: Res<Content>,
    limbs: Query<(Entity, Ref<Limb>, Option<&MeshMaterial3d<HandMaterial>>)>,
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<HandMaterial>>>,
) {
    let (Some(mut meshes), Some(mut materials)) = (meshes, materials) else {
        return;
    };
    for (entity, limb, material) in &limbs {
        if !(content.is_changed() || limb.is_added()) {
            continue;
        }
        let look = content.player_rules().hand.look.as_ref();
        let boxes = look.map_or(&[][..], |look| match *limb {
            Limb::Arm => &look.arm,
            Limb::Hand => &look.hand,
        });
        let mut limb = commands.entity(entity);
        if boxes.is_empty() {
            limb.remove::<Mesh3d>();
            continue;
        }
        limb.insert(Mesh3d(
            meshes.add(mesh::boxes(boxes, POSE.item_size / 16.0)),
        ));
        if material.is_none() {
            let material = HandMaterial::new(LinearRgba::WHITE, None, AlphaMode::Opaque);
            limb.insert(MeshMaterial3d(materials.add(material)));
        }
    }
}

/// Shows the hand and arm, or only while they hold nothing, if that's
/// their look.
fn show_the_hand(
    content: Res<Content>,
    held: Query<&Visibility, (With<HeldModel>, Without<Limb>)>,
    mut limbs: Query<&mut Visibility, With<Limb>>,
) {
    let look = content.player_rules().hand.look.as_ref();
    let holds = held.iter().any(|held| *held != Visibility::Hidden);
    let shown = look.is_some_and(|look| !(look.empty_only && holds));
    for mut visibility in &mut limbs {
        visibility.set_if_neq(match shown {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
    }
}

/// Builds the model of what the local player holds when that changes, or
/// the tiles it's made from do, and shows it or hides it.
fn hold_the_item(
    content: Res<Content>,
    tiles: Option<Res<BlockTiles>>,
    players: Query<
        (&Hotbar, &ActiveSlot, Option<&Inventory>, Option<&GameMode>),
        With<LocalPlayer>,
    >,
    mut held: Query<(
        Entity,
        &mut HeldModel,
        &mut Transform,
        &mut Visibility,
        Option<&MeshMaterial3d<HandMaterial>>,
    )>,
    mut commands: Commands,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<HandMaterial>>>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let Some((hotbar, active, inventory, mode)) = players.iter().next() else {
        return;
    };
    let item = held_item(
        hotbar,
        *active,
        inventory,
        mode.copied().unwrap_or_default(),
    );
    // Built again when the tiles are: new content, or its images reloaded.
    let rebuilt = content.is_changed() || tiles.as_ref().is_some_and(|tiles| tiles.is_changed());
    for (entity, mut model, mut transform, mut visibility, material) in &mut held {
        if model.built && model.item == item && !rebuilt {
            continue;
        }
        model.item = item;
        model.built = true;
        let built = item.and_then(|item| mesh::in_hand(&content, &tiles.as_ref()?.0, item));
        let Some((built, is_block)) = built else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        *transform = if is_block {
            let (from, to) = built.bounds();
            block_held(from, to)
        } else {
            let upright = item
                .and_then(|item| content.item_states.get(item.0 as usize))
                .is_some_and(|info| content.items[info.item].upright_in_hand);
            item_held(mesh::handle(&built.pixels, upright))
        };
        visibility.set_if_neq(Visibility::Inherited);
        let (Some(meshes), Some(materials), Some(images)) =
            (&mut meshes, &mut materials, &mut images)
        else {
            continue;
        };
        let texture = images.add(built.image());
        let tint = material
            .and_then(|material| materials.get(&material.0))
            .map_or(LinearRgba::WHITE, |material| material.tint);
        let alpha_mode = item.map_or(AlphaMode::Mask(0.5), |item| {
            mesh::alpha_mode(&content, item)
        });
        let handle = materials.add(HandMaterial::new(tint, Some(texture), alpha_mode));
        commands
            .entity(entity)
            .insert((Mesh3d(meshes.add(built.mesh)), MeshMaterial3d(handle)));
    }
}

/// Tints the hand by the light at the eyes: the brighter of the sky's
/// (coloured by the time of day) and the blocks', per channel, and at
/// least what the item in hand gives off. A tool that's hot glows, if its
/// look says so.
fn light_the_hand(
    content: Res<Content>,
    sky: Option<Res<SkyLight>>,
    map: Option<Res<ChunkMap>>,
    chunks: Query<&ChunkLight>,
    players: Query<
        (
            &Hotbar,
            &ActiveSlot,
            Option<&Inventory>,
            Option<&GameMode>,
            Option<&ToolHeats>,
        ),
        With<LocalPlayer>,
    >,
    views: Query<&GlobalTransform, With<EyeView>>,
    parts: Query<
        (&MeshMaterial3d<HandMaterial>, Has<HeldModel>),
        Or<(With<Limb>, With<HeldModel>)>,
    >,
    materials: Option<ResMut<Assets<HandMaterial>>>,
) {
    let (Some(map), Some(mut materials)) = (map, materials) else {
        return;
    };
    let Some(eyes) = views.iter().next() else {
        return;
    };
    let voxel = eyes.translation().floor().as_ivec3();
    let (coord, local) = ChunkCoord::split(voxel);
    let mut light = map
        .get(coord)
        .and_then(|chunk| chunks.get(chunk).ok())
        .map_or(Light::new(15, [0; 3]), |light| light.at(local));
    // What it glows, and how much of its colour that is.
    let mut glow = None;
    if let Some((hotbar, active, inventory, mode, heats)) = players.iter().next() {
        if let (Some(heats), Some(item)) = (heats, hotbar.item(*active)) {
            let heat = heats.of(item).heat;
            glow = (content.heat_look(item).and_then(|look| look.glow))
                .map(|(color, strength)| (color, heat * heat * strength));
        }
        let held = item_light(
            &content,
            hotbar,
            *active,
            inventory,
            mode.copied().unwrap_or_default(),
        );
        for (channel, level) in held.into_iter().enumerate() {
            let channel = channel + SKY + 1;
            if level > light.get(channel) {
                light.set(channel, level);
            }
        }
    }
    let sky = sky.map_or(Color::WHITE, |sky| sky.0).to_linear();
    let lit = lit_color(sky, light);
    let glowing = glow.map_or(lit, |(color, share)| lit.mix(&color, share));
    for (material, held) in &parts {
        let color = if held { glowing } else { lit }.to_linear();
        if let Some(mut material) = materials.get_mut(&material.0)
            && material.tint != color
        {
            material.tint = color;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{math::DVec3, time::TimeUpdateStrategy};

    use super::*;
    use defaria_core::{
        content::{MAX_SHAKE, fixture},
        player::{Look, local_player},
    };

    /// The hand's plugin, a local player holding stone in slot 1 in
    /// creative, its view, and tiles for every texture, a tenth of a
    /// second a frame.
    fn app() -> (App, Entity) {
        let content = fixture().clone();
        let tiles = BlockTiles(
            (0..content.textures.len())
                .map(|_| [200, 200, 200, 255].repeat((16 * 16) as usize))
                .collect(),
        );
        let mut hotbar = Hotbar::default();
        hotbar.assign(
            0,
            content
                .item("fixture:stone")
                .map(|item| item.default_state()),
        );
        hotbar.assign(
            1,
            content
                .item("fixture:pickaxe")
                .map(|item| item.default_state()),
        );
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .insert_resource(content)
            .insert_resource(tiles)
            .add_plugins(HandPlugin);
        let player = app
            .world_mut()
            .spawn((
                local_player(DVec3::ZERO, Look::default()),
                hotbar,
                ActiveSlot(0),
                GameMode::Creative,
                Mining::default(),
            ))
            .id();
        app.world_mut().spawn((EyeView, ChildOf(player)));
        app.update();
        app.update();
        (app, player)
    }

    fn held(app: &mut App) -> (Option<ItemState>, Visibility) {
        let mut models = app.world_mut().query::<(&HeldModel, &Visibility)>();
        let (model, visibility) = models.single(app.world()).unwrap();
        (model.item, *visibility)
    }

    fn swing(app: &mut App) -> Swing {
        let mut swings = app.world_mut().query::<&Swing>();
        *swings.single(app.world()).unwrap()
    }

    /// Where the hand and arm are.
    fn posed(app: &mut App) -> Posed {
        let mut arms = app.world_mut().query_filtered::<&Transform, With<Hand>>();
        let arm = *arms.single(app.world()).unwrap();
        let mut wrists = app.world_mut().query_filtered::<&Transform, With<Wrist>>();
        let wrist = *wrists.single(app.world()).unwrap();
        Posed { arm, wrist }
    }

    /// The view gets a hand, with the arm and the held model under it,
    /// which goes when the view does.
    #[test]
    fn the_view_gets_a_hand() {
        let (mut app, _) = app();
        let mut hands = app.world_mut().query::<(&Hand, &Children, &HandOf)>();
        let (_, children, view) = hands.single(app.world()).unwrap();
        assert!(app.world().get::<EyeView>(view.0).is_some());
        let limb = |children: &Children| {
            let mut limbs = children
                .iter()
                .filter_map(|child| app.world().get::<Limb>(child));
            limbs.next().copied()
        };
        assert_eq!(limb(children), Some(Limb::Arm));
        let wrist = children
            .iter()
            .find(|&child| app.world().get::<Wrist>(child).is_some());
        let children = app.world().get::<Children>(wrist.unwrap()).unwrap();
        assert_eq!(limb(children), Some(Limb::Hand));
        assert!(
            children
                .iter()
                .any(|child| app.world().get::<HeldModel>(child).is_some())
        );
        let view = view.0;
        app.world_mut().despawn(view);
        let mut parts = (app.world_mut())
            .query_filtered::<(), Or<(With<Hand>, With<Wrist>, With<Limb>, With<HeldModel>)>>();
        assert_eq!(parts.iter(app.world()).count(), 0);
    }

    /// The held model is the active slot's item, shown; an empty slot, or
    /// one the survival player has none of, shows nothing.
    #[test]
    fn the_hand_holds_the_active_item() {
        let (mut app, player) = app();
        let stone = fixture().item("fixture:stone").unwrap().default_state();
        assert_eq!(held(&mut app), (Some(stone), Visibility::Inherited));
        app.world_mut().get_mut::<ActiveSlot>(player).unwrap().0 = 1;
        app.update();
        let pickaxe = fixture().item("fixture:pickaxe").unwrap().default_state();
        assert_eq!(held(&mut app), (Some(pickaxe), Visibility::Inherited));
        app.world_mut().get_mut::<ActiveSlot>(player).unwrap().0 = 5;
        app.update();
        assert_eq!(held(&mut app), (None, Visibility::Hidden));
        // In survival with none in the inventory: an empty hand.
        app.world_mut().get_mut::<ActiveSlot>(player).unwrap().0 = 0;
        app.world_mut()
            .entity_mut(player)
            .insert((GameMode::Survival, Inventory::new()));
        app.update();
        assert_eq!(held(&mut app), (None, Visibility::Hidden));
    }

    /// A see-through block in hand is, and a solid one isn't.
    #[test]
    fn a_see_through_block_in_hand_is_see_through() {
        let (mut app, player) = app();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<HandMaterial>>()
            .init_resource::<Assets<Image>>();
        let mut held = |id: &str| {
            let mut hotbar = Hotbar::default();
            hotbar.assign(0, fixture().default_item(id));
            app.world_mut().entity_mut(player).insert(hotbar);
            app.update();
            let mut models =
                (app.world_mut()).query_filtered::<&MeshMaterial3d<_>, With<HeldModel>>();
            let material = &models.single(app.world()).unwrap().0;
            let materials = app.world().resource::<Assets<HandMaterial>>();
            let material = materials.get(material).unwrap();
            material.alpha_mode()
        };
        assert_eq!(held("fixture:glass"), AlphaMode::Blend);
        assert_eq!(held("fixture:planks"), AlphaMode::Mask(0.5));
    }

    /// Holding the mine button swings the hand once a hit, over and over; a
    /// click swings it once, even one made during a swing; a press of the
    /// use button swings it once; at rest it's at its rest pose.
    #[test]
    fn mining_and_using_swing_the_hand() {
        let (mut app, player) = app();
        app.world_mut()
            .entity_mut(player)
            .insert((GameMode::Survival, Inventory::new()));
        assert_eq!(swing(&mut app).elapsed, None);
        let hold = |app: &mut App, holding| {
            app.world_mut()
                .get_mut::<Mining>(player)
                .unwrap()
                .hold(holding);
        };
        // The swings begun in this many frames, a tenth of a second each.
        let starts = |app: &mut App, frames: usize| {
            let mut before = swing(app).elapsed;
            (0..frames)
                .filter(|_| {
                    app.update();
                    let now = swing(app).elapsed;
                    let started = now.is_some_and(|now| before.is_none_or(|before| now < before));
                    before = now;
                    started
                })
                .count()
        };
        hold(&mut app, true);
        // Two seconds of hits a quarter second apart, though frames don't
        // divide it.
        assert_eq!(starts(&mut app, 20), 8);
        hold(&mut app, false);
        assert_eq!(starts(&mut app, 10), 0);
        assert_eq!(swing(&mut app).elapsed, None);
        assert_eq!(posed(&mut app), rest());
        // Two clicks, the second during the first's swing.
        let mut swings = 0;
        for _ in 0..2 {
            hold(&mut app, true);
            swings += starts(&mut app, 1);
            hold(&mut app, false);
        }
        assert_eq!((swings, starts(&mut app, 10)), (1, 1));

        // Using: one swing, not more while it's held.
        app.world_mut().entity_mut(player).insert(HoldingUse(true));
        app.update();
        assert!(swing(&mut app).elapsed.is_some());
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(swing(&mut app).elapsed, None, "held, not pressed again");
    }

    /// A tool held to the block shakes there while it's at it, with no
    /// swing, and comes back to rest; not while it vents.
    #[test]
    fn a_steady_tool_shakes_instead() {
        use defaria_core::{testing::test_content, tool_heat::ToolHeats};
        let (mut app, player) = app();
        let content = test_content(&[(
            "items/borer.json5",
            r#"{ texture: "fixture:moss", tool: { kind: "pickaxe", damage: 0.1, interval: 0.1,
                 steady: true, heat: { heating: 0.2, cooling: 1, vent: 1,
                                       look: { shake: [0.5, 2.5] } } } }"#,
        )]);
        let borer = content.default_item("test:borer").unwrap();
        let mut inventory = Inventory::new();
        inventory.add(&content, defaria_core::inventory::ItemStack::one(borer));
        let mut hotbar = Hotbar::default();
        hotbar.assign(0, Some(borer));
        app.insert_resource(content.clone());
        app.world_mut().entity_mut(player).insert((
            GameMode::Survival,
            inventory,
            hotbar,
            ToolHeats::default(),
        ));
        let at_rest = |app: &mut App| {
            assert_eq!(swing(app).elapsed, None);
            posed(app) == rest()
        };
        let hold = |app: &mut App, holding| {
            let mut mining = app.world_mut().get_mut::<Mining>(player).unwrap();
            mining.hold(holding);
        };
        hold(&mut app, true);
        for _ in 0..10 {
            app.update();
            assert!(!at_rest(&mut app));
        }
        let mut heats = app.world_mut().get_mut::<ToolHeats>(player).unwrap();
        heats.add(&content, borer, 1.0);
        for _ in 0..3 {
            app.update();
        }
        assert!(at_rest(&mut app), "venting");
        // As hard as its look says, by how hot it is.
        for (heat, shake) in [(0.5, 1.5), (0.0, 0.5)] {
            let mut heats = ToolHeats::default();
            heats.add(&content, borer, heat);
            *app.world_mut().get_mut::<ToolHeats>(player).unwrap() = heats;
            for _ in 0..2 {
                app.update();
            }
            assert!(!at_rest(&mut app));
            assert!((swing(&mut app).shake - shake).abs() < 1e-6, "{heat}");
        }
        hold(&mut app, false);
        for _ in 0..3 {
            app.update();
        }
        assert!(at_rest(&mut app), "let go");
    }

    /// The hand and arm show as the planet's player's look has them: with
    /// whatever's in hand, only with nothing, or never.
    #[test]
    fn the_hand_shows_as_its_look_says() {
        use defaria_core::testing::test_content;
        let shown = |look: &str, slot: usize| {
            let (mut app, player) = app();
            let patch = format!("{{ hand: {{ look: {look} }} }}");
            app.insert_resource(test_content(&[(
                "patches/fixture/players/human.json5",
                &patch,
            )]));
            app.world_mut().get_mut::<ActiveSlot>(player).unwrap().0 = slot;
            app.update();
            let mut limbs = app.world_mut().query_filtered::<&Visibility, With<Limb>>();
            let shown: Vec<bool> = limbs
                .iter(app.world())
                .map(|&visibility| visibility != Visibility::Hidden)
                .collect();
            assert_eq!(shown.len(), 2);
            assert_eq!(shown[0], shown[1]);
            shown[0]
        };
        let (holding, empty) = (0, 5);
        let look = "{ hand: [], empty_only: false }";
        assert_eq!([holding, empty].map(|slot| shown(look, slot)), [true; 2]);
        let look = "{ hand: [], empty_only: true }";
        assert_eq!(
            [holding, empty].map(|slot| shown(look, slot)),
            [false, true]
        );
        assert_eq!([holding, empty].map(|slot| shown("null", slot)), [false; 2]);
    }

    /// The hand and arm are built of their look's boxes, and again when the
    /// content changes.
    #[test]
    fn the_hand_is_built_of_its_boxes() {
        use defaria_core::testing::test_content;
        let (mut app, _) = app();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<HandMaterial>>();
        let mut corners = |hand: &str| {
            let patch = format!("{{ hand: {{ look: {{ hand: [{hand}], arm: [] }} }} }}");
            app.insert_resource(test_content(&[(
                "patches/fixture/players/human.json5",
                &patch,
            )]));
            app.update();
            let mut limbs = app.world_mut().query::<(&Limb, Option<&Mesh3d>)>();
            let meshes = app.world().resource::<Assets<Mesh>>();
            let [arm, hand] = [Limb::Arm, Limb::Hand].map(|limb| {
                let mut limbs = limbs.iter(app.world());
                let (_, mesh) = limbs.find(|(other, _)| **other == limb).unwrap();
                mesh.map_or(0, |mesh| meshes.get(&mesh.0).unwrap().count_vertices())
            });
            assert_eq!(arm, 0, "the arm has no boxes");
            hand
        };
        let piece = r##"{ from: [0, 0, 0], to: [1, 1, 1], color: "#ffffff" }"##;
        assert_eq!(corners(piece), 24);
        assert_eq!(corners(&format!("{piece}, {piece}")), 48);
        assert_eq!(corners(""), 0);
    }

    /// Whatever boxes a mod gives the hand and arm, and whatever they
    /// hold, all of it in front of the eyes stays within [`MAX_REACH`] of
    /// them all through a swing, and that's inside the body standing and
    /// swimming flat.
    #[test]
    fn the_hand_stays_inside_the_body() {
        use defaria_core::{
            content::HAND_ROOM,
            player::{EYE_HEIGHT, SIZE, SWIM},
        };
        let room = (SIZE.y - EYE_HEIGHT)
            .min(SWIM.pose_height - SWIM.pose_eye_height)
            .min(SIZE.x / 2.0) as f32;
        assert!(MAX_REACH < room, "{MAX_REACH} against {room}");
        // The long edges of a box, a step at a time.
        let edges = |from: Vec3, to: Vec3| {
            (0..4).flat_map(move |i| {
                let x = if i & 1 == 0 { from.x } else { to.x };
                let y = if i & 2 == 0 { from.y } else { to.y };
                (0..=64).map(move |step| Vec3::new(x, y, from.z.lerp(to.z, step as f32 / 64.0)))
            })
        };
        let (least, most) = HAND_ROOM;
        let pixels = Transform::from_scale(Vec3::splat(POSE.item_size / 16.0));
        let half = Vec3::splat(0.5);
        // The hand and what it holds, which turn at the wrist.
        let mut held: Vec<Vec3> = [
            (pixels, least, most),
            (block_held(-half, half), -half, half),
        ]
        .into_iter()
        .flat_map(|(part, from, to)| edges(from, to).map(move |at| part.transform_point(at)))
        .collect();
        // An item can fill its tile between any two lines across its
        // handle, the first of them the end of it.
        for (from, to) in (0..=30).flat_map(|from| (from..=30).map(move |to| (from, to))) {
            if from % 2 != 0 || to % 2 != 0 {
                continue;
            }
            for (upright, rests) in [(false, false), (true, false), (true, true)] {
                let line = |(x, y)| if upright { 2 * y } else { x + y };
                let corners = (0..17 * 17)
                    .map(|i| (i % 17, i / 17))
                    .filter(|&at| (from..=to + 2).contains(&line(at)))
                    .flat_map(|(x, y)| [-0.5, 0.5].map(|z| Vec3::new(x as f32, y as f32, z)))
                    .map(|at| (at - Vec3::new(8.0, 8.0, 0.0)) / 16.0);
                let most = match upright {
                    true => mesh::MOST_ASIDE_UPRIGHT,
                    false => mesh::MOST_ASIDE,
                };
                for aside in [-most, 0.0, most] {
                    let item = item_held(Handle {
                        upright,
                        rests,
                        end: from as f32 / 2.0,
                        length: (to - from) as f32 / 2.0 + 1.0,
                        aside,
                    });
                    held.extend(corners.clone().map(|at| item.transform_point(at)));
                }
            }
        }
        let mut furthest: f32 = 0.0;
        let mut reach = |at: Vec3| {
            if at.z < 0.0 {
                furthest = furthest.max(at.length());
            }
        };
        let swings = (0..=100).map(|step| swung(step as f32 / 100.0));
        let shakes = (0..=100).map(|step| held_to_it(MAX_SHAKE, step as f32 / 60.0));
        for Posed { arm, wrist } in swings.chain(shakes) {
            for at in edges(least, most) {
                reach(arm.transform_point(pixels.transform_point(at)));
            }
            for &at in &held {
                reach(arm.transform_point(wrist.transform_point(at)));
            }
        }
        assert!(furthest <= MAX_REACH, "reaches {furthest}");
    }

    /// The swing starts and ends at rest, reaches out in the middle, and
    /// turns the hand about the wrist, which stays at the end of the arm.
    #[test]
    fn a_swing_goes_out_and_back() {
        let near = |a: Transform, b: Transform| {
            a.translation.distance(b.translation) < 1e-6
                && a.rotation.angle_between(b.rotation) < 1e-3
        };
        let rest = rest();
        for end in [swung(0.0), swung(1.0)] {
            assert!(
                near(end.arm, rest.arm) && near(end.wrist, rest.wrist),
                "{end:?}"
            );
        }
        let middle = swung(0.4);
        assert!(middle.arm.translation.distance(rest.arm.translation) > 0.01);
        assert!(middle.arm.rotation.angle_between(rest.arm.rotation) > 0.1);
        assert!(middle.wrist.rotation.angle_between(rest.wrist.rotation) > 0.3);
        let wrist = POSE.wrist * POSE.item_size / 16.0;
        assert!(middle.wrist.transform_point(wrist).distance(wrist) < 1e-6);
    }

    /// The item in hand is held by the handle drawn on its own tile.
    #[test]
    fn the_held_item_is_held_by_its_own_handle() {
        let (mut app, player) = app();
        // A bar beside the diagonal, a pixel higher.
        let mut tile = vec![0; 16 * 16 * 4];
        for (x, up) in (2..14).map(|x| (x, x + 1)) {
            tile[((15 - up) * 16 + x) * 4 + 3] = 255;
        }
        let tiles = vec![tile; fixture().textures.len()];
        app.insert_resource(BlockTiles(tiles));
        app.world_mut().get_mut::<ActiveSlot>(player).unwrap().0 = 1;
        app.update();
        let mut models = app
            .world_mut()
            .query_filtered::<&Transform, With<HeldModel>>();
        let held = *models.single(app.world()).unwrap();
        let handle = Handle {
            upright: false,
            rests: false,
            end: 2.5,
            length: 12.0,
            aside: -0.5,
        };
        assert_eq!(held, item_held(handle));
        // A plant stands upright, held by its bottom.
        let tulip = fixture().item("fixture:tulip").unwrap().default_state();
        let mut hotbar = app.world_mut().get_mut::<Hotbar>(player).unwrap();
        hotbar.assign(1, Some(tulip));
        app.update();
        let handle = Handle {
            upright: true,
            rests: false,
            end: 3.0,
            length: 12.0,
            aside: -2.5,
        };
        assert_eq!(*models.single(app.world()).unwrap(), item_held(handle));
    }

    /// A block that fills only some of its cell is held within the room a
    /// full one is, wherever in the cell it's drawn, and lies on the hand.
    #[test]
    fn a_small_block_is_held_where_a_full_one_is() {
        let half = Vec3::splat(0.5);
        let full = block_held(-half, half);
        assert!(full.translation.distance(POSE.block_offset) < 1e-6);
        let into_full = full.to_matrix().inverse();
        for size in [
            Vec3::splat(0.25),
            Vec3::new(1.0, 0.2, 1.0),
            Vec3::new(1.0, 1.0, 0.5),
        ] {
            let places = [-half, half - size, -size / 2.0].map(|from| {
                let held = into_full * block_held(from, from + size).to_matrix();
                [from, from + size].map(|corner| held.transform_point3(corner))
            });
            for [from, to] in places {
                assert!(from.cmpge(-half - 1e-5).all() && to.cmple(half + 1e-5).all());
                assert!(from.distance(places[0][0]) < 1e-5, "{from}");
                assert!((from.x + to.x).abs() < 1e-5 && from.y < 0.0);
            }
        }
    }

    /// A tool is held near the end of its handle, wherever that is, its
    /// head above the hand and leaning forward, and its right side turned
    /// forward.
    #[test]
    fn a_tool_is_held_by_its_handle() {
        for (end, aside) in [(0.0, 0.0), (1.0, -0.5), (4.0, 0.75)] {
            let length = 12.0;
            let held = item_held(Handle {
                upright: false,
                rests: false,
                end,
                length,
                aside,
            });
            let along = |pixels: f32| {
                let at = Vec2::new(pixels + aside, pixels - aside) / 16.0 - 0.5;
                held.transform_point(at.extend(0.0))
            };
            assert!(along(end + POSE.item_grip * length).length() < 1e-6);
            let head = along(16.0);
            assert!(head.y > 0.5 * head.length() && head.z < 0.0, "{head}");
            // The side drawn on the right, an axe's blade, leads.
            let right = held.rotation * Vec3::new(1.0, -1.0, 0.0);
            assert!(right.z < 0.0, "{right}");
        }
    }

    /// What's in hand glows as its look says, the more the hotter, and
    /// only if it does; the arm never.
    #[test]
    fn a_hot_tool_glows_as_its_look_says() {
        use defaria_core::testing::test_content;

        let tint = |look: &str, heat: f32| {
            let content = test_content(&[(
                "items/borer.json5",
                &format!(
                    r#"{{ texture: "fixture:moss", tool: {{ kind: "pickaxe", damage: 0.1,
                         heat: {{ heating: 0.2, cooling: 1, vent: 1, look: {{ {look} }} }} }} }}"#
                ),
            )]);
            let borer = content.default_item("test:borer").unwrap();
            let (mut app, player) = app();
            app.init_resource::<ChunkMap>()
                .init_resource::<Assets<HandMaterial>>();
            let material = |app: &mut App| {
                let mut materials = (app.world_mut()).resource_mut::<Assets<HandMaterial>>();
                materials.add(HandMaterial::new(
                    LinearRgba::WHITE,
                    None,
                    AlphaMode::Opaque,
                ))
            };
            let (arm, held) = (material(&mut app), material(&mut app));
            let mut limbs = app.world_mut().query_filtered::<Entity, With<Limb>>();
            for limb in limbs.iter(app.world()).collect::<Vec<_>>() {
                (app.world_mut().entity_mut(limb)).insert(MeshMaterial3d(arm.clone()));
            }
            let mut models = app.world_mut().query_filtered::<Entity, With<HeldModel>>();
            let model = models.single(app.world()).unwrap();
            (app.world_mut().entity_mut(model)).insert(MeshMaterial3d(held.clone()));
            let mut hotbar = Hotbar::default();
            hotbar.assign(0, Some(borer));
            let mut heats = ToolHeats::default();
            heats.add(&content, borer, heat);
            app.world_mut().entity_mut(player).insert((hotbar, heats));
            app.insert_resource(content);
            app.update();
            let materials = app.world().resource::<Assets<HandMaterial>>();
            let color = |material| materials.get(material).unwrap().tint.to_vec4();
            assert!((color(&arm) - Vec4::ONE).length() < 1e-3);
            color(&held)
        };
        let glow = r##"glow: { color: "#0000ff", strength: 0.8 }"##;
        assert!((tint(glow, 0.0) - Vec4::ONE).length() < 1e-3);
        assert!((tint("", 0.5) - Vec4::ONE).length() < 1e-3);
        // A quarter of it at half as hot.
        let half = tint(glow, 0.5);
        let wanted = Vec4::new(0.8, 0.8, 1.0, 1.0);
        assert!((half - wanted).length() < 1e-3, "{half}");
    }

    /// The furthest the wrist is drawn from where its own pose has it, in
    /// pixels of a 2560 by 1440 screen, while the player at `feet` is
    /// `doing` something, in `frames` (in microseconds, over and over).
    fn furthest_off_screen_pose(feet: DVec3, frames: &[u64], doing: &str) -> f32 {
        use bevy::{math::Vec3Swizzles, transform::TransformPlugin};
        use defaria_core::player::{Player, tests::*};

        let top = feet.y as i32;
        let mut app = app(feet.as_ivec3(), FRAME, floor(top));
        app.add_plugins((
            TransformPlugin,
            crate::view_bob::ViewBobPlugin,
            crate::fly_camera::FlyCameraPlugin,
            HandPlugin,
        ))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<bevy::input::mouse::AccumulatedMouseMotion>();
        let player = spawn(&mut app, feet);
        app.world_mut().entity_mut(player).insert((
            Mining::default(),
            GameMode::Creative,
            Hotbar::default(),
            ActiveSlot(0),
        ));
        run(&mut app, 0.2);
        let (mut turning, mut keys) = (false, vec![]);
        match doing {
            "standing" => {}
            "turning" => turning = true,
            "walking" => keys = vec![KeyCode::KeyW],
            "walking and turning" => (turning, keys) = (true, vec![KeyCode::KeyW]),
            "sprinting" => keys = vec![KeyCode::KeyW, KeyCode::KeyF],
            "jumping" => (turning, keys) = (true, vec![KeyCode::KeyW, KeyCode::Space]),
            "flying" => {
                let mut state = app.world_mut().get_mut::<Player>(player).unwrap();
                state.flying = true;
                (turning, keys) = (true, vec![KeyCode::KeyD, KeyCode::KeyF]);
            }
            "swinging" => {
                let mut mining = app.world_mut().get_mut::<Mining>(player).unwrap();
                mining.hold(true);
                turning = true;
            }
            _ => panic!("doing {doing}"),
        }
        hold(&mut app, &keys);
        let mut wrists = app.world_mut().query_filtered::<Entity, With<Wrist>>();
        let wrist = wrists.single(app.world()).unwrap();
        let on_screen = |from_eyes: Vec3| {
            let across = 720.0 / (crate::fly_camera::FOV.to_radians() / 2.0).tan();
            from_eyes.xy() / -from_eyes.z * across
        };
        let mut furthest: f32 = 0.0;
        let mut elapsed = 0;
        for &frame in frames.iter().cycle() {
            if elapsed > 600_000 {
                break;
            }
            elapsed += frame;
            let step = Duration::from_micros(frame);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(step));
            if turning {
                let mut look = app.world_mut().get_mut::<Look>(player).unwrap();
                look.turn(0.9 * step.as_secs_f32(), 0.1 * step.as_secs_f32());
            }
            app.update();
            let Posed { arm, wrist: bent } = posed(&mut app);
            // What the shader takes to be from the eyes.
            let drawn = app.world().get::<GlobalTransform>(wrist).unwrap();
            let off = on_screen(drawn.translation()) - on_screen((arm * bent).translation);
            furthest = furthest.max(off.length());
        }
        furthest
    }

    /// However far out in the world the player is, whatever they do and
    /// however unevenly the frames come, the hand is drawn just where its
    /// pose puts it.
    #[test]
    fn the_hand_doesnt_jitter() {
        let uneven = [2100, 1900, 2500, 2000, 18_000, 2200, 45_000, 3000, 6900];
        let far_out = DVec3::new(20_008.5, 64.0, -9992.5);
        for doing in [
            "standing",
            "turning",
            "walking",
            "walking and turning",
            "sprinting",
            "jumping",
            "flying",
            "swinging",
        ] {
            let off = furthest_off_screen_pose(far_out, &uneven, doing);
            assert!(off < 0.01, "{doing}: {off} pixels off");
        }
    }
}
