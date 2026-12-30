//! An Iced message invalidates the view even when update returns Task::none().
//! Keep the service clock outside the window, and only publish changes.
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    process::Child,
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use super::{FRAME, Message, POLL, Shell};
use iced::{
    Subscription,
    futures::{StreamExt, channel::mpsc, stream},
};
use xyn_shell_core::{
    desk::Desk,
    playlist::Transport,
    system::{self, AudioStatus, ShellChoice},
};

#[derive(Clone)]
pub struct Player(Arc<Mutex<Child>>);

impl Player {
    pub fn new(child: Child) -> Self {
        Self(Arc::new(Mutex::new(child)))
    }
    pub fn lock(&self) -> MutexGuard<'_, Child> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[derive(Clone, PartialEq)]
struct Project {
    revision: Option<u64>,
    transport: Transport,
    mode: serde_json::Value,
}

#[derive(Clone, Default)]
pub struct Observed(Arc<Mutex<Option<Project>>>);

#[derive(Clone)]
struct Watch {
    path: PathBuf,
    observed: Observed,
    settings: bool,
    player: Option<Player>,
}

impl Hash for Watch {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // A fader drag can advance the revision on every mouse movement.
        // Keep one clock through all those edits.
        self.path.hash(state);
        self.settings.hash(state);
        self.player.as_ref().map(|p| p.lock().id()).hash(state);
    }
}

pub fn project(shell: &Shell, path: &Path) -> Subscription<Message> {
    *shell.observed.0.lock().unwrap() = Some(Project {
        revision: shell.mixer.revision(),
        transport: shell.reported,
        mode: shell.mixer.project()["playMode"].clone(),
    });
    Subscription::run_with(
        Watch {
            path: path.to_owned(),
            observed: shell.observed.clone(),
            settings: shell.settings.open,
            player: shell.player.as_ref().map(|(child, _)| child.clone()),
        },
        poll,
    )
}

fn poll(watch: &Watch) -> mpsc::Receiver<Message> {
    let watch = watch.clone();
    let (mut out, rx) = mpsc::channel(0);
    thread::spawn(move || {
        let mut desk = Desk::connect(watch.path);
        let mut failure = None;
        let config = system::config_dir();
        let runtime = system::runtime_dir().filter(|_| watch.settings);
        let settings = || {
            (
                config.as_deref().map(ShellChoice::load),
                runtime.as_deref().map(AudioStatus::load),
            )
        };
        let mut saved = settings();
        let mut read = Instant::now();
        while !out.is_closed() {
            thread::sleep(POLL);
            if out.is_closed() {
                break;
            }
            let mut changed = match desk.snapshot() {
                Ok(p) => {
                    let current = Project {
                        revision: Some(desk.revision()),
                        transport: Transport::of(&p),
                        mode: p["playMode"].clone(),
                    };
                    failure.take().is_some()
                        || watch.observed.0.lock().unwrap().as_ref() != Some(&current)
                }
                Err(e) => {
                    let changed = failure.as_ref() != Some(&e.message);
                    failure = Some(e.message);
                    changed
                }
            };
            if read.elapsed() >= Duration::from_secs(1) {
                let next = settings();
                changed |= next != saved;
                saved = next;
                read = Instant::now();
            }
            if changed
                || watch
                    .player
                    .as_ref()
                    .is_some_and(|p| !matches!(p.lock().try_wait(), Ok(None)))
            {
                // One pending wake suffices: the UI reads the latest state, never
                // applying a stale snapshot over an intervening local edit.
                let _ = out.try_send(Message::Poll);
            }
        }
    });
    rx
}

pub type Peaks = HashMap<String, f32>;

fn peaks(payload: &serde_json::Value) -> Peaks {
    payload["tracks"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, track)| {
            let peak = track["channels"]
                .as_array()?
                .iter()
                .filter_map(|c| c["samplePeak"].as_f64())
                .fold(0.0, f64::max);
            (peak > 0.0).then(|| (id.clone(), peak.min(1.0) as f32))
        })
        .collect()
}

// Dropping the subscription must wake a reader even if the engine sends
// no frames (for example, when the mixer is closed during silence).
#[derive(Default)]
struct Feed(Mutex<Option<std::os::unix::net::UnixStream>>);

impl Drop for Feed {
    fn drop(&mut self) {
        if let Ok(Some(socket)) = self.0.get_mut() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }
}

pub fn levels(path: &Path) -> Subscription<Message> {
    Subscription::run_with(path.to_owned(), |path| {
        let path = path.clone();
        let (mut out, rx) = mpsc::channel(0);
        let feed = Arc::new(Feed::default());
        let weak = Arc::downgrade(&feed);
        thread::spawn(move || {
            while !out.is_closed() {
                if let Ok(Some(mut stream)) = Desk::meters(&path) {
                    {
                        let Some(feed) = weak.upgrade() else { return };
                        let Ok(cancel) = stream.cancellation() else {
                            return;
                        };
                        *feed.0.lock().unwrap() = Some(cancel);
                    }
                    while let Ok(Some(event)) = stream.read_event() {
                        if out.is_closed() {
                            return;
                        }
                        let levels = peaks(&event.payload);
                        if !levels.is_empty() {
                            let _ = out.try_send(Message::Meters(levels));
                        }
                    }
                }
                thread::sleep(Duration::from_secs(1));
            }
        });
        stream::unfold((rx, feed), |(mut rx, feed)| async move {
            rx.next().await.map(|msg| (msg, (rx, feed)))
        })
    })
}

#[derive(Default)]
pub struct Meters {
    peaks: HashMap<String, (f32, Instant)>,
}

impl Meters {
    fn falling(peak: f32, at: Instant, now: Instant) -> f32 {
        (peak - 2.0 * now.saturating_duration_since(at).as_secs_f32()).max(0.0)
    }

    pub fn level(&self, id: &str, now: Instant) -> Option<f32> {
        self.peaks
            .get(id)
            .map(|&(peak, at)| Self::falling(peak, at, now))
    }

    pub fn receive(&mut self, peaks: Peaks, now: Instant) {
        self.peaks
            .retain(|_, (peak, at)| Self::falling(*peak, *at, now) > 0.0);
        for (id, peak) in peaks {
            let level = self.level(&id, now).unwrap_or_default().max(peak);
            self.peaks.insert(id, (level, now));
        }
    }

    pub fn next(&self, now: Instant, animate: bool) -> Option<Instant> {
        (animate
            || self
                .peaks
                .values()
                .any(|&(peak, at)| Self::falling(peak, at, now) > 0.0))
        .then(|| now + FRAME)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn silence_is_quiet_and_the_loudest_channel_wakes_the_track() {
        let frame = |peak: f32| {
            json!({"tracks":{
                "a":{"channels":[{"samplePeak":0.0},{"samplePeak":peak}]},
                "b":{"channels":[{"samplePeak":0.0}]}
            }})
        };
        assert!(peaks(&frame(0.0)).is_empty());
        assert_eq!(peaks(&frame(0.75)), HashMap::from([("a".into(), 0.75)]));
    }
}
