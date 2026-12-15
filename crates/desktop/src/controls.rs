use crate::{Action as A, Icon::*, *};

impl<I> Model<I> {
    pub fn nav_items(&self) -> [(Icon, &'static str, bool, A); 3] {
        let albums = self.view == View::Albums;
        let artists = matches!(self.view, View::Artists | View::Artist { .. });
        let songs = matches!(self.view, View::Songs(_));
        [
            (
                if albums { VinylRecordFill } else { VinylRecord },
                "Albums",
                albums,
                A::Open(View::Albums),
            ),
            (
                if artists {
                    MicrophoneStageFill
                } else {
                    MicrophoneStage
                },
                "Artists",
                artists,
                A::Open(View::Artists),
            ),
            (
                if songs { MusicNotesFill } else { MusicNotes },
                "Songs",
                songs,
                A::Open(View::songs()),
            ),
        ]
    }
    pub fn sort_icon(&self, field: &str) -> Option<Icon> {
        match &self.view {
            View::Songs(sort) if sort == field => Some(CaretUp),
            View::Songs(sort) if sort.strip_suffix("-desc") == Some(field) => Some(CaretDown),
            _ => None,
        }
    }
    pub fn album_control(&self) -> (&'static str, Icon) {
        let order = self.prefs.album_order.as_str();
        (
            match order {
                "added" => "Recently added",
                "artist" | "artist-desc" => "Artist",
                _ => "Year",
            },
            if order.ends_with("-desc") || order == "added" {
                ArrowDown
            } else {
                ArrowUp
            },
        )
    }
    pub fn transport(&self) -> [(Icon, u32, A); 4] {
        [
            (Shuffle, if self.shuffle { ACCENT } else { INK }, A::Shuffle),
            (SkipBackFill, INK, A::Previous),
            (
                if self.playing { PauseFill } else { PlayFill },
                PANEL,
                A::Toggle,
            ),
            (
                SkipForwardFill,
                if self.upcoming.is_empty() && self.manual.is_empty() {
                    QUIET
                } else {
                    INK
                },
                A::Next,
            ),
        ]
    }
    pub fn queue_sections(&self) -> [(&'static str, &[Item]); 3] {
        [
            ("Now playing", self.now.as_slice()),
            ("Next in queue", &self.manual),
            ("Next from source", &self.upcoming),
        ]
    }
}
