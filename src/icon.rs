//! Tray dot pixel maths. Pure: anti-aliased coverage from a distance field.

pub const RED: (u8, u8, u8) = (0xE5, 0x48, 0x4D);
pub const AMBER: (u8, u8, u8) = (0xF5, 0xA5, 0x24);

fn circle_coverage(x: usize, y: usize, cx: f32, cy: f32, r: f32) -> f32 {
    let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt() - r;
    (0.5 - d).clamp(0.0, 1.0)
}

/// Tray dot: non-premultiplied ARGB (what icons want), `size` x `size`.
pub fn dot_icon(size: usize, rgb: (u8, u8, u8)) -> Vec<u32> {
    let c = size as f32 / 2.0;
    let r = size as f32 * 0.42;
    let mut v = vec![0u32; size * size];
    for y in 0..size {
        for x in 0..size {
            let cov = circle_coverage(x, y, c, c, r);
            if cov > 0.0 {
                v[y * size + x] = ((cov * 255.0 + 0.5) as u32) << 24 | (rgb.0 as u32) << 16 | (rgb.1 as u32) << 8 | rgb.2 as u32;
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_dot() {
        let v = dot_icon(16, RED);
        assert_eq!(v[0], 0);
        assert_eq!(v[8 * 16 + 8] >> 24, 255);
        assert_eq!(v[8 * 16 + 8] & 0xFFFFFF, 0xE5484D);
    }
}
