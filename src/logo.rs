// The Nivo mark from the reference interface: a violet rounded square with
// the letter N. Rasterised once at 64 px and sampled for the icon sizes.
fn logo() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(64 * 64 * 4);
    for y in 0i32..64 {
        for x in 0i32..64 {
            let d = (x - 32).abs().saturating_sub(14).max(0).pow(2)
                + ((y - 32).abs() - 14).max(0).pow(2);
            pixels.extend(if d > 300 {
                [0, 0, 0, 0]
            } else if (13..=50).contains(&y) && (14..=22).contains(&x) {
                [255, 255, 255, 255]
            } else if (13..=50).contains(&y) && ((41..=49).contains(&x) || (y - x - 1).abs() < 6) {
                [151, 245, 219, 255]
            } else {
                [124 - y as u8, 84 - y as u8, 225 - y as u8, 255]
            });
        }
    }
    pixels
}
#[allow(dead_code)]
fn logo_size(size: u32) -> Vec<u8> {
    let source = logo();
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let sx = (x * 64 / size.max(1)).min(63);
            let sy = (y * 64 / size.max(1)).min(63);
            let index = ((sy * 64 + sx) * 4) as usize;
            out.extend_from_slice(&source[index..index + 4]);
        }
    }
    out
}
