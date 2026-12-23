//! How the player feels: every number for the body, its movement and the
//! way the view moves with it, in [`FEEL`], so a playtest's retuning is a
//! change to one line here.
//!
//! What the numbers must keep true (checked as the code builds, and by
//! `player`'s tests):
//!
//! - The body is under a block wide, so it fits a one-block gap, and
//!   enough under two tall that a two-high room fits it standing on
//!   something thin, such as a bedroll.
//! - It steps up a slab (half a block) but not a full block.
//! - A jump clears a block, and not a block and a half.
//! - There's room above the eyes for the hand (`hand::MAX_REACH`).
//!
//! `player` moves the body by these, `view_bob` sways the view and `fov`
//! widens it. Swimming's own numbers are [`FEEL`]'s `swim`.

/// How the player moves in one situation: the speed it settles at with a
/// key held, and how quickly it gets there or stops. Velocity closes
/// `1 − 1/e` (63%) of the gap to its target every `response` seconds, so
/// it's 95% of the way after three.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rule {
    /// Blocks per second.
    pub speed: f64,
    /// Seconds.
    pub response: f64,
}

impl Rule {
    /// How quickly velocity decays, per second.
    pub fn decay(self) -> f64 {
        1.0 / self.response
    }

    /// The acceleration, in blocks per second per second, that settles at
    /// [`Rule::speed`].
    pub fn accel(self) -> f64 {
        self.speed / self.response
    }
}

/// The player's body. Lengths are in blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyTuning {
    /// Across, both ways.
    pub width: f64,
    pub height: f64,
    /// How high the eyes (the camera) are above the feet.
    pub eye_height: f64,
    /// How high they are while sneaking.
    pub sneak_eye_height: f64,
    /// Seconds the eyes take to move 63% of the way to a new height, as
    /// the player starts or stops sneaking or lies flat.
    pub eye_response: f64,
    /// The tallest step walked up without jumping: a slab, not a block.
    pub step_height: f64,
}

/// Moving: speeds in blocks a second, responses in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveTuning {
    /// On the ground.
    pub walk: Rule,
    /// Steering in the air: looser than on the ground. Its top speed is
    /// walking's, so a running jump keeps its speed.
    pub air_response: f64,
    pub fly: Rule,
    /// Up and down, flying.
    pub fly_vertical: Rule,
    /// Sprinting multiplies walking and air speed by this.
    pub sprint: f64,
    /// And flying speed by this.
    pub sprint_flying: f64,
    /// Sneaking multiplies walking speed by this.
    pub sneak: f64,
    /// Falling: how fast the fall gains speed from rest, in blocks a
    /// second a second, and the speed it levels off at. A planet's own
    /// `gravity` multiplies the first (`Content::gravity`).
    pub gravity: f64,
    pub terminal_speed: f64,
    /// The jump's speed straight up. With the gravity above it peaks
    /// about 1.3 blocks up (a test measures it).
    pub jump_speed: f64,
    /// A sprinting jump's push forward.
    pub sprint_jump_boost: f64,
}

/// The view moving with the body: the bob as the player walks (see
/// `view_bob`) and the widening as it speeds up (see `fov`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewTuning {
    /// Steps a block walked: a sway left and right is two steps.
    pub steps_per_block: f64,
    /// How far the view sways to each side, and lifts at each step, in
    /// blocks, at full sway.
    pub bob_side: f64,
    pub bob_lift: f64,
    /// How far it rolls and nods each step, in degrees, at full sway.
    pub bob_roll: f64,
    pub bob_nod: f64,
    /// Seconds the sway takes to swell or settle 63% of the way, as the
    /// player starts or stops walking. It's full at walking speed.
    pub bob_response: f64,
    /// How much wider the field of view is while sprinting, and flying.
    pub sprint_widening: f64,
    pub flying_widening: f64,
    /// Seconds the widening takes to move 63% of the way.
    pub widening_response: f64,
}

/// How swimming feels. Speeds are in blocks per second in a fluid with a
/// `move_speed` of 1; slower fluids scale them down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwimTuning {
    /// How much of the body must be under a fluid to swim, rather than
    /// walk or fall: about chest deep.
    pub depth: f64,
    /// How much must be under to keep swimming up with Space held, or to
    /// keep swimming lying flat: less, so you rise until your feet are
    /// near enough the surface to step out onto a shore level with it,
    /// and a fast swim along the surface stays a swim.
    pub keep_depth: f64,
    /// Sinking, with nothing held: slow, so you drift down rather than
    /// drop.
    pub sink: f64,
    /// Swimming up, Space held.
    pub rise: f64,
    /// Diving, Shift held.
    pub dive: f64,
    /// Seconds to reach those speeds.
    pub response: f64,
    /// Sprinting while swimming: this fast the way you look.
    pub sprint: f64,
    /// Seconds to reach it, and to turn.
    pub sprint_response: f64,
    /// How tall the body is lying flat, sprint-swimming: under a block,
    /// so it fits through a gap a block high.
    pub pose_height: f64,
    /// How high the eyes are above the feet then.
    pub pose_eye_height: f64,
    /// Swimming up against a wall pushes up this fast while any of the
    /// body is in the fluid: enough to climb out onto a side a block
    /// above the surface, where gravity is no more than a jump gets up a
    /// block in.
    pub climb_out: f64,
}

/// Everything in one place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feel {
    pub body: BodyTuning,
    pub moving: MoveTuning,
    pub view: ViewTuning,
    pub swim: SwimTuning,
}

/// The jump's speed, which climbing out of a fluid shares.
const JUMP_SPEED: f64 = 8.773;

/// The player's feel. Provisional until the designer's playtest (#477).
pub const FEEL: Feel = Feel {
    body: BodyTuning {
        width: 0.7,
        height: 1.75,
        eye_height: 1.56,
        sneak_eye_height: 1.3,
        eye_response: 0.06,
        step_height: 0.55,
    },
    moving: MoveTuning {
        walk: Rule {
            speed: 4.6,
            response: 0.12,
        },
        air_response: 0.3,
        fly: Rule {
            speed: 12.0,
            response: 0.06,
        },
        fly_vertical: Rule {
            speed: 10.0,
            response: 0.06,
        },
        sprint: 1.4,
        sprint_flying: 2.0,
        sneak: 0.35,
        gravity: 27.0,
        terminal_speed: 60.0,
        jump_speed: JUMP_SPEED,
        sprint_jump_boost: 3.0,
    },
    view: ViewTuning {
        steps_per_block: 0.55,
        bob_side: 0.04,
        bob_lift: 0.05,
        bob_roll: 0.4,
        bob_nod: 0.3,
        bob_response: 0.12,
        sprint_widening: 1.08,
        flying_widening: 1.06,
        widening_response: 0.1,
    },
    swim: SwimTuning {
        depth: 0.6,
        keep_depth: 0.25,
        sink: 0.9,
        rise: 3.2,
        dive: 3.6,
        response: 0.3,
        sprint: 8.0,
        sprint_response: 0.35,
        pose_height: 0.7,
        pose_eye_height: 0.5,
        climb_out: JUMP_SPEED,
    },
};

// The promises above, broken by a retune, fail the build.
const _: () = {
    let body = FEEL.body;
    assert!(body.width < 1.0, "the body fits a one-block gap");
    assert!(
        body.height < 2.0 - 3.0 / 16.0,
        "a two-high room fits the body standing on a thin block (a bedroll)"
    );
    assert!(
        body.step_height >= 0.5 && body.step_height < 1.0,
        "a slab steps up, a block doesn't"
    );
    assert!(body.sneak_eye_height < body.eye_height && body.eye_height < body.height);
    assert!(
        body.height - body.eye_height >= 0.18,
        "room for the hand above the eyes"
    );
    let swim = FEEL.swim;
    assert!(swim.pose_height < 1.0 && swim.pose_eye_height < swim.pose_height);
};

/// How much of the way to a target a value moves in `dt` seconds, when it
/// moves 63% of the way every `response` seconds.
pub fn ease(response: f64, dt: f64) -> f64 {
    1.0 - (-dt / response).exp()
}
