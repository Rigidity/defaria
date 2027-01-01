//! The player: a body that walks, jumps, sneaks, sprints and flies through
//! the world.
//!
//! - **WASD** moves relative to where you face; looking up or down doesn't
//!   change the direction.
//! - **Space** jumps, as high as the player's rules say (`jump` in
//!   `players/`, in a mod); held, it jumps again on landing. **Double-tap Space**
//!   to start or stop flying. Landing on the ground stops flying too.
//! - **Shift** sneaks: slower, and you don't walk off edges. Flying, Space
//!   rises and Shift sinks.
//! - **N**, flying in creative, flies through blocks (noclip): the body
//!   passes through everything, for getting into caves and looking at
//!   builds from inside. It stops when flying does, or creative.
//! - **F** with W sprints, a little faster on foot and twice as fast
//!   flying. A sprinting jump gets a push forward. Sprinting and flying
//!   widen the view (see `fov`).
//! - **In a fluid** (water, lava) you move slower, by the fluid's
//!   `move_speed`, the deeper you're in. Chest deep you swim: you sink
//!   slowly, **Space** swims up, so holding it keeps your head above
//!   the surface, and **Shift** dives. Swimming up against a wall climbs
//!   out over it. A fall into deep water slows to a sink.
//! - **Sprinting while swimming** swims fast the way you look, up and
//!   down too, lying flat: the body is [`SwimTuning::pose_height`] tall
//!   and the eyes low, so it fits through a gap a block high. It stands
//!   up again once it stops and there's room.
//!
//! Every other number the body, its movement and swimming use is in
//! [`FEEL`](crate::feel::FEEL), to retune together.
//!
//! The player is an entity of its own, [`LocalPlayer`] for the one this
//! game is played as: a [`Body`] [`SIZE`] big that climbs steps up to
//! [`STEP_HEIGHT`] (a slab, not a block) and collides with blocks as `physics`
//! describes, flying included. Its [`Transform`] is at its feet, turned to
//! face its [`Look`]'s yaw; its eyes ([`Eyes`]) are [`Player::eye_height`]
//! above, looking along the [`Look`]. Gameplay (the crosshair, mining,
//! using blocks) works from the eyes, never the camera: the camera
//! (`fly_camera`) is only a child of the local player that shows what its
//! eyes see.
//!
//! What a player does comes from its [`Controls`]: the keys fill the local
//! player's, so any other body with a [`Player`] (a mob, another player)
//! moves the same way from its own. It moves in [`FixedUpdate`]; the
//! [`Transform`] is placed between the last two steps every frame, so it
//! moves smoothly at any frame rate.
//!
//! Moving is a top speed and how quickly it's reached ([`Rule`]).
//! Velocities change exactly as they would continuously between steps, so
//! the step rate barely matters.

use std::f32::consts::FRAC_PI_2;

use bevy::{
    ecs::query::QueryData,
    math::{DQuat, DVec3},
    prelude::*,
    transform::TransformSystems,
};

pub use crate::feel::SwimTuning;
use crate::{
    feel::{BodyTuning, FEEL, MoveTuning, Rule, ease},
    fluid::FluidView,
    physics::{self, Body, Shapes, WorldShapes, collides, guard_edges},
};

/// Where the local player's eyes start: just above the hills, so there's
/// ground right below. The scenarios' coordinates are picked around it.
pub const START_POSITION: Vec3 = Vec3::new(64.0, 56.0, 92.0);
/// The point the local player looks at when it starts.
pub const START_TARGET: Vec3 = Vec3::new(64.0, 28.0, 56.0);
/// Keep pitch just inside ±90° so the eyes never look exactly straight up
/// or down, where yaw becomes ambiguous.
pub const MAX_PITCH: f32 = FRAC_PI_2 - 0.01;

/// Width, height and depth.
pub const SIZE: DVec3 = DVec3::new(BODY.width, BODY.height, BODY.width);
/// How high the eyes (the camera) are above the feet.
pub const EYE_HEIGHT: f64 = BODY.eye_height;
/// How high they are while sneaking.
pub const SNEAK_EYE_HEIGHT: f64 = BODY.sneak_eye_height;
/// The tallest step the player walks up without jumping: a slab, not a
/// block.
pub const STEP_HEIGHT: f64 = BODY.step_height;
/// Two presses of Space within this many seconds start or stop flying.
pub const DOUBLE_TAP: f32 = 0.35;
/// Swimming's numbers.
pub const SWIM: SwimTuning = FEEL.swim;

const BODY: BodyTuning = FEEL.body;
const MOVE: MoveTuning = FEEL.moving;
const WALK: Rule = MOVE.walk;
const AIR: Rule = Rule {
    speed: WALK.speed,
    response: MOVE.air_response,
};

pub struct PlayerPlugin;

impl Plugin for PlayerPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<LocalPlayer>()
            .register_type::<Look>()
            .register_type::<Controls>()
            .configure_sets(FixedUpdate, ReadControls.before(PlayerMovement))
            .add_systems(FixedUpdate, move_players.in_set(PlayerMovement))
            .add_systems(
                RunFixedMainLoop,
                place_the_player
                    .in_set(PlacePlayers)
                    .in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
            )
            // Whatever turned the look this frame (the mouse, a script's
            // `camera`), the body faces it when it's drawn. Nothing else
            // turns the body.
            .add_systems(
                PostUpdate,
                face_the_look.before(TransformSystems::Propagate),
            );
    }
}

/// The local player, standing with its feet at `feet` and looking along
/// `look`.
pub fn local_player(feet: DVec3, look: Look) -> impl Bundle {
    (LocalPlayer, DrawnFeet(feet), player(feet, look))
}

/// A player, standing with its feet at `feet` and looking along `look`.
pub fn player(feet: DVec3, look: Look) -> impl Bundle {
    (
        Player::default(),
        look,
        Body::new(feet, SIZE, STEP_HEIGHT),
        Transform::from_translation(feet.as_vec3()).with_rotation(look.yaw_rotation()),
    )
}

/// The chunk the server loads around and the client waits for. A
/// player's loader stays at standing eye height even when crouched.
pub fn eye_chunk(body: &Body) -> IVec3 {
    let eyes = body.position + DVec3::Y * EYE_HEIGHT;
    crate::world::ChunkCoord::split(eyes.floor().as_ivec3()).0.0
}

/// Where players start, and respawn: their feet, and which way they look
/// (from [`START_POSITION`] at [`START_TARGET`]).
pub fn start_pose() -> (DVec3, Look) {
    let eyes = Transform::from_translation(START_POSITION).looking_at(START_TARGET, Vec3::Y);
    let feet = feet_below(START_POSITION.as_dvec3(), EYE_HEIGHT);
    (feet, Look::from_rotation(eyes.rotation))
}

/// Where the feet are for eyes at `eyes`, `eye_height` above them.
pub fn feet_below(eyes: DVec3, eye_height: f64) -> DVec3 {
    eyes - DVec3::Y * eye_height
}

/// Puts a body's eyes at `eyes` at once, `eye_height` above its feet: the
/// body jumps there (it isn't drawn sliding), and so does its
/// [`Transform`]. Which way it looks is its [`Look`]'s, which turns the
/// body when it's drawn.
pub fn put_eyes(eyes: DVec3, eye_height: f64, body: &mut Body, transform: &mut Transform) {
    let feet = feet_below(eyes, eye_height);
    body.teleport(feet);
    transform.translation = feet.as_vec3();
}

/// Which way a body looks: its yaw turns the whole body (and its
/// [`Transform`]), its pitch only the head.
#[derive(
    Component, Reflect, Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Look {
    /// Rotation around the world Y axis, in radians.
    pub yaw: f32,
    /// Rotation up (+) or down (-), in radians, within ±[`MAX_PITCH`].
    pub pitch: f32,
}

impl Look {
    /// The look that faces the way `rotation` does, its roll left out.
    pub fn from_rotation(rotation: Quat) -> Self {
        let (yaw, pitch, _) = rotation.to_euler(EulerRot::YXZ);
        Self {
            yaw,
            pitch: pitch.clamp(-MAX_PITCH, MAX_PITCH),
        }
    }

    /// The eyes' rotation, from yaw and pitch. No roll, ever.
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0)
    }

    /// The body's rotation: the yaw alone.
    pub fn yaw_rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw)
    }

    /// The head's rotation on the body: the pitch alone.
    pub fn pitch_rotation(&self) -> Quat {
        Quat::from_rotation_x(self.pitch)
    }

    /// Turns by `yaw` and `pitch` radians, keeping the pitch within
    /// ±[`MAX_PITCH`].
    pub fn turn(&mut self, yaw: f32, pitch: f32) {
        self.yaw += yaw;
        self.pitch = (self.pitch + pitch).clamp(-MAX_PITCH, MAX_PITCH);
    }
}

/// What a player is trying to do, for its next physics step: for the local
/// player, the keys held.
#[derive(
    Component, Reflect, Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize,
)]
#[reflect(Component)]
pub struct Controls {
    /// Forward (+1) or back (−1), relative to where it faces.
    pub forward: f64,
    /// Right (+1) or left (−1).
    pub right: f64,
    /// Jumping, or rising when flying, or swimming up.
    pub jump: bool,
    /// Sneaking, or sinking when flying.
    pub sneak: bool,
    pub sprint: bool,
    /// Start or stop flying, on the next physics step, which clears it.
    pub toggle_fly: bool,
    /// Start or stop flying through blocks ([`Player::noclip`]), on the
    /// next physics step, which clears it.
    pub toggle_noclip: bool,
}

/// Where a player is and how it's moving: all a physics step starts from
/// but its [`Controls`] and [`Look`]. What a client's prediction and the
/// server compare.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Motion {
    pub feet: DVec3,
    pub velocity: DVec3,
    pub on_ground: bool,
    pub flying: bool,
    pub lift_airborne: bool,
    pub lift_credit: u32,
    /// Edge detection and time left for a tap just before landing, in physics ticks.
    pub jump_held: bool,
    pub buffered_jump: u8,
    pub lift_available: Option<u32>,
    pub noclip: bool,
    pub sneaking: bool,
    pub sprinting: bool,
    pub swimming: bool,
    pub eye_height: f64,
}

/// How far from the origin, on any axis, a player may be put (a
/// command's `tp`, a client's teleport): ten million blocks, far inside
/// where chunk coordinates, the chunks loaded around a player and
/// terrain generation's `i32` maths overflow.
pub const WORLD_LIMIT: f64 = 10_000_000.0;
/// The fastest a teleport may leave a player moving, in blocks a second.
const MAX_TELEPORT_SPEED: f64 = 1000.0;

/// Whether `pos` is a place a player may be put: finite and within
/// [`WORLD_LIMIT`] on every axis.
pub fn within_world(pos: DVec3) -> bool {
    pos.is_finite() && pos.abs().max_element() <= WORLD_LIMIT
}

impl Motion {
    /// Whether a client's teleport to this is one the server may take:
    /// within the world, moving no faster than [`MAX_TELEPORT_SPEED`],
    /// with an eye height a player has.
    pub fn is_sane(&self) -> bool {
        self.lift_credit < crate::physics::STEP_HZ as u32
            && self.buffered_jump <= (crate::physics::STEP_HZ / 2) as u8
            && within_world(self.feet)
            && self.velocity.is_finite()
            && self.velocity.length() <= MAX_TELEPORT_SPEED
            && self.eye_height.is_finite()
            && (0.0..=2.0 * EYE_HEIGHT).contains(&self.eye_height)
    }
}

/// How far apart two [`Motion`]s may be and still count as the same: far
/// below what anyone sees, far above the rounding of the same steps.
const MOTION_TOLERANCE: f64 = 1e-4;

impl Motion {
    /// A player's.
    pub fn of(body: &Body, player: &Player) -> Self {
        Self {
            feet: body.position,
            velocity: body.velocity,
            on_ground: body.on_ground,
            flying: player.flying,
            lift_airborne: player.lift_airborne,
            lift_credit: player.lift_credit,
            jump_held: player.jump_held,
            buffered_jump: player.buffered_jump,
            lift_available: player.lift.map(|lift| lift.available),
            noclip: player.noclip,
            sneaking: player.sneaking,
            sprinting: player.sprinting,
            swimming: player.swimming,
            eye_height: player.eye_height,
        }
    }

    /// Puts a player in this motion at once, with nothing drawn between
    /// where it was and here.
    pub fn put(&self, body: &mut Body, player: &mut Player) {
        body.position = self.feet;
        body.previous = self.feet;
        body.velocity = self.velocity;
        body.on_ground = self.on_ground;
        player.flying = self.flying;
        player.lift_airborne = self.lift_airborne;
        player.lift_credit = self.lift_credit;
        player.jump_held = self.jump_held;
        player.buffered_jump = self.buffered_jump;
        if let (Some(lift), Some(available)) = (&mut player.lift, self.lift_available) {
            lift.available = available;
        }
        player.noclip = self.noclip;
        player.sneaking = self.sneaking;
        player.sprinting = self.sprinting;
        player.swimming = self.swimming;
        body.size = body_size(self.swimming);
        player.eye_height = self.eye_height;
        player.previous_eye_height = self.eye_height;
    }

    /// Whether `other` is this one, but for rounding.
    pub fn matches(&self, other: &Motion) -> bool {
        // Even a tiny correction can change a block or chunk. Loading
        // uses standing eye height, aiming uses the current eye height.
        self.feet.distance(other.feet) <= MOTION_TOLERANCE
            && self.feet.floor() == other.feet.floor()
            && (self.feet.y + EYE_HEIGHT).floor() == (other.feet.y + EYE_HEIGHT).floor()
            && (self.feet.y + self.eye_height).floor() == (other.feet.y + other.eye_height).floor()
            && self.lift_airborne == other.lift_airborne
            && self.lift_credit == other.lift_credit
            && self.jump_held == other.jump_held
            && self.buffered_jump == other.buffered_jump
            && self.lift_available == other.lift_available
            && self.velocity.distance(other.velocity) <= MOTION_TOLERANCE
            && (self.eye_height - other.eye_height).abs() <= MOTION_TOLERANCE
            && (
                self.on_ground,
                self.flying,
                self.noclip,
                self.sneaking,
                self.sprinting,
                self.swimming,
            ) == (
                other.on_ground,
                other.flying,
                other.noclip,
                other.sneaking,
                other.sprinting,
                other.swimming,
            )
    }
}

/// The local player was put somewhere (a scenario's `camera`): its next
/// input tells the server, which puts it there too.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
pub struct Teleported;

/// Where a player's eyes are and which way they look: what it aims from.
#[derive(QueryData)]
pub struct Eyes {
    drawn: Option<&'static DrawnFeet>,
    body: Option<&'static Body>,
    transform: &'static Transform,
    player: &'static Player,
    look: &'static Look,
}

impl EyesItem<'_, '_> {
    /// The eyes, in the world: at the eye height drawn this frame above the
    /// feet, looking along the [`Look`].
    pub fn transform(&self) -> EyePose {
        // On the server an input-driven player's authoritative feet are
        // the body's. Only the local view interpolates and smooths them.
        let feet = self
            .drawn
            .map(|feet| feet.0)
            .or_else(|| self.body.map(|body| body.position))
            .unwrap_or_else(|| self.transform.translation.as_dvec3());
        EyePose {
            translation: feet + DVec3::Y * self.player.drawn_eye_height,
            rotation: self.look.rotation(),
        }
    }
}

/// The client's interpolated, corrected feet in absolute world coordinates.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct DrawnFeet(pub DVec3);

/// A world-space aim, including the position at the instant of a click.
/// A renderer's Transform would lose sub-block offsets far from spawn.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EyePose {
    pub translation: DVec3,
    pub rotation: Quat,
}

impl EyePose {
    pub fn forward(&self) -> Dir3 {
        Transform::from_rotation(self.rotation).forward()
    }
}

impl From<Transform> for EyePose {
    fn from(value: Transform) -> Self {
        Self {
            translation: value.translation.as_dvec3(),
            rotation: value.rotation,
        }
    }
}

/// The eyes of a player whose feet are at `transform`.
pub fn eyes(transform: &Transform, player: &Player, look: &Look) -> Transform {
    Transform::from_translation(transform.translation + Vec3::Y * player.drawn_eye_height as f32)
        .with_rotation(look.rotation())
}

/// Where players' [`Controls`] are set for the coming physics step (the
/// local player's from the keys), in [`FixedUpdate`] before
/// [`PlayerMovement`].
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReadControls;

/// The player's physics step, in [`FixedUpdate`]. Whatever follows how the
/// player moved runs after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlayerMovement;

/// Where players are put where they're drawn, between their last two
/// physics steps, after the fixed main loop.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlacePlayers;

/// The player this game is played as, as opposed to other players and
/// mobs. Features that act for whoever is playing (the hotbar, the
/// inventory screen, placing blocks) find the player with this. The
/// camera (`fly_camera`) is its child.
#[derive(Component, Reflect, Debug, Clone, Copy, Default)]
#[reflect(Component)]
pub struct LocalPlayer;

/// The player's movement state. Its [`Body`] is on the same entity.
#[derive(Component, Reflect, Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[reflect(Component)]
#[require(
    Look,
    Controls,
    Transform,
    Visibility,
    crate::use_action::UseAction,
    crate::worn::Worn
)]
pub struct Player {
    pub flying: bool,
    /// Whether it may fly: in creative, not survival (see
    /// `game_mode::ground_in_survival`). Without it, it stops flying and
    /// can't start.
    pub can_fly: bool,
    /// Equipped thrust never grants creative flight or noclip.
    pub lift: Option<crate::portable::Lift>,
    /// Joules spent on this movement step.
    pub lift_cost: u32,
    /// Fractions of a joule already paid, in units of 1/STEP_HZ.
    pub lift_credit: u32,
    /// Edge detection and time left for a tap just before landing, in physics ticks.
    pub jump_held: bool,
    pub buffered_jump: u8,
    /// A powered climb arms the emergency descent until landing.
    pub lift_airborne: bool,
    /// Flying through blocks: only while flying, and so only where it may
    /// fly. The body moves with nothing in its way.
    pub noclip: bool,
    pub sneaking: bool,
    pub sprinting: bool,
    /// Lying flat, swimming fast: its body [`SwimTuning::pose_height`]
    /// tall and its eyes low. Kept until there's room to stand.
    pub swimming: bool,
    /// Whether its last physics step jumped (off the ground: not swimming
    /// up or climbing out of a fluid), which costs a stat's `jumping`.
    pub jumped: bool,
    /// How high the eyes are above the feet: [`EYE_HEIGHT`], or
    /// [`SNEAK_EYE_HEIGHT`] sneaking, or [`SwimTuning::pose_eye_height`]
    /// lying flat swimming, easing between them.
    pub eye_height: f64,
    /// [`Player::eye_height`] before the last physics step, for drawing it
    /// smoothly between steps.
    pub previous_eye_height: f64,
    /// The eye height drawn this frame, between the last two steps'.
    pub drawn_eye_height: f64,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            flying: false,
            can_fly: true,
            lift: None,
            lift_cost: 0,
            lift_credit: 0,
            jump_held: false,
            buffered_jump: 0,
            lift_airborne: false,
            noclip: false,
            sneaking: false,
            sprinting: false,
            swimming: false,
            jumped: false,
            eye_height: EYE_HEIGHT,
            previous_eye_height: EYE_HEIGHT,
            drawn_eye_height: EYE_HEIGHT,
        }
    }
}

/// A player's body size: lying flat, [`SwimTuning::pose_height`] tall.
pub fn body_size(swimming: bool) -> DVec3 {
    if swimming {
        DVec3::new(SIZE.x, SWIM.pose_height, SIZE.z)
    } else {
        SIZE
    }
}

/// How a velocity component changes over `dt` with constant `accel` and
/// exponential `decay`: the new velocity, and how far it went.
fn drift(velocity: f64, accel: f64, decay: f64, dt: f64) -> (f64, f64) {
    let settled = accel / decay;
    let fade = (-decay * dt).exp();
    let new = settled + (velocity - settled) * fade;
    let distance = settled * dt + (velocity - settled) * (1.0 - fade) / decay;
    (new, distance)
}

/// Both sides read the same server-supplied stats. Speed never comes from input.
pub type WalkingStats<'a> = Option<(&'a crate::stats::Stats, &'a crate::game_mode::GameMode)>;

fn walk_factor(content: &crate::content::Content, stats: WalkingStats) -> f64 {
    let Some((stats, crate::game_mode::GameMode::Survival)) = stats else {
        return 1.;
    };
    content
        .stats
        .iter()
        .filter_map(|kind| {
            let speed = kind.walk_when_warned?;
            kind.warns?
                .at(stats.get(&kind.id)?.value)
                .then_some(f64::from(speed))
        })
        .fold(1., f64::min)
}

/// One physics step of each player that moves itself (not one a server
/// moves from its client's inputs: [`MovedByInputs`]).
fn move_players(
    time: Res<Time>,
    shapes: WorldShapes,
    fluids: FluidView,
    mut players: Query<
        (&Look, &mut Controls, &mut Player, &mut Body, WalkingStats),
        Without<MovedByInputs>,
    >,
) {
    let dt = time.delta_secs_f64();
    for (look, mut controls, mut player, mut body, stats) in &mut players {
        step(
            dt,
            look,
            &mut controls,
            &mut player,
            &mut body,
            &shapes,
            &fluids,
            stats,
        );
    }
}

/// A player a server moves a step for each of its client's inputs as they
/// arrive, rather than each physics step of its own.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
pub struct MovedByInputs;

/// One physics step of `dt` seconds of a player: its controls to velocity,
/// then through the world, and its eyes eased toward their height. The
/// same on a client predicting its own player and on the server: given the
/// same world, state and inputs, they come out the same.
pub fn step(
    dt: f64,
    look: &Look,
    controls: &mut Controls,
    player: &mut Player,
    body: &mut Body,
    shapes: &WorldShapes,
    fluids: &FluidView,
    stats: WalkingStats,
) {
    move_player(dt, look, controls, player, body, shapes, fluids, stats);
    ease_eye_height(dt, player);
}

/// Probe at the next riser using the normal step solver. If the player's
/// back is still under the previous stair's ceiling, keep walking until
/// the whole body can rise. A tap always launches immediately.
enum StepAhead {
    Jump,
    Walk,
    Hop,
}

fn step_ahead(body: &Body, wish: DVec3, shapes: &impl Shapes, pressed: bool) -> StepAhead {
    let here = body.aabb();
    let approach = physics::move_box(here, wish, 0., true, shapes);
    if !approach.blocked.x && !approach.blocked.z {
        return StepAhead::Jump;
    }
    let face = here.offset(approach.offset);
    let probe = physics::move_box(face, wish * physics::MAX_STEP, 1., true, shapes);
    if probe.offset.y <= body.step_height || probe.offset.dot(wish) <= 0. {
        return StepAhead::Jump;
    }
    if !pressed
        && approach.offset.dot(wish) > 1e-6
        && physics::move_box(here, DVec3::Y, 0., true, shapes)
            .blocked
            .y
    {
        return StepAhead::Walk;
    }
    StepAhead::Hop
}

/// Invert the peak-height formula in JumpRules::launch at the current
/// gravity. Only the takeoff speed changes, never gravity or fall speed.
fn hop_speed(height: f64, gravity: f64) -> f64 {
    let top = MOVE.terminal_speed;
    let h = height * gravity / (top * top);
    let mut u = (2. * h).sqrt();
    for _ in 0..5 {
        u -= (u - u.ln_1p() - h) * (1. + u) / u;
    }
    top * u
}

/// The step's movement: [`step`] but the eyes.
fn move_player(
    dt: f64,
    look: &Look,
    controls: &mut Controls,
    player: &mut Player,
    body: &mut Body,
    shapes: &WorldShapes,
    fluids: &FluidView,
    stats: WalkingStats,
) {
    if dt == 0.0 {
        return;
    }
    player.lift_cost = 0;
    if body.on_ground || player.can_fly || player.lift.is_none() {
        player.lift_airborne = false;
    }
    if controls.toggle_fly {
        controls.toggle_fly = false;
        if player.can_fly || player.flying {
            player.flying = !player.flying;
            body.velocity.y = 0.0;
        }
    }
    if player.flying && !player.can_fly {
        player.flying = false;
    }
    if controls.toggle_noclip {
        controls.toggle_noclip = false;
        player.noclip = !player.noclip && player.flying;
    }
    if !player.flying || !player.can_fly {
        player.noclip = false;
    }
    let Controls {
        forward: forward_input,
        right: right_input,
        jump,
        sneak: shift,
        sprint,
        toggle_fly: _,
        toggle_noclip: _,
    } = *controls;
    // In the unloaded world, wait for it to load.
    if shapes.shape(body.position.floor().as_ivec3()).is_none() {
        body.velocity = DVec3::ZERO;
        return;
    }
    // In a fluid: slower the deeper, down to its `move_speed` waist
    // deep; swimming once it's chest deep (or, lying flat or swimming
    // up, while a little of it is under).
    let (min, max) = (body.aabb().min, body.aabb().max);
    let immersion = (!player.flying)
        .then(|| fluids.immersion(body.position.x, body.position.z, min.y, max.y))
        .flatten()
        .and_then(|(kind, depth)| Some((fluids.fluid(kind)?.move_speed as f64, depth)));
    let swim = immersion.and_then(|(move_speed, depth)| {
        let needed = if jump || player.swimming {
            SWIM.keep_depth
        } else {
            SWIM.depth
        };
        (depth >= needed).then_some(move_speed)
    });
    // Shift dives while swimming, rather than sneaking.
    player.sneaking = shift && !player.flying && swim.is_none();
    player.sprinting = sprint && forward_input > 0.0 && !player.sneaking;
    // Sprinting while swimming lies flat and swims the way it looks;
    // stopping stands up again once there's room.
    let sprint_swim = swim.is_some() && player.sprinting;
    if sprint_swim {
        lie_flat(player, body, true, shapes);
    } else if player.swimming {
        lie_flat(player, body, false, shapes);
    }

    // Horizontal movement follows yaw only.
    let yaw = DQuat::from_rotation_y(look.yaw as f64);
    let forward = yaw * DVec3::NEG_Z;
    let right = yaw * DVec3::X;
    let wish = (forward * forward_input + right * right_input).normalize_or_zero();

    let (rule, mut boost) = if player.flying {
        (
            MOVE.fly,
            if player.sprinting {
                MOVE.sprint_flying
            } else {
                1.0
            },
        )
    } else if body.on_ground {
        (WALK, 1.0)
    } else {
        (AIR, 1.0)
    };
    if !player.flying && swim.is_none() {
        boost *= walk_factor(&fluids.content, stats);
    }
    if player.sneaking {
        boost *= MOVE.sneak;
    }
    if player.sprinting && !player.flying {
        boost *= MOVE.sprint;
    }
    if let Some((move_speed, depth)) = immersion {
        boost *= 1.0 - (1.0 - move_speed) * (depth * 2.0).min(1.0);
    }
    let mut velocity = body.velocity;
    let rules = fluids.content.player_rules();
    let launch = rules.jump.launch();
    let pressed = jump && !player.jump_held;
    player.jump_held = jump;
    let on_foot = !player.flying && swim.is_none() && !player.swimming;
    player.jumped = on_foot && body.on_ground && (jump || player.buffered_jump > 0);
    player.buffered_jump = if !on_foot || player.jumped || player.lift_airborne {
        0
    } else if pressed && body.velocity.y < 0. {
        (rules.jump_buffer * physics::STEP_HZ as f32).round() as u8
    } else {
        player.buffered_jump.saturating_sub(1)
    };
    let assist = rules.step_hop.filter(|_| {
        on_foot
            && !player.sneaking
            && forward_input > 0.
            && immersion.is_none()
            && player.lift.is_none()
    });
    if player.jumped {
        let step = if assist.is_some() && jump {
            step_ahead(body, wish, shapes, pressed)
        } else {
            StepAhead::Jump
        };
        match (step, assist) {
            (StepAhead::Walk, _) => player.jumped = false,
            (StepAhead::Hop, Some(height)) => {
                velocity.y = launch.speed.min(hop_speed(
                    height as f64,
                    launch.gravity * fluids.content.gravity(),
                ));
            }
            _ => {
                velocity.y = launch.speed;
                if player.sprinting {
                    velocity += forward * MOVE.sprint_jump_boost;
                }
            }
        }
    }
    let mut motion = DVec3::ZERO;
    if let Some(move_speed) = swim.filter(|_| sprint_swim) {
        // The way it looks, up and down too; Space and Shift still rise
        // and dive past it.
        let mut target = look.rotation().as_dquat() * DVec3::NEG_Z * SWIM.sprint;
        // Looking up at the surface swims along it rather than out of it,
        // which would end the swim and drop it back in: near the top the
        // climb stops at once, rather than easing off past the surface.
        let depth = immersion.map_or(0.0, |(_, depth)| depth);
        if depth < SWIM.depth && !jump {
            target.y = target.y.min(0.0);
            velocity.y = velocity.y.min(0.0);
        }
        if jump {
            target.y = target.y.max(SWIM.rise);
        }
        if shift {
            target.y = target.y.min(-SWIM.dive);
        }
        target.y = target.y.min(SWIM.climb);
        let target = target * move_speed;
        let decay = 1.0 / SWIM.sprint_response;
        for axis in 0..3 {
            (velocity[axis], motion[axis]) = drift(velocity[axis], target[axis] * decay, decay, dt);
        }
    } else {
        let accel = wish * rule.accel() * boost;
        for axis in [0, 2] {
            (velocity[axis], motion[axis]) = drift(velocity[axis], accel[axis], rule.decay(), dt);
        }
        (velocity.y, motion.y) = if player.flying {
            let rise = jump as i8 as f64 - shift as i8 as f64;
            let rule = MOVE.fly_vertical;
            drift(velocity.y, rule.accel() * rise, rule.decay(), dt)
        } else if let Some(move_speed) = swim {
            let target = if jump {
                SWIM.rise
            } else if shift {
                -SWIM.dive
            } else {
                -SWIM.sink
            } * move_speed;
            drift(velocity.y, target / SWIM.response, 1.0 / SWIM.response, dt)
        } else {
            // The planet's changes how fast a fall gets faster, not the
            // speed it levels off at.
            let gravity = launch.gravity * fluids.content.gravity();
            if let Some(lift) = player.lift.as_mut()
                && !player.can_fly
                && jump
                && !body.on_ground
                && let Some((cost, credit)) = lift.payment(player.lift_credit)
            {
                lift.available -= cost;
                player.lift_cost = cost;
                player.lift_credit = credit;
                player.lift_airborne = true;
                let next = (velocity.y + (lift.acceleration - gravity) * dt).min(lift.speed);
                (next, (velocity.y + next) * 0.5 * dt)
            } else if let Some(lift) = player.lift.filter(|l| {
                player.lift_airborne && l.payment(player.lift_credit).is_none() && velocity.y <= 0.
            }) {
                let next = (velocity.y - gravity * dt).max(-lift.descent);
                (next, next * dt)
            } else {
                drift(velocity.y, -gravity, gravity / MOVE.terminal_speed, dt)
            }
        };
    }

    // Not when jumping: a sneaking jump off an edge carries on over it.
    if player.sneaking && body.on_ground && motion.y <= 0.0 {
        let guarded = guard_edges(body.aabb(), motion, body.step_height, shapes);
        for axis in [0, 2] {
            if guarded[axis] != motion[axis] {
                velocity[axis] = 0.0;
            }
        }
        motion = guarded;
    }
    if player.noclip {
        // Nothing in the way, and nothing to land on.
        body.position += motion;
        body.velocity = velocity;
        body.on_ground = false;
        return;
    }
    let before = body.position;
    let collision = body.advance(motion, velocity, shapes);
    // A riser still stops displacement. Keep only motion actively driven
    // into it during ascent, capped at running speed so boosts cannot stack.
    if assist.is_some() && body.velocity.y > 0. {
        for (axis, stopped) in [(0, collision.blocked.x), (2, collision.blocked.z)] {
            if stopped && velocity[axis] * wish[axis] > 0. {
                body.velocity[axis] = velocity[axis].signum()
                    * velocity[axis]
                        .abs()
                        .min(wish[axis].abs() * WALK.speed * boost);
            }
        }
    }
    // Swimming up into a wall climbs it, and out over it as a jump would.
    let moved = body.position - before;
    let blocked = (moved.xz() - motion.xz()).length() > 1e-6;
    if let Some((move_speed, depth)) =
        immersion.filter(|&(_, depth)| depth > 0.0 && jump && blocked)
    {
        let under = depth > 0.999;
        let climb = if under {
            (SWIM.climb * move_speed).min(launch.speed)
        } else {
            launch.speed
        };
        body.velocity.y = body.velocity.y.max(climb);
    }
    if player.flying && body.on_ground {
        player.flying = false;
    }
}

/// Lies the body flat (`flat`), or stands it up again if there's room
/// above it: until there is, it stays flat.
fn lie_flat(player: &mut Player, body: &mut Body, flat: bool, shapes: &WorldShapes) {
    if flat == player.swimming {
        return;
    }
    let size = body_size(flat);
    if !flat && collides(physics::Aabb::standing(body.position, size), shapes) {
        return;
    }
    player.swimming = flat;
    body.size = size;
}

/// Moves the eyes part of the way to where they should be: lower when
/// sneaking, and low lying flat, over [`BodyTuning::eye_response`].
fn ease_eye_height(dt: f64, player: &mut Player) {
    let ease = ease(BODY.eye_response, dt);
    let target = if player.swimming {
        SWIM.pose_eye_height
    } else if player.sneaking {
        SNEAK_EYE_HEIGHT
    } else {
        EYE_HEIGHT
    };
    player.previous_eye_height = player.eye_height;
    player.eye_height += (target - player.eye_height) * ease;
}

/// Puts each player's [`Transform`] at its feet, and its eyes at their
/// height, between the last two physics steps, so they move smoothly
/// whatever the frame rate.
fn place_the_player(
    time: Res<Time<Fixed>>,
    mut players: Query<
        (&Body, &mut Player, &mut Transform, Option<&mut DrawnFeet>),
        Without<MovedByInputs>,
    >,
) {
    let fraction = time.overstep_fraction_f64();
    for (body, mut player, mut transform, drawn) in &mut players {
        player.drawn_eye_height = player.previous_eye_height
            + (player.eye_height - player.previous_eye_height) * fraction;
        let feet = body.interpolated(fraction);
        if let Some(mut drawn) = drawn {
            drawn.0 = feet;
        }
        transform.translation = feet.as_vec3();
    }
}

/// Turns each body to face its look's yaw. What's placed against the body
/// as it's drawn runs after this.
pub fn face_the_look(mut bodies: Query<(&Look, &mut Transform), Changed<Look>>) {
    for (look, mut transform) in &mut bodies {
        transform.rotation = look.yaw_rotation();
    }
}

// Its helpers are other crates' too (`test-support`).
#[cfg(any(test, feature = "test-support"))]
#[cfg_attr(not(test), allow(dead_code, unused_imports))]
pub mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::{
        content::{BlockState, Content, FULL_FLUID, JumpRules, block, fixture},
        physics::{PhysicsPlugin, STEP},
        testing::insert_chunk,
        world::{CHUNK_VOLUME, Chunk, ChunkCoord, ChunkMap, VoxelFluid},
    };

    #[test]
    fn correcting_motion_restores_emergency_descent() {
        let mut body = Body::new(DVec3::ZERO, SIZE, STEP_HEIGHT);
        let mut pilot = Player::default();
        let original = Motion::of(&body, &pilot);
        let mut server = original;
        server.lift_airborne = true;
        assert!(!server.matches(&original));
        server.lift_credit = 20;
        server.put(&mut body, &mut pilot);
        assert_eq!(Motion::of(&body, &pilot), server);
    }

    #[test]
    fn motion_tolerance_stops_at_eye_boundaries() {
        let motion = |height, y| Motion {
            eye_height: height,
            feet: DVec3::Y * y,
            ..Motion::of(
                &Body::new(DVec3::ZERO, SIZE, STEP_HEIGHT),
                &Player::default(),
            )
        };
        let epsilon = MOTION_TOLERANCE / 4.0;
        let crouched = 1.25;
        for height in [EYE_HEIGHT, crouched] {
            let before = motion(crouched, 16.0 - height - epsilon);
            let after = motion(crouched, 16.0 - height + epsilon);
            assert!(!before.matches(&after));
            assert!(before.matches(&motion(crouched, before.feet.y - epsilon)));
        }
    }

    /// The player and its systems in a world of the chunks around
    /// `around` (3×3×3 of them), filled by `fill`, with frames of `frame`.
    pub fn app(around: IVec3, frame: Duration, fill: impl Fn(IVec3) -> BlockState) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, PhysicsPlugin, PlayerPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(frame))
            .insert_resource(fixture().clone())
            .init_resource::<ChunkMap>()
            .init_resource::<HeldKeys>()
            .add_systems(
                FixedUpdate,
                press_held_keys
                    .run_if(resource_exists::<HeldKeys>)
                    .in_set(ReadControls),
            );
        let (center, _) = ChunkCoord::split(around);
        for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    let coord = ChunkCoord(center.0 + IVec3::new(x, y, z));
                    let mut chunk = Chunk::default();
                    for index in 0..CHUNK_VOLUME {
                        let local = Chunk::position_of(index);
                        chunk.put(local, fill(coord.origin() + local));
                    }
                    insert_chunk(&mut app, coord.0, chunk);
                }
            }
        }
        app
    }

    /// A flat stone floor whose top is at `y = top`.
    pub fn floor(top: i32) -> impl Fn(IVec3) -> BlockState {
        move |pos| {
            if pos.y < top {
                block("stone")
            } else {
                BlockState::AIR
            }
        }
    }

    pub const FRAME: Duration = STEP;

    /// Spawns the local player with its feet at `feet`, facing north (−Z).
    pub fn spawn(app: &mut App, feet: DVec3) -> Entity {
        let entity = app
            .world_mut()
            .spawn(local_player(feet, Look::default()))
            .id();
        app.update();
        entity
    }

    /// The local player with its eyes at `eyes`, looking the way they face.
    pub fn local_player_at(eyes: Transform) -> impl Bundle {
        local_player(
            feet_below(eyes.translation.as_dvec3(), EYE_HEIGHT),
            Look::from_rotation(eyes.rotation),
        )
    }

    /// Puts a player's eyes at `eyes` at once, keeping its eye height, and
    /// turns it to look the way they face.
    pub fn put_eyes(world: &mut World, player: Entity, eyes: Transform) {
        let mut entity = world.entity_mut(player);
        entity.insert(Look::from_rotation(eyes.rotation));
        let height = entity.get::<Player>().unwrap().drawn_eye_height;
        let eyes = eyes.translation.as_dvec3();
        if let Some(mut drawn) = entity.get_mut::<DrawnFeet>() {
            drawn.0 = feet_below(eyes, height);
        }
        let mut transform = *entity.get::<Transform>().unwrap();
        match entity.get_mut::<Body>() {
            Some(mut body) => super::put_eyes(eyes, height, &mut body, &mut transform),
            // Some tests' players are only eyes, with no body in the way.
            None => transform.translation = feet_below(eyes, height).as_vec3(),
        }
        entity.insert(transform);
    }

    /// The local player.
    pub fn local(app: &mut App) -> Entity {
        app.world_mut()
            .query_filtered::<Entity, With<LocalPlayer>>()
            .single(app.world())
            .unwrap()
    }

    /// Where the local player's eyes are, and which way they look.
    pub fn local_eyes(app: &mut App) -> Transform {
        let player = local(app);
        let world = app.world();
        eyes(
            world.get::<Transform>(player).unwrap(),
            world.get::<Player>(player).unwrap(),
            world.get::<Look>(player).unwrap(),
        )
    }

    /// Puts the local player's eyes at `eyes`, looking the way they face.
    pub fn put_local_eyes(app: &mut App, eyes: Transform) {
        let player = local(app);
        put_eyes(app.world_mut(), player, eyes);
    }

    /// Where a player's eyes are drawn this frame.
    pub fn eye(app: &App, player: Entity) -> Vec3 {
        let world = app.world();
        eyes(
            world.get::<Transform>(player).unwrap(),
            world.get::<Player>(player).unwrap(),
            world.get::<Look>(player).unwrap(),
        )
        .translation
    }

    fn body(app: &App, player: Entity) -> Body {
        app.world().get::<Body>(player).unwrap().clone()
    }

    fn player(app: &App, entity: Entity) -> Player {
        app.world().get::<Player>(entity).unwrap().clone()
    }

    /// The keys held in these tests. Remove it to have the real keyboard
    /// set the controls instead.
    #[derive(Resource, Default)]
    pub struct HeldKeys(Vec<KeyCode>);

    /// The held keys as the local player's [`Controls`], as the client's
    /// keys give them (see `input::movement`), so these tests read as
    /// play does.
    fn press_held_keys(keys: Res<HeldKeys>, mut players: Query<&mut Controls, With<LocalPlayer>>) {
        let held = |key: KeyCode| keys.0.contains(&key);
        let axis = |positive: KeyCode, negative: KeyCode| {
            held(positive) as i8 as f64 - held(negative) as i8 as f64
        };
        for mut controls in &mut players {
            let new = Controls {
                forward: axis(KeyCode::KeyW, KeyCode::KeyS),
                right: axis(KeyCode::KeyD, KeyCode::KeyA),
                jump: held(KeyCode::Space),
                sneak: held(KeyCode::ShiftLeft) || held(KeyCode::ShiftRight),
                sprint: held(KeyCode::KeyF),
                toggle_fly: controls.toggle_fly,
                toggle_noclip: controls.toggle_noclip,
            };
            controls.set_if_neq(new);
        }
    }

    /// Holds these keys, and only these, from the next frame.
    pub fn hold(app: &mut App, keys: &[KeyCode]) {
        app.world_mut().resource_mut::<HeldKeys>().0 = keys.to_vec();
    }

    pub fn run(app: &mut App, seconds: f64) {
        let frame = match app.world().resource::<TimeUpdateStrategy>() {
            TimeUpdateStrategy::ManualDuration(frame) => frame.as_secs_f64(),
            _ => unreachable!(),
        };
        for _ in 0..(seconds / frame).round() as usize {
            app.update();
        }
    }

    #[test]
    fn the_player_falls_and_lands_on_the_ground() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let player = spawn(&mut app, DVec3::new(8.5, 12.0, 8.5));
        run(&mut app, 2.0);
        let body = body(&app, player);
        assert!(body.on_ground);
        assert!((body.position.y - 4.0).abs() < 1e-9, "{}", body.position);
        assert_eq!(body.velocity, DVec3::ZERO);
        // The body's transform is at its feet, and the eyes above them.
        let feet = app.world().get::<Transform>(player).unwrap().translation;
        assert!((feet.y - 4.0).abs() < 1e-4, "{feet}");
        let eye = eye(&app, player);
        assert!((eye.y - (4.0 + EYE_HEIGHT as f32)).abs() < 1e-4, "{eye}");
    }

    #[test]
    fn surface_details_do_not_change_a_walk() {
        let walk = |cover| {
            let mut app = app(IVec3::new(8, 8, 8), FRAME, |pos| {
                if pos.y == 4 && pos.z < 12 {
                    cover
                } else {
                    floor(4)(pos)
                }
            });
            let player = spawn(&mut app, DVec3::new(8.5, 4.0, 15.0));
            hold(&mut app, &[KeyCode::KeyW]);
            run(&mut app, 1.5);
            body(&app, player).position
        };
        let clear = walk(BlockState::AIR);
        assert!(clear.z < 11.);
        assert_eq!(walk(block("trace")), clear);
    }

    /// Walking, sprinting and sneaking settle at their speeds.
    #[test]
    fn walking_sprinting_and_sneaking_speeds() {
        for (keys, speed) in [
            (&[KeyCode::KeyW][..], WALK.speed),
            (&[KeyCode::KeyW, KeyCode::KeyF], WALK.speed * MOVE.sprint),
            (
                &[KeyCode::KeyW, KeyCode::ShiftLeft],
                WALK.speed * MOVE.sneak,
            ),
        ] {
            let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
            let player = spawn(&mut app, DVec3::new(8.5, 4.0, 15.0));
            run(&mut app, 0.1);
            hold(&mut app, keys);
            run(&mut app, 1.0);
            let start = body(&app, player).position;
            run(&mut app, 0.5);
            let moved = body(&app, player).position - start;
            assert!((moved.z / 0.5 + speed).abs() < 0.01, "{keys:?}: {moved}");
            assert!(moved.x.abs() < 1e-9 && moved.y.abs() < 1e-9, "{moved}");
        }
    }

    /// Flying settles at its speed, and faster sprinting. Ctrl with S isn't sprinting.
    #[test]
    fn flying_and_backwards_speeds() {
        for (flying, keys, speed) in [
            (true, &[KeyCode::KeyW][..], -MOVE.fly.speed),
            (
                true,
                &[KeyCode::KeyW, KeyCode::KeyF],
                -MOVE.fly.speed * MOVE.sprint_flying,
            ),
            (false, &[KeyCode::KeyS, KeyCode::KeyF], WALK.speed),
        ] {
            let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
            let player = spawn(
                &mut app,
                DVec3::new(8.5, if flying { 10.0 } else { 4.0 }, 8.5),
            );
            app.world_mut().get_mut::<Player>(player).unwrap().flying = flying;
            run(&mut app, 0.1);
            hold(&mut app, keys);
            run(&mut app, 0.4);
            // Back to where it started now and then, so it doesn't run out
            // of loaded world: speeds don't depend on where.
            for _ in 0..6 {
                app.world_mut().get_mut::<Body>(player).unwrap().position.z = 8.5;
                run(&mut app, 0.5);
            }
            app.world_mut().get_mut::<Body>(player).unwrap().position.z = 8.5;
            let start = self::body(&app, player).position;
            run(&mut app, 0.25);
            let moved = self::body(&app, player).position - start;
            assert!(
                (moved.z / 0.25 - speed).abs() < 0.02 * speed.abs(),
                "{keys:?}: {moved}"
            );
            assert!(!self::player(&app, player).sprinting || flying);
        }
    }

    /// Walking through a doorway a block wide and two high, in a wall.
    #[test]
    fn walking_fits_a_doorway_a_block_wide_and_two_high() {
        // A wall at z = 5, its doorway at x = 8, y 4 and 5.
        let world = |pos: IVec3| match pos {
            IVec3 { y: ..4, .. } => block("stone"),
            IVec3 {
                x: 8,
                y: 4..=5,
                z: 5,
            } => BlockState::AIR,
            IVec3 { y: 4..=6, z: 5, .. } => block("stone"),
            _ => BlockState::AIR,
        };
        let mut app = app(IVec3::new(8, 8, 8), FRAME, world);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        run(&mut app, 0.1);
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 1.5);
        let through = body(&app, player).position;
        assert!(through.z < 4.0, "{through}");
        assert_eq!(through.y, 4.0);
    }

    /// Sneaking lowers the eyes, easing down over a few ticks rather than
    /// at once, and standing up raises them again.
    #[test]
    fn sneaking_lowers_the_eyes() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        run(&mut app, 0.1);
        let eye = |app: &App| eye(app, player).y;
        assert!((eye(&app) - (4.0 + EYE_HEIGHT as f32)).abs() < 1e-4);
        hold(&mut app, &[KeyCode::ShiftLeft]);
        run(&mut app, 0.05);
        let partway = eye(&app);
        assert!(
            partway < 4.0 + EYE_HEIGHT as f32 && partway > 4.0 + SNEAK_EYE_HEIGHT as f32 + 0.1,
            "{partway}"
        );
        run(&mut app, 0.5);
        assert!((eye(&app) - (4.0 + SNEAK_EYE_HEIGHT as f32)).abs() < 1e-3);
        hold(&mut app, &[]);
        run(&mut app, 0.5);
        assert!((eye(&app) - (4.0 + EYE_HEIGHT as f32)).abs() < 1e-3);
    }

    /// Letting go stops the player quickly: within three fifths of a
    /// block walking and a block flying.
    #[test]
    fn letting_go_stops_quickly() {
        for (flying, limit) in [(false, 0.6), (true, 1.0)] {
            let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
            let player = spawn(
                &mut app,
                DVec3::new(8.5, if flying { 10.0 } else { 4.0 }, 15.0),
            );
            app.world_mut().get_mut::<Player>(player).unwrap().flying = flying;
            run(&mut app, 0.1);
            hold(&mut app, &[KeyCode::KeyW]);
            run(&mut app, 0.6);
            hold(&mut app, &[]);
            let from = body(&app, player).position;
            run(&mut app, 0.5);
            let after = body(&app, player);
            let slid = from.z - after.position.z;
            assert!(slid < limit, "flying {flying}: slid {slid}");
            assert!(
                after.velocity.length() < 0.5,
                "flying {flying}: {}",
                after.velocity
            );
        }
    }

    /// In the air, the player steers far less than on the ground.
    #[test]
    fn air_control_is_weak() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        run(&mut app, 0.1);
        hold(&mut app, &[KeyCode::Space]);
        run(&mut app, STEP.as_secs_f64());
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 0.25);
        let body = body(&app, player);
        assert!(!body.on_ground);
        // Air: 4.6 × (1 − e^(−0.25 / 0.3)) ≈ 2.6; the ground would be
        // 4.6 × (1 − e^(−0.25 / 0.12)) ≈ 4.0.
        assert!((2.4..2.8).contains(&-body.velocity.z), "{}", body.velocity);
    }

    /// Sprint-jumping gets a push forward, so it's faster than sprinting.
    #[test]
    fn sprint_jumping_beats_sprinting() {
        let distance = |keys: &[KeyCode]| {
            let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
            let player = spawn(&mut app, DVec3::new(8.5, 4.0, 23.0));
            run(&mut app, 0.1);
            hold(&mut app, keys);
            run(&mut app, 1.5);
            8.5 - body(&app, player).position.z
        };
        let sprint = distance(&[KeyCode::KeyW, KeyCode::KeyF]);
        let jump = distance(&[KeyCode::KeyW, KeyCode::KeyF, KeyCode::Space]);
        assert!(jump > sprint + 0.5, "{jump} vs {sprint}");
    }

    /// The fixture, its player jumping `height` blocks up in `rise`
    /// seconds.
    fn with_jump(height: f32, rise: f32) -> Content {
        let mut content = fixture().clone();
        content.players.get_mut("fixture:human").unwrap().jump = JumpRules { height, rise };
        content
    }

    /// Jumps like the test mods' player's, and one two blocks high.
    const JUMPS: [(f32, f32); 2] = [(1.3, 0.30326), (2.25, 0.34)];

    /// Jumping under a low ceiling bumps the head and comes straight back
    /// down, rather than sticking to it.
    #[test]
    fn ceilings_stop_jumps() {
        for (height, rise) in JUMPS {
            jump_under_a_ceiling(with_jump(height, rise));
        }
    }

    fn jump_under_a_ceiling(content: Content) {
        // Floor top at 4, ceiling from 6: a little above the head.
        let world = |pos: IVec3| match pos.y {
            ..4 | 6 => block("stone"),
            _ => BlockState::AIR,
        };
        let mut app = app(IVec3::new(8, 8, 8), FRAME, world);
        app.insert_resource(content);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        run(&mut app, 0.1);
        hold(&mut app, &[KeyCode::Space]);
        run(&mut app, STEP.as_secs_f64());
        hold(&mut app, &[]);
        let mut peak: f64 = 0.0;
        for _ in 0..12 {
            run(&mut app, STEP.as_secs_f64());
            let body = body(&app, player);
            peak = peak.max(body.position.y);
            if body.position.y > 6.0 - SIZE.y - 1e-9 {
                assert!(body.velocity.y <= 0.0, "{}", body.velocity);
            }
        }
        assert!((peak - (6.0 - SIZE.y)).abs() < 1e-9, "{peak}");
        assert!(body(&app, player).on_ground, "back down within 0.2 s");
    }

    /// The planet's gravity makes falls and jumps slower or faster, but a
    /// long fall levels off at the same speed.
    #[test]
    fn a_planets_gravity_pulls_harder_or_less() {
        // The time to fall 4 blocks, the jump's peak and the fastest fall.
        let on = |gravity: f32| {
            let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(-12));
            let mut content = fixture().clone();
            for planet in &mut content.planets {
                planet.gravity = gravity;
            }
            app.insert_resource(content);
            let player = spawn(&mut app, DVec3::new(8.5, -8.0, 8.5));
            let mut steps = 0;
            while !body(&app, player).on_ground {
                run(&mut app, STEP.as_secs_f64());
                steps += 1;
                assert!(steps < 1000, "it never landed");
            }
            hold(&mut app, &[KeyCode::Space]);
            run(&mut app, 0.1);
            hold(&mut app, &[]);
            let mut peak: f64 = 0.0;
            for _ in 0..180 {
                run(&mut app, STEP.as_secs_f64());
                peak = peak.max(body(&app, player).position.y + 12.0);
            }
            let mut falling = app.world_mut().get_mut::<Body>(player).unwrap();
            falling.teleport(DVec3::new(8.5, 30.0, 8.5));
            falling.velocity.y = -MOVE.terminal_speed;
            run(&mut app, 0.1);
            (steps, peak, -body(&app, player).velocity.y)
        };
        let (steps, peak, fastest) = on(1.0);
        let (light_steps, light_peak, light_fastest) = on(0.5);
        let (heavy_steps, heavy_peak, heavy_fastest) = on(2.0);
        assert!(
            heavy_steps < steps && steps < light_steps,
            "{heavy_steps} {steps} {light_steps}"
        );
        // Twice as high at half the gravity, near enough.
        assert!(
            (1.9..2.1).contains(&(light_peak / peak)),
            "{light_peak} {peak}"
        );
        assert!(
            (0.45..0.55).contains(&(heavy_peak / peak)),
            "{heavy_peak} {peak}"
        );
        for fastest in [fastest, light_fastest, heavy_fastest] {
            assert!((fastest - MOVE.terminal_speed).abs() < 1e-6, "{fastest}");
        }
    }

    /// A jump goes as high as the player's rules say, in as long.
    #[test]
    fn jumps_go_as_the_players_rules_say() {
        for (height, rise) in JUMPS {
            let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
            app.insert_resource(with_jump(height, rise));
            let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
            run(&mut app, 0.1);
            hold(&mut app, &[KeyCode::Space]);
            let (mut peak, mut at): (f64, usize) = (0.0, 0);
            let mut jumps = 0;
            for step in 1..=30 {
                run(&mut app, STEP.as_secs_f64());
                let up = body(&app, player).position.y - 4.0;
                if up > peak {
                    (peak, at) = (up, step);
                }
                jumps += self::player(&app, player).jumped as u32;
            }
            // Sampled a step at a time, it's a hair under the top.
            let height = f64::from(height);
            assert!((height - 0.005..=height + 1e-6).contains(&peak), "{peak}");
            let took = at as f64 * STEP.as_secs_f64();
            assert!((took - f64::from(rise)).abs() < 0.02, "{took}");
            // Half a second: the one jump, said by the step that made it.
            assert_eq!(jumps, 1);
        }
    }

    /// Running at a wall with jump held, over one a little lower than the
    /// jump, and not one half a block higher: two blocks but not two and a
    /// half for a jump of 2.25.
    #[test]
    fn jumps_clear_walls_their_height_and_no_higher() {
        // Heading north to a wall from z = 5 on, `halves` half blocks high.
        let gets_up = |(height, rise), halves: i32| {
            let world = move |pos: IVec3| match (pos.y, pos.z) {
                (y, _) if y < 4 => block("stone"),
                (y, ..5) if y < 4 + halves / 2 => block("stone"),
                (y, ..5) if y == 4 + halves / 2 && halves % 2 == 1 => block("slab(stone)"),
                _ => BlockState::AIR,
            };
            let mut app = app(IVec3::new(8, 8, 8), FRAME, world);
            app.insert_resource(with_jump(height, rise));
            let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
            run(&mut app, 0.1);
            hold(&mut app, &[KeyCode::KeyW, KeyCode::Space]);
            run(&mut app, 2.0);
            body(&app, player).position.z < 4.5
        };
        let [low, high] = JUMPS;
        assert_eq!([2, 3].map(|halves| gets_up(low, halves)), [true, false]);
        assert_eq!([4, 5].map(|halves| gets_up(high, halves)), [true, false]);
    }

    #[test]
    fn successive_steps_keep_speed_with_headroom_and_stop_without_it() {
        for clearance in [2, 3, 10] {
            let mut app = app(IVec3::splat(8), FRAME, move |pos| {
                let ground = 4 + (11 - pos.z).clamp(0, 6);
                if pos.y < ground || pos.y >= ground + clearance {
                    block("stone")
                } else {
                    BlockState::AIR
                }
            });
            app.insert_resource(with_jump(2.25, 0.34));
            let entity = spawn(&mut app, DVec3::new(8.5, 4., 12.5));
            hold(&mut app, &[KeyCode::KeyW]);
            run(&mut app, 0.8);
            assert_eq!(body(&app, entity).position.y, 4.);
            hold(&mut app, &[KeyCode::KeyW, KeyCode::Space]);
            let mut first_peak: f64 = 0.;
            let mut clearing_speed = None;
            for i in 0..150 {
                app.update();
                let b = body(&app, entity);
                if i < 18 {
                    first_peak = first_peak.max(b.position.y);
                }
                if b.position.y >= 5. && b.position.z < 11.35 {
                    clearing_speed.get_or_insert(-b.velocity.z);
                }
                if b.position.y >= 10. && b.position.z < 6. {
                    break;
                }
            }
            let b = body(&app, entity);
            if clearance == 2 {
                assert!(b.position.z >= 11.35 - 1e-6 && first_peak < 5.);
            } else {
                assert!(
                    (5.05..5.16).contains(&first_peak),
                    "{clearance} {first_peak}"
                );
                assert!(clearing_speed.unwrap() > 1.5);
                assert!(
                    b.position.z < 6. && b.position.y >= 10.,
                    "{clearance} {b:?}"
                );
            }
        }
    }

    #[test]
    fn pre_landing_tap_is_consumed_once_or_expires() {
        for (feet, expected) in [(4.03, 1), (6., 0)] {
            let mut app = app(IVec3::splat(8), FRAME, floor(4));
            let entity = spawn(&mut app, DVec3::new(8.5, feet, 8.5));
            app.world_mut().get_mut::<Body>(entity).unwrap().velocity.y = -1.;
            hold(&mut app, &[KeyCode::Space]);
            app.update();
            hold(&mut app, &[]);
            let pending = Motion::of(&body(&app, entity), &player(&app, entity));
            assert!(pending.buffered_jump > 0);
            assert!(!pending.matches(&Motion {
                jump_held: !pending.jump_held,
                ..pending
            }));
            assert!(!pending.matches(&Motion {
                buffered_jump: 0,
                ..pending
            }));
            let mut restored = Player::default();
            let mut copy = body(&app, entity);
            pending.put(&mut copy, &mut restored);
            assert!(pending.matches(&Motion::of(&copy, &restored)));
            let mut jumps = 0;
            for _ in 0..80 {
                app.update();
                jumps += usize::from(player(&app, entity).jumped);
            }
            assert_eq!(jumps, expected);
        }
    }

    /// Walking climbs a slab, then a block on from the slab (half a block
    /// up again), and stops at a wall a block higher; with jump held, it
    /// hops up that.
    #[test]
    fn walking_climbs_slabs_and_jumping_climbs_blocks() {
        // Heading north (−Z) from z = 8.5 on a floor with its top at 4.
        let world = |pos: IVec3| match (pos.y, pos.z) {
            (y, _) if y < 4 => block("stone"),
            (4, 5..=6) => block("slab(stone)"),
            (4, ..=4) | (5, ..=3) => block("stone"),
            _ => BlockState::AIR,
        };
        let mut app = app(IVec3::new(8, 8, 8), FRAME, world);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        run(&mut app, 0.1);
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 2.0);
        let stopped = body(&app, player);
        assert!(
            (stopped.position.y - 5.0).abs() < 1e-9,
            "{}",
            stopped.position
        );
        assert!(
            (stopped.position.z - (4.0 + SIZE.z / 2.0)).abs() < 1e-9,
            "{}",
            stopped.position
        );
        hold(&mut app, &[KeyCode::KeyW, KeyCode::Space]);
        run(&mut app, 1.0);
        let up = body(&app, player);
        assert!(up.position.z < 4.0, "{}", up.position);
        assert!(up.position.y >= 6.0 - 1e-9, "{}", up.position);
    }

    /// Sneaking, the player stops at the edge with the body still over it.
    #[test]
    fn sneaking_doesnt_walk_off_edges() {
        // A platform ending at z = 6.
        let world = |pos: IVec3| {
            if pos.y < 4 && pos.z >= 6 || pos.y < 0 {
                block("stone")
            } else {
                BlockState::AIR
            }
        };
        let mut app = app(IVec3::new(8, 8, 8), FRAME, world);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        run(&mut app, 0.1);
        hold(&mut app, &[KeyCode::KeyW, KeyCode::ShiftLeft]);
        run(&mut app, 4.0);
        let sneaking = body(&app, player);
        assert!(sneaking.on_ground);
        // Held at the edge, it doesn't build up speed to fly off with.
        assert_eq!(sneaking.velocity.z, 0.0);
        assert_eq!(sneaking.position.y, 4.0);
        assert!(
            sneaking.position.z + SIZE.z / 2.0 > 6.0,
            "{}",
            sneaking.position
        );
        // A sneaking jump carries on over the edge.
        hold(
            &mut app,
            &[KeyCode::KeyW, KeyCode::ShiftLeft, KeyCode::Space],
        );
        run(&mut app, 0.3);
        // All of the body past the edge at z = 6.
        let past = body(&app, player).position;
        assert!(past.z + SIZE.z / 2.0 < 6.0, "{past}");
    }

    /// Without sneaking, the player walks off.
    #[test]
    fn walking_goes_off_edges() {
        let world = |pos: IVec3| {
            if pos.y < 4 && pos.z >= 6 || pos.y < 0 {
                block("stone")
            } else {
                BlockState::AIR
            }
        };
        let mut app = app(IVec3::new(8, 8, 8), FRAME, world);
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        run(&mut app, 0.1);
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 1.5);
        assert!(body(&app, player).position.y < 4.0);
    }

    /// Between physics steps, the eyes are drawn part of the way from the
    /// last position to the new one.
    #[test]
    fn the_eyes_are_drawn_between_steps() {
        let mut app = app(IVec3::new(8, 8, 8), STEP / 2, floor(4));
        let player = spawn(&mut app, DVec3::new(8.5, 10.0, 8.5));
        app.world_mut().get_mut::<Player>(player).unwrap().flying = true;
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 0.5);
        let mut fractions = Vec::new();
        for _ in 0..4 {
            run(&mut app, STEP.as_secs_f64() / 2.0);
            let body = body(&app, player);
            let eye = eye(&app, player);
            let (from, to) = (body.previous.z, body.position.z);
            assert!(to < from, "moving north");
            fractions.push((eye.z as f64 - from) / (to - from));
        }
        // Every other frame has no step, so it's drawn half way.
        assert!(
            fractions.iter().any(|f| (f - 0.5).abs() < 0.01),
            "{fractions:?}"
        );
        assert!(
            fractions.iter().all(|f| (-0.01..=1.01).contains(f)),
            "{fractions:?}"
        );
    }

    /// Between physics steps, the eyes are drawn part of the way from the
    /// last step's height to the new one's as they lower for sneaking.
    #[test]
    fn the_eye_height_is_drawn_between_steps() {
        let mut app = app(IVec3::new(8, 8, 8), STEP / 2, floor(4));
        let entity = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        run(&mut app, 0.1);
        hold(&mut app, &[KeyCode::ShiftLeft]);
        run(&mut app, STEP.as_secs_f64());
        let mut fractions = Vec::new();
        for _ in 0..4 {
            run(&mut app, STEP.as_secs_f64() / 2.0);
            let player = player(&app, entity);
            let (from, to) = (player.previous_eye_height, player.eye_height);
            assert!(to < from, "lowering");
            let eye = eye(&app, entity);
            fractions.push((eye.y as f64 - 4.0 - from) / (to - from));
        }
        // Every other frame has no step, so it's drawn half way.
        assert!(
            fractions.iter().filter(|f| (*f - 0.5).abs() < 0.01).count() == 2,
            "{fractions:?}"
        );
    }

    /// The fixed step makes the path the same at any frame rate, including
    /// long frames from lag.
    #[test]
    fn frame_rate_doesnt_change_the_path() {
        let path = |frame: Duration| {
            let mut app = app(IVec3::new(8, 8, 8), frame, floor(4));
            let player = spawn(&mut app, DVec3::new(8.5, 9.0, 8.5));
            hold(&mut app, &[KeyCode::KeyW, KeyCode::KeyD, KeyCode::Space]);
            run(&mut app, 1.2);
            body(&app, player).position
        };
        let reference = path(STEP);
        for frame in [STEP / 2, STEP * 3, Duration::from_millis(200)] {
            let other = path(frame);
            assert!(
                other.abs_diff_eq(reference, 1e-9),
                "{frame:?}: {other} vs {reference}"
            );
        }
    }

    /// Falling for a long way, and landing on a single layer, far from the
    /// origin.
    #[test]
    fn long_falls_land_far_from_the_origin() {
        let x = 30_000_000;
        let world = move |pos: IVec3| {
            if pos.y == -12 {
                block("stone")
            } else {
                BlockState::AIR
            }
        };
        let mut app = app(IVec3::new(x, 0, x), Duration::from_millis(100), world);
        let feet = DVec3::new(x as f64 + 0.5, 20.0, x as f64 + 0.5);
        let player = spawn(&mut app, feet);
        // A fast fall, drifting sideways.
        app.world_mut().get_mut::<Body>(player).unwrap().velocity = DVec3::new(3.0, -70.0, 0.0);
        run(&mut app, 3.0);
        let landed = body(&app, player);
        assert!(landed.on_ground, "{}", landed.position);
        assert_eq!(landed.position.y, -11.0);
        assert!(landed.position.x > feet.x + 0.1, "{}", landed.position);
        assert_eq!(landed.position.z, feet.z);
    }

    /// In the unloaded world, the player waits.
    #[test]
    fn the_player_waits_where_the_world_isnt_loaded() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let feet = DVec3::new(500.5, 9.0, 8.5);
        let player = spawn(&mut app, feet);
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 1.0);
        assert_eq!(body(&app, player).position, feet);
    }

    /// Stone below `floor`, then water up to (not including) `top`.
    fn pool(floor: i32, top: i32) -> impl Fn(IVec3) -> BlockState {
        move |pos| {
            if pos.y < floor {
                block("stone")
            } else if pos.y < top {
                block("water")
            } else {
                BlockState::AIR
            }
        }
    }

    #[test]
    fn swim_ascent_depends_on_the_fluid_even_against_a_wall() {
        for (fluid, factor) in [("water", 0.5), ("oil", 0.3), ("lava", 0.25)] {
            for wall in [false, true] {
                let mut app = app(IVec3::new(8, 8, 8), FRAME, move |pos| {
                    if wall && pos.z < 8 {
                        block("stone")
                    } else {
                        block(fluid)
                    }
                });
                let player = spawn(&mut app, DVec3::new(8.5, 3., 8.5));
                hold(&mut app, &[KeyCode::Space, KeyCode::KeyW]);
                run(&mut app, 1.5);
                let speed = body(&app, player).velocity.y;
                let target = if wall { SWIM.climb } else { SWIM.rise };
                assert!(
                    (speed - target * factor).abs() < 0.03,
                    "{fluid} wall={wall} speed={speed}"
                );
            }
        }
    }

    /// Water half as deep as the player slows walking to its
    /// `move_speed`: half.
    #[test]
    fn wading_is_slower() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, pool(4, 5));
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 15.0));
        run(&mut app, 0.1);
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 1.0);
        let start = body(&app, player).position;
        run(&mut app, 0.5);
        let moved = body(&app, player).position - start;
        assert!((moved.z / 0.5 + WALK.speed * 0.5).abs() < 0.01, "{moved}");
    }

    /// In deep water the player sinks slowly, and holding Space swims up to
    /// the surface and stays there, feet near enough it to step out.
    #[test]
    fn swimming_sinks_slowly_and_space_swims_up() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, pool(0, 12));
        let player = spawn(&mut app, DVec3::new(8.5, 8.0, 8.5));
        run(&mut app, 2.0);
        let sinking = body(&app, player).velocity.y;
        // Water's `move_speed` is a half.
        assert!(
            (sinking + SWIM.sink * 0.5).abs() < 0.05,
            "sinks at {sinking}"
        );

        hold(&mut app, &[KeyCode::Space]);
        // Off the bottom and up: swimming, never a jump.
        for _ in 0..(6.0 / FRAME.as_secs_f64()) as usize {
            run(&mut app, FRAME.as_secs_f64());
            assert!(!self::player(&app, player).jumped);
        }
        let mut lowest = f64::MAX;
        let mut highest = f64::MIN;
        for _ in 0..120 {
            run(&mut app, FRAME.as_secs_f64());
            let feet = body(&app, player).position.y;
            lowest = lowest.min(feet);
            highest = highest.max(feet);
        }
        // The surface is at 12. Floating there, the feet stay under it, but
        // within a step of it.
        assert!(highest < 12.0, "{highest}");
        assert!(lowest > 12.0 - STEP_HEIGHT - 0.05, "{lowest}");
    }

    /// Shift dives, faster than sinking, and doesn't sneak: the eyes stay
    /// where they are and nothing slows.
    #[test]
    fn shift_dives() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, pool(0, 12));
        let player = spawn(&mut app, DVec3::new(8.5, 10.0, 8.5));
        hold(&mut app, &[KeyCode::ShiftLeft]);
        run(&mut app, 1.5);
        let diving = body(&app, player).velocity.y;
        assert!((diving + SWIM.dive * 0.5).abs() < 0.05, "dives at {diving}");
        const { assert!(SWIM.dive > SWIM.sink) };
        let player = self::player(&app, player);
        assert!(!player.sneaking);
        assert_eq!(player.eye_height, EYE_HEIGHT);
    }

    /// Sprinting while swimming swims fast the way the player looks, down
    /// too, lying flat: a short body and low eyes. Letting go of sprint in
    /// open water stands it up again.
    #[test]
    fn sprint_swimming_goes_where_you_look_lying_flat() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, pool(-16, 12));
        let player = spawn(&mut app, DVec3::new(8.5, 8.0, 8.5));
        // North and 30° down.
        let look = Look {
            yaw: 0.0,
            pitch: -std::f32::consts::FRAC_PI_6,
        };
        *app.world_mut().get_mut::<Look>(player).unwrap() = look;
        hold(&mut app, &[KeyCode::KeyW, KeyCode::KeyF]);
        // Long enough to settle: ten responses.
        run(&mut app, SWIM.sprint_response * 10.0);
        let velocity = body(&app, player).velocity;
        let expected = look.rotation().as_dquat() * DVec3::NEG_Z * SWIM.sprint * 0.5;
        assert!(
            velocity.distance(expected) < 0.05,
            "{velocity} not {expected}"
        );
        assert!(velocity.length() > SWIM.rise * 0.5, "faster than swimming");
        let swimmer = self::player(&app, player);
        assert!(swimmer.swimming && swimmer.sprinting);
        assert_eq!(body(&app, player).size.y, SWIM.pose_height);
        assert!((swimmer.eye_height - SWIM.pose_eye_height).abs() < 0.01);
        // Back to swimming: it stands up, there being room.
        hold(&mut app, &[]);
        run(&mut app, 1.0);
        let swimmer = self::player(&app, player);
        assert!(!swimmer.swimming);
        assert_eq!(body(&app, player).size, SIZE);
        assert!((swimmer.eye_height - EYE_HEIGHT).abs() < 0.01);
    }

    /// Sprint-swimming at the surface looking a little up swims along
    /// it, lying flat all the way, rather than out of the water and back
    /// in.
    #[test]
    fn sprint_swimming_up_at_the_surface_stays_a_swim() {
        for pitch in [0.1, 0.5, 1.0, 1.5] {
            sprint_swim_up_to_the_surface(pitch);
        }
    }

    /// [`sprint_swimming_up_at_the_surface_stays_a_swim`], looking `pitch`
    /// radians up, from two blocks down.
    fn sprint_swim_up_to_the_surface(pitch: f32) {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, pool(0, 12));
        let player = spawn(&mut app, DVec3::new(8.5, 10.0, 15.0));
        *app.world_mut().get_mut::<Look>(player).unwrap() = Look { yaw: 0.0, pitch };
        hold(&mut app, &[KeyCode::KeyW, KeyCode::KeyF]);
        run(&mut app, 0.2);
        for _ in 0..(4.0 / FRAME.as_secs_f64()) as usize {
            run(&mut app, FRAME.as_secs_f64());
            assert!(
                self::player(&app, player).swimming,
                "{pitch}: {}",
                body(&app, player).position
            );
            // Back where it started now and then, to stay in the loaded
            // world.
            let mut body = app.world_mut().get_mut::<Body>(player).unwrap();
            if body.position.z < 2.0 {
                body.position.z = 15.0;
            }
        }
        let feet = body(&app, player).position.y;
        assert!(
            (11.0..12.0).contains(&feet),
            "{pitch}: at the surface: {feet}"
        );
    }

    /// Lying flat, the swimmer fits through a gap a block high in an
    /// underwater wall, and stays flat while it's in it, with no room to
    /// stand.
    #[test]
    fn sprint_swimming_fits_through_a_gap_a_block_high() {
        // Water to 12 over stone below 6, and a wall across z 4 with a
        // gap at y 6.
        let mut app = app_with_wall();
        let player = spawn(&mut app, DVec3::new(8.5, 6.0, 9.5));
        hold(&mut app, &[KeyCode::KeyW, KeyCode::KeyF]);
        run(&mut app, 3.0);
        let feet = body(&app, player).position;
        assert!(feet.z < 3.5, "through the gap: {feet}");

        // Stopped in the gap: still flat.
        hold(&mut app, &[]);
        {
            let mut body = app.world_mut().get_mut::<Body>(player).unwrap();
            body.teleport(DVec3::new(8.5, 6.0, 4.5));
        }
        run(&mut app, 0.5);
        assert!(self::player(&app, player).swimming, "no room to stand");
        assert_eq!(body(&app, player).size.y, SWIM.pose_height);

        // Without lying flat the wall stops it.
        let mut app = app_with_wall();
        let player = spawn(&mut app, DVec3::new(8.5, 6.0, 9.5));
        hold(&mut app, &[KeyCode::KeyW]);
        run(&mut app, 4.0);
        assert!(
            body(&app, player).position.z > 5.0,
            "{}",
            body(&app, player).position
        );
    }

    /// The pool and wall of [`sprint_swimming_fits_through_a_gap_a_block_high`].
    fn app_with_wall() -> App {
        app(IVec3::new(8, 8, 8), FRAME, |pos: IVec3| {
            if pos.y < 6 || (pos.z == 4 && pos.y != 6) {
                block("stone")
            } else if pos.y < 12 {
                block("water")
            } else {
                BlockState::AIR
            }
        })
    }

    /// Swimming up against the side of a pool climbs out onto it, as high
    /// above the water as a jump gets up, going up the wall underwater no
    /// faster for a higher jump.
    #[test]
    fn swimming_into_a_wall_climbs_out() {
        for ((height, rise), blocks, out) in [
            (JUMPS[0], 1, true),
            (JUMPS[0], 2, false),
            (JUMPS[1], 2, true),
            (JUMPS[1], 3, false),
            // A slow jump, under gentle gravity.
            ((1.3, 0.8), 1, true),
            ((1.3, 0.8), 2, false),
        ] {
            // Water below 12 for z under 12, and stone past it beyond.
            let mut app = app(IVec3::new(8, 8, 8), FRAME, |pos: IVec3| {
                if pos.y < 0 || (pos.z >= 12 && pos.y < 12 + blocks) {
                    block("stone")
                } else if pos.y < 12 {
                    block("water")
                } else {
                    BlockState::AIR
                }
            });
            app.insert_resource(with_jump(height, rise));
            let player = spawn(&mut app, DVec3::new(8.5, 1.0, 8.5));
            // Facing +Z.
            app.world_mut().get_mut::<Look>(player).unwrap().yaw = std::f32::consts::PI;
            hold(&mut app, &[KeyCode::Space, KeyCode::KeyW]);
            let mut fastest: f64 = 0.0;
            for _ in 0..(7.0 / STEP.as_secs_f64()) as usize {
                run(&mut app, STEP.as_secs_f64());
                let body = body(&app, player);
                if body.position.y + SIZE.y < 12.0 {
                    fastest = fastest.max(body.velocity.y);
                }
            }
            assert!((SWIM.rise..=SWIM.climb).contains(&fastest), "{fastest}");
            let feet = body(&app, player).position;
            let got_out = feet.z > 12.3 && feet.y >= f64::from(12 + blocks);
            assert_eq!(got_out, out, "{blocks} blocks, jumping {height}: {feet}");
        }
    }

    /// Water short of its bank by an eighth of a block, as the land's is
    /// made, is swum out of the same.
    #[test]
    fn swimming_climbs_out_of_water_below_its_bank() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, |pos: IVec3| {
            if pos.y < 0 || (pos.z >= 12 && pos.y < 12) {
                block("stone")
            } else if pos.y < 12 {
                block("water")
            } else {
                BlockState::AIR
            }
        });
        let mut chunks = app.world_mut().query::<(&ChunkCoord, &mut Chunk)>();
        for (coord, mut chunk) in chunks.iter_mut(app.world_mut()) {
            for index in 0..CHUNK_VOLUME {
                let local = Chunk::position_of(index);
                if (coord.origin() + local).y == 11 && chunk.fluid_at(local).is_some() {
                    chunk.set_fluid_at(local, VoxelFluid::of(block("water"), 875), FULL_FLUID);
                }
            }
        }
        let player = spawn(&mut app, DVec3::new(8.5, 1.0, 8.5));
        app.world_mut().get_mut::<Look>(player).unwrap().yaw = std::f32::consts::PI;
        hold(&mut app, &[KeyCode::Space, KeyCode::KeyW]);
        run(&mut app, 7.0);
        let feet = body(&app, player).position;
        assert!(feet.z > 12.3 && feet.y >= 12.0, "{feet}");
    }

    /// A long fall into deep water slows to a sink rather than hitting the
    /// bottom at full speed.
    #[test]
    fn deep_water_breaks_a_fall() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, pool(-8, 12));
        let player = spawn(&mut app, DVec3::new(8.5, 22.0, 8.5));
        run(&mut app, 2.0);
        let body = body(&app, player);
        assert!(body.position.y < 12.0, "in the water: {}", body.position.y);
        assert!(body.velocity.y > -3.0, "slowed: {}", body.velocity.y);
    }

    /// Another body, with no camera and not the local player, walks with
    /// the same physics from its own controls, and the keys move only the
    /// local player.
    #[test]
    fn a_second_body_walks_without_a_camera() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let local = spawn(&mut app, DVec3::new(8.5, 4.0, 15.0));
        let other = app
            .world_mut()
            .spawn((
                Player::default(),
                Body::new(DVec3::new(4.5, 4.0, 15.0), SIZE, STEP_HEIGHT),
                Controls {
                    forward: 1.0,
                    ..default()
                },
            ))
            .id();
        assert!(app.world().get::<LocalPlayer>(other).is_none());
        run(&mut app, 1.1);
        let start = body(&app, other).position;
        run(&mut app, 0.5);
        let moved = body(&app, other).position - start;
        assert!((moved.z / 0.5 + WALK.speed).abs() < 0.01, "{moved}");
        assert_eq!(body(&app, local).position.z, 15.0, "no keys held");
        // Its transform follows its body, as the local player's does.
        let feet = app.world().get::<Transform>(other).unwrap().translation;
        assert!(feet.distance(body(&app, other).previous.as_vec3()) < 1e-4);

        // Keys held move the local player, and leave the other's controls
        // alone: turned to face east, it walks east.
        app.world_mut().get_mut::<Look>(other).unwrap().yaw = -std::f32::consts::FRAC_PI_2;
        hold(&mut app, &[KeyCode::KeyD]);
        run(&mut app, 1.0);
        assert!(body(&app, local).position.x > 8.5 + 2.0);
        let other_now = body(&app, other).velocity;
        assert!((other_now.x - WALK.speed).abs() < 0.01, "{other_now}");
        assert_eq!(
            *app.world().get::<Controls>(other).unwrap(),
            Controls {
                forward: 1.0,
                ..default()
            }
        );
    }

    /// A body that isn't the local player starts and stops flying when its
    /// controls ask, once for each request.
    #[test]
    fn controls_toggle_flying() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let other = app
            .world_mut()
            .spawn((
                Player::default(),
                Body::new(DVec3::new(4.5, 4.0, 8.5), SIZE, STEP_HEIGHT),
                Controls {
                    toggle_fly: true,
                    jump: true,
                    ..default()
                },
            ))
            .id();
        run(&mut app, 0.5);
        assert!(self::player(&app, other).flying);
        assert!(!app.world().get::<Controls>(other).unwrap().toggle_fly);
        // Flying with jump held rises; it didn't jump and land.
        assert!(
            body(&app, other).position.y > 5.0,
            "{}",
            body(&app, other).position
        );
        app.world_mut()
            .get_mut::<Controls>(other)
            .unwrap()
            .toggle_fly = true;
        run(&mut app, STEP.as_secs_f64());
        assert!(!self::player(&app, other).flying);
    }

    /// A player that can't fly (in survival) doesn't start when asked,
    /// and one flying as it loses the right comes down.
    #[test]
    fn only_a_player_who_can_fly_flies() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let other = app
            .world_mut()
            .spawn((
                Player {
                    can_fly: false,
                    ..default()
                },
                Body::new(DVec3::new(4.5, 4.0, 8.5), SIZE, STEP_HEIGHT),
                Controls {
                    toggle_fly: true,
                    ..default()
                },
            ))
            .id();
        run(&mut app, 0.2);
        assert!(!self::player(&app, other).flying);
        assert!(!app.world().get::<Controls>(other).unwrap().toggle_fly);
        let mut player = app.world_mut().get_mut::<Player>(other).unwrap();
        player.can_fly = true;
        player.flying = true;
        app.world_mut()
            .get_mut::<Body>(other)
            .unwrap()
            .teleport(DVec3::new(4.5, 7.0, 8.5));
        run(&mut app, 0.1);
        assert!(self::player(&app, other).flying);
        app.world_mut().get_mut::<Player>(other).unwrap().can_fly = false;
        run(&mut app, 0.5);
        assert!(!self::player(&app, other).flying);
        assert!(body(&app, other).position.y < 7.0, "it falls");
        let mut pilot = app.world_mut().get_mut::<Player>(other).unwrap();
        pilot.lift = Some(crate::portable::Lift {
            acceleration: 80.,
            speed: 12.,
            descent: 3.,
            watts: 2000,
            available: 2000,
        });
        app.world_mut()
            .get_mut::<Body>(other)
            .unwrap()
            .teleport(DVec3::new(4.5, 7.0, 8.5));
        let mut controls = app.world_mut().get_mut::<Controls>(other).unwrap();
        controls.jump = true;
        controls.toggle_fly = true;
        controls.toggle_noclip = true;
        // Two fixed steps in a single frame must not reuse the first
        // step's rounding credit. Replaying the inputs must agree.
        let before = Motion::of(&body(&app, other), &self::player(&app, other));
        app.insert_resource(TimeUpdateStrategy::ManualDuration(STEP * 2));
        let two_steps = STEP.as_secs_f64() * 2.;
        run(&mut app, two_steps);
        let predicted = Motion::of(&body(&app, other), &self::player(&app, other));
        assert_eq!(predicted.lift_credit, 20);
        assert_eq!(self::player(&app, other).lift.unwrap().available, 1933);
        let world = app.world_mut();
        let (mut body_now, mut pilot) = world
            .query::<(&mut Body, &mut Player)>()
            .get_mut(world, other)
            .unwrap();
        before.put(&mut body_now, &mut pilot);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(STEP));
        run(&mut app, two_steps);
        assert!(predicted.matches(&Motion::of(&body(&app, other), &self::player(&app, other))));
        assert!(!self::player(&app, other).flying && !self::player(&app, other).noclip);
        assert_eq!(self::player(&app, other).lift_cost, 33);
        let rising = body(&app, other).velocity.y;
        assert!(rising > 0.);
        app.world_mut().get_mut::<Controls>(other).unwrap().jump = false;
        run(&mut app, 0.1);
        assert_eq!(self::player(&app, other).lift_cost, 0);
        assert!(body(&app, other).velocity.y < rising);
        app.world_mut()
            .get_mut::<Player>(other)
            .unwrap()
            .lift
            .as_mut()
            .unwrap()
            .available = 0;
        run(&mut app, 0.3);
        assert!((-3.0..0.).contains(&body(&app, other).velocity.y));
        app.world_mut().get_mut::<Player>(other).unwrap().lift = None;
        // Asking to fly as it falls doesn't stop its fall either.
        app.world_mut()
            .get_mut::<Body>(other)
            .unwrap()
            .teleport(DVec3::new(4.5, 7.0, 8.5));
        run(&mut app, 0.15);
        let falling = body(&app, other).velocity.y;
        assert!(falling < -1.0, "{falling}");
        app.world_mut()
            .get_mut::<Controls>(other)
            .unwrap()
            .toggle_fly = true;
        run(&mut app, STEP.as_secs_f64());
        assert!(body(&app, other).velocity.y < falling, "still falling");
    }

    /// Asks `player` to toggle flying through blocks on its next step.
    fn toggle_noclip(app: &mut App, player: Entity) {
        app.world_mut()
            .get_mut::<Controls>(player)
            .unwrap()
            .toggle_noclip = true;
    }

    /// A flying player asked to fly through blocks sinks through the
    /// floor with Shift held, as far as it likes, and never lands; asked
    /// again, it collides once more, here with the stone it's in.
    #[test]
    fn noclip_flies_through_blocks() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let other = app
            .world_mut()
            .spawn((
                Player {
                    flying: true,
                    ..default()
                },
                Body::new(DVec3::new(4.5, 6.0, 8.5), SIZE, STEP_HEIGHT),
                Controls {
                    toggle_noclip: true,
                    sneak: true,
                    ..default()
                },
            ))
            .id();
        run(&mut app, 1.0);
        let player = self::player(&app, other);
        assert!(player.noclip && player.flying);
        assert!(!app.world().get::<Controls>(other).unwrap().toggle_noclip);
        let sunk = body(&app, other);
        assert!(
            sunk.position.y < 0.0,
            "through the floor: {}",
            sunk.position
        );
        assert!(!sunk.on_ground);
        // Sideways through the stone too.
        app.world_mut().get_mut::<Controls>(other).unwrap().sneak = false;
        app.world_mut().get_mut::<Controls>(other).unwrap().forward = 1.0;
        run(&mut app, 0.5);
        assert!(
            body(&app, other).position.z < 6.0,
            "{}",
            body(&app, other).position
        );
        app.world_mut().get_mut::<Controls>(other).unwrap().forward = 0.0;
        // Back up through the floor into the air, and off: sinking lands
        // on the floor again, which stops flying.
        let controls = &mut app.world_mut().get_mut::<Controls>(other).unwrap();
        controls.forward = 0.0;
        controls.jump = true;
        run(&mut app, 1.5);
        assert!(
            body(&app, other).position.y > 5.0,
            "{}",
            body(&app, other).position
        );
        toggle_noclip(&mut app, other);
        let controls = &mut app.world_mut().get_mut::<Controls>(other).unwrap();
        controls.jump = false;
        controls.sneak = true;
        run(&mut app, 1.5);
        assert!(!self::player(&app, other).noclip);
        assert!(!self::player(&app, other).flying, "landed");
        assert_eq!(body(&app, other).position.y, 4.0);
    }

    /// Flying through blocks needs flying: asked on the ground, or by a
    /// player who can't fly, nothing happens, and it stops when flying
    /// does or when the player loses the right to fly (leaves creative).
    #[test]
    fn noclip_only_while_flying() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let other = app
            .world_mut()
            .spawn((
                Player::default(),
                Body::new(DVec3::new(4.5, 4.0, 8.5), SIZE, STEP_HEIGHT),
                Controls {
                    toggle_noclip: true,
                    ..default()
                },
            ))
            .id();
        run(&mut app, 0.2);
        assert!(!self::player(&app, other).noclip, "on the ground");
        // A survival player asking to fly and noclip at once gets neither.
        app.world_mut().get_mut::<Player>(other).unwrap().can_fly = false;
        app.world_mut()
            .get_mut::<Controls>(other)
            .unwrap()
            .toggle_fly = true;
        toggle_noclip(&mut app, other);
        run(&mut app, 0.2);
        let player = self::player(&app, other);
        assert!(!player.flying && !player.noclip);

        // Flying, then through blocks; landing can't stop it, but
        // stopping flying does.
        app.world_mut().get_mut::<Player>(other).unwrap().can_fly = true;
        app.world_mut()
            .get_mut::<Controls>(other)
            .unwrap()
            .toggle_fly = true;
        run(&mut app, STEP.as_secs_f64());
        toggle_noclip(&mut app, other);
        run(&mut app, STEP.as_secs_f64());
        assert!(self::player(&app, other).noclip);
        app.world_mut()
            .get_mut::<Controls>(other)
            .unwrap()
            .toggle_fly = true;
        run(&mut app, STEP.as_secs_f64());
        let player = self::player(&app, other);
        assert!(!player.flying && !player.noclip);

        // Losing the right to fly stops both.
        app.world_mut()
            .get_mut::<Controls>(other)
            .unwrap()
            .toggle_fly = true;
        run(&mut app, STEP.as_secs_f64());
        toggle_noclip(&mut app, other);
        run(&mut app, STEP.as_secs_f64());
        assert!(self::player(&app, other).noclip);
        app.world_mut().get_mut::<Player>(other).unwrap().can_fly = false;
        run(&mut app, STEP.as_secs_f64());
        let player = self::player(&app, other);
        assert!(!player.flying && !player.noclip);
    }

    /// The local player's eyes look along its [`Look`], and only the yaw
    /// turns its body.
    #[test]
    fn the_body_turns_with_the_yaw_and_the_eyes_with_the_pitch() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        let look = Look {
            yaw: 0.7,
            pitch: -0.4,
        };
        *app.world_mut().get_mut::<Look>(player).unwrap() = look;
        app.update();
        let transform = *app.world().get::<Transform>(player).unwrap();
        assert!(transform.rotation.angle_between(Quat::from_rotation_y(0.7)) < 1e-5);
        let world = app.world();
        let eyes = eyes(
            &transform,
            world.get::<Player>(player).unwrap(),
            world.get::<Look>(player).unwrap(),
        );
        let forward = Quat::from_euler(EulerRot::YXZ, 0.7, -0.4, 0.0) * Vec3::NEG_Z;
        assert!(eyes.forward().distance(forward) < 1e-5, "{eyes:?}");
        assert!(
            (eyes.translation - transform.translation).distance(Vec3::Y * EYE_HEIGHT as f32) < 1e-5
        );
    }

    /// Turning never pitches past [`MAX_PITCH`], and a look from a rotation
    /// faces the same way.
    #[test]
    fn looks_clamp_their_pitch_and_round_trip() {
        let mut look = Look::default();
        look.turn(0.2, 10.0);
        assert_eq!(look.pitch, MAX_PITCH);
        look.turn(0.0, -20.0);
        assert_eq!(look.pitch, -MAX_PITCH);
        let rotation = Transform::IDENTITY
            .looking_to(Vec3::new(1.0, -0.5, 0.3), Vec3::Y)
            .rotation;
        let back = Look::from_rotation(rotation).rotation();
        assert!((back * Vec3::NEG_Z).distance(rotation * Vec3::NEG_Z) < 1e-5);
    }

    /// Putting the eyes somewhere moves the body under them at once.
    #[test]
    fn putting_the_eyes_moves_the_body() {
        let mut app = app(IVec3::new(8, 8, 8), FRAME, floor(4));
        let player = spawn(&mut app, DVec3::new(8.5, 4.0, 8.5));
        let to = Transform::from_xyz(10.0, 9.0, 7.0).looking_to(Vec3::X, Vec3::Y);
        put_eyes(app.world_mut(), player, to);
        let body = body(&app, player);
        let feet = DVec3::new(10.0, 9.0 - EYE_HEIGHT, 7.0);
        assert!(body.position.distance(feet) < 1e-5, "{}", body.position);
        assert!(eye(&app, player).distance(to.translation) < 1e-5);
        let look = *app.world().get::<Look>(player).unwrap();
        assert!((look.rotation() * Vec3::NEG_Z).distance(Vec3::X) < 1e-5);
    }
}
