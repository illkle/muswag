//! Translate the semantic colors used by the single Rune window and its icon atlas.
use muswag::*;
use std::cell::Cell;
pub const PRIMARY_HOVER: u32 = 0xdadada;
pub const PRIMARY_PRESS: u32 = 0xbdbdbd;
pub const DANGER: u32 = 0xff8585;
pub const ROW_TEXT: u32 = 0xe3e3e6;
pub const DESCRIPTION: u32 = 0xb5b5bc;
pub const SCROLLBAR: u32 = 0x56565d;
pub const FIELD: u32 = 0x0e0e0f;
pub const SEARCH: u32 = 0x1d1d1f;
pub const FILTER: u32 = 0x19191b;
pub const THUMB: u32 = 0x3a3a3d;
pub const SURFACE: u32 = 0x141415;
pub const OUTLINE: u32 = 0x343436;
thread_local! {static LIGHT:Cell<bool>=const{Cell::new(false)};}
pub fn update(theme: Theme, system_dark: bool) {
    let light = match theme {
        Theme::System => !system_dark,
        Theme::Light => true,
        Theme::Dark => false,
    };
    LIGHT.set(light);
}
pub fn light() -> bool {
    LIGHT.get()
}
pub fn color(c: u32) -> u32 {
    if !LIGHT.get() {
        return c;
    }
    match c {
        BG => 0xffffff,
        SIDE => 0xf6f6f7,
        PANEL => 0xffffff,
        HOVER => 0xf3f3f5,
        SELECT => 0xe7e7eb,
        INK => 0x141416,
        ROW_TEXT => 0x303035,
        DESCRIPTION => 0x55555d,
        DIM => 0x606068,
        NAV_INK => 0x353539,
        QUIET => 0x6a6a72,
        PRIMARY => 0x171717,
        PRIMARY_HOVER => 0x454545,
        PRIMARY_PRESS => 0x595959,
        DANGER => 0xb71a24,
        FIELD => 0xf9f9fa,
        SEARCH => 0xf3f3f5,
        FILTER => 0xededf0,
        THUMB | SURFACE => 0xffffff,
        OUTLINE => 0xdcdcdf,
        BORDER => 0xe6e6e9,
        TRACK => 0xd3d3d8,
        SCROLLBAR => 0xc3c3c3,
        other => other,
    }
}
pub fn rgb(c: u32) -> rune::Color {
    rune::Color::srgb(color(c))
}
