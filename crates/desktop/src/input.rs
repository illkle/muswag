use super::*;

impl Music {
    // Position ticks change only live bindings. A mixed batch (including a seek
    // acknowledgement or a track change) still commits the whole view once.
    pub(super) fn worker_update(&mut self, batch: Vec<Event>, tx: &mut Tx) -> bool {
        if batch.iter().all(|e| matches!(e, Event::Position(..))) {
            for event in batch {
                self.apply_event(event, tx);
            }
            self.playhead.update(&self.m, &self.seek_bar);
            return false;
        }
        self.events(batch, tx);
        true
    }

    fn apply_event(&mut self, event: Event, tx: &Tx) {
        if self.meter.get()
            && let Event::Position(_, bands) = event
        {
            self.indicator.sample.set(Some((tx.clock(), bands)));
        }
        self.m.update(event, make);
    }

    pub(super) fn events(&mut self, batch: Vec<Event>, tx: &mut Tx) {
        use muswag_library::player::Update;
        tx.instant();
        let old = self.m.dialog;
        let generation = self.m.generation;
        let had_message = self.showing_message();
        let oldest_edit = self.oldest_edit();
        let previous_shuffle = self.m.shuffle;
        let had_source = self.m.queue_keys.len() > self.m.manual_len;
        let mut transport = false;
        let mut track_changed = false;
        // Only an empty library includes sync progress inside the memoized list.
        if batch.iter().any(|e| match e {
            Event::CatalogProgress(_) => self.m.total == 0,
            Event::PlaylistAppended(_)
            | Event::Results(..)
            | Event::Position(..)
            | Event::SeekHandled(..)
            | Event::Player(Update::Position(_) | Update::CacheFill(_) | Update::Buffered(_)) => {
                false
            }
            _ => true,
        }) {
            self.refresh_library();
        }
        for event in batch {
            if matches!(event, Event::LogoutFailed(_)) {
                tx.scroll_to_instant("logout-details", 0., 0.);
                tx.focus("cancel", false);
            }
            if matches!(event, Event::Session(..)) {
                transport = true;
                track_changed = true;
                self.playlist_menu = None;
                self.target = Source::Rows(0).into();
                self.playlist_feedback.clear();
                self.removal_feedback = None;
                self.queue_selection.clear();
                self.history = Default::default();
                self.home_offsets = Default::default();
            }
            let results =
                matches!(&event, Event::Results(query, _) if query == &self.m.search.text);
            if let Event::Image(key, Some(_)) = &event {
                self.palettes.get_mut().invalidate(key);
            }
            if let Event::Transport(t) = &event {
                transport = true;
                let changed = self.m.now.as_ref().map(|i| i.key) != t.now.as_ref().map(|i| i.key);
                track_changed |= changed;
                if changed
                    || !std::sync::Arc::ptr_eq(&self.m.queue_keys, &t.queue_keys)
                    || self.m.queue_tail != t.queue_tail
                {
                    self.queue_selection.reconcile(&self.m, t);
                }
            }
            if let Event::RemovalFeedback(message, undo) = event {
                let until = tx.clock() + if undo { 7. } else { 2. };
                self.removal_feedback = Some((message, undo, until));
                tx.wake_at(until);
                continue;
            }
            if let Event::PlaylistAppended(id) = event {
                // Hold each confirmation briefly, then let its exit transition fade it.
                let until = tx.clock() + 0.05;
                self.playlist_feedback.insert(id, until);
                tx.wake_at(until);
                continue;
            }
            self.apply_event(event, tx);
            if results && self.m.search.visible() {
                if let Some(i) = self.m.search.cursor {
                    tx.scroll_into_view(format!("hit-{i}"));
                } else {
                    tx.scroll_to_instant("matches", 0., 0.);
                }
            }
        }
        if generation != self.m.generation
            && matches!(self.m.dialog, Some(Dialog::TrackMenu(..)))
            && matches!(
                self.target,
                context_menu::Target::Source(Source::Rows(_) | Source::Album(_, Some(_)))
            )
        {
            self.close_menu(tx);
        }
        if transport {
            self.credit_menu = self.credit_menu.filter(|source| source.current(&self.m));
        }
        // A pending playlist drop can finish after focus moved back to the queue.
        if self.queue_selection.focused && self.m.selected.cursor.is_some() {
            self.m.clear_library_selection();
        }
        if self.oldest_edit() != oldest_edit {
            self.update_pending_badge(tx);
        }
        if self.m.settings.is_none() {
            self.settings_menu = None;
            self.pending_setting = None;
        }
        // Even a switch away and back in one batch ends the old drag.
        if track_changed {
            self.indicator.new_track(self.m.playing);
            self.seek_bar = Default::default();
        }
        self.seek_bar.update(&self.m, transport, tx);
        self.refresh_inputs(old, tx);
        self.scroll(tx);
        if !had_message && self.showing_message() {
            motion::animate(tx);
        }
        // Animate the replacement only when the worker delivers the new order.
        if self.m.prefs.queue_open
            && had_source
            && !track_changed
            && previous_shuffle != self.m.shuffle
        {
            tx.animated();
        }
    }
    pub(super) fn refresh_library(&mut self) {
        // Rune can batch many worker callbacks into one view. Advancing the
        // cache clock twice without a redraw evicts still-visible covers.
        if self.library_dirty.replace(true) {
            return;
        }
        self.revision += 1;
        self.m.art.begin_frame();
    }
    pub(super) fn act(&mut self, a: A, tx: &mut Tx) {
        self.credit_menu = None;
        tx.instant();
        self.refresh_library();
        let search = matches!(a, A::FocusSearch | A::ClearSearch | A::PlayHit(_));
        let history = matches!(a, A::Back | A::Forward);
        // Retry unmounts its own button. Do not let Rune move focus into
        // the search editor when the button disappears.
        if (!search && self.m.search.focused) || matches!(a, A::RetryLibrary) {
            tx.blur();
        }
        match a {
            A::UndoRemoval => self.removal_feedback = None,
            A::FocusSearch => {
                self.queue_selection.clear();
                self.edit_search();
            }
            A::Open(..)
            | A::RetryLibrary
            | A::OpenHit(_)
            | A::SearchFilter(_)
            | A::PlayResult(_)
            | A::Back
            | A::Forward
            | A::ShowQueue
            | A::Select(..)
            | A::Activate(_)
            | A::Sort(_)
            | A::SortByDateAdded
            | A::AlbumOrder(_) => self.queue_selection.clear(),
            A::ClearQueue | A::RemoveQueued(_) => {
                self.focus_queue();
                self.queue_selection.deselect();
            }
            _ => (),
        }
        let old = self.m.dialog;
        if matches!(old, Some(Dialog::TrackMenu(..) | Dialog::SidebarMenu(..))) {
            self.m.dialog = None;
            self.playlist_menu = None;
        }
        let was_settings = self.m.settings.is_some();
        let was_logout = self.m.settings == Some(Section::Logout);
        let generation = self.m.generation;
        let was_menu = self.settings_menu.is_some();
        let toggle_queue = matches!(a, A::ShowQueue);
        let had_message = self.showing_message();
        self.settings_menu = None;
        let confirming_reset = old == Some(Dialog::ResetSettings) && matches!(a, A::Submit);
        if confirming_reset || !was_settings {
            self.custom_intervals.clear();
        }
        if was_settings {
            if confirming_reset {
                self.pending_setting = None;
                self.fields.clear();
                tx.blur();
            } else if matches!(a, A::Cancel | A::Settings(_) | A::ResetSettings) {
                // The old editor may unmount before Rune delivers its blur.
                self.flush_setting();
            }
        }
        let jump = match a {
            A::Settings(section) => Some(section),
            _ => None,
        };
        self.panel_action(a, tx);
        if self.m.dialog == Some(Dialog::DiagnosticLog) && old != self.m.dialog {
            tx.focus("close-log", false);
        } else if old == Some(Dialog::DiagnosticLog) && self.m.dialog.is_none() {
            tx.focus("open-log", false);
        } else if self.m.dialog == Some(Dialog::ResetSettings) {
            tx.focus("cancel", false);
        } else if old == Some(Dialog::ResetSettings) {
            tx.focus("reset-settings", false);
        } else if !was_logout && self.m.settings == Some(Section::Logout) {
            tx.focus("cancel", false);
        } else if was_logout && self.m.settings == Some(Section::ServerSync) {
            tx.scroll_key_to(Section::ServerSync.anchor(), 0.);
            tx.focus("logout", false);
        } else if was_settings && self.m.settings.is_none() {
            tx.blur();
            self.restore_inner_lists(tx);
            tx.scroll_to_instant("viewport", 0., self.offset.get().offset[1]);
            tx.scroll_to_instant("queue-scroll", 0., self.queue_offset.get().offset[1]);
        } else if let Some(section) = jump {
            tx.blur();
            tx.scroll_key_to(section.anchor(), 0.);
        }
        self.refresh_inputs(old, tx);
        if search || (history && self.m.search.focused) {
            tx.focus("search", false);
        }
        self.scroll(tx);
        if toggle_queue
            || was_menu
            || (old != self.m.dialog && (motion::dialog(old) || motion::dialog(self.m.dialog)))
            || (generation == self.m.generation
                && was_settings == self.m.settings.is_some()
                && had_message != self.showing_message())
        {
            motion::pointer(tx);
        }
    }

    pub(super) fn showing_message(&self) -> bool {
        let m = &self.m;
        m.settings.is_none()
            && !self.shows_form_feedback()
            && !m.error.is_empty()
            && (m.total > 0 || (m.view == View::Home && m.home.iter().any(|a| !a.is_empty())))
    }

    pub(super) fn history_button(&mut self, button: rune::PointerButton, tx: &mut Tx) -> bool {
        if self.m.dialog.is_some() || self.m.settings.is_some() || self.credit_menu.is_some() {
            return false;
        }
        let action = match button {
            rune::PointerButton::Back if self.m.previous_view().is_some() => A::Back,
            rune::PointerButton::Forward if self.m.next_view().is_some() => A::Forward,
            _ => return false,
        };
        self.act(action, tx);
        true
    }

    pub(super) fn key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        // Only animate steps within a track list. Animating a replaced
        // virtual list can leave Rune with stale layout nodes.
        tx.instant();
        let cmd = e.mods.cmd || matches!(e.key, Key::Command(_));
        if matches!(e.key, Key::Command('q')) {
            tx.quit();
            return true;
        }
        // Option+arrow edits words on macOS. Leave it to the text editor.
        let history = e.mods.alt
            && !cmd
            && !e.mods.shift
            && !(cfg!(target_os = "macos") && self.m.search.focused);
        match e.key {
            Key::Media(key) => return self.m.media_key(key),
            Key::BrowserBack => return self.history_button(rune::PointerButton::Back, tx),
            Key::BrowserForward => return self.history_button(rune::PointerButton::Forward, tx),
            Key::Left if history => return self.history_button(rune::PointerButton::Back, tx),
            Key::Right if history => return self.history_button(rune::PointerButton::Forward, tx),
            _ => (),
        }
        if let Some(source) = self.credit_menu {
            if e.key == Key::Escape {
                self.credit_menu = None;
                if tx.focus_within("credit-menu") {
                    tx.focus(source.anchor(), true);
                }
                return true;
            }
            if tx.focus_within("credit-menu") && !cmd {
                return false;
            }
        }
        if !cmd
            && (e.key == Key::Enter || matches!(&e.key, Key::Text(t) if t == " "))
            && tx.focus_visible()
            && tx
                .focused()
                .is_some_and(|key| key.starts_with("more-artists-"))
        {
            return false;
        }
        if self.m.settings.is_some() {
            if e.key == Key::Escape {
                if let Some(menu) = self.settings_menu.take() {
                    tx.focus(menu.anchor(), true);
                } else {
                    self.act(A::Cancel, tx);
                }
                return true;
            }
            return false;
        }
        if e.key == Key::Function(10) && e.mods.shift && self.m.dialog.is_none() {
            return self.open_selected_menu(tx);
        }
        let mut buf = [0; 4];
        let key: &str = match &e.key {
            Key::Text(s) => s.as_str(),
            Key::Command(c) => c.encode_utf8(&mut buf),
            Key::Delete => "delete",
            Key::Left => "left",
            Key::Right => "right",
            Key::Up => "up",
            Key::Down => "down",
            Key::Enter => "enter",
            Key::Escape => "escape",
            Key::Home => "home",
            Key::End => "end",
            Key::PageDown => "pagedown",
            Key::PageUp => "pageup",
            Key::Backspace => "backspace",
            _ => return false,
        };
        if self.m.dialog.is_none() && cmd && matches!(key, "f" | ",") {
            self.act(
                if key == "," {
                    A::Settings(Section::General)
                } else {
                    A::FocusSearch
                },
                tx,
            );
            return true;
        }
        if self.m.dialog.is_none() && !self.m.search.focused && cmd && !e.mods.shift && key == "z" {
            self.act(A::UndoRemoval, tx);
            return true;
        }
        if self.m.dialog.is_some() {
            if matches!(
                self.m.dialog,
                Some(Dialog::TrackMenu(..) | Dialog::SidebarMenu(..))
            ) {
                if self.playlist_menu_key(key, tx) {
                    return true;
                }
                if self.playlist_menu.is_none() && matches!(key, "up" | "down") {
                    if key == "down" {
                        tx.focus_next_in("context-menu", true);
                    } else {
                        tx.focus_previous_in("context-menu", true);
                    }
                    return true;
                }
                if key == "escape" {
                    self.close_menu(tx);
                    return true;
                }
                return false;
            }
            if key == "escape" {
                self.act(A::Cancel, tx);
                return true;
            }
            return false;
        }
        if cmd && matches!(key, "+" | "=" | "-" | "0") {
            self.refresh_library();
            self.m.change_zoom(match key {
                "0" => 0,
                "-" => -1,
                _ => 1,
            });
            return true;
        }
        if !cmd && !e.mods.shift && tx.focus_visible() && self.filter_key(&e.key, tx) {
            return true;
        }
        // Tab can leave a selection behind a focused control. Delete is a
        // list shortcut. Buttons are activated explicitly with Return/Space.
        if matches!(key, "delete" | "backspace")
            && !self.m.search.focused
            && tx.focus_visible()
            && tx.focused().is_some()
        {
            return true;
        }
        // Let Rune activate a visibly focused button before list shortcuts.
        if !cmd
            && !e.mods.shift
            && tx.focus_visible()
            && tx.focused().is_some()
            && !self.m.search.focused
            && matches!(key, "enter" | " ")
        {
            return false;
        }
        let navigating = matches!(
            key,
            "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown"
        );
        if !self.m.search.focused && self.queue_key(key, e.mods.shift, cmd, tx) {
            self.refresh_library();
            if navigating {
                tx.blur();
            }
            return true;
        }
        let was_searching = self.m.search.focused;
        let pos = self.offset.get();
        let offset = pos.offset[1];
        let (height, row) = if self.m.view.is_search() {
            (pos.viewport[1], top_bar::RESULT_HEIGHT)
        } else {
            (pos.viewport[1] - TOP, ROW)
        };
        let handled = self.album_key(key, e.mods.shift, cmd)
            || self.m.key_in_view(
                key,
                e.mods.shift,
                cmd,
                self.first_track(offset),
                (((height - PLAYER) / row) as usize).max(1),
            );
        // Type-ahead has no visible editor. The eventual Jump selects and
        // scrolls the row. Leaving the queue still needs a redraw now.
        if handled
            && !was_searching
            && !self.queue_selection.focused
            && !cmd
            && key != " "
            && key.chars().count() == 1
            && !self.m.prefix.is_empty()
        {
            tx.live_only();
            return true;
        }
        // The text editor and its results are outside the memoized list.
        // Ordinary typing and arrow keys in the overlay only update that layer.
        if handled && (!was_searching || key == "enter") {
            self.refresh_library();
        }
        self.refresh_inputs(None, tx);
        if (was_searching && !self.m.search.focused && key == "enter")
            || (handled && !was_searching && !self.m.prefix.is_empty())
        {
            self.queue_selection.clear();
        }
        if !self.m.search.focused && (was_searching || (handled && navigating)) {
            tx.blur();
        }
        if let Some(i) = self.m.search.cursor {
            tx.scroll_into_view(format!("hit-{i}"))
        }
        if handled
            && !was_searching
            && matches!(key, "up" | "down")
            && !self.m.view.tile_grid()
            && !matches!(self.m.view, View::Artists { .. })
        {
            tx.animated();
        }
        self.scroll(tx);
        handled
    }
}
