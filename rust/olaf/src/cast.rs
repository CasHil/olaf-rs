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
