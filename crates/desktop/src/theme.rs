//! Translate the semantic colors used by the single GPUI window and its icon atlas.
use muswag::*;
use std::cell::Cell;
thread_local! {static LIGHT:Cell<bool>=const{Cell::new(false)};}
pub fn update(theme: Theme, appearance: gpui::WindowAppearance) {
    let light = match theme {
        Theme::System => matches!(
            appearance,
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        ),
        Theme::Light => true,
        Theme::Dark => false,
    };
    LIGHT.set(light);
}
pub fn color(c: u32) -> u32 {
    if !LIGHT.get() {
        return c;
    }
    match c {
        BG => 0xffffff,
        SIDE => 0xf7f7f7,
        PANEL => 0xeeeeee,
        HOVER => 0xf4f4f4,
        SELECT => 0xe3e3e3,
        INK => 0x0a0a0a,
        DIM => 0x525252,
        NAV_INK => 0x353535,
        QUIET => 0x696969,
        ACCENT => 0x477800,
        PRIMARY => 0x171717,
        BORDER | 0x1e1e1e => 0xdadada,
        0x454545 => 0xbfbfbf,
        TRACK => 0xcccccc,
        0xffaaaa => 0xaf1824,
        other => other,
    }
}
pub fn rgb(c: u32) -> gpui::Rgba {
    gpui::rgb(color(c))
}
