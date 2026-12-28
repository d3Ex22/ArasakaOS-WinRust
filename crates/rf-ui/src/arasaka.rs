//! ArasakaOS's corners, fixed at build time (`RUSTYFILES_RADIUS`, `RUSTYFILES_RADIUS_SM`, whole pixels, default 0: square corners).

pub const RADIUS: f32 = whole_px(option_env!("RUSTYFILES_RADIUS"));
pub const RADIUS_SM: f32 = whole_px(option_env!("RUSTYFILES_RADIUS_SM"));

const fn whole_px(v: Option<&str>) -> f32 {
    let Some(s) = v else { return 0.0 };
    let b = s.as_bytes();
    let mut n = 0u32;
    let mut i = 0;
    while i < b.len() {
        assert!(b[i].is_ascii_digit(), "RUSTYFILES_RADIUS and RUSTYFILES_RADIUS_SM take whole pixels");
        n = n * 10 + (b[i] - b'0') as u32;
        i += 1;
    }
    n as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_is_read_as_whole_pixels() {
        assert_eq!(whole_px(None), 0.0);
        assert_eq!(whole_px(Some("8")), 8.0);
        assert_eq!(whole_px(Some("12")), 12.0);
    }
}
