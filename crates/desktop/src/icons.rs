//! Phosphor artwork from the desktop app. The 2x alpha mask cells follow enum order.
//! See icons/LICENSE for attribution.
use crate::RgbaImage;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    VinylRecord,
    MicrophoneStage,
    MusicNotes,
    Playlist,
    ArrowsClockwise,
    Plus,
    HardDrives,
    CaretUpDown,
    MagnifyingGlass,
    Shuffle,
    Queue,
    SlidersHorizontal,
    ArrowDown,
    ArrowUp,
    CaretUp,
    CaretDown,
    X,
    VinylRecordFill,
    MicrophoneStageFill,
    MusicNotesFill,
    PlaylistFill,
    CaretLeftFill,
    CaretRightFill,
    PlayFill,
    PauseFill,
    SkipBackFill,
    SkipForwardFill,
    SpeakerHighFill,
    SpeakerLowFill,
    SpeakerXFill,
    QueueFill,
    GearSix,
    Waveform,
    SignOut,
    CircleHalf,
    Package,
    Sun,
    Laptop,
    Moon,
    FolderOpen,
    WarningCircle,
    CheckCircle,
    Copy,
    ArrowSquareOut,
    ArrowCounterClockwise,
    PencilSimple,
    Trash,
    Check,
    Heart,
    HeartFill,
    House,
}

pub struct Icons<I> {
    sheet: RgbaImage,
    cache: std::cell::RefCell<std::collections::HashMap<(Icon, u32), I>>,
    make: fn(RgbaImage) -> I,
}
impl<I: Clone> Icons<I> {
    pub fn new(make: fn(RgbaImage) -> I) -> Self {
        Self {
            sheet: image::load_from_memory(include_bytes!("../icons/phosphor.png"))
                .unwrap()
                .into_rgba8(),
            cache: Default::default(),
            make,
        }
    }
    pub fn get(&self, icon: Icon, color: u32) -> I {
        self.cache
            .borrow_mut()
            .entry((icon, color))
            .or_insert_with(|| {
                let mut cell = match icon {
                    Icon::House | Icon::Heart | Icon::HeartFill => personal_icon(icon),
                    _ => image::imageops::crop_imm(&self.sheet, icon as u32 * 32, 0, 32, 32)
                        .to_image(),
                };
                for p in cell.pixels_mut() {
                    p.0[..3].copy_from_slice(&color.to_be_bytes()[1..]);
                }
                (self.make)(cell)
            })
            .clone()
    }
}

// Draw the additional 2x masks with subpixel coverage, leaving the atlas intact.
fn personal_icon(icon: Icon) -> RgbaImage {
    let shape = |x: f32, y: f32| {
        let x = x.abs();
        if icon == Icon::House {
            let outer = x <= 12. && y >= x - 13. && y <= 12.;
            return outer
                && (y < x - 10. || x >= 9.5 || y >= 9.5 || (y >= 0. && x <= 5.))
                && !(x < 2.5 && y > 2.5);
        }
        let edge = if y < x - 10. {
            ((x - 6.).powi(2) + (y + 4.).powi(2)).sqrt() - 7.5
        } else {
            (x + y - 12.61) / std::f32::consts::SQRT_2
        };
        edge <= 0. && (icon == Icon::HeartFill || edge >= -2.5)
    };
    RgbaImage::from_fn(32, 32, |x, y| {
        let hits = (0..16)
            .filter(|i| {
                shape(
                    x as f32 - 15.875 + (i % 4) as f32 / 4.,
                    y as f32 - 15.875 + (i / 4) as f32 / 4.,
                )
            })
            .count();
        image::Rgba([255, 255, 255, (hits * 255 / 16) as u8])
    })
}
