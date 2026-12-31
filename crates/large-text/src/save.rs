// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Integrity-checked atomic save for `LargeText`.

use crate::index::{LargeOpenOutcome, probe_and_index};
use crate::piece_table::{LargeText, Source};
use crate::reader::IntegrityState;
use crate::{LineEnding, ReadOnlyReason, SCAN_CHUNK};
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_NONCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub enum SaveError {
    TailAppended { new_len: u64 },
    OriginalMutated,
    ReadOnly(ReadOnlyReason),
    Io(io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TailAppended { new_len } => {
                write!(f, "File was appended on disk (new size: {new_len} bytes)")
            }
            Self::OriginalMutated => {
                write!(f, "Backing file was modified or truncated in-place on disk")
            }
            Self::ReadOnly(reason) => write!(f, "File is read-only ({reason:?})"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub(crate) fn save_large_text_atomic(
    lt: &mut LargeText,
    force_on_tail_append: bool,
) -> Result<u64, SaveError> {
    if let Some(reason) = lt.readonly_reason {
        return Err(SaveError::ReadOnly(reason));
    }

    match lt.reader.check_integrity(&lt.snapshot) {
        IntegrityState::Unchanged => {}
        IntegrityState::TailAppended { new_len } => {
            if !force_on_tail_append {
                return Err(SaveError::TailAppended { new_len });
            }
        }
        // In-place corruption or truncation MUST NEVER be silently overwritten even when forced,
        // because Piece Table `Original` pieces would stream corrupted/shifted bytes from disk.
        IntegrityState::BackingCorrupted => {
            return Err(SaveError::OriginalMutated);
        }
    }

    let tmp_path = make_sibling_temp_path(&lt.path);
    let write_result = stream_pieces_to_temp(lt, &tmp_path);
    let bytes_written = match write_result {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(SaveError::Io(e));
        }
    };

    // Release our open read handle before atomic replace so Windows `MoveFileExW`
    // is never blocked by our own `DiskReader` handle.
    lt.reader.close_handle();
    if let Err(e) = atomic_replace(&tmp_path, &lt.path) {
        let _ = std::fs::remove_file(&tmp_path);
        let _ = lt.reader.reopen_handle();
        return Err(SaveError::Io(e));
    }

    // Re-open and re-index the cleanly saved file so `DiskReader`, `FileSnapshot`,
    // checkpoints, and pieces are completely fresh and dirty state is cleared.
    // Retry briefly on transient Windows AV sharing locks after MoveFileExW.
    let mut last_err = None;
    for attempt in 0..3 {
        match probe_and_index(&lt.path, None) {
            Ok(LargeOpenOutcome::Indexed(indexed)) => {
                lt.reset_from_saved(indexed);
                return Ok(bytes_written);
            }
            Ok(LargeOpenOutcome::Binary { .. }) => {
                let _ = lt.reader.reopen_handle();
                return Err(SaveError::Io(io::Error::other(
                    "saved file unexpectedly detected as binary",
                )));
            }
            Err(e) => {
                last_err = Some(e);
                if attempt < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
            }
        }
    }
    let _ = lt.reader.reopen_handle();
    Err(SaveError::Io(io::Error::other(
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "post-save reindex failed".to_string()),
    )))
}

fn make_sibling_temp_path(target: &Path) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let pid = std::process::id();
    let nonce = TEMP_NONCE.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(".graft-save-{pid}-{nonce}.tmp"))
}

fn stream_pieces_to_temp(lt: &LargeText, tmp_path: &Path) -> io::Result<u64> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp_path)?;
    let mut writer = BufWriter::with_capacity(SCAN_CHUNK, file);
    let mut written = 0u64;

    if lt.bom_len == 3 {
        writer.write_all(&[0xEF, 0xBB, 0xBF])?;
        written += 3;
    }

    let mut disk_buf = vec![0u8; SCAN_CHUNK];
    let mut prev_byte_was_cr = false;
    for piece in &lt.pieces {
        match piece.source {
            Source::Original => {
                let mut off = 0u64;
                while off < piece.bytes {
                    let want = ((piece.bytes - off) as usize).min(SCAN_CHUNK);
                    let n = lt
                        .reader
                        .read_exact_at(lt.bom_len + piece.start + off, &mut disk_buf[..want])?;
                    if n == 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "unexpected EOF while streaming original piece",
                        ));
                    }
                    writer.write_all(&disk_buf[..n])?;
                    prev_byte_was_cr = disk_buf[n - 1] == b'\r';
                    off += n as u64;
                    written += n as u64;
                }
            }
            Source::Added => {
                let bytes = &lt.added.as_bytes()
                    [piece.start as usize..(piece.start + piece.bytes) as usize];
                if lt.line_ending == LineEnding::CrLf {
                    written += write_with_crlf(&mut writer, bytes, &mut prev_byte_was_cr)?;
                } else {
                    writer.write_all(bytes)?;
                    if let Some(&last) = bytes.last() {
                        prev_byte_was_cr = last == b'\r';
                    }
                    written += bytes.len() as u64;
                }
            }
        }
    }

    writer.flush()?;
    let file = writer
        .into_inner()
        .map_err(io::IntoInnerError::into_error)?;
    file.sync_all()?;
    drop(file);
    Ok(written)
}

fn write_with_crlf(
    writer: &mut impl Write,
    bytes: &[u8],
    prev_byte_was_cr: &mut bool,
) -> io::Result<u64> {
    let mut written = 0u64;
    let mut pos = 0usize;
    while pos < bytes.len() {
        match memchr::memchr(b'\n', &bytes[pos..]) {
            Some(rel) => {
                let nl_idx = pos + rel;
                let preceded_by_cr = if nl_idx > pos {
                    bytes[nl_idx - 1] == b'\r'
                } else {
                    *prev_byte_was_cr
                };
                if preceded_by_cr {
                    writer.write_all(&bytes[pos..=nl_idx])?;
                    written += (nl_idx - pos + 1) as u64;
                } else {
                    if nl_idx > pos {
                        writer.write_all(&bytes[pos..nl_idx])?;
                        written += (nl_idx - pos) as u64;
                    }
                    writer.write_all(b"\r\n")?;
                    written += 2;
                }
                *prev_byte_was_cr = false;
                pos = nl_idx + 1;
            }
            None => {
                writer.write_all(&bytes[pos..])?;
                written += (bytes.len() - pos) as u64;
                *prev_byte_was_cr = bytes.last() == Some(&b'\r');
                break;
            }
        }
    }
    Ok(written)
}

#[cfg(windows)]
fn atomic_replace(tmp_path: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};
    use windows::core::PCWSTR;

    let src: Vec<u16> = tmp_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst: Vec<u16> = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: Both `src` and `dst` are valid NUL-terminated UTF-16 buffers alive across the call.
    unsafe {
        MoveFileExW(
            PCWSTR(src.as_ptr()),
            PCWSTR(dst.as_ptr()),
            MOVEFILE_REPLACE_EXISTING,
        )
    }
    .map_err(|e| io::Error::from_raw_os_error(e.code().0))
}

#[cfg(not(windows))]
fn atomic_replace(tmp_path: &Path, target: &Path) -> io::Result<()> {
    std::fs::rename(tmp_path, target)
}

/// Atomically write `bytes` to `target` using a unique sibling temp file, `sync_all`, and
/// platform-native atomic replace (`MoveFileExW(MOVEFILE_REPLACE_EXISTING)` on Windows,
/// `rename(2)` on Unix).
pub fn write_bytes_atomic(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let stem = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let pid = std::process::id();
    let nonce = TEMP_NONCE.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{stem}.graft-tmp-{pid}-{nonce}"));

    let write_res = (|| -> io::Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = atomic_replace(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{LargeOpenOutcome, probe_and_index};
    use crate::piece_table::LargeText;
    use std::io::Write;
    use tempfile::TempDir;

    #[test]
    fn atomic_save_preserves_crlf_and_enforces_integrity_rules() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("crlf.log");
        let initial = "alpha\r\nbeta\r\ngamma\r\n";
        std::fs::write(&path, initial).expect("write");

        let LargeOpenOutcome::Indexed(idx) = probe_and_index(&path, None).expect("idx") else {
            panic!("expected indexed");
        };
        let mut lt = LargeText::from_indexed(idx);
        let pos = lt.line_to_char(1);
        lt.replace_range(pos..pos, "inserted\n").expect("edit");
        assert!(lt.is_dirty());

        let written = lt.save_atomic(false).expect("clean atomic save");
        assert!(!lt.is_dirty());
        let saved = std::fs::read(&path).expect("read saved");
        assert_eq!(written, saved.len() as u64);
        assert_eq!(
            String::from_utf8(saved).expect("utf8"),
            "alpha\r\ninserted\r\nbeta\r\ngamma\r\n"
        );
        // No leftover temp files in directory.
        let leftover = std::fs::read_dir(dir.path())
            .expect("readdir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".graft-save-"))
            .count();
        assert_eq!(leftover, 0);

        // Pure tail append on disk: save_atomic(false) -> TailAppended; save_atomic(true) -> Ok
        lt.replace_range(0..0, "TOP\n").expect("edit 2");
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("append");
        f.write_all(b"external-tail\r\n").expect("write tail");
        f.flush().expect("flush");
        drop(f);

        assert!(matches!(
            lt.save_atomic(false),
            Err(SaveError::TailAppended { .. })
        ));
        lt.save_atomic(true)
            .expect("force save allowed on pure tail append");
        assert!(!lt.is_dirty());
        let after_force = std::fs::read_to_string(&path).expect("read");
        assert!(after_force.starts_with("TOP\r\nalpha\r\n"));

        // In-place mid-file mutation: BOTH save_atomic(false) AND save_atomic(true) MUST fail!
        lt.replace_range(0..0, "MOD\n").expect("edit 3");
        let mut raw = std::fs::read(&path).expect("read");
        raw[0] = b'Z';
        std::fs::write(&path, &raw).expect("corrupt head");

        assert!(matches!(
            lt.save_atomic(false),
            Err(SaveError::OriginalMutated)
        ));
        assert!(matches!(
            lt.save_atomic(true),
            Err(SaveError::OriginalMutated)
        ));
    }
}
