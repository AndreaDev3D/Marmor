//! Transcendental functions with the same result on every platform.
//!
//! `f64::sin` and its relatives call the platform's C maths library (the Universal CRT on
//! Windows, glibc on Linux, Apple's libm on macOS), which differ in the last bit for some inputs.
//! An iterative step or a threshold downstream can turn that bit into a different mesh (a quad
//! layout that keeps or drops a region, a bevel rim with 99 or 100 edges). Every transcendental
//! call in Marmor goes through [`Fmath`], which uses the `libm` crate (a Rust port of musl's
//! maths library): the same code, and so the same bits, on Windows, Linux, macOS and wasm32.
//! `clippy.toml` refuses the standard methods.
//!
//! `max` and `min` are here too ([`Fmath::fmax`], [`Fmath::fmin`]): exact, but the standard ones
//! leave the sign of a zero result open.
//!
//! Left on the standard library because IEEE 754 specifies them exactly: `sqrt`, `abs`, `floor`,
//! `ceil`, `round`, `trunc`, `fract`, `clamp`, `copysign`, `signum`, `%`,
//! `to_radians` / `to_degrees` (one multiplication) and `powi` (the same multiplications on every
//! target).

/// The transcendental functions of `f64` and `f32`, computed by the `libm` crate.
pub trait Fmath: Sized + Copy {
    fn fsin(self) -> Self;
    fn fcos(self) -> Self;
    fn ftan(self) -> Self;
    fn fasin(self) -> Self;
    fn facos(self) -> Self;
    fn fatan(self) -> Self;
    fn fatan2(self, x: Self) -> Self;
    fn fsinh(self) -> Self;
    fn fcosh(self) -> Self;
    fn ftanh(self) -> Self;
    fn fasinh(self) -> Self;
    fn facosh(self) -> Self;
    fn fatanh(self) -> Self;
    fn fexp(self) -> Self;
    fn fexp2(self) -> Self;
    fn fexp_m1(self) -> Self;
    fn fln(self) -> Self;
    fn fln_1p(self) -> Self;
    fn flog10(self) -> Self;
    fn flog2(self) -> Self;
    fn fpowf(self, e: Self) -> Self;
    fn fhypot(self, o: Self) -> Self;
    fn fcbrt(self) -> Self;
    /// `(sin, cos)`.
    fn fsin_cos(self) -> (Self, Self);
    /// The larger of two numbers, `+0` from `+0` and `-0`, the other one when one is NaN.
    fn fmax(self, o: Self) -> Self;
    /// The smaller of two numbers, `-0` from `+0` and `-0`, the other one when one is NaN.
    fn fmin(self, o: Self) -> Self;
}

// `max` and `min` are exact, but the standard ones leave the sign of a zero open (`max(0.0, -0.0)`
// is `-0.0` on x86-64 and `+0.0` on arm64), and a signed zero can reach a division, an atan2, a
// hash, a sort key or a printed coordinate. These pick the sign as IEEE 754-2019's maximum and
// minimum do.
macro_rules! minmax_impl {
    ($t:ty) => {
        #[inline]
        fn fmax(self, o: Self) -> Self {
            if self > o || o.is_nan() {
                self
            } else if o > self || self.is_nan() {
                o
            } else {
                <$t>::from_bits(self.to_bits() & o.to_bits())
            }
        }
        #[inline]
        fn fmin(self, o: Self) -> Self {
            if self < o || o.is_nan() {
                self
            } else if o < self || self.is_nan() {
                o
            } else {
                <$t>::from_bits(self.to_bits() | o.to_bits())
            }
        }
    };
}

macro_rules! fmath_impl {
    ($t:ty, $sin:ident, $cos:ident, $tan:ident, $asin:ident, $acos:ident, $atan:ident, $atan2:ident,
     $sinh:ident, $cosh:ident, $tanh:ident, $asinh:ident, $acosh:ident, $atanh:ident, $exp:ident,
     $exp2:ident, $expm1:ident, $ln:ident, $ln1p:ident, $log10:ident, $log2:ident, $pow:ident,
     $hypot:ident, $cbrt:ident, $sincos:ident) => {
        impl Fmath for $t {
            #[inline]
            fn fsin(self) -> Self { libm::$sin(self) }
            #[inline]
            fn fcos(self) -> Self { libm::$cos(self) }
            #[inline]
            fn ftan(self) -> Self { libm::$tan(self) }
            #[inline]
            fn fasin(self) -> Self { libm::$asin(self) }
            #[inline]
            fn facos(self) -> Self { libm::$acos(self) }
            #[inline]
            fn fatan(self) -> Self { libm::$atan(self) }
            #[inline]
            fn fatan2(self, x: Self) -> Self { libm::$atan2(self, x) }
            #[inline]
            fn fsinh(self) -> Self { libm::$sinh(self) }
            #[inline]
            fn fcosh(self) -> Self { libm::$cosh(self) }
            #[inline]
            fn ftanh(self) -> Self { libm::$tanh(self) }
            #[inline]
            fn fasinh(self) -> Self { libm::$asinh(self) }
            #[inline]
            fn facosh(self) -> Self { libm::$acosh(self) }
            #[inline]
            fn fatanh(self) -> Self { libm::$atanh(self) }
            #[inline]
            fn fexp(self) -> Self { libm::$exp(self) }
            #[inline]
            fn fexp2(self) -> Self { libm::$exp2(self) }
            #[inline]
            fn fexp_m1(self) -> Self { libm::$expm1(self) }
            #[inline]
            fn fln(self) -> Self { libm::$ln(self) }
            #[inline]
            fn fln_1p(self) -> Self { libm::$ln1p(self) }
            #[inline]
            fn flog10(self) -> Self { libm::$log10(self) }
            #[inline]
            fn flog2(self) -> Self { libm::$log2(self) }
            #[inline]
            fn fpowf(self, e: Self) -> Self { libm::$pow(self, e) }
            #[inline]
            fn fhypot(self, o: Self) -> Self { libm::$hypot(self, o) }
            #[inline]
            fn fcbrt(self) -> Self { libm::$cbrt(self) }
            #[inline]
            fn fsin_cos(self) -> (Self, Self) { libm::$sincos(self) }
            minmax_impl!($t);
        }
    };
}

fmath_impl!(f64, sin, cos, tan, asin, acos, atan, atan2, sinh, cosh, tanh, asinh, acosh, atanh, exp, exp2, expm1,
    log, log1p, log10, log2, pow, hypot, cbrt, sincos);

// `f32`: evaluated in `f64` and rounded once. The point is the same as for `f64`: one answer on
// every platform. Rounding the `f64` result gives the correctly rounded `f32` except in rare
// double-rounding cases (the `f64` result within half an `f64` unit of an `f32` midpoint), which
// is what the platforms' own `acosf` and relatives give at the values Blender's `f32` code
// tests: the `f32` acos of -1 is the `f32` nearest pi. musl's `f32` functions (and so the `libm`
// crate's) are not always correctly rounded: its `acosf(-1)` is one unit below that, which turns a
// flat edge into a concave one in Solidify's Bevel Convex.
macro_rules! f32_via_f64 {
    ($($name:ident),*) => {
        $( #[inline] fn $name(self) -> Self { f64::from(self).$name() as f32 } )*
    };
}
impl Fmath for f32 {
    f32_via_f64!(fsin, fcos, ftan, fasin, facos, fatan, fsinh, fcosh, ftanh, fasinh, facosh, fatanh, fexp, fexp2,
        fexp_m1, fln, fln_1p, flog10, flog2, fcbrt);
    #[inline]
    fn fatan2(self, x: Self) -> Self {
        f64::from(self).fatan2(f64::from(x)) as f32
    }
    #[inline]
    fn fpowf(self, e: Self) -> Self {
        f64::from(self).fpowf(f64::from(e)) as f32
    }
    #[inline]
    fn fhypot(self, o: Self) -> Self {
        f64::from(self).fhypot(f64::from(o)) as f32
    }
    #[inline]
    fn fsin_cos(self) -> (Self, Self) {
        let (s, c) = f64::from(self).fsin_cos();
        (s as f32, c as f32)
    }
    minmax_impl!(f32);
}

#[cfg(test)]
mod tests {
    use super::Fmath;

    #[test]
    fn f32_results_are_the_nearest_f32() {
        assert_eq!((-1.0f32).facos(), std::f32::consts::PI);
        assert_eq!(0.0f32.facos(), std::f32::consts::FRAC_PI_2);
        assert_eq!(1.0f32.fasin(), std::f32::consts::FRAC_PI_2);
        assert_eq!(1.0f32.fatan(), std::f32::consts::FRAC_PI_4);
    }

    #[test]
    fn max_and_min_pick_the_sign_of_zero() {
        for (a, b) in [(0.0f64, -0.0f64), (-0.0, 0.0)] {
            assert_eq!(a.fmax(b).to_bits(), 0.0f64.to_bits());
            assert_eq!(a.fmin(b).to_bits(), (-0.0f64).to_bits());
        }
        assert_eq!(0.0f32.fmax(-0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(1.0f64.fmax(f64::NAN), 1.0);
        assert_eq!(f64::NAN.fmin(2.0), 2.0);
        assert!(f64::NAN.fmax(f64::NAN).is_nan());
        assert_eq!(3.0f64.fmax(2.0), 3.0);
        assert_eq!(3.0f64.fmin(2.0), 2.0);
    }
}
