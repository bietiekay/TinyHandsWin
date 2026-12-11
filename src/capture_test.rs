//! `--capture-test` — the harness for the D3D11/Direct2D capture-mode
//! overlay (`src/capture.rs`), the modern-graphics counterpart of the
//! GDI+ overlay's e2e coverage.
//!
//! Runs the real app in `AppMode::Test` with `render_mode = "capture"`
//! set BEFORE `activate()`, so the overlay is the flip-swap-chain
//! renderer instead of the GDI+ layered window. The same background
//! "real screen" window as the e2e (topmost tool window created before
//! `activate()`, so it stays in the topmost band below the overlay)
//! flips red/green on a 500 ms timer and counts the left-clicks that
//! reach it.
//!
//! The five expectations:
//!
//! 1. **Window architecture** — the overlay hwnd exists and its exstyle
//!    does NOT contain `WS_EX_LAYERED`: a plain flip-swap-chain window,
//!    not a layered window.
//! 2. **Live background through the capture** — a pixel inside the bg
//!    window that the hand does not cover shows the bg colour: the
//!    overlay's periodic live-desktop capture (the window is briefly
//!    hidden so the GDI capture shows the desktop, not the overlay's
//!    own opaque content) renders the window through the (opaque,
//!    probe-verified) flip window.
//! 3. **Hand on top** — the hand zone (hand bbox ∩ bg window) contains
//!    more than 300 non-bg pixels: the D2D-drawn hand sits on top of
//!    the captured background.
//! 4. **Background keeps updating** — between two captures ~0.65 s
//!    apart the bg colour flips red↔green and its tick counter
//!    advances: the captured desktop under the overlay is live, not
//!    frozen (an environmental topmost window that occludes the sample
//!    point is rejected via the re-assert + bg-colour check).
//! 5. **Click passthrough** — with the interact key held, a synthesized
//!    click reaches the bg window (exactly one `WM_LBUTTONDOWN`); a
//!    plain click leaks 0 (the hook still absorbs it).
//!
//! `render_mode` is saved before and restored after the run.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetWindowLongW, GWL_EXSTYLE, WS_EX_LAYERED,
};

use crate::app::{App, AppMode};
use crate::e2e;
use crate::hook;
use crate::types::Pt;

/// The hand cursor position for the capture steps: the bg window
/// centre (computed from the live virtual-screen metrics — the hand
/// overlap measurements follow the bg window wherever the desktop puts
/// it; the old 1920×1080 constants broke on other resolutions).

/// Run the capture-mode harness; returns the process exit code (0 = pass).
pub fn run() -> i32 {
    let mut app = match App::new(AppMode::Test) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("capture-test: App::new(Test) failed: {e}");
            return 1;
        }
    };

    let prev_mode = app.render_mode().to_string();
    let (vsx, vsy, vw, vh) = e2e::virtual_screen();
    if vw <= 0 || vh <= 0 {
        eprintln!("capture-test: virtual screen metrics unavailable");
        return 1;
    }

    // Capture mode BEFORE activate: the overlay activate() creates must
    // be the swap-chain renderer.
    app.set_render_mode("capture");

    // Background window: created BEFORE activate() so it stays in the
    // topmost band below the overlay (same construction order as the
    // e2e).
    let bg_x = vsx + vw - e2e::BG_W - e2e::BG_RIGHT_MARGIN;
    let bg_y = vsy + (vh - e2e::BG_H) / 2;
    let bg_center = Pt::new(
        bg_x as f32 + e2e::BG_W as f32 / 2.0,
        bg_y as f32 + e2e::BG_H as f32 / 2.0,
    );
    let mut bg_hwnd = Option::<HWND>::None;
    match e2e::bg_create(bg_x, bg_y) {
        Ok(hwnd) => bg_hwnd = Some(hwnd),
        Err(e) => println!("[setup bg] {e}"),
    }

    let mut passed = 0;
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // ---- [1 activate + window architecture] ------------------------
        let mut ok1 = false;
        match app.activate() {
            Ok(()) => {
                // activate() spawns the hook thread and returns; give it
                // a beat to finish installing both hooks.
                let mut installed = hook::is_installed();
                let mut waited = 0.0f64;
                while !installed && waited < 2.0 {
                    app.pump(0.1);
                    waited += 0.1;
                    installed = hook::is_installed();
                }
                // The capture overlay must be a plain (non-layered)
                // swap-chain window: per-pixel transparency comes from
                // the cleared back buffer + DWM, not from a layered
                // surface.
                let (layered, has_hwnd) = match app.overlay_hwnd() {
                    Some(h) => {
                        let ex = unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32;
                        (ex & WS_EX_LAYERED.0 != 0, true)
                    }
                    None => (false, false),
                };
                ok1 = installed && app.is_active() && app.render_mode() == "capture" && has_hwnd && !layered;
                println!(
                    "[1 window] installed={} active={} render_mode={} layered={} {}",
                    installed,
                    app.is_active(),
                    app.render_mode(),
                    layered,
                    e2e::ok_label(ok1)
                );
            }
            Err(e) => {
                println!("[1 window] activate error: {e} FAIL");
            }
        }
        passed += ok1 as i32;

        // Place the hand on the bg window centre (the same anchor as
        // the e2e, so the hand/bg overlap geometry follows the live
        // virtual-screen metrics).
        e2e::send_mouse_move(bg_center.x, bg_center.y);
        app.pump(0.4);

        // An environmental topmost window (tab previews, automation
        // overlays) may have risen above both windows: restore the
        // layering and re-capture until the expected architecture is
        // visible — up to five attempts (the swap-chain window itself
        // is never blanked by the z-order move, unlike a layered one).
        let mut ok2 = false;
        let mut ok3 = false;
        let mut bg_corner = String::from("n/a");
        let mut hand_px = 0;
        let is_bg = |c: (u8, u8, u8)| {
            e2e::close_bgr(c, e2e::BG_RED, 60) || e2e::close_bgr(c, e2e::BG_GREEN, 60)
        };
        for _attempt in 0..5 {
            if let Some(bg) = bg_hwnd {
                e2e::reassert_bg_below_overlay(bg, app.overlay_hwnd());
                app.force_render();
            }
            if let Some((sw, sh, cap)) = e2e::capture_screen() {
                // [2] A bg pixel the hand does not cover must show the
                // window's own colour through the captured background
                // (the live desktop under the overlay).
                let p = e2e::sample_bgr(&cap, sw, bg_x + 50, bg_y + 60);
                bg_corner = format!("BGR({},{},{})", p.0, p.1, p.2);
                ok2 = is_bg(p);
                // [3] The hand zone on top of the bg window must contain
                // hand pixels (the D2D arm + hand + shadow): the quadrant
                // right/below the hand centre, as in the e2e bg step.
                hand_px = 0;
                let zx0 = bg_center.x as i32;
                let zx1 = (bg_x + e2e::BG_W).min(sw);
                let zy0 = (bg_center.y as i32 - 10).max(0);
                let zy1 = (bg_y + e2e::BG_H).min(sh);
                for y in zy0..zy1 {
                    for x in zx0..zx1 {
                        if !is_bg(e2e::sample_bgr(&cap, sw, x, y)) {
                            hand_px += 1;
                        }
                    }
                }
                ok3 = hand_px > 300;
                if ok2 && ok3 {
                    break;
                }
            }
            app.pump(0.3);
        }
        println!(
            "[2 live bg] px({},{})={bg_corner} {}",
            bg_x + 50,
            bg_y + 60,
            e2e::ok_label(ok2)
        );
        passed += ok2 as i32;
        println!(
            "[3 hand on top] non-bg px in hand zone: {hand_px} {}",
            e2e::ok_label(ok3)
        );
        passed += ok3 as i32;

        // ---- [4 background keeps updating] ------------------------------
        // Two captures ~0.65 s apart (the bg flips on a 500 ms timer):
        // both samples must be one of the window's own colours (an
        // environmental topmost window can have risen above both — the
        // layering is re-asserted before each capture) and the colour
        // must differ between them with the tick counter advancing
        // (the captured desktop under the overlay is live, not frozen).
        let mut ok4 = false;
        let mut ticks_delta = 0;
        let mut c1 = (0, 0, 0);
        let mut c2 = (0, 0, 0);
        for _attempt in 0..6 {
            let mut pair = Option::<((u8, u8, u8), (u8, u8, u8), i32)>::None;
            if let Some(bg) = bg_hwnd {
                e2e::reassert_bg_below_overlay(bg, app.overlay_hwnd());
                app.force_render();
            }
            if let Some((sw, _, cap)) = e2e::capture_screen() {
                let a = e2e::sample_bgr(&cap, sw, bg_x + 50, bg_y + 60);
                if is_bg(a) {
                    let t0 = e2e::bg_ticks();
                    app.pump(0.65);
                    if let Some(bg) = bg_hwnd {
                        e2e::reassert_bg_below_overlay(bg, app.overlay_hwnd());
                        app.force_render();
                    }
                    if let Some((sw, _, cap)) = e2e::capture_screen() {
                        let b = e2e::sample_bgr(&cap, sw, bg_x + 50, bg_y + 60);
                        let dt = e2e::bg_ticks() - t0;
                        pair = Some((a, b, dt));
                    }
                }
            }
            if let Some((a, b, dt)) = pair {
                c1 = a;
                c2 = b;
                ticks_delta = dt;
                // A flip landed in between: the two colours differ.
                if !e2e::close_bgr(a, b, 40) && dt > 0 {
                    ok4 = true;
                    break;
                }
            }
            app.pump(0.3);
        }
        println!(
            "[4 bg updates] color1=BGR({},{},{}) color2=BGR({},{},{}) ticks_delta={} {}",
            c1.0, c1.1, c1.2, c2.0, c2.1, c2.2, ticks_delta, e2e::ok_label(ok4)
        );
        passed += ok4 as i32;

        // ---- [5 click-through] -------------------------------------------
        // The bg window counts the button-downs that actually reach it.
        // Keep the exact layering (bg directly below the overlay) so the
        // interact click hit-tests to the bg window; plain click:
        // swallowed by the hook → 0 new downs; interact-key click:
        // passed through to the window below → exactly 1 new down.
        if let Some(bg) = bg_hwnd {
            for _ in 0..3 {
                e2e::reassert_bg_below_overlay(bg, app.overlay_hwnd());
                app.force_render();
                if e2e::overlay_directly_above(bg, app.overlay_hwnd()) {
                    break;
                }
                app.pump(0.1);
            }
        }
        e2e::send_mouse_move(bg_center.x, bg_center.y);
        app.pump(0.15);
        let d0 = e2e::bg_downs();
        e2e::send_mouse_down();
        app.pump(0.1);
        e2e::send_mouse_up();
        app.pump(0.15);
        let plain_leak = e2e::bg_downs() - d0;
        let vk = app.interact_vk();
        let interact_pass = if vk != 0 {
            e2e::send_key(VIRTUAL_KEY(vk as u16), true);
            app.pump(0.15);
            let d1 = e2e::bg_downs();
            e2e::send_mouse_down();
            app.pump(0.1);
            e2e::send_mouse_up();
            app.pump(0.1);
            e2e::send_key(VIRTUAL_KEY(vk as u16), false);
            app.pump(0.15);
            e2e::bg_downs() - d1
        } else {
            // Interact key disabled in settings: only the swallow half
            // of the click-through contract is verifiable.
            0
        };
        let ok5 = plain_leak == 0 && (vk == 0 || interact_pass == 1);
        println!(
            "[5 click-through] plain leak={plain_leak}, interact pass={interact_pass} (vk={vk}) {}",
            e2e::ok_label(ok5)
        );
        passed += ok5 as i32;
    }))
    .is_err();

    if panicked {
        eprintln!("capture-test: a step panicked; cleanup still runs");
    }

    // ---- Cleanup (always) ------------------------------------------------
    app.deactivate();
    app.set_render_mode(&prev_mode);
    if let Some(hwnd) = bg_hwnd {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
    e2e::send_mouse_move(960.0, 540.0);

    println!("capture-test: {passed}/5 pass");
    if passed == 5 {
        0
    } else {
        1
    }
}
