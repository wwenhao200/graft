// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! macOS custom `GlobalAlloc` routing allocations `>= 1 MiB` (with `align <= 4096`)
//! directly through anonymous `mmap` / `munmap` so large temporary buffers return
//! physical pages immediately to the OS instead of staying pinned in libmalloc magazines.

#![cfg(target_os = "macos")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::{self, null_mut};

/// Threshold above which allocations bypass macOS libmalloc magazines (`1 MiB`).
const LARGE: usize = 1 << 20;
const PAGE_ALIGN: usize = 4096;
/// Custom Mach VM user tag (`VM_MAKE_TAG(240)`) for clean `vmmap` / Instruments attribution.
const VM_TAG: libc::c_int = 240 << 24;

pub struct LargeAlloc;

#[inline]
fn is_large_mmap(layout: Layout) -> bool {
    layout.size() >= LARGE && layout.align() <= PAGE_ALIGN
}

#[inline]
fn mmap_anon(size: usize) -> *mut u8 {
    // SAFETY: Anonymous private RW mapping with valid `VM_TAG` fd and zero offset;
    // returns `MAP_FAILED` on allocation failure which we convert to null per `GlobalAlloc`.
    let p = unsafe {
        libc::mmap(
            null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            VM_TAG,
            0,
        )
    };
    if p == libc::MAP_FAILED {
        null_mut()
    } else {
        p as *mut u8
    }
}

// SAFETY: `LargeAlloc` forwards small or over-aligned layouts directly to `System`,
// and routes `size >= 1 MiB && align <= 4096` allocations symmetrically through `mmap`/`munmap`
// (page-aligned >= 4096 bytes and zero-initialized by the macOS kernel).
unsafe impl GlobalAlloc for LargeAlloc {
    #[inline(never)]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if is_large_mmap(layout) {
            mmap_anon(layout.size())
        } else {
            // SAFETY: Delegating directly to `System::alloc` with caller's valid `layout`.
            unsafe { System.alloc(layout) }
        }
    }

    #[inline(never)]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if is_large_mmap(layout) {
            // Fresh anonymous `mmap` pages are guaranteed zero-filled by the OS kernel.
            mmap_anon(layout.size())
        } else {
            // SAFETY: Delegating directly to `System::alloc_zeroed` with caller's valid `layout`.
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    #[inline(never)]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if is_large_mmap(layout) {
            // SAFETY: `ptr` was returned by `mmap_anon(layout.size())` for the matching `layout`.
            unsafe {
                libc::munmap(ptr as *mut libc::c_void, layout.size());
            }
        } else {
            // SAFETY: `ptr` was allocated by `System` with the matching `layout`.
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[inline(never)]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old_large = is_large_mmap(layout);
        let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
            return null_mut();
        };
        let new_large = is_large_mmap(new_layout);

        if !old_large && !new_large {
            // SAFETY: Both old and new layouts belong to `System`.
            return unsafe { System.realloc(ptr, layout, new_size) };
        }

        // SAFETY: Crossing the `1 MiB` boundary or resizing an `mmap` block — allocate fresh
        // target buffer, copy `old.min(new)` bytes, and release the old allocation cleanly.
        let new_ptr = unsafe { self.alloc(new_layout) };
        if !new_ptr.is_null() {
            unsafe {
                ptr::copy_nonoverlapping(ptr, new_ptr, layout.size().min(new_size));
                self.dealloc(ptr, layout);
            }
        }
        new_ptr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_alloc_handles_small_large_and_threshold_crossing_realloc() {
        let alloc = LargeAlloc;
        unsafe {
            let small_l = Layout::from_size_align(4096, 8).unwrap();
            let p = alloc.alloc_zeroed(small_l);
            assert!(!p.is_null());
            *p = 0xAB;
            // Grow across 1 MiB threshold
            let p2 = alloc.realloc(p, small_l, LARGE + 4096);
            assert!(!p2.is_null());
            assert_eq!(*p2, 0xAB);
            // Shrink back below 1 MiB threshold
            let big_l = Layout::from_size_align(LARGE + 4096, 8).unwrap();
            let p3 = alloc.realloc(p2, big_l, 8192);
            assert!(!p3.is_null());
            assert_eq!(*p3, 0xAB);
            alloc.dealloc(p3, Layout::from_size_align(8192, 8).unwrap());
        }
    }
}
