use crate::View;
use muswag_library::Record;

#[derive(Default, Clone, Debug)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: String,
    pub artist_id: String,
    pub credits: Vec<(String, String)>,
    pub cover: String,
    pub portrait: bool,
    pub own_albums: usize,
    pub unavailable: bool,
    pub release_info: String,
    pub hide_credit: bool,
    pub time: String,
    pub key: u64,
    pub year: String,
    pub track: Option<usize>,
    pub seconds: f64,
}
pub fn time(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "-".into();
    }
    let t = seconds as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}
impl From<Record> for Item {
    fn from(r: Record) -> Self {
        Self {
            id: r.id,
            title: r.title,
            artist: r.artist,
            album: r.album,
            album_id: r.album_id,
            artist_id: r.artist_id,
            credits: r
                .credits
                .into_iter()
                .zip(r.credit_names)
                .filter(|(_, name)| !name.is_empty())
                .collect(),
            cover: r.cover,
            time: if r.duration > 0. {
                time(r.duration)
            } else {
                "-".into()
            },
            seconds: r.duration,
            year: r.release.chars().take(4).collect(),
            track: r.track,
            ..Default::default()
        }
    }
}
impl Item {
    pub fn discography(&self, favorites: bool) -> View {
        View::Discography {
            id: self.id.clone(),
            name: self.title.clone(),
            favorites,
        }
    }

    pub(super) fn portrait(r: Record) -> Self {
        Self {
            portrait: true,
            ..Self::from(r)
        }
    }
    pub fn caption(&self) -> String {
        [self.artist.as_str(), self.year.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" • ")
    }
    pub fn initial(&self) -> String {
        let name = if self.album.is_empty() {
            &self.title
        } else {
            &self.album
        };
        name.trim()
            .chars()
            .next()
            .unwrap_or('♪')
            .to_uppercase()
            .collect()
    }
}
