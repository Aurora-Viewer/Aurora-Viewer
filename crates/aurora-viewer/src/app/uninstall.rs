//! The app's side of the removal from this computer (`uninstall.rs`,
//! `ui/uninstall.rs`): the plan when Preferences asks for it, the removal
//! on a thread of its own (it may start each Blender found, for minutes),
//! then the result window. `AURORA_DEMO_UNINSTALL` shows each step, as a dry
//! run.

use super::App;
use crate::ui::uninstall::{Action, UninstallUi};
use crate::uninstall::{self, Login, Report};
use std::sync::mpsc::Receiver;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Uninstall {
    ui: UninstallUi,
    running: Option<Receiver<Report>>,
}

impl App {
    /// Preferences asked: the confirmation, with what this system holds.
    pub(super) fn uninstall_asked(&mut self) {
        let system = uninstall::system::for_run();
        let logins = if system.dry_run() {
            uninstall::system::demo_logins()
        } else {
            uninstall::saved_logins(Some(Login {
                grid: self.settings.login_uri(),
                user: self.settings.username.clone(),
            }))
        };
        self.uninstall.ui.confirm = Some(uninstall::plan(system.as_ref(), &logins));
    }

    /// The confirmation and the result window, drawn with the preferences.
    pub(super) fn uninstall_window(&mut self, ctx: &egui::Context, p: &crate::theme::Palette) {
        if let Some(rx) = &self.uninstall.running {
            match rx.try_recv() {
                Ok(report) => {
                    log::info!(
                        "removal from this computer: finished{}{}",
                        if report.dry_run { " (dry run)" } else { "" },
                        if report.failed() { ", some parts not removed" } else { "" }
                    );
                    // shown again if it was closed while the removal ran
                    self.uninstall.ui.report = Some(report);
                    self.uninstall.ui.open = true;
                    self.uninstall.running = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(250)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.uninstall.running = None,
            }
        }
        if self.uninstall.ui.confirm.is_none() && !self.uninstall.ui.open {
            return;
        }
        if self.uninstall.ui.bases.is_empty() {
            self.uninstall.ui.bases = uninstall::known_bases();
        }
        for action in crate::ui::uninstall::show(ctx, p, &mut self.uninstall.ui) {
            match action {
                Action::Run(plan) => self.uninstall_start(plan, ctx),
                Action::OpenFolder(dir) => {
                    if let Err(e) = crate::open_path::open(&dir) {
                        log::warn!("removal from this computer: folder not opened ({e})");
                    }
                }
                Action::Quit => self.request_exit(),
            }
        }
    }

    fn uninstall_start(&mut self, plan: uninstall::Plan, ctx: &egui::Context) {
        self.uninstall.ui.open = true;
        if self.uninstall.running.is_some() {
            return;
        }
        self.uninstall.ui.report = None;
        let settings = self.settings.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let has_history_key = plan
            .parts
            .iter()
            .any(|p| matches!(p, uninstall::Part::Secret(uninstall::Secret::ScriptHistoryKey)));
        let spawned = std::thread::Builder::new().name("aurora-uninstall".into()).spawn(move || {
            let mut system = uninstall::system::for_run();
            log::info!(
                "removal from this computer: {} parts{}",
                plan.parts.len(),
                if system.dry_run() { " (dry run)" } else { "" }
            );
            let (steps, blender) = if has_history_key && !system.dry_run() {
                // Drain off-frame, then block recreation before key deletion.
                // Remember the state before this run: an earlier successful
                // removal left writes disabled, and a failed retry must
                // preserve that instead of re-enabling recreation.
                let was_disabled = crate::ui::scripts::history_writes_disabled();
                crate::ui::scripts::disable_history_writes();
                let drained = crate::ui::scripts::flush_history_storage(std::time::Duration::from_secs(5));
                if !drained {
                    if !was_disabled {
                        crate::ui::scripts::enable_history_writes();
                    }
                    log::warn!("removal from this computer: history writes did not drain; key not deleted");
                    let (key_parts, rest): (Vec<_>, Vec<_>) = plan
                        .parts
                        .into_iter()
                        .partition(|p| matches!(p, uninstall::Part::Secret(uninstall::Secret::ScriptHistoryKey)));
                    let (mut steps, blender) = uninstall::run(&uninstall::Plan { parts: rest }, system.as_mut());
                    for part in key_parts {
                        steps.push((
                            part,
                            uninstall::Done::Failed(aurora_i18n::tr!("uninstall-script-history-drain-timeout").into()),
                        ));
                    }
                    (steps, blender)
                } else {
                    let result = uninstall::run(&plan, system.as_mut());
                    // The queue drained and writes were disabled so the
                    // key deletion could not race recreation; if that
                    // deletion then failed, the key is still there and
                    // the viewer keeps running — restore writes instead
                    // of failing every later append until restart. A
                    // removed or absent key stays disabled.
                    if !was_disabled
                        && result.0.iter().any(|(part, done)| {
                            matches!(part, uninstall::Part::Secret(uninstall::Secret::ScriptHistoryKey))
                                && matches!(done, uninstall::Done::Failed(_))
                        })
                    {
                        crate::ui::scripts::enable_history_writes();
                    }
                    result
                }
            } else {
                uninstall::run(&plan, system.as_mut())
            };
            let (remaining, kept) = uninstall::left(&settings, &blender);
            let _ = tx.send(Report {
                steps,
                blender,
                remaining,
                kept,
                dry_run: system.dry_run(),
            });
            ctx.request_repaint();
        });
        match spawned {
            Ok(_) => self.uninstall.running = Some(rx),
            Err(e) => log::warn!("removal from this computer: no thread ({e})"),
        }
    }

    /// `AURORA_DEMO_UNINSTALL=confirm|running|result|left`: the preferences
    /// on the action, then its confirmation, the result window while it
    /// runs, or once the dry run finished (`left`: scrolled to the folders).
    pub(super) fn uninstall_demo(&mut self, mode: &str) {
        self.panels.settings = true;
        crate::ui::options::demo(&mut self.options_ui, "system:remove-aurora");
        match mode {
            "running" => self.uninstall.ui.open = true,
            "result" | "left" => {
                self.uninstall.ui.scroll_to_left = if mode == "left" { 30 } else { 0 };
                self.uninstall_asked();
                if let Some(plan) = self.uninstall.ui.confirm.take() {
                    let ctx = self.egui_ctx.clone();
                    self.uninstall_start(plan, &ctx);
                }
            }
            _ => self.uninstall_asked(),
        }
    }
}
