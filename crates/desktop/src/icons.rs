//! Iconoteka alpha masks in enum order. See icons/generate.py and icons/LICENSE.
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
    HouseFill,
    Minus,
}

pub struct Icons<I> {
    sheet: RgbaImage,
    cache: std::cell::RefCell<std::collections::HashMap<(Icon, u32), I>>,
    make: fn(RgbaImage) -> I,
}
impl<I: Clone> Icons<I> {
    pub fn new(make: fn(RgbaImage) -> I) -> Self {
        Self {
            sheet: image::load_from_memory(include_bytes!("../icons/iconoteka.png"))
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
                let side = self.sheet.height();
                let mut cell =
                    image::imageops::crop_imm(&self.sheet, icon as u32 * side, 0, side, side)
                        .to_image();
                for p in cell.pixels_mut() {
                    p.0[..3].copy_from_slice(&color.to_be_bytes()[1..]);
                }
                (self.make)(cell)
            })
            .clone()
    }
}

#[test]
fn active_icons_are_distinct_from_their_outlines() {
    use Icon::*;
    let icons = Icons::new(std::convert::identity);
    for (normal, active) in [
        (House, HouseFill),
        (VinylRecord, VinylRecordFill),
        (MicrophoneStage, MicrophoneStageFill),
        (MusicNotes, MusicNotesFill),
        (Playlist, PlaylistFill),
        (Queue, QueueFill),
        (Heart, HeartFill),
    ] {
        let coverage = |icon| {
            icons
                .get(icon, 0)
                .pixels()
                .map(|p| u32::from(p[3]))
                .sum::<u32>()
        };
        assert!(coverage(active) > coverage(normal), "{active:?}");
    }
}
