//! Conversions that round or saturate, as in the C code.
//! See <https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast>.

pub(crate) trait ToF32 {
    fn to_f32(self) -> f32;
}

macro_rules! to_f32 {
    ($($from:ty),*) => {$(
        impl ToF32 for $from {
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                reason = "rounds to the nearest: https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast"
            )]
            #[inline]
            fn to_f32(self) -> f32 {
                self as f32
            }
        }
    )*};
}
to_f32!(i32, u64, usize, f64);

#[cfg(feature = "std")]
#[allow(
    clippy::cast_precision_loss,
    reason = "rounds to the nearest: https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast"
)]
pub(crate) fn to_f64(value: usize) -> f64 {
    value as f64
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "saturates: https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast"
)]
#[inline]
pub(crate) fn to_i32(value: f64) -> i32 {
    value as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_i32_truncates_toward_zero() {
        assert_eq!(to_i32(2.9), 2);
        assert_eq!(to_i32(-2.9), -2);
    }

    #[test]
    fn to_i32_saturates_out_of_range_values() {
        assert_eq!(to_i32(1e20), i32::MAX);
        assert_eq!(to_i32(-1e20), i32::MIN);
        assert_eq!(to_i32(f64::INFINITY), i32::MAX);
        assert_eq!(to_i32(f64::NEG_INFINITY), i32::MIN);
    }

    #[test]
    fn to_i32_maps_nan_to_zero() {
        assert_eq!(to_i32(f64::NAN), 0);
    }

    #[test]
    fn to_f32_keeps_exact_values() {
        assert_eq!(0_i32.to_f32().to_bits(), 0.0_f32.to_bits());
        assert_eq!((-7_i32).to_f32().to_bits(), (-7.0_f32).to_bits());
        assert_eq!(1024_usize.to_f32().to_bits(), 1024.0_f32.to_bits());
        assert_eq!(1_u64.to_f32().to_bits(), 1.0_f32.to_bits());
        assert_eq!(0.5_f64.to_f32().to_bits(), 0.5_f32.to_bits());
    }

    #[test]
    fn to_f32_rounds_to_nearest() {
        assert_eq!(
            16_777_217_i32.to_f32().to_bits(),
            16_777_216.0_f32.to_bits()
        );
        assert_eq!(
            16_777_219_i32.to_f32().to_bits(),
            16_777_220.0_f32.to_bits()
        );
        assert_eq!(
            u64::MAX.to_f32().to_bits(),
            18_446_744_073_709_551_616.0_f32.to_bits()
        );
    }

    #[test]
    fn to_f32_overflows_to_infinity() {
        assert_eq!(f64::MAX.to_f32().to_bits(), f32::INFINITY.to_bits());
        assert!(f64::NAN.to_f32().is_nan());
    }

    #[cfg(feature = "std")]
    #[test]
    fn to_f64_is_exact_up_to_two_to_the_53() {
        assert_eq!(to_f64(0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(
            to_f64(9_007_199_254_740_991).to_bits(),
            9_007_199_254_740_991.0_f64.to_bits()
        );
        assert_eq!(
            to_f64(9_007_199_254_740_992).to_bits(),
            9_007_199_254_740_992.0_f64.to_bits()
        );
    }
}
