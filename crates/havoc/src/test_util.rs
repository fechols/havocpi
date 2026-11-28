//! Assertions for f32 tests.

/// `assert!((a - b).abs() <= eps)` with both values in the message.
#[macro_export]
macro_rules! assert_near {
    ($a:expr, $b:expr, $eps:expr $(,)?) => {{
        let (a, b, eps): (f32, f32, f32) = ($a, $b, $eps);
        assert!((a - b).abs() <= eps, "{} = {a} is not within {eps} of {} = {b}", stringify!($a), stringify!($b));
    }};
    ($a:expr, $b:expr, $eps:expr, $($arg:tt)+) => {{
        let (a, b, eps): (f32, f32, f32) = ($a, $b, $eps);
        assert!((a - b).abs() <= eps, "{a} is not within {eps} of {b}: {}", format_args!($($arg)+));
    }};
}

/// `assert_near!` for each coordinate of two `Vec3`s.
#[macro_export]
macro_rules! assert_vec_near {
    ($a:expr, $b:expr, $eps:expr $(,)?) => {{
        let (a, b, eps): ($crate::Vec3, $crate::Vec3, f32) = ($a, $b, $eps);
        assert!(
            (a.x - b.x).abs() <= eps && (a.y - b.y).abs() <= eps && (a.z - b.z).abs() <= eps,
            "{} = {a:?} is not within {eps} of {} = {b:?}", stringify!($a), stringify!($b)
        );
    }};
    ($a:expr, $b:expr, $eps:expr, $($arg:tt)+) => {{
        let (a, b, eps): ($crate::Vec3, $crate::Vec3, f32) = ($a, $b, $eps);
        assert!(
            (a.x - b.x).abs() <= eps && (a.y - b.y).abs() <= eps && (a.z - b.z).abs() <= eps,
            "{a:?} is not within {eps} of {b:?}: {}", format_args!($($arg)+)
        );
    }};
}
