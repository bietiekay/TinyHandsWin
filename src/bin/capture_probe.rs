//! One-shot diagnostic binary (NOT part of the shipped app).
//!
//! Investigates why `UpdateLayeredWindow(ULW_ALPHA)` fails with
//! 0x8007001F (ERROR_GEN_FAILURE) for the full-screen hand overlay in
//! this software/VNC display session, while it succeeds for small
//! windows.
//!
//! Modes:
//!   - (default)  run a matrix test: layered windows at several sizes,
//!     each with the source DIB created from `None` and from the screen
//!     DC, reporting which (size x source) combinations succeed.
//!   - `--capture <path>`  BitBlt the primary screen to a 32bpp BMP.
//!
//! Run: `cargo run --release --bin capture_probe [--capture <path>]`

use std::ptr;

use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, HGDIOBJ, BITMAPINFO, BI_RGB, DIB_RGB_COLORS, SRCCOPY, BLENDFUNCTION,
    AC_SRC_ALPHA, AC_SRC_OVER,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, RegisterClassW, ShowWindow,
    WNDCLASSW, WINDOW_EX_STYLE, WINDOW_STYLE, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNOACTIVATE,
    ULW_ALPHA, UpdateLayeredWindow,
};

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn fill_bmi(bmi: &mut BITMAPINFO, w: i32, h: i32) {
    bmi.bmiHeader.biSize =
        std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB.0;
}

/// Create a layered popup window at (x,y) w×h and present a red-block
/// surface via `UpdateLayeredWindow(ULW_ALPHA)`. The source DIB is
/// created from `dib_src` (a screen DC or None). Returns the
/// `UpdateLayeredWindow` result.
fn test_layered(
    instance: HINSTANCE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dib_src: Option<
        windows::Win32::Graphics::Gdi::HDC,
    >,
) -> windows::core::Result<()> {
    unsafe {
        // The app's exact overlay exstyle (adds NOACTIVATE + TRANSPARENT).
        let exstyle = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
            | WS_EX_TRANSPARENT;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(exstyle),
            windows::core::w!("CaptureProbeWin"),
            windows::core::w!("capture_probe"),
            WINDOW_STYLE(WS_POPUP),
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )
        .expect("CreateWindowExW failed");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        let mut bmi = BITMAPINFO::default();
        fill_bmi(&mut bmi, w, h);
        let mut bits = ptr::null_mut();
        let hbm = CreateDIBSection(
            dib_src,
            ptr::addr_of!(bmi),
            DIB_RGB_COLORS,
            ptr::addr_of_mut!(bits),
            None,
            0,
        )
        .expect("CreateDIBSection failed");
        // Red block in the middle quarter, transparent elsewhere.
        {
            let px = bits as *mut u32;
            let row = w as usize;
            let x0 = (w / 4) as usize;
            let x1 = (3 * w / 4) as usize;
            for ry in 0..(h as usize) {
                for rx in 0..row {
                    *px.add(ry * row + rx) =
                        if (x0..x1).contains(&rx) { 0xFFFF_0000u32 } else { 0u32 };
                }
            }
        }
        let src_dc = CreateCompatibleDC(dib_src);
        if src_dc.is_invalid() {
            let _ = DestroyWindow(hwnd);
            panic!("CreateCompatibleDC failed");
        }
        let _ = SelectObject(src_dc, HGDIOBJ(hbm.0));
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let dst_pt = POINT { x, y };
        let size = SIZE { cx: w, cy: h };
        let src_pt = POINT { x: 0, y: 0 };
        let res = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&dst_pt),
            Some(&size),
            Some(src_dc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = DeleteDC(src_dc);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        let _ = DestroyWindow(hwnd);
        res
    }
}

fn describe(res: &windows::core::Result<()>) -> String {
    match res {
        Ok(()) => "OK".to_string(),
        Err(e) => format!("FAIL {e:?}"),
    }
}

/// Reproduce the app's exact present flow: `Framebuffer` (DIB + private
/// DC), GDI+ draw into it, then present via a fresh `src_dc` with
/// `UpdateLayeredWindow`. Confirms whether the GDI+ draw step is what
/// breaks `UpdateLayeredWindow` in this session.
fn appflow_test(instance: HINSTANCE, draw: bool, use_fb_dc: bool) {
    unsafe {
        let _gdip = match tinyhands_win::gdiplus::init() {
            Ok(g) => g,
            Err(e) => {
                println!("gdiplus init failed: {e}");
                return;
            }
        };
        let (w, h) = (1920i32, 1080i32);
        let fb = match tinyhands_win::gdiplus::Framebuffer::new(w, h) {
            Ok(f) => f,
            Err(e) => {
                println!("Framebuffer::new failed: {e}");
                return;
            }
        };
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT,
            ),
            windows::core::w!("CaptureProbeWin"),
            windows::core::w!("capture_probe"),
            WINDOW_STYLE(WS_POPUP),
            0,
            0,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )
        .expect("CreateWindowExW failed");
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        // App flow: clear + (optional) GDI+ draw + finish.
        fb.clear();
        if draw {
            let g = fb.graphics().expect("graphics() failed");
            {
                use windows::Win32::Graphics::GdiPlus::{
                    GdipCreateSolidFill, GdipDeleteBrush, GdipFillRectangle, GpBrush,
                    GpSolidFill,
                };
                let mut brush: *mut GpSolidFill = ptr::null_mut();
                let _ = GdipCreateSolidFill(0xFFFF_0000, ptr::addr_of_mut!(brush));
                let _ =
                    GdipFillRectangle(g, brush as *mut GpBrush, 100.0, 100.0, 400.0, 200.0);
                let _ = GdipDeleteBrush(brush as *mut GpBrush);
            }
            let _ = tinyhands_win::gdiplus::finish_graphics(g, fb.dc());
        }

        // Present. Two modes:
        //  - use_fb_dc=false (app's current behaviour): fresh src_dc,
        //    re-select the DIB into it (DIB now in two DCs -> expected
        //    to fail).
        //  - use_fb_dc=true (the fix): present via the frame buffer's
        //    own DC, which already holds the DIB (single DC).
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let dst_pt = POINT { x: 0, y: 0 };
        let size = SIZE { cx: w, cy: h };
        let src_pt = POINT { x: 0, y: 0 };
        let res = if use_fb_dc {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&size),
                Some(fb.dc()),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        } else {
            let src_dc = CreateCompatibleDC(None);
            if src_dc.is_invalid() {
                println!("src_dc invalid");
                return;
            }
            let _ = SelectObject(src_dc, HGDIOBJ(fb.hbitmap().0));
            let r = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst_pt),
                Some(&size),
                Some(src_dc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = DeleteDC(src_dc);
            r
        };
        println!(
            "appflow (draw={}, use_fb_dc={}) UpdateLayeredWindow: {}",
            draw,
            use_fb_dc,
            describe(&res)
        );

        // Verify whether the presented content is actually visible to a
        // GDI BitBlt screen capture (the VNC capture path). The red
        // block was drawn at x[100,500) x y[100,300).
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (sw, sh, data) = capture_screen();
        let stride = sw as usize;
        let get = |x: i32, y: i32| -> (u8, u8, u8) {
            let i = (y as usize) * stride + (x as usize);
            (data[i * 4 + 2], data[i * 4 + 1], data[i * 4]) // (R, G, B)
        };
        let block = get(300, 200);
        let corner = get(5, 5);
        println!("appflow VERIFY: red block px (300,200) = {:?}  (expect ~red)", block);
        println!("appflow VERIFY: transparent px (5,5)   = {:?}  (expect wallpaper)", corner);
        let captured = block.0 > 150 && block.1 < 120 && block.2 < 120;
        println!(
            "appflow VERIFY: full-screen layered content captured = {} (sw={}, sh={})",
            captured, sw, sh
        );
        let _ = DestroyWindow(hwnd);
    }
}

/// BitBlt the primary screen into a fresh 32bpp top-down DIB and return
/// (width, height, raw BGRA bytes). All GDI objects are released before
/// returning.
fn capture_screen() -> (i32, i32, Vec<u8>) {
    unsafe {
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let scr = GetDC(None);
        let mem = CreateCompatibleDC(Some(scr));
        if mem.is_invalid() {
            panic!("CreateCompatibleDC (capture) failed");
        }
        let mut bmi = BITMAPINFO::default();
        fill_bmi(&mut bmi, sw, sh);
        let mut bits = ptr::null_mut();
        let hbm = match CreateDIBSection(
            Some(scr),
            ptr::addr_of!(bmi),
            DIB_RGB_COLORS,
            ptr::addr_of_mut!(bits),
            None,
            0,
        ) {
            Ok(h) => h,
            Err(e) => panic!("CreateDIBSection (capture) failed: {e:?}"),
        };
        let _ = SelectObject(mem, HGDIOBJ(hbm.0));
        if let Err(e) = BitBlt(mem, 0, 0, sw, sh, Some(scr), 0, 0, SRCCOPY) {
            panic!("BitBlt (capture) failed: {e:?}");
        }
        let data = std::slice::from_raw_parts(bits as *const u8, (sw * sh * 4) as usize).to_vec();
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(None, scr);
        let _ = DeleteObject(HGDIOBJ(hbm.0));
        (sw, sh, data)
    }
}

/// `--handflow <out.bmp> <asset.png>`: replicates the app's live draw
/// path off-screen — load the hand asset, measure it, aim the arm at
/// (960, 540) in a 1920×1080 canvas, run `render::draw_frame` on a fresh
/// frame buffer — then report the opaque pixel count and dump the frame.
/// If the hand appears here but not in the app's live frame the bug is in
/// app state; if it is missing here, `draw_frame` itself is broken.
fn handflow_test(out: &str, asset: &str, no_shadow: bool) {
    use tinyhands_win::armview::ArmView;
    use tinyhands_win::gdiplus;
    use tinyhands_win::ink::Ink;
    use tinyhands_win::measure;
    use tinyhands_win::rcache::RenderCache;
    use tinyhands_win::render::{self, FrameState};
    use tinyhands_win::styles;
    use tinyhands_win::types::Pt;

    let _gdip = match gdiplus::init() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("gdiplus init failed: {e}");
            std::process::exit(1);
        }
    };
    // Declared after `_gdip`: the cache's GDI+ handles drop while GDI+ is up.
    let mut cache = RenderCache::new();

    let path = std::path::Path::new(asset);
    let img = match gdiplus::HandImage::load(path) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("HandImage::load({}) failed: {e}", path.display());
            std::process::exit(1);
        }
    };
    let alpha = match img.alpha_channel() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("alpha_channel failed: {e}");
            std::process::exit(1);
        }
    };
    let (aw, ah) = img.size();
    let metrics = match measure::measure_alpha(&alpha, aw, ah) {
        Some(m) => m,
        None => {
            eprintln!("measure_alpha returned None");
            std::process::exit(1);
        }
    };
    println!("asset: {aw}x{ah} metrics ok");

    let size = styles::clamp_pointer_size(styles::POINTER_SIZE_DEFAULT);
    let (iw, ih) = img.size();
    let wrist_row = (metrics.wrist * ih as f32) as i32;
    let rod_row = (metrics.rod_end * ih as f32) as i32;
    let hand_top_row = (metrics.hand_top * ih as f32) as i32;
    println!(
        "rows: wrist={wrist_row} rod={rod_row} hand_top={hand_top_row} (image {iw}x{ih})"
    );

    // Pose A: the live-app case — cursor (960,540) in 1920×1080 space,
    // not pressed.
    let mut arm_a = ArmView::new("lavender", Some(metrics));
    let pose_a = match arm_a.aim_hand(Pt::new(960.0, 540.0), 1920.0, 1080.0, size) {
        Some(p) => {
            println!(
                "poseA: grip=({:.1},{:.1}) rotation={:.4} rod_len={:.1} hand_pts={:.1} width_pts={:.1} rod_shift={:.1} press={:.2}",
                p.grip.x, p.grip.y, p.rotation, p.rod_len, p.hand_pts, p.width_pts, p.rod_shift, p.press
            );
            p
        }
        None => {
            eprintln!("aim_hand (A) returned None");
            std::process::exit(1);
        }
    };
    // Pose B: the render-test case — pressed, aimed in 420×560 panel
    // space (small magnitudes, press = 1).
    let mut arm_b = ArmView::new("lavender", Some(metrics));
    arm_b.press();
    let pose_b = match arm_b.aim_hand(Pt::new(190.0, 380.0), 420.0, 560.0, size) {
        Some(p) => {
            println!(
                "poseB: grip=({:.1},{:.1}) rotation={:.4} rod_len={:.1} hand_pts={:.1} width_pts={:.1} rod_shift={:.1} press={:.2}",
                p.grip.x, p.grip.y, p.rotation, p.rod_len, p.hand_pts, p.width_pts, p.rod_shift, p.press
            );
            p
        }
        None => {
            eprintln!("aim_hand (B) returned None");
            std::process::exit(1);
        }
    };

    let ink = Ink::new(0x2E64FF, 3.0_f32.max(1080.0 * 0.0055));

    // A: the live-app path — poseA through render::draw_frame on a
    // 1920×1080 canvas.
    let frame_a = FrameState {
        ink: &ink,
        now: 0.0,
        pointer_hidden: false,
        pose: Some(pose_a),
        hand_image: Some(&img),
        hand_metrics: Some(&metrics),
        laser: None,
        show_shadow: !no_shadow,
    };
    let fb_a = match gdiplus::Framebuffer::new(1920, 1080) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("Framebuffer A failed: {e}");
            std::process::exit(1);
        }
    };
    let g_a = match fb_a.graphics() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("graphics A failed: {e}");
            std::process::exit(1);
        }
    };
    render::draw_frame(g_a, &frame_a, &mut cache, &fb_a);
    let _ = gdiplus::finish_graphics(g_a, fb_a.dc());
    println!("A: draw_frame(poseA) -> {} opaque px", count_opaque(&fb_a));

    // B: the render-test pose through the same draw_frame on the same
    // canvas size.
    let frame_b = FrameState {
        ink: &ink,
        now: 0.0,
        pointer_hidden: false,
        pose: Some(pose_b),
        hand_image: Some(&img),
        hand_metrics: Some(&metrics),
        laser: None,
        show_shadow: !no_shadow,
    };
    let fb_b = match gdiplus::Framebuffer::new(1920, 1080) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("Framebuffer B failed: {e}");
            std::process::exit(1);
        }
    };
    let g_b = match fb_b.graphics() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("graphics B failed: {e}");
            std::process::exit(1);
        }
    };
    render::draw_frame(g_b, &frame_b, &mut cache, &fb_b);
    let _ = gdiplus::finish_graphics(g_b, fb_b.dc());
    println!("B: draw_frame(poseB) -> {} opaque px", count_opaque(&fb_b));

    // Controls on a fresh canvas, isolating transform vs image vs fill.
    let fb_c = match gdiplus::Framebuffer::new(1920, 1080) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("Framebuffer C failed: {e}");
            std::process::exit(1);
        }
    };
    // C: identity transform + solid red rect (GDI+ fill baseline).
    let g_c = match fb_c.graphics() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("graphics C failed: {e}");
            std::process::exit(1);
        }
    };
    fill_red(g_c, 100.0, 100.0, 400.0, 200.0);
    let _ = gdiplus::finish_graphics(g_c, fb_c.dc());
    println!("C: identity + red fill -> {} opaque px", count_opaque(&fb_c));
    // D: identity transform + the hand image (no world transform).
    fb_c.clear();
    let g_c = match fb_c.graphics() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("graphics C2 failed: {e}");
            std::process::exit(1);
        }
    };
    let _ = gdiplus::set_interpolation_mode(
        g_c,
        windows::Win32::Graphics::GdiPlus::InterpolationModeHighQualityBicubic,
    );
    if wrist_row > hand_top_row {
        let _ = gdiplus::draw_image_rect_rect_i(
            g_c,
            img.image(),
            400,
            300,
            512,
            (wrist_row - hand_top_row) / 2,
            0,
            hand_top_row,
            iw as i32,
            wrist_row - hand_top_row,
        );
    }
    let _ = gdiplus::finish_graphics(g_c, fb_c.dc());
    println!("D: identity + hand image -> {} opaque px", count_opaque(&fb_c));
    // E: poseA world transform + solid red rect in arm-local coords.
    fb_c.clear();
    let g_c = match fb_c.graphics() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("graphics C3 failed: {e}");
            std::process::exit(1);
        }
    };
    let m_a = match pose_matrix(pose_a) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("poseA matrix failed: {e}");
            std::process::exit(1);
        }
    };
    let _ = gdiplus::set_world_transform(g_c, m_a);
    fill_red(g_c, 0.0, -300.0, 200.0, 200.0);
    let _ = gdiplus::delete_matrix(m_a);
    let _ = gdiplus::finish_graphics(g_c, fb_c.dc());
    println!("E: poseA transform + red fill -> {} opaque px", count_opaque(&fb_c));
    // F: poseA world transform + the arm strips (draw_arm's draws).
    fb_c.clear();
    let g_c = match fb_c.graphics() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("graphics C4 failed: {e}");
            std::process::exit(1);
        }
    };
    let m_a = match pose_matrix(pose_a) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("poseA matrix failed: {e}");
            std::process::exit(1);
        }
    };
    let _ = gdiplus::set_world_transform(g_c, m_a);
    let _ = gdiplus::set_interpolation_mode(
        g_c,
        windows::Win32::Graphics::GdiPlus::InterpolationModeHighQualityBicubic,
    );
    let half_w = (-pose_a.width_pts / 2.0) as i32;
    if rod_row > wrist_row {
        let _ = gdiplus::draw_image_rect_rect_i(
            g_c,
            img.image(),
            half_w,
            (-pose_a.rod_len) as i32,
            pose_a.width_pts as i32,
            pose_a.rod_len as i32,
            0,
            wrist_row,
            iw as i32,
            rod_row - wrist_row,
        );
    }
    if wrist_row > hand_top_row {
        let _ = gdiplus::draw_image_rect_rect_i(
            g_c,
            img.image(),
            half_w,
            (-pose_a.rod_len - pose_a.hand_pts) as i32,
            pose_a.width_pts as i32,
            pose_a.hand_pts as i32,
            0,
            hand_top_row,
            iw as i32,
            wrist_row - hand_top_row,
        );
    }
    let _ = gdiplus::delete_matrix(m_a);
    let _ = gdiplus::finish_graphics(g_c, fb_c.dc());
    println!("F: poseA transform + arm strips -> {} opaque px", count_opaque(&fb_c));
    // G: reversed-order matrix (grip -> rotate -> rod_shift) + arm
    // strips — tests whether the wrapper's prepend order composes
    // opposite to the documented direction.
    fb_c.clear();
    let g_c = match fb_c.graphics() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("graphics C5 failed: {e}");
            std::process::exit(1);
        }
    };
    let m_r = match pose_matrix_reversed(pose_a) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("poseA reversed matrix failed: {e}");
            std::process::exit(1);
        }
    };
    let _ = gdiplus::set_world_transform(g_c, m_r);
    let _ = gdiplus::set_interpolation_mode(
        g_c,
        windows::Win32::Graphics::GdiPlus::InterpolationModeHighQualityBicubic,
    );
    if rod_row > wrist_row {
        let _ = gdiplus::draw_image_rect_rect_i(
            g_c,
            img.image(),
            half_w,
            (-pose_a.rod_len) as i32,
            pose_a.width_pts as i32,
            pose_a.rod_len as i32,
            0,
            wrist_row,
            iw as i32,
            rod_row - wrist_row,
        );
    }
    if wrist_row > hand_top_row {
        let _ = gdiplus::draw_image_rect_rect_i(
            g_c,
            img.image(),
            half_w,
            (-pose_a.rod_len - pose_a.hand_pts) as i32,
            pose_a.width_pts as i32,
            pose_a.hand_pts as i32,
            0,
            hand_top_row,
            iw as i32,
            wrist_row - hand_top_row,
        );
    }
    let _ = gdiplus::delete_matrix(m_r);
    let _ = gdiplus::finish_graphics(g_c, fb_c.dc());
    println!(
        "G: reversed-order matrix + arm strips -> {} opaque px, bbox {:?} (hand should sit near the cursor 960x540)",
        count_opaque(&fb_c),
        opaque_bbox(&fb_c)
    );

    if let Err(e) = fb_a.save_bmp(std::path::Path::new(out)) {
        eprintln!("save_bmp failed: {e}");
        std::process::exit(1);
    }
    println!("frame dumped (A): {out}");
}

/// Count pixels with alpha > 0 in a frame buffer.
fn count_opaque(fb: &tinyhands_win::gdiplus::Framebuffer) -> u32 {
    let (w, h) = fb.size();
    let mut n = 0u32;
    for y in 0..h {
        for x in 0..w {
            if fb.pixel(x, y) >> 24 > 0 {
                n += 1;
            }
        }
    }
    n
}

/// Solid red rectangle (diagnostic control fill).
fn fill_red(g: *mut windows::Win32::Graphics::GdiPlus::GpGraphics, x: f32, y: f32, w: f32, h: f32) {
    use windows::Win32::Graphics::GdiPlus::{
        GdipCreateSolidFill, GdipDeleteBrush, GdipFillRectangle, GpBrush, GpSolidFill,
    };
    let mut brush: *mut GpSolidFill = ptr::null_mut();
    let _ = unsafe { GdipCreateSolidFill(0xFFFF_0000, ptr::addr_of_mut!(brush)) };
    let _ = unsafe { GdipFillRectangle(g, brush as *mut GpBrush, x, y, w, h) };
    let _ = unsafe { GdipDeleteBrush(brush as *mut GpBrush) };
}

/// The arm world matrix (same composition as `render::draw_arm`).
fn pose_matrix(
    pose: tinyhands_win::armview::Pose,
) -> std::io::Result<*mut windows::Win32::Graphics::GdiPlus::Matrix> {
    let m = tinyhands_win::gdiplus::create_matrix()?;
    tinyhands_win::gdiplus::translate_matrix(m, pose.rod_shift, 0.0)?;
    tinyhands_win::gdiplus::rotate_matrix(
        m,
        pose.rotation * 180.0 / std::f32::consts::PI,
    )?;
    tinyhands_win::gdiplus::translate_matrix(m, pose.grip.x, pose.grip.y)?;
    Ok(m)
}

/// The arm world matrix with the calls in REVERSED order (grip →
/// rotate → rod_shift) — control for the prepend direction.
fn pose_matrix_reversed(
    pose: tinyhands_win::armview::Pose,
) -> std::io::Result<*mut windows::Win32::Graphics::GdiPlus::Matrix> {
    let m = tinyhands_win::gdiplus::create_matrix()?;
    tinyhands_win::gdiplus::translate_matrix(m, pose.grip.x, pose.grip.y)?;
    tinyhands_win::gdiplus::rotate_matrix(
        m,
        pose.rotation * 180.0 / std::f32::consts::PI,
    )?;
    tinyhands_win::gdiplus::translate_matrix(m, pose.rod_shift, 0.0)?;
    Ok(m)
}

/// Bounding box of opaque pixels; all -1 when the frame is empty.
fn opaque_bbox(fb: &tinyhands_win::gdiplus::Framebuffer) -> (i32, i32, i32, i32) {
    let (w, h) = fb.size();
    let (mut minx, mut miny) = (i32::MAX, i32::MAX);
    let (mut maxx, mut maxy) = (i32::MIN, i32::MIN);
    for y in 0..h {
        for x in 0..w {
            if fb.pixel(x, y) >> 24 > 0 {
                minx = minx.min(x);
                maxx = maxx.max(x);
                miny = miny.min(y);
                maxy = maxy.max(y);
            }
        }
    }
    if maxx < 0 {
        (-1, -1, -1, -1)
    } else {
        (minx, miny, maxx, maxy)
    }
}

/// `--png-alpha <path>`: load a PNG through GDI+, draw it into a 32bpp
/// scan0 bitmap, and report how many pixels differ from the
/// render-test background #EDEFEA (per 420px panel column) — proves
/// whether a render-test canvas actually contains hand pixels.
fn png_alpha_check(path: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::GdiPlus::{
        BitmapData, GdipBitmapLockBits, GdipBitmapUnlockBits, GdipDisposeImage,
        GdipGetImageHeight, GdipGetImageWidth, GdipLoadImageFromFile, GpBitmap, GpImage,
        ImageLockModeRead, Rect as GdiPlusRect,
    };
    const PF_32BPP_ARGB: i32 = 0x0026_200A;

    let _gdip = match tinyhands_win::gdiplus::init() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("gdiplus init failed: {e}");
            std::process::exit(1);
        }
    };
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut src: *mut GpImage = ptr::null_mut();
    if unsafe { GdipLoadImageFromFile(PCWSTR(wide.as_ptr()), ptr::addr_of_mut!(src)) }.0 != 0 {
        eprintln!("GdipLoadImageFromFile failed for {path}");
        std::process::exit(1);
    }
    let mut w: u32 = 0;
    let mut h: u32 = 0;
    unsafe {
        let _ = GdipGetImageWidth(src, &mut w);
        let _ = GdipGetImageHeight(src, &mut h);
    }
    println!("png: {w}x{h}");
    let bmp = src as *mut GpBitmap;
    let rect = GdiPlusRect {
        X: 0,
        Y: 0,
        Width: w as i32,
        Height: h as i32,
    };
    let mut data = BitmapData::default();
    if unsafe {
        GdipBitmapLockBits(
            bmp,
            ptr::addr_of!(rect),
            ImageLockModeRead.0 as u32,
            PF_32BPP_ARGB,
            ptr::addr_of_mut!(data),
        )
    }
    .0 != 0
    {
        eprintln!("GdipBitmapLockBits failed");
        std::process::exit(1);
    }
    // While locked, `Scan0` points at `w*h` readable 32-bit ARGB pixels
    // (`Stride / 4` per row, row 0 at the top).
    let scan0 = data.Scan0 as *const u32;
    let stride = (data.Stride / 4) as usize;
    // The render-test canvas background is #EDEFEA (R=237, G=239, B=234).
    let mut panels = [0u32; 40];
    let mut content = 0u32;
    let (mut minx, mut miny) = (i32::MAX, i32::MAX);
    let (mut maxx, mut maxy) = (i32::MIN, i32::MIN);
    for y in 0..h {
        for x in 0..w {
            let v = unsafe { *scan0.add((y as usize) * stride + (x as usize)) };
            let d = ((v & 0xFF) as i32 - 234).abs()
                + (((v >> 8) & 0xFF) as i32 - 239).abs()
                + (((v >> 16) & 0xFF) as i32 - 237).abs();
            if d > 30 {
                content += 1;
                let p = (x / 420) as usize;
                if p < panels.len() {
                    panels[p] += 1;
                }
                minx = minx.min(x as i32);
                maxx = maxx.max(x as i32);
                miny = miny.min(y as i32);
                maxy = maxy.max(y as i32);
            }
        }
    }
    println!("content px (differs from #EDEFEA): {content}");
    if content > 0 {
        println!("content bbox: x[{}..{}] y[{}..{}]", minx, maxx, miny, maxy);
        let nonempty = panels.iter().filter(|&&n| n > 100).count();
        println!("panels with >100 content px: {nonempty}");
        for (i, n) in panels.iter().enumerate() {
            if *n > 100 {
                println!("  panel {i} (x {}..{}): {n} px", i * 420, i * 420 + 419);
            }
        }
    }
    let _ = unsafe { GdipBitmapUnlockBits(bmp, ptr::addr_of_mut!(data)) };
    let _ = unsafe { GdipDisposeImage(src) };
}

fn main() {
    // `--capture <path>`: just BitBlt the primary screen to a 32bpp BMP
    // and exit (used to grab the live app overlay for inspection).
    let args: Vec<String> = std::env::args().collect();
    let draw = !args.iter().any(|a| a == "--appflow-nodraw");
    let use_fb_dc = args.iter().any(|a| a == "--appflow-fbdc");
    if args.iter().any(|a| a == "--appflow"
        || a == "--appflow-nodraw"
        || a == "--appflow-fbdc")
    {
        let module = unsafe { GetModuleHandleW(None).unwrap() };
        let instance = HINSTANCE(module.0);
        unsafe {
            let mut wc = WNDCLASSW::default();
            wc.lpfnWndProc = Some(wnd_proc);
            wc.hInstance = instance;
            wc.lpszClassName = windows::core::w!("CaptureProbeWin");
            let _ = RegisterClassW(ptr::addr_of!(wc));
        }
        appflow_test(instance, draw, use_fb_dc);
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--handflow") {
        if i + 2 < args.len() {
            let no_shadow = args.get(i + 3).is_some_and(|a| a == "noshadow");
            handflow_test(&args[i + 1], &args[i + 2], no_shadow);
            return;
        }
        eprintln!("--handflow needs <out.bmp> <asset.png>");
        std::process::exit(2);
    }
    if let Some(i) = args.iter().position(|a| a == "--png-alpha") {
        if i + 1 < args.len() {
            png_alpha_check(&args[i + 1]);
            return;
        }
        eprintln!("--png-alpha needs a <path> argument");
        std::process::exit(2);
    }
    if let Some(i) = args.iter().position(|a| a == "--capture") {
        if i + 1 < args.len() {
            capture_to_bmp(&args[i + 1]);
            return;
        }
        eprintln!("--capture needs a <path> argument");
        std::process::exit(2);
    }

    unsafe {
        let module = GetModuleHandleW(None).unwrap();
        let instance = HINSTANCE(module.0);

        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = windows::core::w!("CaptureProbeWin");
        let atom = RegisterClassW(ptr::addr_of!(wc));
        println!("RegisterClassW atom: {atom} (0 = failure)");

        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        println!("primary screen: {sw} x {sh}");

        let screen_dc = GetDC(None);
        let sizes: [(i32, i32); 5] = [
            (200, 100),
            (500, 500),
            (1024, 1024),
            (1400, 900),
            (sw, sh), // full screen
        ];

        println!("\n== UpdateLayeredWindow matrix (size x DIB source) ==");
        for (w, h) in sizes {
            let r_none = test_layered(instance, 100, 100, w, h, None);
            let r_scr = test_layered(instance, 100, 100, w, h, Some(screen_dc));
            println!(
                "{w:>5}x{h:<5}  DIB-from-None: {:<24}  DIB-from-screen: {}",
                describe(&r_none),
                describe(&r_scr)
            );
        }

        let _ = ReleaseDC(None, screen_dc);

        println!("\n== interpretation ==");
        println!("If small sizes are OK but full-screen fails => size/display limit.");
        println!("If DIB-from-screen succeeds where None fails => DIB must match the display.");
    }
}

/// Capture the primary screen to a 32bpp top-down BMP at `path`.
fn capture_to_bmp(path: &str) {
    unsafe {
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let scr = GetDC(None);
        let mem = CreateCompatibleDC(Some(scr));
        if mem.is_invalid() {
            eprintln!("CreateCompatibleDC failed");
            std::process::exit(1);
        }
        let mut bmi = BITMAPINFO::default();
        fill_bmi(&mut bmi, sw, sh);
        let mut bits = ptr::null_mut();
        let _hbm = match CreateDIBSection(
            Some(scr),
            ptr::addr_of!(bmi),
            DIB_RGB_COLORS,
            ptr::addr_of_mut!(bits),
            None,
            0,
        ) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("CreateDIBSection failed: {e:?}");
                std::process::exit(1);
            }
        };
        let _ = SelectObject(mem, HGDIOBJ(_hbm.0));
        if let Err(e) = BitBlt(mem, 0, 0, sw, sh, Some(scr), 0, 0, SRCCOPY) {
            eprintln!("BitBlt failed: {e:?}");
            std::process::exit(1);
        }
        let img_size = (sw * sh * 4) as usize;
        let mut out = Vec::with_capacity(54 + img_size);
        // Standard 54-byte header: 14-byte file header (signature,
        // filesize, reserved x2, pixel-data offset) + 40-byte
        // BITMAPINFOHEADER.
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&(54 + img_size).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // reserved1
        out.extend_from_slice(&0u32.to_le_bytes()); // reserved2
        out.extend_from_slice(&54u32.to_le_bytes()); // pixel data offset
        out.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        out.extend_from_slice(&sw.to_le_bytes());
        out.extend_from_slice(&(-sh).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(img_size as u32).to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(std::slice::from_raw_parts(bits as *const u8, img_size));
        if let Err(e) = std::fs::write(path, &out) {
            eprintln!("write {path} failed: {e}");
            std::process::exit(1);
        }
        println!("captured {sw}x{sh} -> {path}");
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(None, scr);
        let _ = DeleteObject(HGDIOBJ(_hbm.0));
    }
}
