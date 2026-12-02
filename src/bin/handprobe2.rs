//! Probe: verify the premultiplied contract of `HandImage::argb_pixels()`
//! (the white-fringe fix, v0.10.0).
//!
//! Usage: handprobe2 <png-path>
//!
//! Known reference values for assets/hand_glove.png (measured from the raw
//! PNG via System.Drawing, i.e. straight/non-premultiplied), row y=384:
//!   x=412: A=1,   R=G=B=255 (edge, nearly transparent)
//!   x=418: A=87,  R=144 G=147 B=152
//!   x=420: A=250, R=176 G=177 B=181 (interior)
//!
//! Since v0.10.0 `argb_pixels()` premultiplies the LockBits output, so the
//! expected channel values are round(R_straight * A / 255):
//!   x=412: R=1      x=418: R=49     x=420: R=173
//! If the probe instead reports the straight values (255 / 144 / 176), the
//! premultiply step in `gdiplus::argb_pixels` is missing or broken.

use std::path::Path;
use tinyhands_win::gdiplus;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: handprobe2 <png-path>");
        std::process::exit(2);
    }
    let path = Path::new(&args[1]);
    let _gdip = gdiplus::init().expect("GDI+ init");

    let img = gdiplus::HandImage::load(path).expect("load");
    let (w, h) = img.size();
    eprintln!("image: {}x{}", w, h);
    let pixels = img.argb_pixels().expect("argb_pixels");

    // y=384 probe points: (x, expected alpha, expected premultiplied R)
    let mut straight_hits = 0;
    for &(x, exp_a, exp_r) in &[(412u32, 1u32, 1u32), (418, 87, 49), (420, 250, 173)] {
        let p = pixels[(384 * w + x) as usize];
        let a = (p >> 24) & 0xFF;
        let r = (p >> 16) & 0xFF;
        let g = (p >> 8) & 0xFF;
        let b = p & 0xFF;
        let verdict = if r == exp_r {
            "premultiplied ✓"
        } else {
            straight_hits += 1;
            "straight ✗ (premultiply step missing?)"
        };
        eprintln!(
            "x={}: A={} (exp {}), R={} (exp premult {} / straight {}), G={}, B={} → {}",
            x, a, exp_a, r, exp_r, (r * 255) / a.max(1), g, b, verdict
        );
    }

    if straight_hits > 0 {
        eprintln!("\nFAIL: {} of 3 probe pixels still straight — argb_pixels() contract violated.", straight_hits);
        std::process::exit(1);
    }
    eprintln!("\nOK: all probe pixels match the premultiplied contract.");

    // Also dump a vertical edge column: find the topmost non-empty row near
    // the centre column, then dump 6 rows.
    let mid = w / 2;
    let mut top = 0;
    for y in 0..h {
        if pixels[(y * w + mid) as usize] >> 24 > 0 {
            top = y;
            break;
        }
    }
    eprintln!("\ntopmost non-empty row at x={}: y={}", mid, top);
    for y in top..(top + 6).min(h) {
        let p = pixels[(y * w + mid) as usize];
        eprintln!(
            "y={}: A={} R={} G={} B={}",
            y,
            (p >> 24) & 0xFF,
            (p >> 16) & 0xFF,
            (p >> 8) & 0xFF,
            p & 0xFF
        );
    }
}
