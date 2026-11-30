//! Drag-tracking probe (NOT part of the shipped app).
//!
//! Question (v0.9.2): does the hand follow the cursor while a swallowed
//! click-drag is in progress, on the app's NATURAL render path (no
//! forced render) — in both render modes (overlay and capture)?
//!
//! Method: the e2e bg window (uniform colour, flips red/green every
//! 500 ms) sits directly below the renderer. The mouse moves to point
//! A, a screen capture computes the centroid of the "hand pixels" (bg
//! pixels that differ from the sampled bg corner colour). Then a
//! left-button press (swallowed tiny tap) is held while the mouse drags
//! to point B in small steps. The final capture is taken WITHOUT a
//! forced render — the app must have re-rendered on its own (overlay:
//! `needs_render` from the pose change; capture: render every tick).
//! If the centroid moved with the cursor delta, the hand tracks on the
//! natural path. The same sequence runs in capture mode afterwards
//! (render mode is restored at the end).
//!
//! Run: `cargo run --release --bin dragprobe`

use tinyhands_win::app::{App, AppMode};
use tinyhands_win::e2e;
use tinyhands_win::hook;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

/// Centroid of "hand pixels" inside the bg window rect: pixels that
/// differ from the sampled bg corner colour (tolerance 32 per channel).
/// Returns `None` if fewer than `min_px` matching pixels exist.
fn hand_centroid(
    cap: &(i32, i32, Vec<u8>),
    bx: i32,
    by: i32,
    min_px: i32,
) -> Option<(i32, i32)> {
    let (sw, sh, data) = cap;
    let (sw, sh) = (*sw, *sh);
    let corner = e2e::sample_bgr(data, sw, bx + 5, by + 5);
    let mut n = 0i64;
    let mut sx = 0i64;
    let mut sy = 0i64;
    for y in by..by + e2e::BG_H {
        for x in bx..bx + e2e::BG_W {
            if x < 0 || y < 0 || x >= sw || y >= sh {
                continue;
            }
            let c = e2e::sample_bgr(data, sw, x, y);
            let diff = (c.0 as i32 - corner.0 as i32).abs()
                + (c.1 as i32 - corner.1 as i32).abs()
                + (c.2 as i32 - corner.2 as i32).abs();
            if diff > 96 {
                n += 1;
                sx += x as i64;
                sy += y as i64;
            }
        }
    }
    if n < min_px as i64 {
        return None;
    }
    Some(((sx / n) as i32, (sy / n) as i32))
}

/// One full drag sequence: hover at A (capture baseline), press, drag to
/// B in 10 steps, release. The baseline capture is taken after a forced
/// render (fresh surface after the z-order re-assert); the end capture
/// is taken on the natural render path only. `hold_ctrl` simulates a
/// real click-drag (interact key held → click passes through, the hand
/// must still stay visible and follow — v0.9.1 contract).
fn run_drag_sequence(
    app: &mut App,
    label: &str,
    bx: i32,
    by: i32,
    hold_ctrl: bool,
) -> (Option<(i32, i32)>, Option<(i32, i32)>, bool, bool) {
    let a = (bx + e2e::BG_W / 2 - 120, by + e2e::BG_H / 2);
    let b = (bx + e2e::BG_W / 2 + 120, by + e2e::BG_H / 2);

    e2e::send_mouse_move(a.0 as f32, a.1 as f32);
    app.pump(0.5);
    if hold_ctrl {
        e2e::send_key(VIRTUAL_KEY(0x11), true); // interact key (Ctrl) down
    }
    app.pump(0.3);
    app.force_render(); // fresh surface after the z-order move
    let cap_a = e2e::capture_screen().expect("capture A failed");
    let cen_a = hand_centroid(&cap_a, bx, by, 200);
    let cursor_hidden_a = app.cursor_hidden();

    e2e::send_mouse_down();
    app.pump(0.3);
    let held = app.is_held();
    for i in 1..=10 {
        let x = a.0 + ((b.0 - a.0) * i) / 10;
        let y = a.1 + ((b.1 - a.1) * i) / 10;
        e2e::send_mouse_move(x as f32, y as f32);
        app.pump(0.15);
    }
    app.pump(0.3); // let natural ticks render (no force_render!)
    let cap_b = e2e::capture_screen().expect("capture B failed");
    let cen_b = hand_centroid(&cap_b, bx, by, 200);
    e2e::send_mouse_up();
    app.pump(0.3);
    if hold_ctrl {
        e2e::send_key(VIRTUAL_KEY(0x11), false);
        app.pump(0.2);
    }

    let follows = match (cen_a, cen_b) {
        (Some(ca), Some(cb)) => (cb.0 - ca.0) >= 60,
        _ => false,
    };
    println!(
        "{label}: held={held} cursor_hidden_a={cursor_hidden_a} centroid_a={cen_a:?} centroid_b={cen_b:?} hand_follows_drag={follows}"
    );
    (cen_a, cen_b, follows, cursor_hidden_a)
}

fn main() {
    let mut app = match App::new(AppMode::Test) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("dragprobe: App::new failed: {e}");
            std::process::exit(1);
        }
    };
    let original_mode = app.render_mode().to_string();
    let (vsx, vsy, vw, vh) = e2e::virtual_screen();
    let center = (vsx + vw / 2, vsy + vh / 2);

    // Uniform bg window centred on the virtual screen (the hand zone).
    let bx = vsx + (vw - e2e::BG_W) / 2;
    let by = vsy + (vh - e2e::BG_H) / 2;
    let bg: HWND = match e2e::bg_create(bx, by) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("dragprobe: bg_create failed: {e}");
            std::process::exit(1);
        }
    };

    let _ = app.activate();
    let mut waited = 0.0;
    while !hook::is_installed() && waited < 2.0 {
        app.pump(0.1);
        waited += 0.1;
    }
    if !hook::is_installed() {
        eprintln!("dragprobe: hooks not installed");
        std::process::exit(1);
    }

    // Deterministic z-order: renderer directly above the bg window.
    for _ in 0..5 {
        e2e::reassert_bg_below_overlay(bg, app.overlay_hwnd());
        app.force_render();
        if e2e::overlay_directly_above(bg, app.overlay_hwnd()) {
            break;
        }
        app.pump(0.1);
    }

    // --- overlay mode, swallowed click-drag: natural render path -----------
    let overlay_ok = run_drag_sequence(&mut app, "overlay plain", bx, by, false).2;

    // --- capture mode, swallowed click-drag: natural render path -----------
    app.set_render_mode("capture");
    app.pump(0.5);
    for _ in 0..5 {
        e2e::reassert_bg_below_overlay(bg, app.overlay_hwnd());
        app.force_render();
        if e2e::overlay_directly_above(bg, app.overlay_hwnd()) {
            break;
        }
        app.pump(0.1);
    }
    let capture_ok = run_drag_sequence(&mut app, "capture plain", bx, by, false).2;

    // --- overlay mode, REAL click-drag (interact key held): the v0.9.1
    //     contract — hand must stay visible and follow the drag.
    app.set_render_mode(&original_mode);
    app.pump(0.5);
    for _ in 0..5 {
        e2e::reassert_bg_below_overlay(bg, app.overlay_hwnd());
        app.force_render();
        if e2e::overlay_directly_above(bg, app.overlay_hwnd()) {
            break;
        }
        app.pump(0.1);
    }
    let real_drag_ok = run_drag_sequence(&mut app, "overlay real (Ctrl held)", bx, by, true).2;

    // Restore the original render mode (set_render_mode persists it).
    app.set_render_mode(&original_mode);

    // Cleanup.
    app.deactivate();
    unsafe {
        let _ = DestroyWindow(bg);
    }
    e2e::send_mouse_move(center.0 as f32, center.1 as f32);
    std::process::exit(if overlay_ok && capture_ok && real_drag_ok { 0 } else { 1 });
}
