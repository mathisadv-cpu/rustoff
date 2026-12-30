//! Régénère l'icône : `cargo run --example icon`.
//! Une plaque rouillée qu'un coup de brosse vient de mettre à nu.

#[path = "../src/plate.rs"]
#[allow(dead_code)]
mod plate;

use std::fs;

fn pixel(u: f32, v: f32) -> [f32; 4] {
    // Carré arrondi, u et v de 0 à 1.
    let r = 0.17;
    let d = |t: f32| ((t - 0.5).abs() - (0.47 - r)).max(0.0);
    if d(u).hypot(d(v)) > r {
        return [0.0; 4];
    }
    // Position en travers et le long du coup de brosse, en diagonale.
    let across = (u + v - 1.0) / std::f32::consts::SQRT_2;
    let along = (u - v) / std::f32::consts::SQRT_2;
    let fray = (plate::fbm(across * 26.0 + 9.0, along * 5.0) - 0.5) * 0.12;
    let c = if (across + fray * 0.6).abs() < 0.17 {
        plate::brushed([226, 233, 232], along * 260.0, across * 60.0)
    } else {
        plate::rust_at([200, 78, 24], u * 74.0, v * 74.0)
    };
    [c[0] as f32, c[1] as f32, c[2] as f32, 255.0]
}

fn draw(size: u32) -> Vec<u8> {
    const N: u32 = 6;
    let mut out = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0f32; 4];
            for i in 0..N * N {
                let at = |p: u32, k: u32| (p as f32 + (k as f32 + 0.5) / N as f32) / size as f32;
                let c = pixel(at(x, i % N), at(y, i / N));
                for k in 0..3 {
                    sum[k] += c[k] * c[3] / 255.0;
                }
                sum[3] += c[3];
            }
            let cover = (sum[3] / 255.0).max(1e-6);
            out.extend([sum[0] / cover, sum[1] / cover, sum[2] / cover, sum[3] / (N * N) as f32].map(|v| v as u8));
        }
    }
    out
}

fn png(size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, size, size);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&draw(size)).unwrap();
    out
}

fn main() {
    let images: Vec<_> = [16u32, 20, 24, 32, 48, 64, 128, 256].map(|s| (s, png(s))).into();
    let mut ico = vec![0, 0, 1, 0, images.len() as u8, 0];
    let mut offset = 6 + 16 * images.len();
    for (s, data) in &images {
        ico.extend([*s as u8, *s as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((data.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        offset += data.len();
    }
    images.iter().for_each(|(_, d)| ico.extend(d));
    fs::create_dir_all("assets").unwrap();
    fs::write("assets/rustoff.ico", ico).unwrap();
    fs::write("assets/rustoff.png", png(256)).unwrap();
}
