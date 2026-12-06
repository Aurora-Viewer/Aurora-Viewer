//! Optional tracking setup. The modal owns consent and the helper runs off the UI thread.

use std::{
    fs, io,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

use aurora_i18n::tr;

use super::{companion, companion_root};
use crate::{theme::Palette, ui::widgets};

const NOTICE: &str = include_str!("../../../../scripts/motion-capture/THIRD-PARTY.md");
const MANIFEST: &str = include_str!("../../../../scripts/motion-capture/runtime.tsv");
const FILES: &[(&str, &str)] = &[
    ("runtime.tsv", MANIFEST),
    ("THIRD-PARTY.md", NOTICE),
    ("setup.py", include_str!("../../../../scripts/motion-capture/setup.py")),
    ("core.txt", include_str!("../../../../scripts/motion-capture/core.txt")),
    (
        "x86_64-apple-darwin.txt",
        include_str!("../../../../scripts/motion-capture/x86_64-apple-darwin.txt"),
    ),
    ("worker.py", include_str!("../webcam_capture.py")),
    #[cfg(windows)]
    ("Setup.ps1", include_str!("../../../../scripts/motion-capture/Setup.ps1")),
    #[cfg(not(windows))]
    ("Setup.command", include_str!("../../../../scripts/motion-capture/Setup.command")),
];

#[derive(Default)]
pub(super) enum Installer {
    #[default]
    Closed,
    Consent,
    Installing(mpsc::Receiver<io::Result<()>>),
    Ready,
    Failed,
}

impl Installer {
    pub(super) fn open(&mut self) {
        if matches!(self, Self::Closed) {
            *self = if companion().is_ok() { Self::Ready } else { Self::Consent };
        }
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, palette: &Palette) {
        if let Self::Installing(receiver) = self {
            match receiver.try_recv() {
                Ok(Ok(())) => *self = Self::Ready,
                Ok(Err(error)) => {
                    log::warn!("motion capture setup failed: {error}");
                    *self = Self::Failed;
                }
                Err(mpsc::TryRecvError::Disconnected) => *self = Self::Failed,
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        if matches!(self, Self::Closed) {
            return;
        }
        let mut accept = false;
        let mut close = false;
        let modal = widgets::Modal::new(egui::Id::unique("motion_capture_setup")).show(ctx, |ui| {
            let available = ctx.content_rect().width() - 64.0;
            ui.set_width(available.clamp(180.0, 560.0));
            widgets::section_header(ui, palette, "video-filled", &tr!("webcam-setup-title"));
            ui.add_space(6.0);
            match self {
                Self::Consent => {
                    if let Some(size) = download_size() {
                        ui.label(tr!("webcam-setup-intro", size = size));
                        ui.add_space(8.0);
                        widgets::surface(ui, palette, |ui| {
                            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.add(egui::Label::new(egui::RichText::new(NOTICE.trim_start_matches("# ")).small()).selectable(false));
                            });
                        });
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            accept =
                                widgets::primary_button_sized(ui, palette, tr!("webcam-setup-accept"), egui::vec2(158.0, 28.0)).clicked();
                            close = ui.button(tr!("common-cancel")).clicked();
                        });
                    } else {
                        ui.label(tr!("webcam-setup-unsupported"));
                        close = ui.button(tr!("common-close")).clicked();
                    }
                }
                Self::Installing(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr!("webcam-setup-installing"));
                    });
                }
                Self::Ready => {
                    ui.colored_label(palette.success, tr!("webcam-setup-ready"));
                    ui.add_space(8.0);
                    close = widgets::primary_button_sized(ui, palette, tr!("common-close"), egui::vec2(98.0, 28.0)).clicked();
                }
                Self::Failed => {
                    ui.label(tr!("webcam-setup-failed"));
                    ui.add_space(8.0);
                    close = ui.button(tr!("common-close")).clicked();
                }
                Self::Closed => {}
            }
        });
        if accept {
            let (send, receive) = mpsc::channel();
            *self = match std::thread::Builder::new().name("motion-capture-setup".into()).spawn(move || {
                let _ = send.send(install());
            }) {
                Ok(_) => Self::Installing(receive),
                Err(error) => {
                    log::warn!("cannot start motion capture setup: {error}");
                    Self::Failed
                }
            };
        } else if (close || modal.should_close()) && !matches!(self, Self::Installing(_)) {
            *self = Self::Closed;
        }
    }
}

fn download_size() -> Option<u64> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64",
        ("linux", "x86_64") => "linux-x64",
        ("macos", "aarch64") => "macos-arm64",
        ("macos", "x86_64") => "macos-x64",
        _ => return None,
    };
    let row = MANIFEST.lines().find(|row| row.split('\t').next() == Some(platform))?;
    let mut fields = row.split('\t').skip(1);
    let wheels = fields.next()?.parse::<u64>().ok()?;
    let runtime = fields.next()?.parse::<u64>().ok()?;
    Some(wheels + (runtime + 500_000) / 1_000_000)
}

fn install() -> io::Result<()> {
    let root = companion_root().ok_or_else(|| io::Error::other("user data folder unavailable"))?;
    fs::create_dir_all(&root)?;
    let stage = root.join(format!("setup-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = stage_and_run(&root, &stage);
    if let Err(error) = fs::remove_dir_all(&stage) {
        log::warn!("cannot remove motion capture staging files: {error}");
    }
    result
}

fn stage_and_run(root: &Path, stage: &Path) -> io::Result<()> {
    for (name, contents) in FILES {
        fs::write(stage.join(name), contents)?;
    }
    let log = fs::File::create(root.join(format!("install-{}.log", uuid::Uuid::new_v4())))?;
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let system = std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot unavailable"))?;
        let mut process = Command::new(Path::new(&system).join("System32/WindowsPowerShell/v1.0/powershell.exe"));
        process
            // The Viewer wrote this local script. Keep execution policy changes scoped to this process.
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "RemoteSigned",
                "-File",
            ])
            .arg(stage.join("Setup.ps1"))
            .arg("-Install");
        process.creation_flags(0x0800_0000);
        process
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut process = Command::new("/bin/sh");
        process.arg(stage.join("Setup.command")).arg("--install");
        process
    };
    let status = command
        .current_dir(stage)
        .env("AURORA_MOTION_INSTALL_ROOT", root)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .status()?;
    if status.success() && companion().is_ok() {
        Ok(())
    } else {
        Err(io::Error::other(format!("installer exited with {status}")))
    }
}
