use crate::View;
use muswag_library::Record;

#[derive(Default, Clone, Debug)]
pub struct Item {
    pub search_kind: Option<muswag_library::Kind>,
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
    /// Local calendar date of the effective song favorite, in YYYY-MM-DD form.
    pub date_added: String,
    pub track: Option<usize>,
    pub seconds: f64,
}
pub(crate) fn song_count(n: usize) -> String {
    format!("{n} {}", if n == 1 { "song" } else { "songs" })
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
            title: if r.title.trim().is_empty() {
                "Untitled".into()
            } else {
                r.title
            },
            artist: r.artist,
            album: r.album,
            album_id: r.album_id,
            artist_id: r.artist_id,
            credits: r
                .credits
                .into_iter()
                .zip(r.credit_names)
                .filter(|(_, name)| !name.trim().is_empty())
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
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub(crate) fn date_parts(date: &str) -> (&str, Option<&'static str>, Option<u8>) {
    let mut parts = date.split('-');
    let year = parts.next().unwrap_or_default();
    let month = parts
        .next()
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|m| m.checked_sub(1))
        .and_then(|i| MONTHS.get(i).copied());
    let day = parts.next().and_then(|d| d.parse().ok());
    (year, month, day)
}

impl Item {
    pub fn favorite_date(&self, compact: bool) -> String {
        let (year, Some(month), Some(day)) = date_parts(&self.date_added) else {
            return "–".into();
        };
        let month = &month[..3];
        if compact && let Ok(year) = year.parse::<u16>() {
            format!("{month} {day} ’{:02}", year % 100)
        } else {
            format!("{month} {day}, {year}")
        }
    }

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
    pub fn initial(&self) -> Option<String> {
        let name = if self.album.is_empty() {
            &self.title
        } else {
            &self.album
        };
        name.chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect())
    }
}

#[test]
fn display_missing_title_and_song_counts() {
    let item = Item::from(Record {
        title: "  \n".into(),
        ..Record::default()
    });
    assert_eq!(item.title, "Untitled");
    assert_eq!(song_count(0), "0 songs");
    assert_eq!(song_count(1), "1 song");
    assert_eq!(song_count(2), "2 songs");
}
