//! Images: decoding (off the UI thread) and a texture cache with a hard ceiling, so a long
//! scroll through a busy channel can't grow GPU memory without bound.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// Decoded RGBA pixels, ready to become a texture.
#[derive(Clone, PartialEq, Eq)]
pub struct Decoded {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Decoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Decoded({}x{})", self.width, self.height)
    }
}

/// Largest file we try to decode.
pub const MAX_INPUT: usize = 25 * 1024 * 1024;

/// Decodes PNG/JPEG/GIF (first frame)/WebP by content, not by file name, and scales it down so
/// its longest side is at most `max_side`.
pub fn decode(bytes: &[u8], max_side: u32) -> Result<Decoded, String> {
    if bytes.len() > MAX_INPUT {
        return Err("image too large".into());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    if reader.format().is_none() {
        return Err("not an image".into());
    }
    let img = reader.decode().map_err(|e| e.to_string())?;
    let img = if img.width() > max_side || img.height() > max_side {
        img.thumbnail(max_side, max_side)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Ok(Decoded {
        width: rgba.width() as usize,
        height: rgba.height() as usize,
        rgba: rgba.into_raw(),
    })
}

/// A least-recently-used map with an item ceiling and a cost ceiling (bytes of texture memory).
pub struct Lru<K, V> {
    map: HashMap<K, (V, usize, u64)>,
    tick: u64,
    cost: usize,
    max_items: usize,
    max_cost: usize,
}

impl<K: Eq + Hash + Clone, V> Lru<K, V> {
    pub fn new(max_items: usize, max_cost: usize) -> Self {
        Self {
            map: HashMap::new(),
            tick: 0,
            cost: 0,
            max_items: max_items.max(1),
            max_cost,
        }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn cost(&self) -> usize {
        self.cost
    }

    pub fn contains(&self, k: &K) -> bool {
        self.map.contains_key(k)
    }

    /// Returns the value and marks it as just used.
    pub fn get(&mut self, k: &K) -> Option<&V> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(k).map(|e| {
            e.2 = tick;
            &e.0
        })
    }

    /// Inserts and evicts least-recently-used entries over the ceilings. Returns evicted keys.
    pub fn insert(&mut self, k: K, v: V, cost: usize) -> Vec<K> {
        self.tick += 1;
        if let Some(old) = self.map.insert(k.clone(), (v, cost, self.tick)) {
            self.cost -= old.1;
        }
        self.cost += cost;
        let mut evicted = Vec::new();
        while self.map.len() > self.max_items || (self.cost > self.max_cost && self.map.len() > 1) {
            let Some(oldest) = self
                .map
                .iter()
                .filter(|(key, _)| **key != k)
                .min_by_key(|(_, e)| e.2)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(e) = self.map.remove(&oldest) {
                self.cost -= e.1;
            }
            evicted.push(oldest);
        }
        evicted
    }
}

/// What the UI knows about one image URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Slot {
    Pending,
    Failed,
}

/// Texture cache for avatars, custom emoji and file previews.
pub struct ImageCache {
    textures: Lru<String, egui::TextureHandle>,
    state: HashMap<String, Slot>,
    /// URLs the UI asked for this frame and that must be fetched.
    wanted: Vec<(String, u32)>,
    known: HashSet<String>,
}

/// At most this many textures (≈ 160 MB at the size ceiling, far less in practice).
pub const MAX_TEXTURES: usize = 600;
pub const MAX_TEXTURE_BYTES: usize = 160 * 1024 * 1024;

impl Default for ImageCache {
    fn default() -> Self {
        Self {
            textures: Lru::new(MAX_TEXTURES, MAX_TEXTURE_BYTES),
            state: HashMap::new(),
            wanted: Vec::new(),
            known: HashSet::new(),
        }
    }
}

impl ImageCache {
    /// The texture for `url`, or `None` while it loads (and queues the fetch once).
    pub fn get(&mut self, url: &str, max_side: u32) -> Option<egui::TextureHandle> {
        if url.is_empty() {
            return None;
        }
        if let Some(t) = self.textures.get(&url.to_string()) {
            return Some(t.clone());
        }
        if !self.state.contains_key(url) {
            self.state.insert(url.to_string(), Slot::Pending);
            self.wanted.push((url.to_string(), max_side));
        }
        None
    }

    pub fn failed(&self, url: &str) -> bool {
        self.state.get(url) == Some(&Slot::Failed)
    }

    /// Fetches requested since the last call.
    pub fn take_wanted(&mut self) -> Vec<(String, u32)> {
        std::mem::take(&mut self.wanted)
    }

    pub fn loaded(&mut self, ctx: &egui::Context, url: String, image: Result<Decoded, String>) {
        match image {
            Ok(d) => {
                let cost = d.rgba.len();
                let color = egui::ColorImage::from_rgba_unmultiplied([d.width, d.height], &d.rgba);
                let tex = ctx.load_texture(&url, color, egui::TextureOptions::LINEAR);
                self.state.remove(&url);
                self.known.insert(url.clone());
                // Evicted textures are freed when their last handle drops; they will be
                // fetched again if they scroll back into view.
                self.textures.insert(url, tex, cost);
            }
            Err(e) => {
                log::debug!("image failed: {e}");
                self.state.insert(url, Slot::Failed);
            }
        }
    }

    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lru_evicts_least_recent_by_count() {
        let mut l = Lru::new(2, usize::MAX);
        l.insert("a", 1, 1);
        l.insert("b", 2, 1);
        assert_eq!(l.get(&"a"), Some(&1)); // a is now newer than b
        let ev = l.insert("c", 3, 1);
        assert_eq!(ev, vec!["b"]);
        assert!(l.contains(&"a") && l.contains(&"c"));
    }

    #[test]
    fn lru_evicts_by_cost_but_keeps_the_new_item() {
        let mut l = Lru::new(100, 10);
        l.insert("a", (), 4);
        l.insert("b", (), 4);
        let ev = l.insert("c", (), 6);
        assert_eq!(ev, vec!["a"]);
        assert_eq!(l.cost(), 10);
        // A single item over the ceiling is still kept (it's on screen).
        let ev = l.insert("huge", (), 50);
        assert_eq!(ev.len(), 2);
        assert_eq!(l.len(), 1);
        // Replacing a key adjusts the cost.
        l.insert("huge", (), 5);
        assert_eq!(l.cost(), 5);
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn decode_scales_down_and_detects_format_by_content() {
        let d = decode(&png(800, 400), 200).unwrap();
        assert_eq!((d.width, d.height), (200, 100));
        assert_eq!(d.rgba.len(), 200 * 100 * 4);
        let small = decode(&png(10, 10), 200).unwrap();
        assert_eq!((small.width, small.height), (10, 10));
        assert!(decode(b"<html>sign in</html>", 200).is_err());
        assert!(decode(&[], 200).is_err());
    }

    #[test]
    fn cache_queues_each_url_once() {
        let ctx = egui::Context::default();
        let mut c = ImageCache::default();
        assert!(c.get("https://a/x.png", 64).is_none());
        assert!(c.get("https://a/x.png", 64).is_none());
        assert_eq!(c.take_wanted().len(), 1);
        c.loaded(&ctx, "https://a/x.png".into(), decode(&png(4, 4), 64));
        assert!(c.get("https://a/x.png", 64).is_some());
        c.loaded(&ctx, "https://a/bad".into(), Err("nope".into()));
        assert!(c.failed("https://a/bad"));
    }
}
