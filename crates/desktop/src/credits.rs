use super::*;
use std::time::Duration;

// Leave time to cross the gap between the count and the list.
const CLOSE_DELAY: Duration = Duration::from_millis(150);
const SEPARATOR: &str = ", ";

pub(super) fn row_credits(it: &Item, size: f32, color: u32, source: Credits) -> El {
    credit_line(it, size, color, source, true)
}

pub(super) fn player_credits(it: &Item, width: f32) -> El {
    const SIZE: f32 = 13.;
    let show_pair = match it.credits.as_slice() {
        [(_, first), (_, second)] => {
            let font = TextStyle::new(SIZE, 400.);
            let measure = |s: &str| rune::text::measure(s, &[], font, None).0;
            measure(first) + measure(SEPARATOR) + measure(second) <= width
        }
        _ => false,
    };
    credit_line(it, SIZE, DIM, Credits::Player(it.key), show_pair)
}

fn credit_line(it: &Item, size: f32, color: u32, source: Credits, show_pair: bool) -> El {
    let mut row = line().min_w(0.);
    if it.credits.is_empty() {
        return row.child(
            link(&it.artist, &it.artist_id, true, size, color)
                .key(format!("artist-0-{}", it.artist_id)),
        );
    }
    let artist = |i: usize| {
        let (id, name) = &it.credits[i];
        link(name, id, true, size, color).key(format!("artist-{i}-{id}"))
    };
    row = row.child(artist(0));
    match it.credits.len() {
        1 => row,
        2 if show_pair => row
            .child(label(SEPARATOR, size, color).key("comma-1"))
            .child(artist(1)),
        _ => row.child(source.trigger(&it.credits, size, color)),
    }
}

// Anchor by occurrence, not song ID. A track can be on screen in several places at once.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Credits {
    Row(usize),
    Home(usize, usize),
    Detail,
    Player(u64),
    QueueNow(u64),
    Queue(usize, u64),
}

impl Credits {
    pub(super) fn anchor(self) -> String {
        match self {
            Self::Row(i) => format!("more-artists-row-{i}"),
            Self::Home(list, i) => format!("more-artists-home-{list}-{i}"),
            Self::Detail => "more-artists-detail".into(),
            Self::Player(_) => "more-artists-player".into(),
            Self::QueueNow(_) => "more-artists-now".into(),
            Self::Queue(i, _) => format!("more-artists-queue-{i}"),
        }
    }

    // A transport update can replace a track without remounting its button.
    // The occurrence key also distinguishes repeated plays of the same song.
    pub(super) fn current(self, m: &Model<Pixels>) -> bool {
        match self {
            Self::Player(key) | Self::QueueNow(key) => {
                m.now.as_ref().is_some_and(|it| it.key == key)
            }
            Self::Queue(i, key) => m.queue_keys.get(i) == Some(&key),
            _ => true,
        }
    }

    fn dismiss(self, s: &mut Music, tx: &mut Tx) {
        if s.credit_menu == Some(self)
            && !tx.is_hovered("credit-menu")
            && !tx.is_hovered(&self.anchor())
            && !tx.focus_within("credit-menu")
        {
            s.credit_menu = None;
            tx.instant();
        }
    }

    fn trigger(self, credits: &[(String, String)], size: f32, color: u32) -> El {
        let total = credits.len();
        let first = credits.iter().position(|(id, _)| !id.is_empty());
        line()
            .key(self.anchor())
            .role("button")
            .focusable(true)
            .press_on_return()
            .label(format!("Show all {total} artists"))
            .cursor(Cursor::Pointer)
            .radius(4.)
            .hover_fill(rgb(SELECT))
            .px(4.)
            .child(weight(format!("+{}", total - 1), size, color, 550.))
            .hover_delays(Duration::ZERO, CLOSE_DELAY)
            .on_hover_change(move |s: &mut Music, over, tx| {
                if over {
                    s.credit_menu = Some(self);
                    tx.instant();
                } else {
                    self.dismiss(s, tx);
                }
            })
            .on_press(move |s: &mut Music, tx: &mut Tx| {
                tx.instant();
                s.credit_menu = Some(self);
                if tx.focus_visible()
                    && let Some(i) = first
                {
                    tx.focus(format!("credit-option-{i}"), true);
                }
            })
            // Virtual lists keep offscreen rows mounted. A clamped popup can
            // stay under the pointer even after its trigger has scrolled away.
            .on_visible(move |s: &mut Music, visible, tx| {
                if !visible && s.credit_menu == Some(self) {
                    s.credit_menu = None;
                    tx.instant();
                }
            })
            .on_unmount(move |s: &mut Music, _| {
                if s.credit_menu == Some(self) {
                    s.credit_menu = None;
                }
            })
    }

    pub(super) fn menu(self, s: &Music) -> Option<El> {
        let m = &s.m;
        if !self.current(m) {
            return None;
        }
        let item = match self {
            Self::Row(i) => m.item(i),
            Self::Home(list, i) => m.home[list].get(i),
            Self::Detail => m.detail.as_ref(),
            Self::Player(_) | Self::QueueNow(_) => m.now.as_ref(),
            Self::Queue(i, _) => m.queue_item(i),
        }?;
        if item.credits.len() < 2 {
            return None;
        }
        let mut list = col()
            .key("credit-scroll")
            .min_h(0.)
            .shrink()
            .scroll(ScrollSpec::default());
        for (i, (id, name)) in item.credits.iter().enumerate() {
            let option = line()
                .key(format!("credit-option-{i}"))
                .px(10.)
                .py(6.)
                .min_h(32.)
                .child(
                    panel::prose(name, 14., INK)
                        .wrap_anywhere()
                        .grow(1.)
                        .min_w(0.),
                );
            list = list.child(if id.is_empty() {
                option
            } else {
                click_artist(option, id, name)
            });
        }
        Some(
            surface(col())
                .key("credit-menu")
                .anchored_fit(self.anchor(), rune::Side::Bottom, rune::Align::Center, 3.)
                .role("menu")
                .label("Artists")
                .focus_group()
                .w(286.)
                .max_h(420.)
                .padding(5.)
                .on_press(|_: &mut Music| {})
                .hover_delays(Duration::ZERO, CLOSE_DELAY)
                .on_hover_change(move |s: &mut Music, over, tx| {
                    if !over {
                        self.dismiss(s, tx)
                    }
                })
                .on_focus_within_change(move |s: &mut Music, focused, tx| {
                    if !focused {
                        self.dismiss(s, tx)
                    }
                })
                .child(list.scroll_bar_styled(bar_style())),
        )
    }
}

fn click_artist(node: El, id: &str, name: &str) -> El {
    button_action(
        node.radius(6.).hover_fill(rgb(SELECT)).label(name),
        A::Open(View::Artist {
            id: id.into(),
            name: name.into(),
        }),
    )
    .role("menuitem")
    .press_on_return()
}
