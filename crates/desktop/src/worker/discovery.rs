//! Probe mpv away from the worker and apply only the latest result.
use super::*;

impl State {
    pub(super) fn discover(&mut self, choice: Option<String>) -> Result<()> {
        self.probe += 1;
        let id = self.probe;
        let manual = choice
            .clone()
            .unwrap_or_else(|| self.prefs.mpv_path.clone());
        let cached: String = if choice.is_none() {
            self.db.load("last_mpv")?
        } else {
            String::new()
        };
        let events = self.events.clone();
        let tx = self.tx.clone();
        background("mpv-probe", move || {
            let result = if choice.as_ref().is_some_and(|p| !p.is_empty()) {
                engine::check(std::path::Path::new(&manual), "Chosen manually").and_then(
                    |checked| {
                        if engine::has_override() {
                            engine::discover("", "")
                        } else {
                            Ok(checked)
                        }
                    },
                )
            } else {
                engine::discover(&manual, &cached)
            };
            if result.is_err() {
                let _ = events.try_send(Event::Installers(engine::Installers::detect()));
            }
            let candidate = result.as_ref().ok().cloned();
            if tx.try_send(Request::Discovered(id, choice, result)).is_ok()
                && candidate.is_some_and(|engine| engine.supports_meter())
            {
                let _ = tx.try_send(Request::MeterReady(id));
            }
        })?;
        self.emit(Event::Engine(None));
        Ok(())
    }
    pub(super) fn discovered(
        &mut self,
        id: u64,
        choice: Option<String>,
        result: Result<engine::Engine>,
    ) -> Result<()> {
        if id != self.probe {
            return Ok(());
        }
        if let Ok(engine) = &result {
            if engine.source != "Environment override"
                && choice.as_ref().is_none_or(String::is_empty)
                && self.prefs.mpv_path.is_empty()
            {
                self.db.save("last_mpv", &engine.path)?;
            }
            self.engine = Some(engine.clone());
        } else if choice.as_ref().is_some_and(|p| !p.is_empty()) {
            self.emit(Event::Error(result.unwrap_err().to_string()));
            self.emit(Event::Engine(Some(
                self.engine.clone().context("mpv was not found"),
            )));
            return Ok(());
        } else {
            self.engine = None;
        }
        // Persist a successful probe before the window can react to it.
        let ready = self.client.is_some() && self.engine.is_some();
        let mut path_changed = false;
        if choice.is_some() || (ready && !self.prefs.setup_done) {
            let mut p = self.prefs.clone();
            p.setup_done |= ready;
            if let Some(path) = choice {
                p.mpv_path = path;
            }
            self.db.save("preferences", &p)?;
            path_changed = p.mpv_path != self.prefs.mpv_path;
            self.prefs = p;
            if path_changed {
                self.emit(Event::EnginePath(self.prefs.mpv_path.clone()));
            }
        }
        self.meter_ready = false;
        self.sync_meter();
        self.emit(Event::Engine(Some(result)));
        self.emit(Event::MeterAvailable(false));
        if path_changed {
            self.restart_player()?;
        }
        Ok(())
    }
}
