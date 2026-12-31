// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Cross-platform positioned file reader (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`
//! on Windows, `pread` on Unix) and disk-integrity verification.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::SystemTime;

/// Sample length from head and tail of the file for fast mid-file mutation detection.
pub const INTEGRITY_SAMPLE_BYTES: usize = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshot {
    pub size: u64,
    pub mtime: Option<SystemTime>,
    pub head_sample: Vec<u8>,
    pub tail_sample: Vec<u8>,
    pub tail_offset: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrityState {
    Unchanged,
    TailAppended { new_len: u64 },
    BackingCorrupted,
}

#[derive(Debug)]
pub struct DiskReader {
    path: PathBuf,
    file: RwLock<Option<File>>,
}

impl DiskReader {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = open_shared_read(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            file: RwLock::new(Some(file)),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Release the underlying OS file handle (needed on Windows right before atomic
    /// `MoveFileExW` replaces the target path).
    pub(crate) fn close_handle(&self) {
        if let Ok(mut guard) = self.file.write() {
            *guard = None;
        }
    }

    /// Re-open the underlying OS file handle if it was released.
    pub(crate) fn reopen_handle(&self) -> io::Result<()> {
        let file = open_shared_read(&self.path)?;
        if let Ok(mut guard) = self.file.write() {
            *guard = Some(file);
        }
        Ok(())
    }

    pub fn file_len(&self) -> io::Result<u64> {
        let guard = self
            .file
            .read()
            .map_err(|_| io::Error::other("DiskReader lock poisoned"))?;
        let file = guard
            .as_ref()
            .ok_or_else(|| io::Error::other("DiskReader handle closed"))?;
        file.metadata().map(|m| m.len())
    }

    pub fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let guard = self
            .file
            .read()
            .map_err(|_| io::Error::other("DiskReader lock poisoned"))?;
        let file = guard
            .as_ref()
            .ok_or_else(|| io::Error::other("DiskReader handle closed"))?;
        let mut total = 0usize;
        while total < buf.len() {
            let n = read_at_once(file, offset + total as u64, &mut buf[total..])?;
            if n == 0 {
                break;
            }
            total += n;
        }
        Ok(total)
    }

    pub fn snapshot(&self) -> io::Result<FileSnapshot> {
        let (size, mtime) = {
            let guard = self
                .file
                .read()
                .map_err(|_| io::Error::other("DiskReader lock poisoned"))?;
            let file = guard
                .as_ref()
                .ok_or_else(|| io::Error::other("DiskReader handle closed"))?;
            let meta = file.metadata()?;
            (meta.len(), meta.modified().ok())
        };
        let head_len = (size as usize).min(INTEGRITY_SAMPLE_BYTES);
        let mut head_sample = vec![0u8; head_len];
        let n_head = self.read_exact_at(0, &mut head_sample)?;
        head_sample.truncate(n_head);

        let tail_offset = size.saturating_sub(INTEGRITY_SAMPLE_BYTES as u64);
        let tail_len = (size - tail_offset) as usize;
        let mut tail_sample = vec![0u8; tail_len];
        let n_tail = self.read_exact_at(tail_offset, &mut tail_sample)?;
        tail_sample.truncate(n_tail);

        Ok(FileSnapshot {
            size,
            mtime,
            head_sample,
            tail_sample,
            tail_offset,
        })
    }

    /// Capture a [`FileSnapshot`] pinned to an exact byte length `size` (used by `check_and_grow`
    /// so concurrent appends after `check_integrity()` are not silently skipped).
    pub fn snapshot_at_len(&self, size: u64) -> io::Result<FileSnapshot> {
        let meta = std::fs::metadata(&self.path)?;
        let mtime = meta.modified().ok();
        let head_len = (size as usize).min(INTEGRITY_SAMPLE_BYTES);
        let mut head_sample = vec![0u8; head_len];
        if head_len > 0 {
            let n = self.read_exact_at(0, &mut head_sample)?;
            head_sample.truncate(n);
        }
        let tail_offset = size.saturating_sub(INTEGRITY_SAMPLE_BYTES as u64);
        let tail_len = (size - tail_offset) as usize;
        let mut tail_sample = vec![0u8; tail_len];
        if tail_len > 0 {
            let n = self.read_exact_at(tail_offset, &mut tail_sample)?;
            tail_sample.truncate(n);
        }
        Ok(FileSnapshot {
            size,
            mtime,
            head_sample,
            tail_sample,
            tail_offset,
        })
    }

    /// Classify whether the backing disk file is unchanged, purely tail-appended, or
    /// mutated/truncated/replaced in-place.
    pub fn check_integrity(&self, snap: &FileSnapshot) -> IntegrityState {
        let Ok(path_meta) = std::fs::metadata(&self.path) else {
            return IntegrityState::BackingCorrupted;
        };
        let Ok(handle_meta) = self
            .file
            .read()
            .ok()
            .and_then(|g| g.as_ref().and_then(|f| f.metadata().ok()))
            .ok_or(())
        else {
            return IntegrityState::BackingCorrupted;
        };
        let path_len = path_meta.len();
        let path_mtime = path_meta.modified().ok();
        if path_len != handle_meta.len() || path_len < snap.size {
            return IntegrityState::BackingCorrupted;
        }
        if !self.samples_match(snap) {
            return IntegrityState::BackingCorrupted;
        }
        // Also verify path still points to identical head/tail content (detects atomic replace
        // of same-sized files on Windows/macOS).
        if let Ok(path_reader) = Self::open(&self.path) {
            if !path_reader.samples_match(snap) {
                return IntegrityState::BackingCorrupted;
            }
        } else {
            return IntegrityState::BackingCorrupted;
        }
        if path_len > snap.size {
            return IntegrityState::TailAppended { new_len: path_len };
        }
        if path_mtime != snap.mtime || handle_meta.modified().ok() != snap.mtime {
            // Same length, different mtime: conservatively treat as potentially mutated mid-file
            // or atomically replaced.
            return IntegrityState::BackingCorrupted;
        }
        IntegrityState::Unchanged
    }

    fn samples_match(&self, snap: &FileSnapshot) -> bool {
        if !snap.head_sample.is_empty() {
            let mut head = vec![0u8; snap.head_sample.len()];
            let Ok(n) = self.read_exact_at(0, &mut head) else {
                return false;
            };
            if n != snap.head_sample.len() || head != snap.head_sample {
                return false;
            }
        }
        if !snap.tail_sample.is_empty() {
            let mut tail = vec![0u8; snap.tail_sample.len()];
            let Ok(n) = self.read_exact_at(snap.tail_offset, &mut tail) else {
                return false;
            };
            if n != snap.tail_sample.len() || tail != snap.tail_sample {
                return false;
            }
        }
        true
    }
}

fn open_shared_read(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ (1) | FILE_SHARE_WRITE (2) | FILE_SHARE_DELETE (4)
        opts.share_mode(0x7);
    }
    opts.open(path)
}

#[cfg(windows)]
fn read_at_once(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buf, offset)
}

#[cfg(unix)]
fn read_at_once(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.read_at(buf, offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    #[test]
    fn opens_with_delete_share_allowing_external_rename_and_detects_corruption() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("shared.log");
        let moved = dir.path().join("shared-moved.log");
        std::fs::write(&path, "line 1\nline 2\nline 3\n").expect("write");

        let reader = DiskReader::open(&path).expect("open");
        let snap = reader.snapshot().expect("snapshot");
        assert_eq!(reader.check_integrity(&snap), IntegrityState::Unchanged);

        // External rename (e.g. git checkout / logrotate) must succeed on Windows while open.
        std::fs::rename(&path, &moved).expect("rename while open must succeed");
        assert_eq!(
            reader.check_integrity(&snap),
            IntegrityState::BackingCorrupted
        );
    }

    #[test]
    fn distinguishes_unchanged_tail_appended_and_mid_file_mutation() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("growing.log");
        let initial: String = (0..300).map(|i| format!("entry {i:04}\n")).collect();
        std::fs::write(&path, &initial).expect("write");

        let reader = DiskReader::open(&path).expect("open");
        let snap = reader.snapshot().expect("snapshot");
        assert_eq!(reader.check_integrity(&snap), IntegrityState::Unchanged);

        // Pure tail append preserves original bytes [0..snap.size].
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open append");
        f.write_all(b"appended tail line\n").expect("append");
        f.flush().expect("flush");
        drop(f);

        let new_len = std::fs::metadata(&path).expect("meta").len();
        assert_eq!(
            reader.check_integrity(&snap),
            IntegrityState::TailAppended { new_len }
        );

        // Overwriting byte 0 corrupts the indexed backing prefix.
        let mut bytes = std::fs::read(&path).expect("read");
        bytes[0] = b'X';
        std::fs::write(&path, &bytes).expect("rewrite");
        assert_eq!(
            reader.check_integrity(&snap),
            IntegrityState::BackingCorrupted
        );
    }
}
