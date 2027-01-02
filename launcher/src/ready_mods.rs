//! Ready-made native mods in the window (`horizon_launcher::abi_mods`): a dropped, chosen or
//! downloaded package is read off the window's thread, the player is asked about exactly that
//! file, and only then is it installed.
use super::*;
use crate::a11y::A11yName;
use build_mode::ModKind;
use horizon_launcher::abi_mods::{self, Game, Held, Offer};
use horizon_launcher::browser;
use horizon_theme::glass::radius;
use instance_mods::ModRow;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What a row shows of one.
#[derive(Clone)]
pub(super) struct ReadyRow {
    pub(super) installed: abi_mods::Installed,
    /// Why the game doesn't get it.
    pub(super) held: Option<Held>,
}

/// The rows of the mods in `home`, as version `tag`'s game takes them. Asks the game, so never on
/// the window's thread.
pub(super) fn rows(home: &Path, tag: Option<&str>) -> Vec<ModRow> {
    let list = abi_mods::list(home);
    if list.is_empty() {
        return Vec::new();
    }
    let game = tag.map_or(Game::Unknown, Game::of_version);
    let held = abi_mods::start(home, &game, &backend::Settings::load()).held;
    list.into_iter()
        .map(|installed| {
            let (name, icon) = abi_mods::face(home, &installed).unwrap_or_default();
            let icon = mod_icons::load(Ok(icon.as_ref()));
            ModRow {
                file: installed.file(),
                name: if name.is_empty() {
                    installed.id.clone()
                } else {
                    name
                },
                version: installed.current.version.clone(),
                on: installed.enabled,
                entry: None,
                icon: icon.image,
                error: None,
                missing: false,
                native: None,
                internals: Vec::new(),
                kind: Some((ModKind::Ready, installed.id.clone())),
                required_by: Vec::new(),
                missing_deps: Vec::new(),
                stamp: None, // Only the WebAssembly refusal cache uses this stamp.
                ready: Some(Arc::new(ReadyRow {
                    held: held
                        .iter()
                        .find(|(id, _)| *id == installed.id)
                        .map(|(_, held)| held.clone()),
                    installed,
                })),
            }
        })
        .collect()
}

/// What the row of a package in the mods folder says until the player answers.
pub(super) fn waiting() -> &'static str {
    tr("Waits for your permission: choose it with Add a file.")
}

impl Launcher {
    /// Asks about the packages the player put into the mods folder, each once: after a No, the
    /// row says how to be asked again.
    pub(super) fn ready_put_in(&mut self, home: &Path, cx: &mut Context<Self>) {
        let new: Vec<PathBuf> = self
            .instance_mods
            .list
            .iter()
            .filter(|row| row.error.as_deref() == Some(waiting()))
            .map(|row| home.join(&row.file))
            .filter(|path| self.ready_asked.insert(path.clone()))
            .collect();
        if !new.is_empty() {
            self.ready_files(new, cx);
        }
    }

    /// Reads packages the player gave for the selected instance, then asks about each.
    pub(super) fn ready_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(i) = self.selected_instance() else {
            return;
        };
        if i.java.is_some() {
            self.importing.note = Some(Err(tr(
                "Ready-made native mods are for Horizon instances. Choose one first.",
            )
            .into()));
            return;
        }
        let home = i.home.clone();
        self.ready_read(cx, move |game, settings| {
            files
                .iter()
                .map(|file| abi_mods::offer(&home, file, game, settings))
                .collect()
        });
    }

    /// Asks again about an installed mod whose permission was taken back.
    fn ready_ask_again(&mut self, id: String, cx: &mut Context<Self>) {
        let home = self.mods.home();
        self.ready_read(cx, move |game, settings| {
            vec![abi_mods::offer_installed(&home, &id, game, settings)]
        });
    }

    fn ready_read(
        &mut self,
        cx: &mut Context<Self>,
        read: impl FnOnce(&Game, &backend::Settings) -> Vec<Result<Offer, String>> + Send + 'static,
    ) {
        let tag = self.selected().cloned();
        let task = cx.background_executor().spawn(async move {
            let game = tag.as_deref().map_or(Game::Unknown, Game::of_version);
            read(&game, &backend::Settings::load())
        });
        cx.spawn(async move |this, cx| {
            let read = task.await;
            let _ = this.update(cx, |this, cx| {
                for offer in read {
                    match offer {
                        Ok(offer) => this.ready_ask(offer),
                        Err(error) => this.importing.note = Some(Err(error)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks about `offer` once the questions before it are answered.
    pub(super) fn ready_ask(&mut self, offer: Offer) {
        self.ready_queue.push_back(offer);
        self.ready_next();
    }

    pub(super) fn ready_next(&mut self) {
        if self.pending_consent.is_none() {
            self.pending_consent = self
                .ready_queue
                .pop_front()
                .map(|offer| PendingConsent::Ready(Box::new(offer)));
        }
    }

    fn ready_install(&mut self, offer: Offer, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let task = cx
            .background_executor()
            .spawn(async move { abi_mods::install(&offer, &settings).map(|done| (offer, done)) });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            let _ = this.update(cx, |this, cx| {
                this.importing.note = Some(done.map(|(offer, done)| {
                    trf(
                        "Installed {name} {version}. It is ready to play.",
                        &[("name", &offer.title()), ("version", &done.current.version)],
                    )
                }));
                this.github_installed_ready();
                this.instance_mods_changed();
                cx.notify();
            });
        })
        .detach();
    }

    /// Chooses packages with the system's file window.
    pub(super) fn ready_choose(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("Add").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update(cx, |this, cx| {
                    this.ready_files(paths, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Switches a row's mod. One that isn't allowed is asked about first.
    pub(super) fn ready_switch(&mut self, row: &ReadyRow, cx: &mut Context<Self>) {
        let (found, home) = (&row.installed, self.mods.home());
        let on = !found.enabled;
        if on && !abi_mods::trusted(&self.settings, &found.id, &found.current.sha256) {
            self.ready_ask_again(found.id.clone(), cx);
            return;
        }
        let Some(_lock) = browser::try_lock_home(&home) else {
            self.mods.message = Some(Err(tr("Wait for the current operation to finish.").into()));
            return;
        };
        self.mods.message = browser::java::set_enabled(&home, &found.id, on)
            .err()
            .map(Err);
        self.instance_mods_changed();
    }

    pub(super) fn ready_rollback(&mut self, id: &str) {
        let home = self.mods.home();
        let Some(_lock) = browser::try_lock_home(&home) else {
            self.mods.message = Some(Err(tr("Wait for the current operation to finish.").into()));
            return;
        };
        self.mods.message = Some(abi_mods::rollback(&home, id).map(|now| {
            trf(
                "{id} is back at {version}.",
                &[("id", id), ("version", &now.current.version)],
            )
        }));
        self.instance_mods_changed();
    }

    /// What the player is asked before a ready-made mod is installed: what it is, where it came
    /// from and what it can do. Nothing of it ran yet.
    pub(super) fn ready_consent(&self, offer: &Offer, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let fact = |label: &'static str, value: String| {
            div()
                .flex()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(110.))
                        .flex_none()
                        .text_color(t.muted)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let version = match &offer.replaces {
            Some(old) if *old != offer.version => trf(
                "{version} (you have {installed})",
                &[("version", &offer.version), ("installed", old)],
            ),
            _ => offer.version.clone(),
        };
        // In four groups, so a player can compare it with the one the author gives.
        let sum = offer.sha256.as_bytes().chunks(16);
        let sum: Vec<_> = sum.map(String::from_utf8_lossy).collect();
        let source = match &offer.origin {
            Some(origin) => trf("GitHub: {source}", &[("source", &origin.label())]),
            None => tr("A file on this computer").into(),
        };
        let facts = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(fact(tr("Version"), version))
            .children(
                (!offer.authors.is_empty()).then(|| fact(tr("Made by"), offer.authors.clone())),
            )
            .child(fact(tr("Comes from"), source))
            .child(fact(tr("Made for"), offer.platform().into()))
            .children(offer.clipboard.then(|| {
                fact(
                    tr("Clipboard"),
                    tr("It can read and change what you copied.").into(),
                )
            }))
            .child(fact("SHA-256", sum.join(" ")));
        let title = match offer.replaces {
            Some(_) => tr("Allow this update?"),
            None => tr("Allow this native mod?"),
        };
        div().absolute().inset_0().occlude().flex().items_center().justify_center().bg(crate::glass_ui::scrim())
            .child(plate(&t).w(px(560.)).p(px(28.)).bg(t.surface).rounded(px(radius::PANEL)).shadow_lg().flex().flex_col().gap(px(18.))
                .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child(title))
                .child(div().w_full().font_weight(FontWeight::BOLD).child(offer.title()))
                .child(facts)
                .child(abi_mods::warning())
                .child(tr("Your answer is for exactly this file: an update asks again. You can take it back in Settings > Storage."))
                .children(self.consent_error.clone().map(|error| div().text_color(t.danger).child(error)))
                .child(div().flex().justify_end().gap(px(12.))
                    .child(button("ready-cancel", "Cancel", Kind::Secondary, &t).w(px(120.)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_native_consent();
                        cx.notify();
                    })))
                    .child(button("ready-allow", tr("Allow and install"), Kind::Primary, &t).w(px(180.)).a11y_name(tr("Allow and install")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let home = this.mods.home();
                        match native_consent::resolve(&mut this.pending_consent, true, true, &mut this.settings, &home) {
                            Ok(Some(PendingConsent::Ready(offer))) => {
                                this.consent_error = None;
                                this.ready_install(*offer, cx);
                                this.ready_next();
                            }
                            Ok(_) => {}
                            Err(error) => this.consent_error = Some(error),
                        }
                        cx.notify();
                    })))))
    }
}

pub(super) type Queue = VecDeque<Offer>;
