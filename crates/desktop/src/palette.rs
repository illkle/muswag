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

impl Palette {
    // Keep the original ranking intact. Only the decorative surfaces skip
    // green hues, including lime covers that used to match the old accent.
    fn for_display(mut self) -> Self {
        let allowed = |c: &u32| {
            let rgb = Rgb::from_u32(*c);
            rgb.green <= rgb.red.max(rgb.blue)
        };
        let Some(fallback) = self.accents.iter().find(|c| allowed(c)).copied() else {
            return NEUTRAL;
        };
        for color in &mut self.accents {
            if !allowed(color) {
                *color = fallback;
            }
        }
        self
    }

    // Shuffle uses the primary accent. Keep Play in the same palette, using
    // another swatch or a different tone if the cover has just one hue.
    pub(super) fn for_play(mut self) -> Self {
        let [first, second, _] = self.accents;
        let next = if first == second || self == NEUTRAL {
            2
        } else {
            1
        };
        self.accents.swap(0, next);
        if self.accents[0] == first {
            // Removing green swatches can leave just one usable colour.
            let rgb = Rgb::from_u32(first);
            let lift = |v: u8| v + (255 - v) / 4;
            self.accents[0] = Rgb::new(lift(rgb.red), lift(rgb.green), lift(rgb.blue)).as_u32();
        }
        self
    }

    /// Two related stops with enough contrast for a dark glyph in dark mode
    /// and a white one in light mode. Bound luminance in linear light so the
    /// same contrast holds between stops as well as at the ends.
    pub(super) fn button_colors(self, light: bool) -> [Color; 2] {
        let [first, second, _] = self.accents.map(Color::srgb);
        // Mixing gold with cyan can introduce a green stripe even when
        // the two swatches have already passed the green hue filter.
        let edge = if (first.r > first.b) == (second.r > second.b) {
            first.mix(second, 0.65)
        } else {
            first
        };
        if light {
            let shade = |c: Color, limit: f32| c.brightness(limit / c.luminance().max(limit));
            [shade(edge, 0.145), shade(first, 0.078)]
        } else {
            let brighten = |c: Color, amount: f32| {
                let min = (0.27 - c.luminance()) / (1. - c.luminance()).max(0.01);
                c.mix(Color::WHITE, amount.max(min))
            };
            [brighten(edge, 0.26), brighten(first, 0.065)]
        }
    }
}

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
    /// The key includes the cover cache generation. A late result for another
    /// cover can populate its own cache entry but cannot recolour this one.
    pub(super) fn palette(&self, item: &Item) -> Palette {
        let Some(key) = self.m.art.key(item, Art::THUMBNAIL) else {
            return NEUTRAL;
        };
        let mut palettes = self.palettes.borrow_mut();
        if let Some((_, colors)) = palettes.ready.iter().find(|(k, _)| *k == key) {
            return *colors;
        }
        if !palettes.pending.contains_key(&key)
            && let Some(image) = self.m.artwork(item, Art::THUMBNAIL)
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
            .map_or(NEUTRAL, |item| self.display_palette(item))
    }

    pub(super) fn display_palette(&self, item: &Item) -> Palette {
        self.palette(item).for_display()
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
    fn display_accents_skip_greens_without_changing_covers() {
        let green = palette(&[([62, 187, 29, 255], 10000)]);
        assert_ne!(green, NEUTRAL);
        assert_eq!(green.for_display(), NEUTRAL);
        let mixed = palette(&[([25, 167, 49, 255], 7000), ([231, 82, 42, 255], 3000)]);
        let display = mixed.for_display();
        assert_eq!(display.swatches, mixed.swatches);
        assert!(
            display
                .accents
                .map(Rgb::from_u32)
                .iter()
                .all(|c| c.red > c.green)
        );
    }

    #[test]
    fn play_uses_a_different_allowed_cover_accent_from_shuffle() {
        for (accents, play) in [
            ([0xd83920, 0xe7a352, 0x7358dc], 0xe7a352),
            ([0xd83920, 0x2dad21, 0x7358dc], 0x7358dc),
            ([0x2dad21, 0xd83920, 0x7358dc], 0x7358dc),
            ([0x2dad21; 3], NEUTRAL.accents[2]),
        ] {
            let palette = Palette { accents, ..NEUTRAL }.for_display();
            assert_eq!(palette.for_play().accents[0], play);
            assert_ne!(palette.accents[0], play);
        }
        let single = Palette {
            accents: [0x2dad21, 0x1265d8, 0x44c844],
            ..NEUTRAL
        }
        .for_display();
        let blue = Rgb::from_u32(single.for_play().accents[0]);
        assert!(blue.blue > blue.green && blue.blue > 0xd8);
    }

    #[test]
    fn album_button_gradients_preserve_contrast_and_skip_green_between_swatches() {
        let samples = [
            0xffcb14, 0x20ddff, 0x0000ff, 0xff4626, 0x30ee55, 0x000000, 0xffffff,
        ];
        for first in samples {
            for second in samples {
                let palette = Palette {
                    accents: [first, second, first],
                    ..NEUTRAL
                }
                .for_display();
                for light in [false, true] {
                    let glyph = if light { Color::WHITE } else { Color::srgb(BG) };
                    let [start, end] = palette.button_colors(light);
                    for step in 0..=10 {
                        let stop = start.mix(end, step as f32 / 10.);
                        assert!(stop.g <= stop.r.max(stop.b) + f32::EPSILON);
                        let fg = glyph.luminance() + 0.05;
                        let bg = stop.luminance() + 0.05;
                        assert!(fg.max(bg) / fg.min(bg) >= 4.5, "{stop:?}");
                    }
                }
            }
        }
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
