// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use gpui_kit::Keystroke;

/// Translate a GPUI `Keystroke` into xterm/VT input bytes suitable for writing to a PTY.
///
/// Returns `None` for modifier-only presses or clipboard shortcuts handled by the host view.
pub fn encode_keystroke(ks: &Keystroke) -> Option<Vec<u8>> {
    let key = ks.key.as_str();
    let ctrl = ks.modifiers.control;
    let alt = ks.modifiers.alt;
    let shift = ks.modifiers.shift;
    let cmd = ks.modifiers.platform;

    // Leave standard macOS Cmd shortcuts (copy/paste/quit) to the host application.
    if cmd {
        return None;
    }

    // Leave Ctrl+Shift+C (copy) and Ctrl+V (paste) to the host view.
    if ctrl && key.eq_ignore_ascii_case("v") {
        return None;
    }
    if ctrl && shift && key.eq_ignore_ascii_case("c") {
        return None;
    }

    // Ctrl+A .. Ctrl+Z -> 0x01 .. 0x1A
    if ctrl && !alt && key.len() == 1 {
        let ch = key.as_bytes()[0].to_ascii_lowercase();
        if ch.is_ascii_lowercase() {
            return Some(vec![ch - b'a' + 1]);
        }
    }

    let bytes: &[u8] = match key {
        "enter" => b"\r",
        "backspace" => b"\x7f",
        "tab" if shift => b"\x1b[Z",
        "tab" => b"\t",
        "escape" => b"\x1b",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "home" => b"\x1b[H",
        "end" => b"\x1b[F",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        "delete" => b"\x1b[3~",
        "space" => b" ",
        _ => {
            if let Some(ch_str) = ks.key_char.as_deref()
                && !ch_str.is_empty()
            {
                let mut out = Vec::with_capacity(ch_str.len() + usize::from(alt));
                if alt {
                    out.push(0x1b);
                }
                out.extend_from_slice(ch_str.as_bytes());
                return Some(out);
            }
            return None;
        }
    };

    Some(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;

    fn ks(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: key_char.map(ToString::to_string),
        }
    }

    #[test]
    fn encodes_control_navigation_and_shift_tab() {
        assert_eq!(
            encode_keystroke(&ks("enter", None, Modifiers::none())),
            Some(b"\r".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("tab", None, Modifiers::shift())),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("up", None, Modifiers::none())),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("c", None, Modifiers::control())),
            Some(vec![0x03])
        );
        assert_eq!(
            encode_keystroke(&ks("v", None, Modifiers::control())),
            None
        );
        assert_eq!(
            encode_keystroke(&ks("a", Some("你"), Modifiers::none())),
            Some("你".as_bytes().to_vec())
        );
    }
}
