//! Probe: reproduce the "make your own…" import pipeline
//! (`custom_hands::add`) in-process, with GDI+ initialised exactly like
//! `App::new` (once per process).
//!
//! Usage:
//!   handprobe add <png>        — full import (load → pixels → compose → save)
//!   handprobe load <png>       — `HandImage::load` only
//!   handprobe pixels <png>     — load + `argb_pixels` (GdipBitmapLockBits)
//!   handprobe measure <png>    — load + `metrics` (alpha channel + measure_alpha)
//!
//! Exit 0 on a clean result; if the process aborts (e.g. AV in
//! gdiplus.dll) WER records the crash exactly like the app crash.

use std::path::Path;

use tinyhands_win::custom_hands;
use tinyhands_win::gdiplus;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: handprobe <add|load|pixels|measure> <png-path>");
        std::process::exit(2);
    }
    let stage = args[1].as_str();
    let path = Path::new(&args[2]);

    eprintln!(
        "handprobe: stage={stage} path={} hands_dir={}",
        path.display(),
        custom_hands::hands_dir().display()
    );
    let _gdip = gdiplus::init().expect("GDI+ init");
    eprintln!("handprobe: GDI+ up");

    match stage {
        "load" => {
            let img = gdiplus::HandImage::load(path).expect("load");
            let (w, h) = img.size();
            eprintln!("load ok: {}x{}", w, h);
        }
        "pixels" => {
            let img = gdiplus::HandImage::load(path).expect("load");
            let pixels = img.argb_pixels().expect("argb_pixels");
            eprintln!("pixels ok: {} px", pixels.len());
        }
        "measure" => {
            let img = gdiplus::HandImage::load(path).expect("load");
            match img.metrics() {
                Some(m) => eprintln!("measure ok: {:?}", m),
                None => eprintln!("measure: no metrics (alpha profile not recognised)"),
            }
        }
        "add" => {
            match custom_hands::add(path) {
                Ok(hand) => eprintln!(
                    "add ok: id={} name={} ink={:#08x}",
                    hand.id, hand.name, hand.ink
                ),
                Err(e) => eprintln!("add failed: {e}"),
            }
        }
        other => {
            eprintln!("unknown stage {other}");
            std::process::exit(2);
        }
    }
    eprintln!("handprobe: done");
}
