// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Cross-platform OS-level notification dispatcher (Windows Toast + macOS Notification Center).
//!
//! Dispatches native notifications asynchronously on a background worker thread so the GPUI
//! render loop is never blocked. On Windows, registers a per-user AppUserModelID under `HKCU`
//! (no elevation required) so Windows Action Center displays "Graft" as the sender.

#[cfg(all(feature = "gui", target_os = "windows"))]
pub const APP_USER_MODEL_ID: &str = "dev.graft.app";

#[cfg(all(feature = "gui", target_os = "windows"))]
pub const APP_DISPLAY_NAME: &str = "Graft";

/// Escape XML text content for WinRT `ToastGeneric` payload.
#[cfg(any(target_os = "windows", test))]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\0' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Build a valid WinRT `ToastGeneric` XML document for Windows 10/11 Action Center.
#[cfg(any(target_os = "windows", test))]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn build_toast_xml(title: &str, body: Option<&str>) -> String {
    let title_esc = escape_xml(title.trim());
    let body_node = match body.map(str::trim).filter(|s| !s.is_empty()) {
        Some(b) => format!("<text>{}</text>", escape_xml(b)),
        None => String::new(),
    };
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{title_esc}</text>{body_node}</binding></visual></toast>"
    )
}

/// Escape an AppleScript double-quoted string literal safely.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
fn escape_applescript(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' => out.push(' '),
            '\0' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Build an `osascript` command expression for macOS Notification Center.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn build_macos_applescript(title: &str, body: Option<&str>) -> String {
    let title_esc = escape_applescript(title.trim());
    let body_esc = escape_applescript(body.map(str::trim).unwrap_or(""));
    format!("display notification \"{body_esc}\" with title \"Graft\" subtitle \"{title_esc}\"")
}

/// Dispatch an OS-level system notification asynchronously without blocking the UI thread.
#[cfg(feature = "gui")]
pub fn send_system_notification(title: String, body: Option<String>) {
    let title_trimmed = title.trim().to_string();
    if title_trimmed.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("graft-os-notify".to_string())
        .spawn(move || {
            if let Err(err) = deliver_os_notification(&title_trimmed, body.as_deref()) {
                tracing::warn!(error = %err, "failed to deliver OS system notification");
            }
        });
}

#[cfg(all(feature = "gui", target_os = "windows"))]
fn ensure_windows_aumid_registered() {
    use std::sync::OnceLock;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| {
        let subkey: Vec<u16> = format!("Software\\Classes\\AppUserModelId\\{APP_USER_MODEL_ID}\0")
            .encode_utf16()
            .collect();
        let value_name: Vec<u16> = "DisplayName\0".encode_utf16().collect();
        let display_name: Vec<u16> = format!("{APP_DISPLAY_NAME}\0").encode_utf16().collect();
        let mut hkey = HKEY::default();
        // SAFETY: All UTF-16 buffers are NUL-terminated and live for the duration of the Win32 calls.
        unsafe {
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                Some(0),
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            );
            if status.is_ok() {
                let bytes = std::slice::from_raw_parts(
                    display_name.as_ptr() as *const u8,
                    display_name.len() * 2,
                );
                let _ = RegSetValueExW(
                    hkey,
                    PCWSTR(value_name.as_ptr()),
                    Some(0),
                    REG_SZ,
                    Some(bytes),
                );
                let _ = RegCloseKey(hkey);
            }
        }
    });
}

#[cfg(all(feature = "gui", target_os = "windows"))]
fn deliver_os_notification(title: &str, body: Option<&str>) -> anyhow::Result<()> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::HSTRING;

    ensure_windows_aumid_registered();

    // SAFETY: Initialize COM on this short-lived worker thread and uninitialize before exit.
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let res = (|| -> anyhow::Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(build_toast_xml(title, body)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_USER_MODEL_ID))?;
        notifier.Show(&toast)?;
        Ok(())
    })();
    if com_ok {
        // SAFETY: Paired with successful `CoInitializeEx` on the same thread.
        unsafe { CoUninitialize() };
    }
    res
}

#[cfg(all(feature = "gui", target_os = "macos"))]
fn deliver_os_notification(title: &str, body: Option<&str>) -> anyhow::Result<()> {
    if is_macos_app_bundle() {
        deliver_macos_user_notification(title, body)
    } else {
        deliver_macos_osascript(title, body)
    }
}

/// Returns true when the current process is launched from a packaged `.app` bundle
/// with a valid `CFBundleIdentifier`. Calling `UNUserNotificationCenter::currentNotificationCenter()`
/// from an unbundled `cargo run` binary raises an Objective-C `NSInternalInconsistencyException`,
/// so we check the bundle identifier first and fall back to `osascript` in dev builds.
#[cfg(all(feature = "gui", target_os = "macos"))]
fn is_macos_app_bundle() -> bool {
    use objc2_foundation::NSBundle;
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

#[cfg(all(feature = "gui", target_os = "macos"))]
fn deliver_macos_user_notification(title: &str, body: Option<&str>) -> anyhow::Result<()> {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};

    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
        UNNotificationSound, UNUserNotificationCenter,
    };

    static AUTH_REQUESTED: OnceLock<()> = OnceLock::new();
    static NOTIFY_SEQ: AtomicU64 = AtomicU64::new(1);

    let center = UNUserNotificationCenter::currentNotificationCenter();
    AUTH_REQUESTED.get_or_init(|| {
        let handler = RcBlock::new(|_granted: Bool, _err: *mut NSError| {});
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &handler,
        );
    });

    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    if let Some(body_text) = body.map(str::trim).filter(|s| !s.is_empty()) {
        content.setBody(&NSString::from_str(body_text));
    }
    content.setSound(Some(&UNNotificationSound::defaultSound()));

    let seq = NOTIFY_SEQ.fetch_add(1, Ordering::Relaxed);
    let identifier = NSString::from_str(&format!("dev.graft.app.notify.{seq}"));
    let request =
        UNNotificationRequest::requestWithIdentifier_content_trigger(&identifier, &content, None);
    center.addNotificationRequest_withCompletionHandler(&request, None);
    Ok(())
}

#[cfg(all(feature = "gui", target_os = "macos"))]
fn deliver_macos_osascript(title: &str, body: Option<&str>) -> anyhow::Result<()> {
    use std::process::{Command, Stdio};

    let script = build_macos_applescript(title, body);
    let status = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        anyhow::bail!("osascript exited with status {status}");
    }
    Ok(())
}

#[cfg(all(feature = "gui", not(any(target_os = "windows", target_os = "macos"))))]
fn deliver_os_notification(_title: &str, _body: Option<&str>) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_escaped_windows_toast_xml() {
        let xml = build_toast_xml(
            "Git <Push> & \"Merge\"",
            Some("Branch 'main' -> origin/main"),
        );
        assert!(xml.contains("template=\"ToastGeneric\""));
        assert!(xml.contains("<text>Git &lt;Push&gt; &amp; &quot;Merge&quot;</text>"));
        assert!(xml.contains("<text>Branch &apos;main&apos; -&gt; origin/main</text>"));
    }

    #[test]
    fn omits_empty_body_in_windows_toast_xml() {
        let xml = build_toast_xml("Commit succeeded", Some("   "));
        assert_eq!(
            xml,
            "<toast><visual><binding template=\"ToastGeneric\"><text>Commit succeeded</text></binding></visual></toast>"
        );
    }

    #[test]
    fn builds_escaped_macos_applescript() {
        let script = build_macos_applescript("Push \"main\"", Some("line1\nline2\\path"));
        assert_eq!(
            script,
            "display notification \"line1 line2\\\\path\" with title \"Graft\" subtitle \"Push \\\"main\\\"\""
        );
    }
}
