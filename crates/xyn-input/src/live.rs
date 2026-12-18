use std::{
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicU16, AtomicU64, Ordering::SeqCst},
    },
};

use rtrb::{Consumer, Producer, RingBuffer};

const PITCHES: usize = 128;
const NS_PER_SECOND: u128 = 1_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteEvent {
    pub time_ns: u64,
    pub note: u8,
    pub velocity: u8,
    pub on: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FramedNote {
    pub frame: usize,
    pub note: u8,
    pub velocity: u8,
    pub on: bool,
}

#[derive(Debug, Clone, Copy)]
struct Queued {
    order: u64,
    event: NoteEvent,
}

#[derive(Debug, Default)]
struct OnsetSlot {
    generation: AtomicU64,
    order: AtomicU64,
    time: AtomicU64,
    midi: AtomicU16,
}

impl OnsetSlot {
    fn write(&self, index: u64, queued: Queued) {
        let version = (index + 1) << 1;
        self.generation.store(version | 1, SeqCst);
        self.order.store(queued.order, SeqCst);
        self.time.store(queued.event.time_ns, SeqCst);
        self.midi.store(
            u16::from_be_bytes([queued.event.note, queued.event.velocity]),
            SeqCst,
        );
        self.generation.store(version, SeqCst);
    }

    fn read(&self, index: u64) -> Option<Queued> {
        let version = (index + 1) << 1;
        if self.generation.load(SeqCst) != version {
            return None;
        }
        let order = self.order.load(SeqCst);
        let time_ns = self.time.load(SeqCst);
        let [note, velocity] = self.midi.load(SeqCst).to_be_bytes();
        // Sequentially consistent reads around the payload rule out a mix
        // of old/new fields if the producer reuses this slot concurrently.
        (self.generation.load(SeqCst) == version).then_some(Queued {
            order,
            event: NoteEvent {
                time_ns,
                note,
                velocity,
                on: true,
            },
        })
    }
}

#[derive(Debug)]
struct Shared {
    onsets: Box<[OnsetSlot]>,
    onsets_written: AtomicU64,
    published: AtomicU64,
}

impl Shared {
    fn slot(&self, index: u64) -> &OnsetSlot {
        &self.onsets[(index % self.onsets.len() as u64) as usize]
    }
}

#[derive(Debug)]
pub(crate) struct SendNotes {
    shared: Arc<Shared>,
    releases: Producer<Queued>,
    onsets_written: u64,
    order: u64,
    time: u64,
    owed_releases: usize,
    refused_onsets: u64,
}

impl SendNotes {
    pub(crate) fn last_time(&self) -> u64 {
        self.time
    }

    pub(crate) fn refused_onsets(&self) -> u64 {
        self.refused_onsets
    }

    // Admit an onset only when an eventual release is guaranteed a slot.
    // If the consumer stalls indefinitely, backpressure rejects new onsets
    // before a bounded release queue can fill up with undeliverable offs.
    pub(crate) fn start(&mut self, time_ns: u64, note: u8, velocity: u8) -> bool {
        if self.releases.slots() <= self.owed_releases {
            self.refused_onsets = self.refused_onsets.saturating_add(1);
            return false;
        }
        self.owed_releases += 1;
        let entry = self.entry(time_ns, note, velocity, true);
        self.shared
            .slot(self.onsets_written)
            .write(self.onsets_written, entry);
        self.onsets_written += 1;
        self.shared
            .onsets_written
            .store(self.onsets_written, SeqCst);
        self.shared.published.store(entry.order, SeqCst);
        true
    }

    pub(crate) fn stop(&mut self, time_ns: u64, note: u8) {
        let entry = self.entry(time_ns, note, 0, false);
        self.releases
            .push(entry)
            .expect("admitted notes reserve a release slot");
        self.owed_releases -= 1;
        self.shared.published.store(entry.order, SeqCst);
    }

    fn entry(&mut self, time_ns: u64, note: u8, velocity: u8, on: bool) -> Queued {
        self.time = self.time.max(time_ns);
        self.order += 1;
        Queued {
            order: self.order,
            event: NoteEvent {
                time_ns: self.time,
                note,
                velocity,
                on,
            },
        }
    }
}

/// The audio-side endpoint. Move it onto the callback once prepared and
/// reclaim it off the audio thread.
#[derive(Debug)]
pub struct LiveNotes {
    shared: Arc<Shared>,
    releases: Consumer<Queued>,
    next_onset: u64,
    overwritten_onsets: u64,
    late: u64,
}

pub(crate) fn prepare(capacity: NonZeroUsize) -> (SendNotes, LiveNotes) {
    let capacity = capacity.get();
    let (releases, drain) = RingBuffer::new(capacity.saturating_add(PITCHES));
    let shared = Arc::new(Shared {
        onsets: (0..capacity).map(|_| OnsetSlot::default()).collect(),
        onsets_written: AtomicU64::new(0),
        published: AtomicU64::new(0),
    });
    let sender = SendNotes {
        shared: Arc::clone(&shared),
        releases,
        onsets_written: 0,
        order: 0,
        time: 0,
        owed_releases: 0,
        refused_onsets: 0,
    };
    let receiver = LiveNotes {
        shared,
        releases: drain,
        next_onset: 0,
        overwritten_onsets: 0,
        late: 0,
    };
    (sender, receiver)
}

impl LiveNotes {
    pub fn late_events(&self) -> u64 {
        self.late
    }

    /// Oldest pending note-ons replaced by newer ones, observed at drain.
    pub fn overwritten_onsets(&self) -> u64 {
        self.overwritten_onsets
    }

    /// Fill the prefix of `out` in time/insertion order. Future events and
    /// events beyond the caller's output capacity stay pending. The clock
    /// must use the same monotonic epoch as the input source.
    ///
    /// O(written + 1), constant scratch space, no allocations, locks,
    /// syscalls or retry loops. A slot reused during the snapshot stays
    /// pending for the next drain rather than blocking the callback.
    pub fn drain_block(
        &mut self,
        block_start_ns: u64,
        frames: usize,
        sample_rate: u32,
        out: &mut [FramedNote],
    ) -> usize {
        if frames == 0 || sample_rate == 0 {
            return 0;
        }
        let published = self.shared.published.load(SeqCst);
        let mut count = 0;
        for target in out {
            let written = self.shared.onsets_written.load(SeqCst);
            let oldest = written.saturating_sub(self.shared.onsets.len() as u64);
            if self.next_onset < oldest {
                self.overwritten_onsets = self
                    .overwritten_onsets
                    .saturating_add(oldest - self.next_onset);
                self.next_onset = oldest;
            }

            let mut onset = None;
            if self.next_onset < written {
                let Some(entry) = self.shared.slot(self.next_onset).read(self.next_onset) else {
                    break;
                };
                onset = (entry.order <= published).then_some(entry);
            }
            let release = self
                .releases
                .peek()
                .ok()
                .copied()
                .filter(|entry| entry.order <= published);
            let (entry, on) = match (onset, release) {
                (Some(onset), Some(release)) if release.order < onset.order => (release, false),
                (Some(onset), _) => (onset, true),
                (None, Some(release)) => (release, false),
                (None, None) => break,
            };
            let event = entry.event;
            let offset = u128::from(event.time_ns.saturating_sub(block_start_ns));
            let frame = (offset * u128::from(sample_rate) + NS_PER_SECOND / 2) / NS_PER_SECOND;
            if frame >= frames as u128 {
                break;
            }
            if on {
                self.next_onset += 1;
            } else {
                self.releases
                    .pop()
                    .expect("peeked release stays in the SPSC ring");
            }
            self.late = self
                .late
                .saturating_add(u64::from(event.time_ns < block_start_ns));
            *target = FramedNote {
                frame: frame as usize,
                note: event.note,
                velocity: event.velocity,
                on,
            };
            count += 1;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::atomic::AtomicBool, thread};

    #[test]
    fn concurrent_overwrite_preserves_coherent_events_and_every_admitted_release() {
        let (mut sender, mut live) = prepare(NonZeroUsize::new(4).unwrap());
        let stopped = AtomicBool::new(false);
        thread::scope(|scope| {
            let writer = scope.spawn(|| {
                let mut admitted = 0;
                for i in 0..20_000 {
                    let note = (i % 128) as u8;
                    let velocity = (i % 127 + 1) as u8;
                    if sender.start(i * 2, note, velocity) {
                        sender.stop(i * 2 + 1, note);
                        admitted += 1;
                    }
                }
                stopped.store(true, SeqCst);
                admitted
            });

            let mut last = None;
            let mut starts = 0;
            let mut releases = 0;
            let mut output = [FramedNote::default(); 16];
            loop {
                let finished = stopped.load(SeqCst);
                let count = live.drain_block(0, 40_000, 1_000_000_000, &mut output);
                for event in &output[..count] {
                    let i = event.frame / 2;
                    assert!(last.is_none_or(|frame| frame < event.frame));
                    assert_eq!(event.note as usize, i % 128);
                    assert_eq!(event.on, event.frame % 2 == 0);
                    if event.on {
                        assert_eq!(event.velocity as usize, i % 127 + 1);
                        starts += 1;
                    } else {
                        assert_eq!(event.velocity, 0);
                        releases += 1;
                    }
                    last = Some(event.frame);
                }
                if count == 0 {
                    if finished {
                        break;
                    }
                    thread::yield_now();
                }
            }
            let admitted = writer.join().unwrap();
            assert_eq!(releases, admitted);
            assert_eq!(starts + live.overwritten_onsets(), admitted);
        });
    }
}
