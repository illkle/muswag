//! In-memory cover ownership. A refresh can replace a live image, but an
//! expired image stays usable until its replacement has actually arrived.
use super::*;
use std::cell::Cell;
use std::sync::atomic::Ordering;

struct Cached<I> {
    image: I,
    // Requested size, even if the source itself was smaller.
    side: u32,
    expires: Instant,
    last_seen: Cell<u64>,
}

pub struct ArtworkState<I> {
    pub(super) epoch: ArtEpoch,
    album_art: HashMap<String, String>,
    images: HashMap<String, Cached<I>>,
    pixel_scale: Cell<f32>,
    grid_side: Cell<u32>,
    failed: HashMap<String, Instant>,
    frame: u64,
    waiting: RefCell<HashMap<String, covers::Priority>>,
}

impl<I> Default for ArtworkState<I> {
    fn default() -> Self {
        Self {
            epoch: ArtEpoch::default(),
            album_art: HashMap::new(),
            images: HashMap::new(),
            pixel_scale: Cell::new(1.),
            grid_side: Cell::new(Art::FULL),
            failed: HashMap::new(),
            frame: 1,
            waiting: RefCell::default(),
        }
    }
}

impl<I> ArtworkState<I> {
    #[cfg(feature = "snap")]
    pub fn rendered_frames(&self) -> u64 {
        self.frame
    }
    #[cfg(feature = "snap")]
    pub fn pending(&self, item: &Item) -> bool {
        self.waiting.borrow().contains_key(self.cover_id(item))
    }
    #[cfg(test)]
    pub(super) fn image_count(&self) -> usize {
        self.images.len()
    }
    pub(super) fn grid_side(&self) -> u32 {
        self.grid_side.get()
    }
    pub(super) fn set_album(&mut self, id: String, cover: String) {
        self.failed.remove(&cover);
        self.album_art.insert(id, cover);
    }

    pub(super) fn set_albums(&mut self, map: HashMap<String, String>) {
        self.album_art = map;
        self.failed.clear();
    }

    pub fn failed(&self, it: &Item) -> bool {
        self.failed.contains_key(self.cover_id(it))
    }
    pub fn begin_frame(&mut self) {
        // Rune builds the viewport and its scroll buffer together. Keep all
        // covers used by that render, however many fit in the window.
        self.images
            .retain(|_, hit| hit.last_seen.get() == self.frame);
        self.frame += 1;
        // A scrolled-away request can wait in either queue. Zero cancels it
        // without blocking the window or racing a new request for the same ID.
        for priority in self.waiting.get_mut().values() {
            if priority.load(Ordering::Relaxed) < self.frame.saturating_sub(2) {
                priority.store(0, Ordering::Relaxed);
            }
        }
    }
    pub fn cover_id<'a>(&'a self, item: &'a Item) -> &'a str {
        self.album_art
            .get(&item.album_id)
            .filter(|id| !id.is_empty())
            .map_or(&item.cover, String::as_str)
    }
    pub fn set_layout(&self, scale: f32, tile: f32) {
        self.pixel_scale.set(scale);
        self.grid_side.set(self.side(tile - 2. * CONTENT_INSET));
    }

    pub fn side(&self, edge: f32) -> u32 {
        // Keep list thumbnails cheap. Round cards up in steps so a small
        // resize doesn't require decoding the entire grid again.
        if edge <= 60. {
            return Art::THUMBNAIL;
        }
        let pixels = edge * self.pixel_scale.get();
        [Art::THUMBNAIL, 160, 200, 256, 320]
            .into_iter()
            .find(|&side| side as f32 >= pixels)
            .unwrap_or(Art::FULL)
    }

    pub fn key(&self, item: &Item, side: u32) -> Option<Art> {
        let id = self.cover_id(item);
        (!id.is_empty()).then(|| Art {
            epoch: self.epoch,
            id: id.into(),
            side,
        })
    }

    pub(super) fn get(
        &self,
        item: &Item,
        side: u32,
        request: impl FnOnce(Art, covers::Priority),
    ) -> Option<&I> {
        let id = self.cover_id(item);
        if id.is_empty() {
            return None;
        }
        let found = self.images.get(id);
        if let Some(hit) = found {
            hit.last_seen.set(self.frame);
            if hit.side >= side && Instant::now() < hit.expires {
                return Some(&hit.image);
            }
        }
        let mut waiting = self.waiting.borrow_mut();
        if let Some(priority) = waiting.get(id) {
            priority.store(self.frame, Ordering::Relaxed);
        } else if self
            .failed
            .get(id)
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
        {
            let priority = covers::Priority::default();
            priority.store(self.frame, Ordering::Relaxed);
            waiting.insert(id.into(), priority.clone());
            let key = Art {
                epoch: self.epoch,
                id: id.into(),
                side: found.map_or(side, |hit| side.max(hit.side)),
            };
            request(key, priority);
        }
        found.map(|hit| &hit.image)
    }

    pub(super) fn skipped(&mut self, key: Art) {
        if key.epoch == self.epoch {
            self.waiting.get_mut().remove(&key.id);
        }
    }

    pub(super) fn receive(
        &mut self,
        key: Art,
        image: Option<RgbaImage>,
        remaining: Duration,
        make: impl FnOnce(RgbaImage) -> I,
    ) -> Option<I> {
        if key.epoch != self.epoch {
            return None;
        }
        // An expired disk hit is followed by a network result for the same request.
        if !remaining.is_zero() {
            self.waiting.get_mut().remove(&key.id);
        }
        let Some(image) = image else {
            self.failed.insert(key.id, Instant::now());
            return None;
        };
        self.failed.remove(&key.id);
        self.images
            .insert(
                key.id,
                Cached {
                    side: key.side,
                    image: make(image),
                    expires: Instant::now() + remaining,
                    last_seen: self.frame.into(),
                },
            )
            .map(|old| old.image)
    }

    pub(super) fn clear(&mut self) -> Vec<I> {
        self.epoch.0 += 1;
        self.failed.clear();
        for (_, priority) in self.waiting.get_mut().drain() {
            priority.store(0, Ordering::Relaxed);
        }
        self.images.drain().map(|(_, i)| i.image).collect()
    }

    pub(super) fn change_account(&mut self) -> Vec<I> {
        self.album_art.clear();
        self.clear()
    }
}
