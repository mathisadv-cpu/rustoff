//! Dessine une jauge comme une tôle : peinte, rouillée, puis nue là où c'est libre.

pub type Rgb = [u8; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub used: Rgb,
    pub rust: Rgb,
    pub cache: Rgb,
    pub free: Rgb,
}

/// Parts de la tôle, de 0 à 1. Le reste est libre.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shares {
    pub used: f32,
    pub rust: f32,
    pub cache: f32,
}

impl Shares {
    /// Avance vers `target`. Vrai s'il reste du chemin.
    pub fn approach(&mut self, target: Shares) -> bool {
        let mut moving = false;
        for (a, b) in [
            (&mut self.used, target.used),
            (&mut self.rust, target.rust),
            (&mut self.cache, target.cache),
        ] {
            if (b - *a).abs() < 0.001 {
                *a = b;
            } else {
                *a += (b - *a) * 0.22;
                moving = true;
            }
        }
        moving
    }
}

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393).wrapping_add((y as u32).wrapping_mul(668_265_263));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

fn noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v) = (s(x - xi), s(y - yi));
    let (xi, yi) = (xi as i32, yi as i32);
    let top = hash(xi, yi) * (1.0 - u) + hash(xi + 1, yi) * u;
    let bottom = hash(xi, yi + 1) * (1.0 - u) + hash(xi + 1, yi + 1) * u;
    top * (1.0 - v) + bottom * v
}

/// Bruit à plusieurs échelles, de 0 à 1.
pub fn fbm(x: f32, y: f32) -> f32 {
    noise(x, y) * 0.5 + noise(x * 2.1 + 17.0, y * 2.1) * 0.3 + noise(x * 4.7, y * 4.7 + 31.0) * 0.2
}

fn shade(c: Rgb, k: f32) -> Rgb {
    c.map(|v| (v as f32 * k).clamp(0.0, 255.0) as u8)
}

/// Couleur d'un point rouillé. `x` et `y` en pixels logiques.
pub fn rust_at(base: Rgb, x: f32, y: f32) -> Rgb {
    let blotch = fbm(x / 11.0, y / 11.0);
    let grain = hash((x * 1.7) as i32, (y * 1.7) as i32);
    let mut c = shade(base, 0.55 + blotch * 0.85 + (grain - 0.5) * 0.16);
    if blotch > 0.6 {
        // Écailles plus claires, tirant vers l'ocre.
        c[1] = c[1].saturating_add(((blotch - 0.6) * 130.0) as u8);
    }
    c
}

pub fn brushed(base: Rgb, x: f32, y: f32) -> Rgb {
    let streak = noise(x / 60.0, y * 1.3) * 0.7 + hash((x / 5.0) as i32, y as i32) * 0.3;
    shade(base, 0.955 + streak * 0.09)
}

/// Pixels RGBA. `sweep` est la position de la brosse, de 0 à 1, pendant un nettoyage.
pub fn render(w: u32, h: u32, scale: f32, s: Shares, p: Palette, sweep: Option<f32>) -> Vec<[u8; 4]> {
    let (lw, lh) = (w as f32 / scale, h as f32 / scale);
    let used_end = s.used.clamp(0.0, 1.0) * lw;
    let rust_end = used_end + s.rust.max(0.0) * lw;
    let cache_end = (rust_end + s.cache.max(0.0) * lw).min(lw);
    let brush = sweep.map(|t| t * (lw + 60.0) - 30.0);
    // Le bord déchiqueté ne dépasse jamais la taille de la zone rouillée.
    let ragged = ((rust_end - used_end) * 0.5).min(11.0);
    let radius = 4.0f32;

    let mut out = Vec::with_capacity((w * h) as usize);
    for py in 0..h {
        let y = (py as f32 + 0.5) / scale;
        let edge = (fbm(3.0, y / 9.0) - 0.5) * 2.0;
        for px in 0..w {
            let x = (px as f32 + 0.5) / scale;
            let pit = (fbm(x / 4.0, y / 4.0) - 0.5) * 1.4;
            let right = rust_end + ragged * (edge + pit);
            let left = used_end + ragged * 0.35 * (edge - pit);
            let scrubbed = brush.is_some_and(|b| x < b + (hash(0, y as i32) - 0.5) * 16.0);

            let mut c = if s.rust > 0.0 && x >= left && x < right && !scrubbed {
                rust_at(p.rust, x, y)
            } else if x < used_end {
                brushed(p.used, x, y)
            } else if x < cache_end && !(scrubbed && x < rust_end) {
                brushed(p.cache, x, y)
            } else {
                brushed(p.free, x, y)
            };
            if let Some(b) = brush {
                let glow = (1.0 - (x - b).abs() / 14.0).max(0.0) * 0.65;
                c = c.map(|v| (v as f32 + (255.0 - v as f32) * glow) as u8);
            }

            // Coins arrondis, lissés.
            let dx = (radius - x).max(x - (lw - radius)).max(0.0);
            let dy = (radius - y).max(y - (lh - radius)).max(0.0);
            let a = ((radius - (dx * dx + dy * dy).sqrt()) * scale + 0.5).clamp(0.0, 1.0);
            out.push([c[0], c[1], c[2], (a * 255.0) as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Palette = Palette { used: [40, 50, 60], rust: [190, 70, 20], cache: [140, 160, 165], free: [210, 220, 220] };

    fn rusty(s: Shares, sweep: Option<f32>) -> usize {
        render(400, 80, 1.0, s, P, sweep).iter().filter(|c| c[0] as i32 > c[2] as i32 + 40).count()
    }

    #[test]
    fn rust_area_matches_its_share() {
        let share = rusty(Shares { used: 0.4, rust: 0.2, cache: 0.1 }, None) as f32 / (400.0 * 80.0);
        assert!((share - 0.2).abs() < 0.03, "{share}");
        assert_eq!(rusty(Shares { used: 0.4, rust: 0.0, cache: 0.1 }, None), 0);
    }

    #[test]
    fn the_brush_removes_all_rust() {
        assert_eq!(rusty(Shares { used: 0.4, rust: 0.2, cache: 0.1 }, Some(1.0)), 0);
    }
}
