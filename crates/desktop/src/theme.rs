//! Translate the semantic colors used by the single Rune window and its icon atlas.
use muswag::*;
use std::cell::Cell;
pub const PRIMARY_HOVER: u32 = 0xbcbcbc;
pub const PRIMARY_PRESS: u32 = 0xa8a8a8;
pub const DANGER: u32 = 0xff8585;
pub const ROW_TEXT: u32 = 0xe2e2e2;
pub const DESCRIPTION: u32 = 0xb2b2b2;
pub const FIELD: u32 = 0x232323;
thread_local! {static LIGHT:Cell<bool>=const{Cell::new(false)};}
pub fn update(theme: Theme, system_dark: bool) {
    let light = match theme {
        Theme::System => !system_dark,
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
        SIDE => 0xfafafa,
        PANEL => 0xffffff,
        HOVER => 0xf4f4f4,
        SELECT => 0xededed,
        INK => 0x0a0a0a,
        ROW_TEXT => 0x323232,
        DESCRIPTION => 0x585858,
        DIM => 0x656565,
        NAV_INK => 0x353535,
        QUIET => 0x696969,
        ACCENT => 0x477800,
        PRIMARY => 0x171717,
        PRIMARY_HOVER => 0x454545,
        PRIMARY_PRESS => 0x595959,
        DANGER => 0xb71a24,
        FIELD => 0xffffff,
        BORDER | 0x1e1e1e => 0xe5e5e5,
        TRACK => 0xe1e1e1,
        0x454545 => 0xc3c3c3,
        0xffaaaa => 0xaf1824,
        other => other,
    }
}
pub fn rgb(c: u32) -> rune::Color {
    rune::Color::srgb(color(c))
}
