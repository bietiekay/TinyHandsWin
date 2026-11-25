//! Shared geometry types.
//!
//! All coordinates are **screen coordinates** in the virtual-screen space:
//! origin at the top-left of the virtual screen, `y` growing **down**
//! (Windows convention). The overlay window covers the whole virtual screen,
//! so window-local coordinates equal screen coordinates by construction
//! (see `overlay::Overlay`).

/// A point in screen coordinates (y down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub fn new(x: f32, y: f32) -> Self {
        Pt { x, y }
    }

    /// Euclidean distance to another point.
    pub fn dist(&self, other: &Pt) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }

    pub fn mid(&self, other: &Pt) -> Pt {
        Pt::new((self.x + other.x) / 2.0, (self.y + other.y) / 2.0)
    }
}

/// An axis-aligned rectangle in screen coordinates (y down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn from_wh(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    /// `true` if the point lies inside (or on the edge of) the rectangle.
    pub fn contains_pt(&self, p: &Pt) -> bool {
        let x = p.x as i32;
        let y = p.y as i32;
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    /// Union of two rectangles.
    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let x2 = (self.x + self.w).max(other.x + other.w);
        let y2 = (self.y + self.h).max(other.y + other.h);
        Rect::new(x, y, x2 - x, y2 - y)
    }

    /// Grow (negative dx/dy) or shrink (positive dx/dy) the rectangle.
    pub fn expand(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x - dx, self.y - dy, self.w + 2 * dx, self.h + 2 * dy)
    }

    pub fn center(&self) -> Pt {
        Pt::new(self.x as f32 + self.w as f32 / 2.0, self.y as f32 + self.h as f32 / 2.0)
    }
}

/// Returns the current cursor position in screen coordinates, or `None`
/// if the system call failed.
pub fn cursor_pos() -> Option<Pt> {
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    use windows::Win32::Foundation::POINT;
    let mut p = POINT::default();
    if unsafe { GetCursorPos(std::ptr::addr_of_mut!(p)) }.is_err() {
        return None;
    }
    Some(Pt::new(p.x as f32, p.y as f32))
}

/// True if a physical mouse button is currently held (async state).
///
/// SAFETY: `GetAsyncKeyState` is a stateless query; a plain virtual key
/// code is a valid argument.
pub fn mouse_button_down(vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let state = unsafe { GetAsyncKeyState(vk as i32) };
    state as u16 & 0x8000 != 0
}

/// True if a keyboard key is currently held (async state).
///
/// SAFETY: `GetAsyncKeyState` is a stateless query; a plain virtual key
/// code is a valid argument.
pub fn key_down(vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let state = unsafe { GetAsyncKeyState(vk as i32) };
    state as u16 & 0x8000 != 0
}
