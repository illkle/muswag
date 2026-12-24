use crate::{Action as A, Icon::*, *};

impl<I> Model<I> {
    pub fn nav_items(&self) -> [(Icon, &'static str, bool, A); 5] {
        let albums = self.view == View::Albums;
        let artists = matches!(self.view, View::Artists | View::Discography { .. });
        let songs = matches!(self.view, View::Songs(_));
        [
            (House, "Home", self.view == View::Home, A::Open(View::Home)),
            (
                Heart,
                "Favorites",
                matches!(self.view, View::Favorites(_)),
                A::Open(View::Favorites(Media::Song)),
            ),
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
    pub fn sort_icon(&self, field: SongField) -> Option<Icon> {
        match &self.view {
            View::Songs(sort) if sort.field == field => {
                Some(if sort.descending { CaretDown } else { CaretUp })
            }
            _ => None,
        }
    }
    pub fn album_control(&self) -> (&'static str, Icon) {
        let order = self.prefs.album_order;
        (
            match order {
                AlbumOrder::Added => "Recently added",
                AlbumOrder::Artist | AlbumOrder::ArtistDesc => "Artist",
                AlbumOrder::Year | AlbumOrder::YearDesc => "Year",
            },
            if matches!(
                order,
                AlbumOrder::YearDesc | AlbumOrder::ArtistDesc | AlbumOrder::Added
            ) {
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
                if self.upcoming.is_empty() { QUIET } else { INK },
                A::Next,
            ),
        ]
    }
}
