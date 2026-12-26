// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use gpui_kit::Keystroke;

/// Compute the xterm CSI modifier parameter (`1 + shift + 2*alt + 4*ctrl`).
fn xterm_modifier_code(shift: bool, alt: bool, ctrl: bool) -> u8 {
    1 + u8::from(shift) + (u8::from(alt) << 1) + (u8::from(ctrl) << 2)
}

/// Encode a CSI final-letter sequence (`\x1b[A` or `\x1b[1;{mod}A`).
fn encode_csi_letter(final_ch: u8, modifier: u8) -> Vec<u8> {
    if modifier <= 1 {
        vec![0x1b, b'[', final_ch]
    } else {
        format!("\x1b[1;{modifier}{}", final_ch as char).into_bytes()
    }
}

/// Encode a CSI tilde sequence (`\x1b[{num}~` or `\x1b[{num};{mod}~`).
fn encode_csi_tilde(num: u8, modifier: u8) -> Vec<u8> {
    if modifier <= 1 {
        format!("\x1b[{num}~").into_bytes()
    } else {
        format!("\x1b[{num};{modifier}~").into_bytes()
    }
}

/// Encode an SS3 function key (`F1`–`F4`: `\x1bOP` or `\x1b[1;{mod}P`).
fn encode_ss3_or_csi(final_ch: u8, modifier: u8) -> Vec<u8> {
    if modifier <= 1 {
        vec![0x1b, b'O', final_ch]
    } else {
        format!("\x1b[1;{modifier}{}", final_ch as char).into_bytes()
    }
}

/// Returns `true` for plain printable text keystrokes (including Space and dead-key/IME
/// text without Ctrl/Alt/Cmd) that GPUI delivers through `EntityInputHandler::replace_text_in_range`
/// on Windows (`WM_CHAR`) and macOS (`insertText:`).
///
/// Deferring these keystrokes to `replace_text_in_range` prevents Windows from double-emitting
/// printable characters (`WM_KEYDOWN` + `WM_CHAR`) while preserving native IME composition.
pub fn is_plain_text_keystroke(ks: &Keystroke) -> bool {
    // Allow Windows AltGr (Ctrl+Alt without Cmd/Win) when it yields a printable character.
    let is_alt_gr = ks.modifiers.control && ks.modifiers.alt && !ks.modifiers.platform;
    if ks.modifiers.platform || ((ks.modifiers.control || ks.modifiers.alt) && !is_alt_gr) {
        return false;
    }
    let key = ks.key.as_str();
    if matches!(
        key,
        "enter"
            | "backspace"
            | "tab"
            | "escape"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "insert"
            | "delete"
            | "pageup"
            | "pagedown"
            | "f1"
            | "f2"
            | "f3"
            | "f4"
            | "f5"
            | "f6"
            | "f7"
            | "f8"
            | "f9"
            | "f10"
            | "f11"
            | "f12"
    ) {
        return false;
    }
    if key == "space" && !is_alt_gr {
        return true;
    }
    ks.key_char
        .as_deref()
        .is_some_and(|s| !s.is_empty() && !s.bytes().all(|b| b < 0x20 || b == 0x7f))
}

/// Translate a GPUI `Keystroke` into xterm/VT/CSI-u input bytes suitable for writing to a PTY.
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

    // Leave Ctrl+Shift+C (copy) and Ctrl+V / Ctrl+Shift+V (paste) to the host view.
    if ctrl && key.eq_ignore_ascii_case("v") {
        return None;
    }
    if ctrl && shift && key.eq_ignore_ascii_case("c") {
        return None;
    }

    let modifier = xterm_modifier_code(shift, alt, ctrl);

    // Special Enter / Backspace / Space modifier combinations (including CSI u for Shift+Enter,
    // used by Claude Code, Codex, and modern TUI editors for multi-line prompt input).
    match key {
        "enter" if shift && !ctrl && !alt => return Some(b"\x1b[13;2u".to_vec()),
        "enter" if ctrl && !alt => return Some(format!("\x1b[13;{modifier}u").into_bytes()),
        "enter" if alt => return Some(b"\x1b\r".to_vec()),
        "enter" => return Some(b"\r".to_vec()),
        "backspace" if alt => return Some(b"\x1b\x7f".to_vec()),
        "backspace" if ctrl => return Some(vec![0x17]),
        "backspace" => return Some(b"\x7f".to_vec()),
        "space" if ctrl => return Some(vec![0x00]),
        "tab" if shift => return Some(b"\x1b[Z".to_vec()),
        "tab" => return Some(b"\t".to_vec()),
        "escape" => return Some(b"\x1b".to_vec()),
        "up" => return Some(encode_csi_letter(b'A', modifier)),
        "down" => return Some(encode_csi_letter(b'B', modifier)),
        "right" => return Some(encode_csi_letter(b'C', modifier)),
        "left" => return Some(encode_csi_letter(b'D', modifier)),
        "home" => return Some(encode_csi_letter(b'H', modifier)),
        "end" => return Some(encode_csi_letter(b'F', modifier)),
        "insert" => return Some(encode_csi_tilde(2, modifier)),
        "delete" => return Some(encode_csi_tilde(3, modifier)),
        "pageup" => return Some(encode_csi_tilde(5, modifier)),
        "pagedown" => return Some(encode_csi_tilde(6, modifier)),
        "f1" => return Some(encode_ss3_or_csi(b'P', modifier)),
        "f2" => return Some(encode_ss3_or_csi(b'Q', modifier)),
        "f3" => return Some(encode_ss3_or_csi(b'R', modifier)),
        "f4" => return Some(encode_ss3_or_csi(b'S', modifier)),
        "f5" => return Some(encode_csi_tilde(15, modifier)),
        "f6" => return Some(encode_csi_tilde(17, modifier)),
        "f7" => return Some(encode_csi_tilde(18, modifier)),
        "f8" => return Some(encode_csi_tilde(19, modifier)),
        "f9" => return Some(encode_csi_tilde(20, modifier)),
        "f10" => return Some(encode_csi_tilde(21, modifier)),
        "f11" => return Some(encode_csi_tilde(23, modifier)),
        "f12" => return Some(encode_csi_tilde(24, modifier)),
        "space" => return Some(b" ".to_vec()),
        _ => {}
    }

    // Ctrl+A .. Ctrl+Z and standard C0 control punctuation
    if ctrl && !alt && key.len() == 1 {
        let ch = key.as_bytes()[0].to_ascii_lowercase();
        if ch.is_ascii_lowercase() {
            return Some(vec![ch - b'a' + 1]);
        }
        let ctrl_byte = match ch {
            b'[' => Some(0x1b),
            b'\\' => Some(0x1c),
            b']' => Some(0x1d),
            b'^' | b'6' => Some(0x1e),
            b'_' | b'-' => Some(0x1f),
            b'@' | b'2' => Some(0x00),
            _ => None,
        };
        if let Some(b) = ctrl_byte {
            return Some(vec![b]);
        }
    }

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

    None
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
            encode_keystroke(&ks("enter", None, Modifiers::shift())),
            Some(b"\x1b[13;2u".to_vec())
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
            encode_keystroke(&ks("right", None, Modifiers::control())),
            Some(b"\x1b[1;5C".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("left", None, Modifiers::alt())),
            Some(b"\x1b[1;3D".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("backspace", None, Modifiers::alt())),
            Some(b"\x1b\x7f".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("f1", None, Modifiers::none())),
            Some(b"\x1bOP".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("f5", None, Modifiers::none())),
            Some(b"\x1b[15~".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("f12", None, Modifiers::shift())),
            Some(b"\x1b[24;2~".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("space", None, Modifiers::control())),
            Some(vec![0x00])
        );
        assert_eq!(
            encode_keystroke(&ks("]", None, Modifiers::control())),
            Some(vec![0x1d])
        );
        // macOS Cmd shortcuts must never leak raw characters to the PTY
        for key in ["c", "v", "f", "k", "q"] {
            assert_eq!(
                encode_keystroke(&ks(key, Some(key), Modifiers::command())),
                None,
                "Cmd+{key} must be handled by the host view, not encoded to PTY"
            );
        }
        assert_eq!(
            encode_keystroke(&ks("c", None, Modifiers::control())),
            Some(vec![0x03])
        );
        assert_eq!(encode_keystroke(&ks("v", None, Modifiers::control())), None);
        assert_eq!(
            encode_keystroke(&ks("a", Some("你"), Modifiers::none())),
            Some("你".as_bytes().to_vec())
        );
    }

    #[test]
    fn identifies_plain_text_keystrokes_for_ime_path() {
        assert!(is_plain_text_keystroke(&ks(
            "s",
            Some("s"),
            Modifiers::none()
        )));
        assert!(is_plain_text_keystroke(&ks(
            "s",
            Some("S"),
            Modifiers::shift()
        )));
        assert!(is_plain_text_keystroke(&ks(
            "space",
            Some(" "),
            Modifiers::none()
        )));
        assert!(is_plain_text_keystroke(&ks(
            "space",
            None,
            Modifiers::none()
        )));
        // Windows AltGr (Ctrl+Alt) producing printable text should defer to WM_CHAR/IME.
        assert!(is_plain_text_keystroke(&ks(
            "q",
            Some("@"),
            Modifiers {
                control: true,
                alt: true,
                ..Modifiers::none()
            }
        )));
        assert!(!is_plain_text_keystroke(&ks(
            "enter",
            Some("\r"),
            Modifiers::none()
        )));
        assert!(!is_plain_text_keystroke(&ks(
            "tab",
            Some("\t"),
            Modifiers::none()
        )));
        assert!(!is_plain_text_keystroke(&ks(
            "backspace",
            Some("\x08"),
            Modifiers::none()
        )));
        assert!(!is_plain_text_keystroke(&ks(
            "escape",
            Some("\x1b"),
            Modifiers::none()
        )));
        assert!(!is_plain_text_keystroke(&ks(
            "c",
            Some("c"),
            Modifiers::control()
        )));
        assert!(!is_plain_text_keystroke(&ks(
            "s",
            Some("s"),
            Modifiers::alt()
        )));
        assert!(!is_plain_text_keystroke(&ks(
            "s",
            Some("s"),
            Modifiers::command()
        )));
    }
}
