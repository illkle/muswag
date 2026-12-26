use crate::{Action as A, Icon::*, *};

impl<I> Model<I> {
    pub fn nav_items(&self) -> [(Icon, &'static str, bool, A); 4] {
        let link = |kind, icon, active_icon, name| {
            let on = self
                .view
                .library_filter()
                .is_some_and(|(section, filtered)| {
                    section == kind && (!filtered || !self.prefs.favorite_link(kind))
                });
            (
                if on { active_icon } else { icon },
                name,
                on,
                A::Open(self.library_view(kind, false)),
            )
        };
        let home = self.view == View::Home;
        [
            (
                if home { HouseFill } else { House },
                "Home",
                home,
                A::Open(View::Home),
            ),
            link(Media::Album, VinylRecord, VinylRecordFill, "Albums"),
            link(
                Media::Artist,
                MicrophoneStage,
                MicrophoneStageFill,
                "Artists",
            ),
            link(Media::Song, MusicNotes, MusicNotesFill, "Songs"),
        ]
    }
    pub fn sort_icon(&self, field: SongField) -> Option<Icon> {
        match &self.view {
            View::Songs(SongList::All(sort) | SongList::Favorites(sort)) if sort.field == field => {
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
            (Shuffle, if self.shuffle { INK } else { DIM }, A::Shuffle),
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
