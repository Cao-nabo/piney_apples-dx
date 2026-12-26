//! DX addition, not upstream: the texture upscale's own job, run after a
//! successful disc build when Settings turns the option on. Ensures
//! Real-ESRGAN (downloading it first if needed), then runs `piney-texpack
//! run` and reads its account the same line protocol the main build's job
//! uses ([`crate::builder::Message`]) — simplified, since `piney-texpack`
//! only ever says a line, finishes or fails; no per-disc progress, no
//! cancel-then-wait-then-kill watchdog like the main build's own job
//! ([`crate::job::BuildJob`]) needs.
//!
//! Scope for now: the Infection disc only, the one with the bulk of the
//! shared UI/font art — covering every volume's own textures too, without
//! risking two volumes' CCS files of the same name colliding in one
//! texpack folder, is later work (would need the texpack folder and the
//! runtime loader to both become volume-aware).

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use piney_data::home::Places;

use crate::builder::Message;
use crate::job::Outcome;

/// What the window reads of a running texture upscale.
#[derive(Clone, Debug, Default)]
pub struct Shared {
    /// The account's last line.
    pub line: String,
    pub outcome: Option<Outcome>,
}

/// A texture upscale running in a process of its own ([`piney_texpack`'s
/// `run`]).
pub struct UpscaleJob {
    shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
}

impl UpscaleJob {
    /// Started: ensures Real-ESRGAN, then runs `piney-texpack run disc
    /// engine realesrgan-x4plus scale places.root/texpack`, on a thread of
    /// its own so the window keeps drawing while it does. `texpack_bin` is
    /// `piney-texpack`'s own path (kept beside the launcher's). `scale` is
    /// Settings' texture upscale factor (2-4).
    pub fn start(texpack_bin: PathBuf, disc: PathBuf, places: Places, scale: u32) -> UpscaleJob {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let thread = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("texture-upscale".into())
                .spawn(move || Self::run(&texpack_bin, &disc, &places, scale, &shared))
                .ok()
        };
        UpscaleJob { shared, thread }
    }

    fn run(texpack_bin: &std::path::Path, disc: &std::path::Path, places: &Places, scale: u32, shared: &Mutex<Shared>) {
        let say = |text: &str| {
            if let Ok(mut s) = shared.lock() {
                s.line = text.to_string();
            }
        };
        let mut say_mut = say;
        let dir = crate::realesrgan::dir(places);
        let engine = match crate::realesrgan::ensure(&dir, &mut say_mut) {
            Ok(p) => p,
            Err(e) => {
                if let Ok(mut s) = shared.lock() {
                    s.outcome = Some(Outcome::Failed(e));
                }
                return;
            }
        };
        let texpack_dir = places.root.join("texpack");
        let mut cmd = Command::new(texpack_bin);
        cmd.arg("run")
            .arg(disc)
            .arg(&engine)
            .args(["realesrgan-x4plus", &scale.to_string()])
            .arg(&texpack_dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null());
        // DX addition, not upstream: works around some installs' broken
        // Vulkan ICD manifests, which otherwise make the engine fall back
        // to (100x+ slower) software rendering with no error. Inherited by
        // `engine`, this process's own child.
        if let Some(icd) = crate::vulkan_fix::icd_override() {
            cmd.env("VK_ICD_FILENAMES", icd);
        }
        let child = cmd.spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                if let Ok(mut s) = shared.lock() {
                    s.outcome = Some(Outcome::Failed(format!("could not run piney-texpack: {e}")));
                }
                return;
            }
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            if let Ok(mut s) = shared.lock() {
                s.outcome = Some(Outcome::Failed("piney-texpack came without its stdout".into()));
            }
            return;
        };
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            match Message::parse(&line) {
                Some(Message::Say(t)) => {
                    if let Ok(mut s) = shared.lock() {
                        s.line = t;
                    }
                }
                Some(Message::End(outcome)) => {
                    if let Ok(mut s) = shared.lock() {
                        s.outcome = Some(outcome);
                    }
                    let _ = child.wait();
                    return;
                }
                _ => {}
            }
        }
        let _ = child.wait();
        if let Ok(mut s) = shared.lock()
            && s.outcome.is_none()
        {
            s.outcome = Some(Outcome::Failed("piney-texpack ended without saying why".into()));
        }
    }

    /// The upscale as it stands.
    pub fn snapshot(&self) -> Shared {
        self.shared.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Its outcome, once: joins the thread the first time it is seen.
    pub fn finished(&mut self) -> Option<Outcome> {
        let outcome = self.shared.lock().ok()?.outcome.clone()?;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        Some(outcome)
    }
}
