// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Off-thread local Markdown image & SVG decoding with repo-jail path validation
//! and strict off-screen GPU texture eviction (`window.drop_image`).

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use gpui_kit::RenderImage;
use image::imageops::FilterType;
use image::{Frame, RgbaImage};

use crate::views::project_files::resolve_repo_file_path;

/// Refuse decoding raster images larger than 8 MiB on disk/in git blob.
pub const MAX_IMAGE_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum rasterized width/height in pixels before off-thread downscaling.
pub const MAX_IMAGE_DIM_PX: u32 = 1_920;
/// Maximum local SVG file size rasterized in preview.
pub const MAX_SVG_BYTES: u64 = 256 * 1024;

/// Where a local Markdown image asset should be loaded from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImageSourceScope {
    WorkingTree,
    Commit(String),
}

/// Unique key identifying a decoded image asset inside [`MarkdownImageCache`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageKey {
    pub source: ImageSourceScope,
    pub rel_path: String,
}

/// Two-stage image slot preserving layout dimensions even when bitmaps are evicted off-screen.
#[derive(Clone)]
pub enum ImageSlot {
    Loading,
    MetadataOnly {
        width_px: u32,
        height_px: u32,
    },
    Ready {
        width_px: u32,
        height_px: u32,
        image: Arc<RenderImage>,
    },
    Failed(#[allow(dead_code)] String),
}

/// Per-window cache of decoded Markdown images with deterministic off-screen eviction.
#[derive(Default)]
pub struct MarkdownImageCache {
    slots: HashMap<ImageKey, ImageSlot>,
    /// Keys currently being decoded on a background task so `MetadataOnly` dimensions remain
    /// intact during reload (preventing layout jumps) without spawning duplicate loads.
    inflight: HashSet<ImageKey>,
}

impl MarkdownImageCache {
    pub fn get(&self, key: &ImageKey) -> Option<&ImageSlot> {
        self.slots.get(key)
    }

    /// Start loading an absent or `MetadataOnly` slot once per key.
    /// Returns `true` if the caller should spawn a background decode task.
    pub fn begin_load(&mut self, key: ImageKey) -> bool {
        if self.inflight.contains(&key) {
            return false;
        }
        match self.slots.get(&key) {
            None => {
                self.inflight.insert(key.clone());
                self.slots.insert(key, ImageSlot::Loading);
                true
            }
            Some(ImageSlot::MetadataOnly { .. }) => {
                // Keep `MetadataOnly` dimensions visible while reloading so list row heights
                // never collapse/jump before the new texture finishes decoding.
                self.inflight.insert(key);
                true
            }
            Some(ImageSlot::Loading | ImageSlot::Ready { .. } | ImageSlot::Failed(_)) => false,
        }
    }

    pub fn insert_ready(
        &mut self,
        key: ImageKey,
        width_px: u32,
        height_px: u32,
        image: Arc<RenderImage>,
    ) {
        self.inflight.remove(&key);
        self.slots.insert(
            key,
            ImageSlot::Ready {
                width_px,
                height_px,
                image,
            },
        );
    }

    pub fn insert_failed(&mut self, key: ImageKey, reason: String) {
        self.inflight.remove(&key);
        self.slots.insert(key, ImageSlot::Failed(reason));
    }

    /// Number of slots currently retaining a decoded `Arc<RenderImage>` in memory/GPU atlas.
    #[allow(dead_code)]
    pub fn ready_count(&self) -> usize {
        self.slots
            .values()
            .filter(|s| matches!(s, ImageSlot::Ready { .. }))
            .count()
    }

    /// Evict every `Ready` image belonging to `scopes` whose key is NOT in `kept`, transitioning
    /// it to `ImageSlot::MetadataOnly { width_px, height_px }` so layout heights remain stable.
    ///
    /// Scoping eviction prevents concurrent preview surfaces (e.g. Project Files `WorkingTree`
    /// and Revision Browser `Commit(oid)`) from evicting each other's visible images in a loop.
    ///
    /// Returns all evicted `Arc<RenderImage>` handles so the caller MUST invoke
    /// `window.drop_image(img)` (or `cx.drop_image(img, None)`) to release GPU textures.
    pub fn evict_outside_keep_set_for_scopes(
        &mut self,
        scopes: &[ImageSourceScope],
        kept: &HashSet<ImageKey>,
    ) -> Vec<Arc<RenderImage>> {
        let mut evicted = Vec::new();
        for (key, slot) in self.slots.iter_mut() {
            if scopes.contains(&key.source)
                && !kept.contains(key)
                && let ImageSlot::Ready {
                    width_px,
                    height_px,
                    ..
                } = *slot
            {
                let prev = std::mem::replace(
                    slot,
                    ImageSlot::MetadataOnly {
                        width_px,
                        height_px,
                    },
                );
                if let ImageSlot::Ready { image, .. } = prev {
                    evicted.push(image);
                }
            }
        }
        evicted
    }

    /// Evict every `Ready` image across all scopes whose key is NOT in `kept`.
    #[cfg(test)]
    pub fn evict_outside_keep_set(&mut self, kept: &HashSet<ImageKey>) -> Vec<Arc<RenderImage>> {
        let mut evicted = Vec::new();
        for (key, slot) in self.slots.iter_mut() {
            if !kept.contains(key)
                && let ImageSlot::Ready {
                    width_px,
                    height_px,
                    ..
                } = *slot
            {
                let prev = std::mem::replace(
                    slot,
                    ImageSlot::MetadataOnly {
                        width_px,
                        height_px,
                    },
                );
                if let ImageSlot::Ready { image, .. } = prev {
                    evicted.push(image);
                }
            }
        }
        evicted
    }

    /// Drop every slot and return all resident `Arc<RenderImage>` handles for immediate GPU release.
    pub fn evict_all(&mut self) -> Vec<Arc<RenderImage>> {
        self.inflight.clear();
        let mut evicted = Vec::new();
        for (_, slot) in self.slots.drain() {
            if let ImageSlot::Ready { image, .. } = slot {
                evicted.push(image);
            }
        }
        self.slots.shrink_to_fit();
        evicted
    }
}

fn percent_decode_basic(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

#[inline]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Resolve a Markdown relative asset URL against `doc_rel_path` into a clean repo-relative
/// POSIX path (`foo/bar.png`), blocking remote URLs, absolute paths, `.git`, and `..` escapes.
pub fn resolve_markdown_asset_rel_path(
    doc_rel_path: &str,
    raw_url: &str,
) -> Result<String, String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err("Empty asset URL".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("file:")
        || lower.starts_with("mailto:")
        || trimmed.starts_with("//")
        || trimmed.starts_with('#')
    {
        return Err(format!("Non-local asset URL rejected: {trimmed}"));
    }

    // Strip query string / fragment before path normalization.
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_frag.split('?').next().unwrap_or(without_frag);
    let decoded = percent_decode_basic(without_query);
    if decoded.is_empty() {
        return Err("Empty asset path".to_string());
    }
    // Reject leading slash or Windows drive / UNC paths.
    if decoded.starts_with('/')
        || decoded.starts_with('\\')
        || Path::new(&decoded).is_absolute()
        || (decoded.len() >= 2 && decoded.as_bytes()[1] == b':')
    {
        return Err(format!("Absolute asset path rejected: {decoded}"));
    }

    let mut segments: Vec<String> = Vec::new();
    if let Some((parent, _)) = doc_rel_path.rsplit_once('/') {
        for seg in parent.split('/') {
            if !seg.is_empty() && seg != "." {
                segments.push(seg.to_string());
            }
        }
    }

    for comp in Path::new(&decoded).components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if segments.pop().is_none() {
                    return Err(format!(
                        "Path traversal outside repository blocked: {raw_url}"
                    ));
                }
            }
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.eq_ignore_ascii_case(".git") {
                    return Err("Access to .git directory is blocked".to_string());
                }
                segments.push(s.into_owned());
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Absolute asset path rejected: {raw_url}"));
            }
        }
    }

    if segments.is_empty() {
        return Err("Resolved asset path is empty".to_string());
    }
    Ok(segments.join("/"))
}

/// Resolve a working-tree Markdown asset path inside `repo_root` with fail-closed canonical
/// symlink jail verification.
pub fn resolve_markdown_working_asset(
    repo_root: &Path,
    doc_rel_path: &str,
    raw_url: &str,
) -> Result<(String, PathBuf), String> {
    let rel = resolve_markdown_asset_rel_path(doc_rel_path, raw_url)?;
    let full = resolve_repo_file_path(repo_root, &rel)?;
    let canon_root = repo_root
        .canonicalize()
        .map_err(|e| format!("Failed to canonicalize repository root: {e}"))?;
    let canon_target = full
        .canonicalize()
        .map_err(|e| format!("Asset path cannot be resolved inside repository ({rel}): {e}"))?;
    if !canon_target.starts_with(&canon_root) {
        return Err(format!("Symlink escape outside repository blocked: {rel}"));
    }
    if let Ok(rel_canon) = canon_target.strip_prefix(&canon_root)
        && rel_canon.components().any(|c| {
            matches!(c, Component::Normal(seg) if seg.to_string_lossy().eq_ignore_ascii_case(".git"))
        })
    {
        return Err(format!(
            "Symlink target inside .git directory is blocked: {rel}"
        ));
    }
    Ok((rel, full))
}

/// Decode raster (`PNG`, `JPEG`, `WebP`, `GIF`) or `SVG` bytes into a BGRA [`RenderImage`],
/// downscaling to `<= MAX_IMAGE_DIM_PX` on a background thread.
pub fn decode_image_bytes(
    bytes: &[u8],
    rel_path: &str,
) -> Result<(u32, u32, Arc<RenderImage>), String> {
    let is_svg = rel_path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("svg"));
    if is_svg {
        return decode_svg_bytes(bytes);
    }
    if bytes.len() as u64 > MAX_IMAGE_FILE_BYTES {
        return Err(format!(
            "Image exceeds {} MiB limit",
            MAX_IMAGE_FILE_BYTES / (1024 * 1024)
        ));
    }
    let img = image::load_from_memory(bytes).map_err(|e| format!("Image decode error: {e}"))?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("Zero-dimension image".to_string());
    }
    let resized = if w > MAX_IMAGE_DIM_PX || h > MAX_IMAGE_DIM_PX {
        img.resize(MAX_IMAGE_DIM_PX, MAX_IMAGE_DIM_PX, FilterType::Triangle)
    } else {
        img
    };
    let mut rgba = resized.to_rgba8();
    drop(resized);
    let (out_w, out_h) = (rgba.width(), rgba.height());
    // GPUI RenderImage requires BGRA byte order.
    for px in rgba.pixels_mut() {
        px.0.swap(0, 2);
    }
    let frame = Frame::new(rgba);
    let render_img = Arc::new(RenderImage::new(vec![frame]));
    Ok((out_w, out_h, render_img))
}

fn decode_svg_bytes(bytes: &[u8]) -> Result<(u32, u32, Arc<RenderImage>), String> {
    if bytes.len() as u64 > MAX_SVG_BYTES {
        return Err(format!("SVG exceeds {} KiB limit", MAX_SVG_BYTES / 1024));
    }
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_data(bytes, &opt).map_err(|e| format!("SVG parse error: {e}"))?;
    let sz = tree.size();
    let src_w = sz.width().max(1.0);
    let src_h = sz.height().max(1.0);
    let scale = (MAX_IMAGE_DIM_PX as f32 / src_w.max(src_h)).min(2.0);
    let out_w = (src_w * scale).round().clamp(1.0, MAX_IMAGE_DIM_PX as f32) as u32;
    let out_h = (src_h * scale).round().clamp(1.0, MAX_IMAGE_DIM_PX as f32) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| "Failed to allocate SVG pixmap".to_string())?;
    let ts = tiny_skia::Transform::from_scale(out_w as f32 / src_w, out_h as f32 / src_h);
    resvg::render(&tree, ts, &mut pixmap.as_mut());

    // Convert premultiplied RGBA pixmap -> unpremultiplied BGRA RgbaImage for GPUI.
    let mut bgra = RgbaImage::new(out_w, out_h);
    let raw = pixmap.data();
    let (chunks, _) = raw.as_chunks::<4>();
    for (dst, chunk) in bgra.pixels_mut().zip(chunks) {
        let a = chunk[3];
        if a == 0 {
            dst.0 = [0, 0, 0, 0];
        } else if a == 255 {
            dst.0 = [chunk[2], chunk[1], chunk[0], 255];
        } else {
            let af = a as f32 / 255.0;
            let r = ((chunk[0] as f32 / af).round()).clamp(0.0, 255.0) as u8;
            let g = ((chunk[1] as f32 / af).round()).clamp(0.0, 255.0) as u8;
            let b = ((chunk[2] as f32 / af).round()).clamp(0.0, 255.0) as u8;
            dst.0 = [b, g, r, a];
        }
    }
    let render_img = Arc::new(RenderImage::new(vec![Frame::new(bgra)]));
    Ok((out_w, out_h, render_img))
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_markdown::IMAGE_KEEP_MARGIN_BLOCKS;
    use image::{ImageFormat, Rgba};
    use std::io::Cursor;

    #[test]
    fn blocks_path_traversal_absolute_and_remote_urls() {
        assert!(resolve_markdown_asset_rel_path("docs/guide.md", "../../outside.png").is_err());
        assert!(resolve_markdown_asset_rel_path("README.md", "../outside.png").is_err());
        assert!(resolve_markdown_asset_rel_path("docs/guide.md", "/etc/passwd").is_err());
        assert!(resolve_markdown_asset_rel_path("docs/guide.md", "C:\\Windows\\win.ini").is_err());
        assert!(
            resolve_markdown_asset_rel_path("docs/guide.md", "https://example.com/a.png").is_err()
        );
        assert!(
            resolve_markdown_asset_rel_path("docs/guide.md", "http://example.com/a.png").is_err()
        );
        assert!(resolve_markdown_asset_rel_path("docs/guide.md", "../.git/config").is_err());
        assert!(resolve_markdown_asset_rel_path("docs/guide.md", "../.GIT/config").is_err());
        assert!(resolve_markdown_asset_rel_path("README.md", ".Git/HEAD").is_err());

        assert_eq!(
            resolve_markdown_asset_rel_path("docs/sub/guide.md", "../img/pic.png?raw=1#top")
                .unwrap(),
            "docs/img/pic.png"
        );
        assert_eq!(
            resolve_markdown_asset_rel_path("README.md", "./assets/logo%201.svg").unwrap(),
            "assets/logo 1.svg"
        );
    }

    #[test]
    fn evicts_offscreen_images_across_50_image_scroll_and_evict_all() {
        // Encode one 1024x1024 solid PNG in memory and decode 50 distinct cached slots.
        let mut png_bytes = Vec::new();
        {
            let img = RgbaImage::from_pixel(1024, 1024, Rgba([53, 116, 240, 255]));
            img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
                .expect("encode 1024x1024 png");
        }
        let mut cache = MarkdownImageCache::default();
        let keys: Vec<ImageKey> = (0..50)
            .map(|i| ImageKey {
                source: ImageSourceScope::WorkingTree,
                rel_path: format!("docs/img_{i:02}.png"),
            })
            .collect();

        // Simulate scrolling a 4-block viewport from block 0 to block 46.
        for viewport_start in 0usize..=46 {
            let viewport_end = (viewport_start + 4).min(50);
            let keep_start = viewport_start.saturating_sub(IMAGE_KEEP_MARGIN_BLOCKS);
            let keep_end = (viewport_end + IMAGE_KEEP_MARGIN_BLOCKS).min(50);
            let mut kept = HashSet::new();
            for key in &keys[keep_start..keep_end] {
                kept.insert(key.clone());
                if matches!(cache.get(key), None | Some(ImageSlot::MetadataOnly { .. })) {
                    let (w, h, rimg) =
                        decode_image_bytes(&png_bytes, &key.rel_path).expect("decode png");
                    cache.insert_ready(key.clone(), w, h, rimg);
                }
            }
            let evicted = cache.evict_outside_keep_set(&kept);
            drop(evicted);

            assert!(
                cache.ready_count() <= 12,
                "retained Ready slots {} exceeded 12 at viewport_start={viewport_start}",
                cache.ready_count()
            );
            // Verify evicted earlier slots preserve exact (1024, 1024) metadata dimensions.
            for key in &keys[..keep_start] {
                assert!(
                    matches!(
                        cache.get(key),
                        Some(ImageSlot::MetadataOnly {
                            width_px: 1024,
                            height_px: 1024
                        })
                    ),
                    "evicted slot {:?} lost MetadataOnly dimensions",
                    key.rel_path
                );
            }
        }

        let remaining = cache.evict_all();
        assert!(!remaining.is_empty());
        drop(remaining);
        assert_eq!(cache.ready_count(), 0);
    }

    #[test]
    fn decodes_local_svg_to_render_image() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><rect width="64" height="32" fill="#3574F0"/></svg>"##;
        let (w, h, img) = decode_image_bytes(svg, "badge.svg").expect("decode svg");
        assert!(w >= 64 && h >= 32);
        assert_eq!(img.frame_count(), 1);
    }

    #[test]
    fn scoped_eviction_isolates_surfaces_and_reload_preserves_metadata_dimensions() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" fill="#3574F0"/></svg>"##;
        let (w, h, img_a) = decode_image_bytes(svg, "a.svg").expect("decode a");
        let (_, _, img_b) = decode_image_bytes(svg, "b.svg").expect("decode b");

        let mut cache = MarkdownImageCache::default();
        let wt_key = ImageKey {
            source: ImageSourceScope::WorkingTree,
            rel_path: "docs/a.svg".to_string(),
        };
        let commit_key = ImageKey {
            source: ImageSourceScope::Commit("HEAD".to_string()),
            rel_path: "docs/b.svg".to_string(),
        };

        assert!(cache.begin_load(wt_key.clone()));
        assert!(!cache.begin_load(wt_key.clone()), "duplicate load blocked");
        cache.insert_ready(wt_key.clone(), w, h, img_a);
        cache.insert_ready(commit_key.clone(), w, h, img_b);

        // Evicting WorkingTree scope must NOT touch Commit("HEAD") slots.
        let evicted = cache
            .evict_outside_keep_set_for_scopes(&[ImageSourceScope::WorkingTree], &HashSet::new());
        assert_eq!(evicted.len(), 1);
        assert!(matches!(
            cache.get(&commit_key),
            Some(ImageSlot::Ready { .. })
        ));
        assert!(matches!(
            cache.get(&wt_key),
            Some(ImageSlot::MetadataOnly {
                width_px,
                height_px
            }) if *width_px == w && *height_px == h
        ));

        // Reloading a MetadataOnly slot must keep its dimensions intact while inflight.
        assert!(cache.begin_load(wt_key.clone()));
        assert!(
            !cache.begin_load(wt_key.clone()),
            "inflight reload must not spawn duplicate task"
        );
        assert!(matches!(
            cache.get(&wt_key),
            Some(ImageSlot::MetadataOnly {
                width_px,
                height_px
            }) if *width_px == w && *height_px == h
        ));
    }
}
