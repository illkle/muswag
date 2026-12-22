//! Material's Celebi + Score pipeline, as used by the Electron player.
//! Any view can request a palette from the shared artwork cache.
use super::*;
use material_colors::{
    color::Rgb,
    hct::Hct,
    quantize::{Quantizer, QuantizerCelebi},
    score::Score,
};
use std::collections::VecDeque;

/// Ranked sRGB colours, packed as 0xRRGGBB. Keep the Material result
/// available separately from the brighter accents used on UI surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Palette {
    pub swatches: [u32; 3],
    pub accents: [u32; 3],
}

pub(super) const NEUTRAL: Palette = Palette {
    swatches: [0xababab, 0x777777, 0xd5d5d5],
    accents: [0xababab, 0x777777, 0xd5d5d5],
};

fn extract(width: u32, height: u32, bytes: &[u8]) -> Palette {
    let Some(image) = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, bytes)
    else {
        return NEUTRAL;
    };
    let small;
    let bytes = if width.max(height) > 128 {
        // Sample actual pixels so transparent edges and neighbouring hues
        // cannot create new colours during downsampling.
        small = image::imageops::resize(
            &image,
            width.min(128),
            height.min(128),
            image::imageops::FilterType::Nearest,
        );
        small.as_raw().as_slice()
    } else {
        bytes
    };
    let pixels: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] == 255)
        .map(|p| Rgb::new(p[0], p[1], p[2]))
        .collect();
    if pixels.is_empty() {
        return NEUTRAL;
    }
    let clusters = QuantizerCelebi::quantize(&pixels, 128);
    let colors = Score::score(
        &clusters.color_to_count,
        Some(3),
        Some(Rgb::default()),
        Some(true),
    );
    if colors[0] == Rgb::default() {
        return NEUTRAL;
    }
    // Preserve the chosen hues. If there are fewer than three, vary the
    // tone of an existing hue instead of supplying an unrelated colour.
    let accents = std::array::from_fn(|i| {
        let c = Hct::new(colors[i % colors.len()]);
        let tone = if i < colors.len() {
            c.get_tone().clamp(48., 72.)
        } else {
            [60., 74., 42.][i]
        };
        Rgb::from(Hct::from(c.get_hue(), c.get_chroma().max(28.), tone)).as_u32()
    });
    let mut swatches = accents;
    for (slot, color) in swatches.iter_mut().zip(colors) {
        *slot = color.as_u32();
    }
    Palette { swatches, accents }
}

#[derive(Default)]
pub(super) struct Palettes {
    ready: VecDeque<(Art, Palette)>,
    pending: HashMap<Art, bool>,
    jobs: Option<async_channel::Sender<(Art, Pixels)>>,
}

impl Palettes {
    pub(super) fn invalidate(&mut self, key: &Art) {
        let key = key.thumbnail();
        self.ready.retain(|(k, _)| *k != key);
        if let Some(valid) = self.pending.get_mut(&key) {
            *valid = false;
        }
    }

    fn insert(&mut self, key: Art, colors: Palette) {
        if self.pending.remove(&key) != Some(true) {
            return;
        }
        self.ready.push_front((key, colors));
        self.ready.truncate(64);
    }

    fn worker(handle: rune::AppHandle<Music>) -> async_channel::Sender<(Art, Pixels)> {
        let (send, receive) = async_channel::bounded::<(Art, Pixels)>(16);
        std::thread::spawn(move || {
            while let Ok((key, pixels)) = receive.recv_blocking() {
                let colors = pixels.with_rgba(extract).unwrap_or(NEUTRAL);
                handle.update(move |s, tx| {
                    tx.instant();
                    s.palettes.get_mut().insert(key, colors);
                    s.revision += 1;
                });
            }
        });
        send
    }
}

impl Music {
    /// The key includes the server session. A late result for another
    /// cover can populate its own cache entry but cannot recolour this one.
    pub(super) fn palette(&self, item: &Item) -> Palette {
        let Some(key) = self.m.art_key(item, false) else {
            return NEUTRAL;
        };
        let mut palettes = self.palettes.borrow_mut();
        if let Some((_, colors)) = palettes.ready.iter().find(|(k, _)| *k == key) {
            return *colors;
        }
        if !palettes.pending.contains_key(&key)
            && let Some(image) = self.m.artwork(item, false)
        {
            let jobs = palettes
                .jobs
                .get_or_insert_with(|| Palettes::worker(self.handle.clone()));
            if jobs.try_send((key.clone(), image.clone())).is_ok() {
                palettes.pending.insert(key, true);
            }
        }
        NEUTRAL
    }

    pub(super) fn playing_palette(&self) -> Palette {
        self.m
            .now
            .as_ref()
            .map_or(NEUTRAL, |item| self.palette(item))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn palette(parts: &[([u8; 4], usize)]) -> Palette {
        let bytes: Vec<_> = parts
            .iter()
            .flat_map(|(p, n)| std::iter::repeat_n(*p, *n))
            .flatten()
            .collect();
        extract(100, 100, &bytes)
    }

    #[test]
    fn large_monochrome_art_and_transparent_edges_stay_neutral() {
        let image = RgbaImage::from_fn(360, 240, |x, y| {
            let grey = (x + y) as u8;
            if x < 30 {
                image::Rgba([54, 250, 30, 0])
            } else {
                image::Rgba([grey, grey, grey, 255])
            }
        });
        assert_eq!(extract(image.width(), image.height(), &image), NEUTRAL);
    }

    #[test]
    fn material_ignores_transparency_and_greys_and_keeps_distinct_hues() {
        let grey = [120, 120, 120, 255];
        let red = [210, 34, 32, 255];
        let blue = [33, 69, 219, 255];
        let green = [19, 165, 68, 255];
        assert_eq!(palette(&[([190, 0, 0, 0], 10000)]), NEUTRAL);
        assert_eq!(palette(&[(grey, 9990), (red, 10)]), NEUTRAL);
        let warm = palette(&[(grey, 7000), (red, 3000)]);
        assert_eq!(warm.swatches[0], 0xd22220);
        assert!(
            warm.accents
                .map(Rgb::from_u32)
                .iter()
                .all(|c| c.red > c.green && c.red > c.blue)
        );
        let mix = palette(&[(red, 5000), (green, 3000), (blue, 2000)])
            .accents
            .map(Rgb::from_u32);
        assert!(mix.iter().any(|c| c.green > c.red && c.green > c.blue));
        assert!(mix.iter().any(|c| c.blue > c.red && c.blue > c.green));
        assert!(mix.iter().any(|c| c.red > c.green && c.red > c.blue));
    }
}
