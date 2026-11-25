//! Tap-sound playback — the Windows counterpart of `TapSound.swift`.
//!
//! Plays `assets/sounds/tap_<choice>.wav` (unmodified assets from the
//! original app) asynchronously; a new tap replaces the previous one
//! (`SND_ASYNC`), exactly like the reference's warm/replace behaviour.

pub fn play(choice: &str) {
    use windows::Win32::Media::Audio::{
        PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT,
    };
    use windows::core::PCWSTR;

    let file = crate::paths::sound_file(choice);
    if !file.exists() {
        crate::log::log(&format!("sound file missing: {}", file.display()));
        return;
    }
    let wide: Vec<u16> = file
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is a valid NUL-terminated UTF-16 string that stays
    // alive for the duration of the call; `PlaySoundW` copies the path
    // before returning (async playback).
    let ok: bool = unsafe {
        PlaySoundW(
            PCWSTR(wide.as_ptr()),
            None,
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        )
    }
    .into();
    if !ok {
        crate::log::log(&format!("PlaySoundW failed for {}", choice));
    }
}

/// Stop any currently playing tap sound (NULL path to PlaySoundW).
pub fn stop() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC};
    use windows::core::PCWSTR;
    let _ = unsafe {
        PlaySoundW(PCWSTR(std::ptr::null()), None, SND_ASYNC)
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_sound_does_not_panic() {
        super::play("does-not-exist");
    }

    #[test]
    fn stop_does_not_panic() {
        super::stop();
    }
}
