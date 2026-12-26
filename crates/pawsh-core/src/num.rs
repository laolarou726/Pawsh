//! Finite clamping and saturating numeric conversion helpers shared across workspace crates.

/// Clamps `value` to `[min, max]` if finite, otherwise returns `fallback.clamp(min, max)`.
#[inline]
#[must_use]
pub fn clamp_finite(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

/// Rounds and clamps a float channel into `0..=255` (non-finite values map to `0`).
#[inline]
#[must_use]
pub fn f32_to_u8_clamped(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite, rounded, and clamped strictly within 0.0..=255.0"
    )]
    {
        v.round().clamp(0.0, 255.0) as u8
    }
}

/// Clamps a float into `[min, max]` as `u16` (non-finite values map to `min`).
#[inline]
#[must_use]
pub fn f32_to_u16_clamped(v: f32, min: u16, max: u16) -> u16 {
    let hi = max.max(min);
    if !v.is_finite() {
        return min;
    }
    let clamped = v.clamp(f32::from(min), f32::from(hi));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite and clamped strictly within u16 bounds [min, hi]"
    )]
    {
        clamped as u16
    }
}

/// Clamps a float into `[min, max]` as `u32` (non-finite values map to `min`).
#[inline]
#[must_use]
pub fn f32_to_u32_clamped(v: f32, min: u32, max: u32) -> u32 {
    let hi = max.max(min);
    if !v.is_finite() {
        return min;
    }
    let clamped = f64::from(v).clamp(f64::from(min), f64::from(hi));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite and clamped strictly within exact f64 bounds [min, hi]"
    )]
    {
        clamped as u32
    }
}

/// Clamps a float into `i32::MIN..=i32::MAX` (non-finite values map to `0`).
#[inline]
#[must_use]
pub fn f32_to_i32_clamped(v: f32) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let clamped = f64::from(v).clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "value is finite and clamped strictly within exact f64 i32 bounds"
    )]
    {
        clamped as i32
    }
}

/// Clamps a float into `[min, max]` as `usize` (non-finite or non-positive values map to `min`).
#[inline]
#[must_use]
pub fn f32_to_usize_clamped(v: f32, min: usize, max: usize) -> usize {
    let hi = max.max(min);
    if !v.is_finite() || v <= 0.0 {
        return min;
    }
    let clamped = f64::from(v).clamp(min as f64, hi as f64);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "value is finite, non-negative, and clamped into [min, hi]"
    )]
    let raw = clamped as usize;
    raw.clamp(min, hi)
}

/// Saturating `usize -> u16` narrowing conversion.
#[inline]
#[must_use]
pub const fn usize_to_u16_sat(v: usize) -> u16 {
    if v > u16::MAX as usize {
        u16::MAX
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "checked v <= u16::MAX as usize immediately above"
        )]
        {
            v as u16
        }
    }
}

/// Saturating `usize -> i32` narrowing conversion.
#[inline]
#[must_use]
pub const fn usize_to_i32_sat(v: usize) -> i32 {
    if v > i32::MAX as usize {
        i32::MAX
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_possible_wrap,
            reason = "checked v <= i32::MAX as usize immediately above"
        )]
        {
            v as i32
        }
    }
}

/// Saturating `u64 -> usize` conversion.
#[inline]
#[must_use]
pub const fn u64_to_usize_sat(v: u64) -> usize {
    if v > usize::MAX as u64 {
        usize::MAX
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "checked v <= usize::MAX as u64 immediately above"
        )]
        {
            v as usize
        }
    }
}

/// Saturating `u64 -> i64` conversion.
#[inline]
#[must_use]
pub const fn u64_to_i64_sat(v: u64) -> i64 {
    if v > i64::MAX as u64 {
        i64::MAX
    } else {
        #[expect(
            clippy::cast_possible_wrap,
            reason = "checked v <= i64::MAX as u64 immediately above"
        )]
        {
            v as i64
        }
    }
}

/// Saturating `usize -> i64` conversion.
#[inline]
#[must_use]
pub const fn usize_to_i64_sat(v: usize) -> i64 {
    if (v as u64) > i64::MAX as u64 {
        i64::MAX
    } else {
        #[expect(
            clippy::cast_possible_wrap,
            reason = "checked (v as u64) <= i64::MAX as u64 immediately above"
        )]
        {
            v as i64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_finite_and_narrowing_casts_behave_safely() {
        assert!((clamp_finite(0.5, 0.2, 0.0, 1.0) - 0.5).abs() < f32::EPSILON);
        assert!((clamp_finite(f32::NAN, 0.2, 0.0, 1.0) - 0.2).abs() < f32::EPSILON);
        assert!((clamp_finite(f32::INFINITY, 2.0, 0.0, 1.0) - 1.0).abs() < f32::EPSILON);

        assert_eq!(f32_to_u8_clamped(f32::NAN), 0);
        assert_eq!(f32_to_u8_clamped(-10.0), 0);
        assert_eq!(f32_to_u8_clamped(127.6), 128);
        assert_eq!(f32_to_u8_clamped(300.0), 255);

        assert_eq!(f32_to_u16_clamped(f32::NAN, 8, 64), 8);
        assert_eq!(f32_to_u16_clamped(999.0, 8, 64), 64);
        assert_eq!(f32_to_u32_clamped(f32::INFINITY, 10, 100), 10);
        assert_eq!(f32_to_u32_clamped(42.9, 10, 100), 42);
        assert_eq!(f32_to_i32_clamped(f32::NAN), 0);
        assert_eq!(f32_to_i32_clamped(-50.0), -50);
        assert_eq!(f32_to_usize_clamped(-5.0, 4, 20), 4);
        assert_eq!(f32_to_usize_clamped(12.9, 4, 20), 12);
        assert_eq!(f32_to_usize_clamped(99.0, 4, 20), 20);

        assert_eq!(usize_to_u16_sat(usize::MAX), u16::MAX);
        assert_eq!(usize_to_i32_sat(usize::MAX), i32::MAX);
        assert_eq!(u64_to_usize_sat(u64::MAX), usize::MAX);
        assert_eq!(u64_to_i64_sat(u64::MAX), i64::MAX);
        assert_eq!(usize_to_i64_sat(42), 42);
    }
}
