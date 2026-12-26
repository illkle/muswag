use super::*;

const SYNC: &[(u32, &str)] = &[
    (0, "Never"),
    (5, "5 min"),
    (15, "15 min"),
    (60, "1 hour"),
    (360, "6 hours"),
    (1440, "1 day"),
    (10080, "1 week"),
];
const PAGES: &[(u32, &str)] = &[
    (0, "Always"),
    (1, "1 min"),
    (5, "5 min"),
    (15, "15 min"),
    (60, "1 hour"),
];

fn options(field: usize) -> &'static [(u32, &'static str)] {
    if field == 0 { SYNC } else { PAGES }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Menu {
    Interval(usize),
    Engine,
}

impl Menu {
    pub(crate) fn anchor(self) -> String {
        match self {
            Self::Interval(field) => format!("interval-{field}"),
            Self::Engine => "engine-actions".into(),
        }
    }
}

fn menu_item(key: impl Into<String>) -> El {
    line()
        .key(key.into())
        .role("menuitem")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .h(31.)
        .px(9.)
        .gap(9.)
        .radius(6.)
        .hover_fill(rgb(SELECT))
        .focus_ring(1., 0., rgb(INK))
}

impl Music {
    pub(super) fn menu_trigger(&self, menu: Menu, title: &str) -> El {
        let open = self.settings_menu == Some(menu);
        secondary(
            line()
                .key(menu.anchor())
                .label(title)
                .role("button")
                .focusable(true)
                .focus_ring(1., 2., rgb(INK))
                .cursor(Cursor::Pointer)
                .radius(7.)
                .h(34.)
                .gap(8.)
                .px(11.)
                .border(1., rgb(if open { QUIET } else { SELECT }))
                .on_press(move |s: &mut Self, tx: &mut Tx| {
                    motion::pointer(tx);
                    s.flush_setting();
                    s.settings_menu = Some(menu);
                    let key = match menu {
                        Menu::Engine => "check".into(),
                        Menu::Interval(i) => match s.preset(i) {
                            Some((n, _)) => format!("preset-{n}"),
                            None => "custom".into(),
                        },
                    };
                    tx.focus(key, false);
                }),
        )
    }

    fn preset(&self, field: usize) -> Option<(u32, &'static str)> {
        if self.custom_intervals[field] {
            return None;
        }
        let minutes = self.fields[field].text.as_str().parse::<u32>().ok()?;
        options(field).iter().copied().find(|&(n, _)| n == minutes)
    }

    pub(super) fn interval(&self, field: usize) -> El {
        let menu = Menu::Interval(field);
        let name = self.m.form.fields[field].0;
        let caret = self.icon(
            CaretDown,
            if self.settings_menu == Some(menu) {
                INK
            } else {
                NAV_INK
            },
        );
        if let Some((_, title)) = self.preset(field) {
            self.menu_trigger(menu, &format!("{name}, {title}"))
                .w(146.)
                .child(label(title, 14., INK).grow(1.))
                .child(caret)
        } else {
            line()
                .gap(6.)
                .child(
                    self.form_input(field, "0", false)
                        .w(if field == 0 { 79. } else { 116. })
                        .h(34.),
                )
                .child(
                    self.menu_trigger(menu, &format!("{name}, custom minutes"))
                        .w(61.)
                        .gap(3.)
                        .px(8.)
                        .child(label("min", 13., INK))
                        .child(caret),
                )
        }
    }

    fn choose_interval(&mut self, field: usize, value: Option<u32>, tx: &mut Tx) {
        motion::pointer(tx);
        self.settings_menu = None;
        self.custom_intervals[field] = value.is_none();
        if let Some(minutes) = value {
            let text = minutes.to_string();
            self.fields[field] = TextEdit::new(&text);
            self.m.apply_setting(field, &text);
            tx.focus(Menu::Interval(field).anchor(), false);
        } else {
            let edit = &mut self.fields[field];
            edit.set_selection(0, edit.text.len());
            tx.focus(format!("field-{field}"), false);
        }
    }

    pub(super) fn settings_popup(&self, menu: Menu) -> El {
        let mut popup = surface(col())
            .key("settings-menu")
            .role("menu")
            .focus_group()
            .anchored(menu.anchor(), rune::Side::Bottom, rune::Align::End, 5.)
            .w(if menu == Menu::Engine { 202. } else { 146. })
            .padding(5.)
            .modal_tx(true, |s: &mut Self, tx| {
                motion::animate(tx);
                s.settings_menu = None;
            })
            .modal_wheel_outside(true);
        match menu {
            Menu::Engine => {
                let item = |key: &str, icon, name: &str, action: A| {
                    menu_item(key)
                        .child(self.icon(icon, NAV_INK))
                        .child(label(name, 14., INK))
                        .on_press(move |s: &mut Self, tx: &mut Tx| s.act(action.clone(), tx))
                };
                popup = popup
                    .child(item(
                        "check",
                        ArrowsClockwise,
                        "Check again",
                        A::Discover(None),
                    ))
                    .child(item("choose", FolderOpen, "Choose mpv…", A::PickEngine));
                if !self.m.prefs.mpv_path.is_empty() {
                    popup = popup.child(item(
                        "reset",
                        ArrowCounterClockwise,
                        "Detect automatically",
                        A::Discover(Some(String::new())),
                    ));
                }
            }
            Menu::Interval(i) => {
                let selected = self.preset(i).map(|p| p.0);
                let option = |key: String, title: &str, value: Option<u32>| {
                    let on = selected == value;
                    menu_item(key)
                        .a11y_selected(on)
                        .child(label(title, 14., INK).grow(1.))
                        .child(if on { self.icon(Check, INK) } else { el() })
                        .on_press(move |s: &mut Self, tx: &mut Tx| s.choose_interval(i, value, tx))
                };
                for &(n, title) in options(i) {
                    popup = popup.child(option(format!("preset-{n}"), title, Some(n)));
                }
                popup = popup
                    .child(divider())
                    .child(option("custom".into(), "Custom…", None));
            }
        }
        popup
    }
}
