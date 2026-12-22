//! Motion facade re-exporting [`pawsh_motion`] plus backward-compatible [`AnimatedPresence`].
//!
//! All motion primitives, spring physics, presets, policy resolution, and controllers live in
//! the standalone [`pawsh_motion`] crate (`Layer 2a`).

pub use pawsh_motion::system::{
    detect_os_reduce_motion_cached, refresh_os_reduce_motion_cache,
};
pub use pawsh_motion::*;

/// Backward-compatible alias for [`PresenceController`].
pub type AnimatedPresence = PresenceController;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instant_and_low_end_motion_policies_behave_consistently() {
        let instant = MotionPolicy::instant();
        assert!(!instant.enabled);
        assert!(instant.effective_reduced_motion());
        assert_eq!(instant.cursor_opacity_at(0.0, false), 1.0);
        assert_eq!(instant.cursor_opacity_at(0.60, false), 1.0);
        assert_eq!(instant.cursor_opacity_at(0.60, true), 1.0);

        let low_end = MotionPolicy::low_end();
        assert!(low_end.enabled);
        assert_eq!(low_end.cursor_opacity_at(0.0, false), 1.0);
        assert_eq!(low_end.cursor_opacity_at(0.60, false), 0.0);
        assert_eq!(low_end.cursor_opacity_at(0.60, true), 1.0);

        let mut presence = AnimatedPresence::new(false, &instant);
        assert!(!presence.is_visible());
        presence.set_open(true);
        assert!(presence.is_visible());
        assert!(!presence.is_animating());
        assert_eq!(presence.value(), 1.0);
    }
}
