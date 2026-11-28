//! The spring a floating panel follows back inside the viewport after a
//! release past an edge. Pure and clock-free: the caller supplies each frame's
//! elapsed time, so trajectories are deterministic for a given sequence of
//! frames.

/// One axis of a spring: where it is and how fast it moves, in pixels and
/// pixels per second.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SpringAxis {
    /// Current position.
    pub position: f64,
    /// Current velocity.
    pub velocity: f64,
}

/// Seconds the spring takes for one undamped period; sets its stiffness.
const RESPONSE: f64 = 0.32;
/// Below 1, so the return overshoots slightly inward (about 3.5%), which
/// always stays legal.
const DAMPING_RATIO: f64 = 0.72;
const OMEGA: f64 = 2.0 * std::f64::consts::PI / RESPONSE;
/// Fixed integration step, so the motion does not depend on the frame rate.
const SUBSTEP: f64 = 1.0 / 480.0;
/// Position and speed below which an axis counts as at rest.
const REST_DISTANCE: f64 = 1.0;
const REST_SPEED: f64 = 60.0;

/// Fastest release velocity a return starts with, in pixels per second.
pub const SPRING_MAX_VELOCITY: f64 = 1500.0;
/// A return ends at its target after this long even if it is still moving.
pub const SPRING_DEADLINE_MS: f64 = 900.0;
/// A frame longer than this is clamped, so a slow frame cannot inject a jump.
pub const SPRING_MAX_FRAME_MS: f64 = 64.0;
/// A gap longer than this (sleep, a stalled tab) ends the return at its target
/// instead of animating catch-up.
pub const SPRING_STALL_MS: f64 = 250.0;

/// Advance one axis by an elapsed time, in equal substeps no longer than
/// `SUBSTEP` (semi-implicit Euler).
pub fn step_spring(axis: &SpringAxis, target: f64, dt_seconds: f64) -> SpringAxis {
    let steps = ((dt_seconds / SUBSTEP).ceil() as usize).max(1);
    let h = dt_seconds / steps as f64;
    let mut position = axis.position;
    let mut velocity = axis.velocity;
    for _ in 0..steps {
        velocity +=
            (-OMEGA * OMEGA * (position - target) - 2.0 * DAMPING_RATIO * OMEGA * velocity) * h;
        position += velocity * h;
    }
    SpringAxis { position, velocity }
}

/// The velocity an axis starts its return with. An axis already at its target
/// keeps still. Outward speed is capped at `omega0 * (reach - |offset|)`: the
/// spring carries a start offset `d` and speed `v` at most `d + 0.46 * v /
/// omega0` from its target, so the whole return stays within `reach`.
pub fn launch_velocity(position: f64, target: f64, velocity: f64, reach: f64) -> f64 {
    let offset = position - target;
    if offset == 0.0 {
        return 0.0;
    }
    if velocity.signum() != offset.signum() {
        return velocity;
    }
    offset.signum() * velocity.abs().min(OMEGA * (reach - offset.abs()).max(0.0))
}

/// Whether an axis has come to rest at its target.
pub fn spring_settled(axis: &SpringAxis, target: f64) -> bool {
    (axis.position - target).abs() <= REST_DISTANCE && axis.velocity.abs() <= REST_SPEED
}
