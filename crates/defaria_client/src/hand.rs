//! The local player's own hand in first person, and what it holds: a
//! placeholder arm (a plain box, until there's art for one), a block in
//! hand as a small copy of its model, and an item as its tile extruded a
//! pixel deep ([`mesh`]).
//!
//! The hand is a child of the [`EyeView`], so it turns and bobs with the
//! view. It's drawn small and close, everything within [`MAX_REACH`] of
//! the eyes, which is inside the player's own body: the body keeps walls
//! and ceilings at least that far away, so the hand never reaches into
//! one, with no pass of its own to draw it in. (Flying through blocks,
//! it's inside them anyway.)
//!
//! It's lit as other things that aren't chunks are ([`lit_color`]): by
//! the light where the eyes are, and at least by the light the held item
//! gives off, so a torch in hand lights the hand in a cave.
//!
//! Mining swings it, over and over while the button's held, and using
//! (right click) swings it once. The rest pose and the swing are
//! [`POSE`]'s, to retune together.

pub mod mesh;

use std::f32::consts::PI;

use bevy::{
    image::{ImageSampler, ImageSamplerDescriptor},
    light::{NotShadowCaster, NotShadowReceiver},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use crate::{fly_camera::EyeView, lighting::lit_color, voxel_material::BlockTiles};
use defaria_core::{
    content::{Content, ItemState},
    game_mode::{GameMode, has_one},
    hotbar::{ActiveSlot, Hotbar, item_light},
    inventory::Inventory,
    light::{ChunkLight, Light, SKY, SkyLight},
    mining::Mining,
    player::LocalPlayer,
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
    /// Where the hand (the end of the arm, where it holds things) rests.
    pub rest: Vec3,
    /// How it's turned at rest: yaw, pitch and roll, in radians.
    pub rest_turn: Vec3,
    /// The arm: how big, and where its middle is from the hand.
    pub arm_size: Vec3,
    pub arm_offset: Vec3,
    /// How big a held block or item is drawn, in blocks across.
    pub held_size: f32,
    /// Where it sits on the hand, and how it's turned there (yaw, pitch,
    /// roll), a block and an item each.
    pub block_offset: Vec3,
    pub block_turn: Vec3,
    pub item_offset: Vec3,
    pub item_turn: Vec3,
    /// How long a swing takes, in seconds.
    pub swing_seconds: f32,
    /// How far the swing reaches at its deepest, and how far it tips the
    /// hand forward and turns it inward, in radians.
    pub swing_reach: Vec3,
    pub swing_tip: f32,
    pub swing_twist: f32,
}

/// The furthest any of the hand may reach from the eyes, in blocks:
/// less than the body's least room around them, above the eyes when it
/// stands (0.18) or swims flat (0.2), less a little for the view's sway.
pub const MAX_REACH: f32 = 0.17;

/// The hand's look.
pub const POSE: HandPose = HandPose {
    rest: Vec3::new(0.06, -0.05, -0.1),
    rest_turn: Vec3::new(0.25, 0.1, 0.0),
    arm_size: Vec3::new(0.025, 0.025, 0.1),
    arm_offset: Vec3::new(0.0, -0.005, 0.05),
    held_size: 0.03,
    block_offset: Vec3::new(-0.0025, 0.0175, -0.01),
    block_turn: Vec3::new(0.7, 0.0, 0.0),
    item_offset: Vec3::new(-0.005, 0.0225, -0.0075),
    item_turn: Vec3::new(1.2, -0.15, 0.25),
    swing_seconds: 0.28,
    swing_reach: Vec3::new(-0.015, 0.0075, -0.0175),
    swing_tip: 0.65,
    swing_twist: 0.3,
};

/// The colour of the placeholder arm, before the light tints it.
const ARM_COLOR: Color = Color::srgb(0.78, 0.6, 0.48);

pub struct HandPlugin;

impl Plugin for HandPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Hand>()
            .register_type::<HeldModel>()
            .register_type::<Swing>()
            .add_observer(give_the_view_a_hand)
            .add_systems(
                Update,
                ((start_swings, swing).chain(), hold_the_item, light_the_hand),
            );
    }
}

/// The hand: a child of the [`EyeView`], with the arm and the
/// [`HeldModel`] under it.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
#[require(Transform, Visibility, Swing)]
pub struct Hand {
    /// The material the arm and what it holds are tinted through: the
    /// arm's, and the held model's, which has the model's texture.
    #[reflect(ignore)]
    arm: Option<Handle<StandardMaterial>>,
    #[reflect(ignore)]
    held: Option<Handle<StandardMaterial>>,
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
    /// Whether the use button was held last frame, to swing as it's
    /// pressed.
    pub using: bool,
}

/// Gives the local player's view a hand, as the view is made.
fn give_the_view_a_hand(
    add: On<Add<EyeView>>,
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let mut hand = Hand::default();
    let mut arm = commands.spawn((
        Name::new("Arm"),
        Transform::from_translation(POSE.arm_offset),
        NotShadowCaster,
        NotShadowReceiver,
        Pickable::IGNORE,
    ));
    if let (Some(mut meshes), Some(mut materials)) = (meshes, materials) {
        let material = materials.add(StandardMaterial {
            base_color: ARM_COLOR,
            unlit: true,
            // The fog's falloff (`fog`) tints StandardMaterial red up
            // close, and the hand is never far enough to fog.
            fog_enabled: false,
            ..default()
        });
        arm.insert((
            Mesh3d(meshes.add(mesh::cuboid(POSE.arm_size))),
            MeshMaterial3d(material.clone()),
        ));
        hand.arm = Some(material);
    }
    let arm = arm.id();
    let held = commands
        .spawn((
            Name::new("Held Model"),
            HeldModel::default(),
            Transform::default(),
            Visibility::Hidden,
            NotShadowCaster,
            NotShadowReceiver,
            Pickable::IGNORE,
        ))
        .id();
    commands
        .spawn((
            Name::new("Hand"),
            hand,
            rest_transform(),
            ChildOf(add.entity),
        ))
        .add_children(&[arm, held]);
}

/// The hand at rest.
fn rest_transform() -> Transform {
    let [yaw, pitch, roll] = POSE.rest_turn.to_array();
    Transform::from_translation(POSE.rest).with_rotation(Quat::from_euler(
        EulerRot::YXZ,
        yaw,
        pitch,
        roll,
    ))
}

/// The hand `t` of the way through a swing (0 to 1): out along
/// [`HandPose::swing_reach`] and tipped forward, deepest half way, and
/// back.
pub fn swung(t: f32) -> Transform {
    let rest = rest_transform();
    // Out quickly, back more slowly.
    let depth = (PI * t.clamp(0.0, 1.0).powf(0.7)).sin();
    let turn = Quat::from_rotation_x(-POSE.swing_tip * depth)
        * Quat::from_rotation_y(POSE.swing_twist * depth);
    Transform {
        translation: rest.translation + POSE.swing_reach * depth,
        rotation: rest.rotation * turn,
        ..rest
    }
}

/// Starts a swing when the local player mines (one after another while
/// the button's held) or presses the use button.
fn start_swings(
    players: Query<(&Mining, Option<&HoldingUse>), With<LocalPlayer>>,
    mut hands: Query<&mut Swing, With<Hand>>,
) {
    let Some((mining, using)) = players.iter().next() else {
        return;
    };
    let using = using.is_some_and(|using| using.0);
    for mut swing in &mut hands {
        let pressed = using && !swing.using;
        swing.using = using;
        if swing.elapsed.is_none() && (mining.holding || pressed) {
            swing.elapsed = Some(0.0);
        }
    }
}

/// Moves each swing on, and puts the hand where it is in it.
fn swing(time: Res<Time>, mut hands: Query<(&mut Swing, &mut Transform), With<Hand>>) {
    for (mut swing, mut transform) in &mut hands {
        let Some(elapsed) = swing.elapsed else {
            continue;
        };
        let elapsed = elapsed + time.delta_secs();
        let t = elapsed / POSE.swing_seconds;
        if t >= 1.0 {
            swing.elapsed = None;
            *transform = rest_transform();
        } else {
            swing.elapsed = Some(elapsed);
            *transform = swung(t);
        }
    }
}

/// The item the local player holds: the hotbar's active slot, if it has
/// one of it (a creative player has everything).
fn held_item(
    hotbar: &Hotbar,
    active: ActiveSlot,
    inventory: Option<&Inventory>,
    mode: GameMode,
) -> Option<ItemState> {
    hotbar
        .item(active)
        .filter(|&item| has_one(mode, inventory, item))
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
    mut hands: Query<&mut Hand>,
    mut held: Query<(
        Entity,
        &ChildOf,
        &mut HeldModel,
        &mut Transform,
        &mut Visibility,
        Option<&MeshMaterial3d<StandardMaterial>>,
    )>,
    mut commands: Commands,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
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
    for (entity, parent, mut model, mut transform, mut visibility, material) in &mut held {
        if model.built && model.item == item && !rebuilt {
            continue;
        }
        model.item = item;
        model.built = true;
        let built = item.and_then(|item| {
            let info = content.item_states.get(item.0 as usize)?;
            let tiles = &tiles.as_ref()?.0;
            if let Some(layer) = info.texture {
                let built = mesh::extruded(tiles.get(layer as usize)?)?;
                Some((built, false))
            } else {
                let block = info.block?;
                Some((mesh::block(&content.state(block).faces, tiles)?, true))
            }
        });
        let Some((built, is_block)) = built else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        let (offset, turn) = if is_block {
            (POSE.block_offset, POSE.block_turn)
        } else {
            (POSE.item_offset, POSE.item_turn)
        };
        let [yaw, pitch, roll] = turn.to_array();
        *transform = Transform::from_translation(offset)
            .with_rotation(Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll))
            .with_scale(Vec3::splat(POSE.held_size));
        visibility.set_if_neq(Visibility::Inherited);
        let (Some(meshes), Some(materials), Some(images)) =
            (&mut meshes, &mut materials, &mut images)
        else {
            continue;
        };
        let mut image = Image::new(
            Extent3d {
                width: built.width,
                height: built.height,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            built.pixels,
            TextureFormat::Rgba8UnormSrgb,
            default(),
        );
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::nearest());
        let texture = images.add(image);
        let tint = material
            .and_then(|material| materials.get(&material.0))
            .map_or(Color::WHITE, |material| material.base_color);
        let handle = materials.add(StandardMaterial {
            base_color: tint,
            base_color_texture: Some(texture),
            unlit: true,
            alpha_mode: AlphaMode::Mask(0.5),
            fog_enabled: false,
            ..default()
        });
        commands.entity(entity).insert((
            Mesh3d(meshes.add(built.mesh)),
            MeshMaterial3d(handle.clone()),
        ));
        if let Ok(mut hand) = hands.get_mut(parent.parent()) {
            hand.held = Some(handle);
        }
    }
}

/// Tints the hand by the light at the eyes: the brighter of the sky's
/// (coloured by the time of day) and the blocks', per channel, and at
/// least what the item in hand gives off.
fn light_the_hand(
    content: Res<Content>,
    sky: Option<Res<SkyLight>>,
    map: Option<Res<ChunkMap>>,
    chunks: Query<&ChunkLight>,
    players: Query<
        (&Hotbar, &ActiveSlot, Option<&Inventory>, Option<&GameMode>),
        With<LocalPlayer>,
    >,
    views: Query<&GlobalTransform, With<EyeView>>,
    hands: Query<&Hand>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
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
    if let Some((hotbar, active, inventory, mode)) = players.iter().next() {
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
    for hand in &hands {
        if let Some(mut material) = hand.arm.as_ref().and_then(|m| materials.get_mut(m)) {
            let (arm, lit) = (ARM_COLOR.to_linear(), lit.to_linear());
            let color: Color = LinearRgba::rgb(
                arm.red * lit.red,
                arm.green * lit.green,
                arm.blue * lit.blue,
            )
            .into();
            if material.base_color != color {
                material.base_color = color;
            }
        }
        if let Some(mut material) = hand.held.as_ref().and_then(|m| materials.get_mut(m))
            && material.base_color != lit
        {
            material.base_color = lit;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{math::DVec3, time::TimeUpdateStrategy};

    use super::*;
    use defaria_core::{
        content::fixture,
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

    /// The view gets a hand, with the arm and the held model under it.
    #[test]
    fn the_view_gets_a_hand() {
        let (mut app, _) = app();
        let mut hands = app.world_mut().query::<(&Hand, &Children, &ChildOf)>();
        let (_, children, parent) = hands.single(app.world()).unwrap();
        assert_eq!(children.len(), 2);
        assert!(app.world().get::<EyeView>(parent.parent()).is_some());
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

    /// Holding the mine button swings the hand over and over; a press of
    /// the use button swings it once; at rest it's at its rest pose.
    #[test]
    fn mining_and_using_swing_the_hand() {
        let (mut app, player) = app();
        assert_eq!(swing(&mut app).elapsed, None);
        app.world_mut().get_mut::<Mining>(player).unwrap().holding = true;
        let frames = (POSE.swing_seconds / 0.1).ceil() as usize;
        let mut starts = 0;
        for _ in 0..frames * 3 {
            app.update();
            if swing(&mut app).elapsed == Some(0.1) {
                starts += 1;
            }
        }
        assert!(starts >= 2, "swings again while held: {starts}");
        app.world_mut().get_mut::<Mining>(player).unwrap().holding = false;
        for _ in 0..frames + 1 {
            app.update();
        }
        assert_eq!(swing(&mut app).elapsed, None);
        let mut hands = app.world_mut().query_filtered::<&Transform, With<Hand>>();
        assert_eq!(*hands.single(app.world()).unwrap(), rest_transform());

        // Using: one swing, not more while it's held.
        app.world_mut().entity_mut(player).insert(HoldingUse(true));
        app.update();
        assert!(swing(&mut app).elapsed.is_some());
        for _ in 0..frames * 2 {
            app.update();
        }
        assert_eq!(swing(&mut app).elapsed, None, "held, not pressed again");
    }

    /// Every corner of the arm and of what the hand holds stays within
    /// [`MAX_REACH`] of the eyes all through a swing, and that's inside
    /// the body standing and swimming flat.
    #[test]
    fn the_hand_stays_inside_the_body() {
        use defaria_core::player::{EYE_HEIGHT, SIZE, SWIM};
        let room = (SIZE.y - EYE_HEIGHT)
            .min(SWIM.pose_height - SWIM.pose_eye_height)
            .min(SIZE.x / 2.0) as f32;
        assert!(MAX_REACH < room, "{MAX_REACH} against {room}");
        let corners = |size: Vec3| {
            (0..8).map(move |i| {
                let sign = Vec3::new(
                    if i & 1 == 0 { -0.5 } else { 0.5 },
                    if i & 2 == 0 { -0.5 } else { 0.5 },
                    if i & 4 == 0 { -0.5 } else { 0.5 },
                );
                sign * size
            })
        };
        let posed = |offset: Vec3, turn: Vec3| {
            let [yaw, pitch, roll] = turn.to_array();
            Transform::from_translation(offset)
                .with_rotation(Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll))
                .with_scale(Vec3::splat(POSE.held_size))
        };
        let parts = [
            (Transform::from_translation(POSE.arm_offset), POSE.arm_size),
            (posed(POSE.block_offset, POSE.block_turn), Vec3::ONE),
            (posed(POSE.item_offset, POSE.item_turn), Vec3::ONE),
        ];
        let mut furthest: f32 = 0.0;
        for step in 0..=100 {
            let hand = swung(step as f32 / 100.0);
            for (part, size) in parts {
                for corner in corners(size) {
                    let at = hand.transform_point(part.transform_point(corner));
                    furthest = furthest.max(at.length());
                }
            }
        }
        assert!(furthest <= MAX_REACH, "reaches {furthest}");
    }

    /// The swing starts and ends at rest, reaches out in the middle.
    #[test]
    fn a_swing_goes_out_and_back() {
        let rest = rest_transform();
        assert!(swung(0.0).translation.distance(rest.translation) < 1e-6);
        assert!(swung(1.0).translation.distance(rest.translation) < 1e-6);
        let middle = swung(0.4);
        assert!(middle.translation.distance(rest.translation) > 0.01);
        assert!(middle.rotation.angle_between(rest.rotation) > 0.3);
    }
}
