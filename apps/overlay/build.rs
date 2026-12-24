#[cfg(windows)]
fn main() {
    use std::env;
    use std::fs::File;
    use std::path::PathBuf;

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let ico_path = out_dir.join("sidequest.ico");

    let mut icon_dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16u32, 32, 48, 64, 256] {
        let rgba = render_emblem_rgba(size);
        let image = ico::IconImage::from_rgba_data(size, size, rgba);
        icon_dir.add_entry(ico::IconDirEntry::encode(&image).expect("failed to encode icon frame"));
    }

    let file = File::create(&ico_path).expect("failed to create sidequest.ico");
    icon_dir.write(file).expect("failed to write sidequest.ico");

    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico_path.to_str().expect("invalid ico path"));
    res.compile()
        .expect("failed to compile Windows icon resource");
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn render_emblem_rgba(size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let half = size as f32 * 0.5;
    let inv = 1.0 / size as f32;

    for y in 0..size {
        for x in 0..size {
            let mut acc = [0.0f32; 4];
            // 4x4 supersampling for razor-sharp edges at every icon resolution.
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = (x as f32 + (sx as f32 + 0.5) * 0.25 - half) * (2.0 * inv);
                    let py = (y as f32 + (sy as f32 + 0.5) * 0.25 - half) * (2.0 * inv);
                    let sample = sample_emblem(px, py);
                    acc[0] += sample[0] * sample[3];
                    acc[1] += sample[1] * sample[3];
                    acc[2] += sample[2] * sample[3];
                    acc[3] += sample[3];
                }
            }
            let a = (acc[3] / 16.0).clamp(0.0, 1.0);
            let idx = ((y * size + x) * 4) as usize;
            if a > 0.001 {
                rgba[idx] = ((acc[0] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[idx + 1] = ((acc[1] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[idx + 2] = ((acc[2] / acc[3]) * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba[idx + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    rgba
}

#[cfg(windows)]
fn sample_emblem(nx: f32, ny: f32) -> [f32; 4] {
    // Rounded squircle SDF: |x|^4 + |y|^4 <= r^4
    let squircle = (nx.abs().powi(4) + ny.abs().powi(4)).powf(0.25);
    if squircle > 0.90 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Subtle dark-slate to deep-indigo vertical gradient
    let grad = ((ny + 0.9) * 0.55).clamp(0.0, 1.0);
    let mut r = 0.06 + 0.04 * (1.0 - grad);
    let mut g = 0.08 + 0.05 * (1.0 - grad);
    let mut b = 0.16 + 0.10 * grad;

    // Glowing indigo/cyan border ring
    if squircle > 0.78 {
        let rim = ((nx - ny) * 0.5 + 0.5).clamp(0.0, 1.0);
        r = 0.22 * rim + 0.39 * (1.0 - rim);
        g = 0.74 * rim + 0.40 * (1.0 - rim);
        b = 0.97;
        return [r, g, b, 1.0];
    }

    // Soft radial cyan glow behind the compass star
    let dist = (nx * nx + ny * ny).sqrt();
    let glow = (1.0 - (dist / 0.72)).clamp(0.0, 1.0).powi(2) * 0.28;
    r += 0.22 * glow;
    g += 0.74 * glow;
    b += 0.97 * glow;

    // 4-point quest compass star
    let ax = nx.abs();
    let ay = ny.abs();
    let star_outer = (ax.powf(0.62) + ay.powf(0.62)) <= 0.56f32.powf(0.62);
    let center_gem = (ax + ay) <= 0.17;
    if star_outer {
        if center_gem {
            return [0.95, 0.98, 1.0, 1.0];
        }
        let bevel = if nx + ny < 0.0 { 1.0 } else { 0.78 };
        return [0.22 * bevel, 0.78 * bevel, 0.98 * bevel, 1.0];
    }

    [r, g, b, 1.0]
}
