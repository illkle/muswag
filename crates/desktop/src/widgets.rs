use super::*;
use gpui::Focusable;
use gpui::{Entity, KeyDownEvent, MouseButton};
use gpui_kit::base::{
    input::{Input, InputAccessibility, InputEvent, InputState, Textarea, TextareaState},
    slider::{Slider, SliderEvent, SliderIndicator, SliderState, SliderTrack},
};

pub struct Widgets {
    pub search: Entity<InputState>,
    pub(super) fields: Vec<Entity<InputState>>,
    description: Option<Entity<TextareaState>>,
    dialog: Option<Dialog>,
    pub sliders: [Entity<SliderState>; 2],
    pub preview: [Option<f32>; 2],
}

impl Widgets {
    pub fn clear_password(&self, w: &mut Window, cx: &mut Ctx) {
        if let Some(field) = self.fields.get(2) {
            field.update(cx, |v, cx| v.set_value("", w, cx));
        }
    }

    pub fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let search = cx.new(|cx| {
            let mut field = InputState::new(w, cx).placeholder("Search");
            field.set_accessibility(
                InputAccessibility::new(Some(gpui::Role::SearchInput))
                    .with_label(Some("Search music".into())),
            );
            field
        });
        cx.subscribe(&search, |s, field, event: &InputEvent, cx| {
            match event {
                InputEvent::Change => s.m.search_changed(field.read(cx).value().to_string()),
                InputEvent::Focus => s.m.search.focused = true,
                InputEvent::Blur => s.m.search.focused = false,
                _ => return,
            }
            cx.notify();
        })
        .detach();
        let sliders = std::array::from_fn(|i| {
            let slider = cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(1.)
                    .step(if i == 1 { 0.01 } else { 0.0001 })
            });
            cx.subscribe(&slider, move |s, _, e: &SliderEvent, cx| {
                match e {
                    SliderEvent::Change(v) => {
                        s.ui.preview[i] = Some(v.end());
                        if i == 1 {
                            s.m.act(A::Volume(v.end().into()));
                        }
                    }
                    SliderEvent::Release(v) => {
                        // GPUI may draw between mouse down and up before delivering
                        // Change. A playback tick can then overwrite the slider state
                        // carried by Release. Commit the last user input.
                        let value = s.ui.preview[i].take().unwrap_or(v.end());
                        if i == 0 {
                            s.m.act(A::Seek(value.into()));
                            s.m.pos = value as f64 * s.m.duration;
                        } else {
                            s.m.volume = value;
                            s.m.muted = false;
                        }
                    }
                }
                cx.notify()
            })
            .detach();
            slider
        });
        Self {
            search,
            fields: vec![],
            description: None,
            dialog: None,
            sliders,
            preview: [None, None],
        }
    }
}

impl Music {
    pub fn sync_widgets(&mut self, w: &mut Window, cx: &mut Ctx) {
        let m = &self.m;
        let ui = &mut self.ui;
        if ui.dialog != m.dialog {
            ui.dialog = m.dialog;
            ui.fields.clear();
            ui.description = None;
            for (i, (name, initial)) in m.form.fields.iter().enumerate() {
                if i == 1 && matches!(m.dialog, Some(Dialog::Create | Dialog::Edit)) {
                    let description = cx.new(|cx| {
                        let mut field = TextareaState::new(w, cx)
                            .rows(3)
                            .placeholder("Optional")
                            .default_value(initial.clone());
                        field.set_accessibility(
                            InputAccessibility::new(None).with_label(Some((*name).into())),
                        );
                        field
                    });
                    cx.subscribe(&description, |s, field, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change)
                            && s.ui.description.as_ref() == Some(&field)
                            && let Some((_, value)) = s.m.form.fields.get_mut(1)
                        {
                            *value = field.read(cx).value().to_string();
                        }
                    })
                    .detach();
                    ui.description = Some(description);
                    continue;
                }
                let field = cx.new(|cx| {
                    let secret = i == 2 && m.dialog == Some(Dialog::Login);
                    let mut field = InputState::new(w, cx)
                        .default_value(initial.clone())
                        .placeholder(if i == 0 && m.dialog == Some(Dialog::Login) {
                            "music.example.com"
                        } else if matches!(m.dialog, Some(Dialog::Create | Dialog::Edit)) {
                            "Late night mix"
                        } else {
                            ""
                        })
                        .masked(secret);
                    field.set_accessibility(
                        InputAccessibility::new(secret.then_some(gpui::Role::PasswordInput))
                            .with_label(Some((*name).into()))
                            .with_value_exposed(!secret),
                    );
                    field
                });
                cx.subscribe(&field, move |s, field, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change)
                        && s.ui.fields.get(i) == Some(&field)
                        && let Some((_, value)) = s.m.form.fields.get_mut(i)
                    {
                        *value = field.read(cx).value().to_string();
                        if s.m.dialog == Some(Dialog::Sync) {
                            s.m.save_interval();
                        }
                        cx.notify();
                    }
                })
                .detach();
                ui.fields.push(field);
            }
            if let Some(first) = ui.fields.get(m.form.focus) {
                first.update(cx, |field, cx| field.focus(w, cx));
            } else if m.dialog.is_some() {
                self.modal_focus.focus(w, cx)
            } else {
                self.focus.focus(w, cx)
            }
        }
        let search_active = ui.search.focus_handle(cx).is_focused(w);
        if !m.search.focused && m.search.text.is_empty() && !ui.search.read(cx).value().is_empty() {
            ui.search.update(cx, |f, cx| f.set_value("", w, cx));
        }
        if m.search.focused && !search_active && m.dialog.is_none() {
            ui.search.update(cx, |f, cx| f.focus(w, cx));
        } else if !m.search.focused && search_active {
            self.focus.focus(w, cx);
        }
        for (i, value) in [
            (m.pos / m.duration.max(1.)) as f32,
            if m.muted { 0. } else { m.volume },
        ]
        .into_iter()
        .enumerate()
        {
            let value = ui.preview[i].unwrap_or(value).clamp(0., 1.);
            if ui.sliders[i].read(cx).value().end() != value {
                ui.sliders[i].update(cx, |slider, cx| slider.set_value(value, w, cx))
            }
        }
    }

    pub fn keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Ctx) {
        // IMEs use Enter, Escape, Tab and arrows to operate the candidate menu.
        if self
            .ui
            .fields
            .iter()
            .chain(std::iter::once(&self.ui.search))
            .any(|field| field.focus_handle(cx).is_focused(w) && field.read(cx).is_composing())
            || self.ui.description.as_ref().is_some_and(|field| {
                field.focus_handle(cx).is_focused(w) && field.read(cx).is_composing()
            })
        {
            return;
        }
        let k = &e.keystroke;
        let cmd = k.modifiers.platform || k.modifiers.control;
        let key = match k.key.as_str() {
            "space" => " ",
            key if key.chars().count() == 1 && !cmd => k.key_char.as_deref().unwrap_or(key),
            key => key,
        };
        if key == "escape" && cx.stop_active_drag(w) {
            cx.stop_propagation();
            return;
        }
        // Tab and activation of focused controls belong to GPUI Kit.
        if key == "tab"
            || (matches!(key, "enter" | " ")
                && !cmd
                && !self.focus.is_focused(w)
                && !self.modal_focus.is_focused(w)
                && !self.m.search.focused
                && !self
                    .ui
                    .fields
                    .iter()
                    .any(|f| f.focus_handle(cx).is_focused(w)))
        {
            return;
        }
        if let Some(dialog) = self.m.dialog {
            match key {
                "down" | "up"
                    if matches!(
                        dialog,
                        Dialog::TrackMenu(..)
                            | Dialog::SidebarMenu(..)
                            | Dialog::Settings
                            | Dialog::AlbumMenu
                    ) =>
                {
                    if key == "down" {
                        w.focus_next(cx);
                    } else {
                        w.focus_prev(cx);
                    }
                    if !self.modal_focus.contains_focused(w, cx) {
                        self.modal_focus.focus(w, cx);
                    }
                }
                "escape" => self.m.act(A::Cancel),
                "enter"
                    if self
                        .ui
                        .description
                        .as_ref()
                        .is_some_and(|v| v.focus_handle(cx).is_focused(w)) =>
                {
                    return;
                }
                "enter"
                    if !matches!(
                        dialog,
                        Dialog::Logout
                            | Dialog::Delete
                            | Dialog::Settings
                            | Dialog::TrackMenu(..)
                            | Dialog::SidebarMenu(..)
                    ) =>
                {
                    self.action(A::Submit, w, cx)
                }
                _ => return,
            }
        } else if self.m.search.focused && !matches!(key, "up" | "down" | "enter" | "escape") {
            // Let GPUI Kit own editing, including Cmd+A, paste and composition.
            return;
        } else if !self.m.search.focused
            && (key == "contextmenu" || (key == "f10" && k.modifiers.shift))
        {
            self.keyboard_menu(w, cx);
        } else if !(self.m.prefs.queue_open
            && !self.m.search.focused
            && self.queue_key(key, k.modifiers.shift, cmd)
            || self.album_key(key, k.modifiers.shift, cmd)
            || self.m.key_in_view(
                key,
                k.modifiers.shift,
                cmd,
                self.first_visible(),
                ((logical(w.viewport_size().height) - TOP - PLAYER) / ROW - 1.).max(1.) as usize,
            ))
        {
            return;
        }
        if let Some(i) = self.m.search.cursor {
            self.hit_scroll.scroll_to_item(i)
        }
        cx.stop_propagation();
        cx.notify();
    }
    pub fn search_input(&self) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(rgb(INK))
            .child(Input::new(&self.ui.search))
    }
    pub fn field(&self, i: usize, cx: &Ctx) -> Div {
        if i == 1
            && let Some(desc) = &self.ui.description
        {
            return stack().gap_1().child(label("Description", 14., INK)).child(
                div()
                    .w_full()
                    .h(px(74.))
                    .p_2()
                    .bg(rgb(SELECT))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(TRACK))
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .text_color(rgb(INK))
                    .child(Textarea::new(desc)),
            );
        }
        let field = &self.ui.fields[i];
        let focus = field.focus_handle(cx);
        let target = field.clone();
        let value = line()
            .h(px(38.))
            .w_full()
            .px_3()
            .rounded(px(7.))
            .bg(rgb(SELECT))
            .border_1()
            .border_color(rgb(TRACK))
            .id(("field", i))
            .test_support()
            .track_focus(&focus)
            .in_focus(|v| v.border_color(rgb(ACCENT)))
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                target.update(cx, |v, cx| v.focus(w, cx))
            })
            .child(
                div()
                    .w_full()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(rgb(INK))
                    .child(Input::new(field)),
            );
        stack()
            .gap_1()
            .child(label(self.m.form.fields[i].0, 14., INK))
            .child(value)
    }
    pub fn slider(&self, cx: &Ctx, volume: bool) -> gpui::Stateful<Div> {
        let index = usize::from(volume);
        let state = &self.ui.sliders[index];
        let percent = state.read(cx).value().end();
        let off = !volume && self.m.duration <= 0.;
        let name = if volume {
            "Volume"
        } else {
            "Playback position"
        };
        line()
            .id(name)
            .h(px(16.))
            .when(volume, |d| d.w(px(112.)))
            .when(!volume, |d| d.flex_1())
            .child(
                Slider::new(state)
                    .accessibility_label(name)
                    .size_full()
                    .disabled(off)
                    .child(
                        SliderTrack::new(state)
                            .disabled(off)
                            .size_full()
                            .flex()
                            .items_center()
                            .when(!off, |d| d.cursor_pointer())
                            .child(
                                SliderIndicator::new(state)
                                    .w_full()
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(rgb(TRACK))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .w(gpui::relative(percent))
                                            .bg(rgb(INK)),
                                    ),
                            ),
                    ),
            )
    }
}
