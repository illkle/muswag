//! Playback ticks update the transport without rebuilding visible tracks,
//! playlists or queue rows. Full model changes invalidate all three panes.
use super::*;

#[derive(Clone, Copy)]
enum Kind {
    Library,
    Sidebar,
    Queue,
    Player,
}
struct Pane {
    owner: gpui::WeakEntity<Music>,
    kind: Kind,
}
impl Render for Pane {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner
            .update(cx, |s, cx| {
                let l = s.m.layout(logical(w.viewport_size().width));
                match self.kind {
                    Kind::Sidebar => s.sidebar(cx).h_full().into_any_element(),
                    Kind::Library => s.library(w, cx, l).size_full().into_any_element(),
                    Kind::Queue => s.queue(w, cx).h_full().into_any_element(),
                    Kind::Player => s.player(cx, l).into_any_element(),
                }
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}
pub(super) struct Panes {
    library: gpui::Entity<Pane>,
    sidebar: gpui::Entity<Pane>,
    queue: gpui::Entity<Pane>,
    player: gpui::Entity<Pane>,
}
impl Panes {
    pub fn new(cx: &mut Ctx) -> Self {
        let music = cx.entity();
        let mut pane = |kind| {
            cx.new(|cx| {
                if !matches!(kind, Kind::Player) {
                    cx.observe(&music, |_, _, cx| cx.notify()).detach();
                }
                Pane {
                    owner: music.downgrade(),
                    kind,
                }
            })
        };
        Self {
            library: pane(Kind::Library),
            sidebar: pane(Kind::Sidebar),
            queue: pane(Kind::Queue),
            player: pane(Kind::Player),
        }
    }
    pub fn tick(&self, cx: &mut Ctx) {
        self.player.update(cx, |_, cx| cx.notify());
    }
    pub fn sidebar(&self) -> impl IntoElement {
        self.sidebar.clone().cached(
            gpui::StyleRefinement::default()
                .w(px(NAV))
                .h_full()
                .flex_shrink_0(),
        )
    }
    pub fn library(&self) -> impl IntoElement {
        self.library
            .clone()
            .cached(gpui::StyleRefinement::default().size_full())
    }
    pub fn queue(&self) -> impl IntoElement {
        self.queue.clone().cached(
            gpui::StyleRefinement::default()
                .w(px(QUEUE))
                .h_full()
                .flex_shrink_0(),
        )
    }
    pub fn player(&self) -> impl IntoElement {
        self.player.clone()
    }
}
