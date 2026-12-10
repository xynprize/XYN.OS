//! Bounded, opt-in capture core for interleaved mono or stereo audio.
//!
//! Each source uses a fixed block size and a continuous capture clock. The adapter supplies
//! the initial frame timestamp. Each valid push advances the clock by one block, including
//! a queue-full push. Pause freezes this clock and preserves the read history. The device's
//! wall-clock time during a pause is outside the capture timeline.
//!
//! Only push and toggling pause are callback operations. Create, drain, read, clear and drop
//! endpoints off the audio thread. Read segments borrow the ring and allocate no snapshots.

pub mod export;
pub mod live;
pub mod policy;
pub mod registry;
pub mod timeline;

use std::{
    alloc::Layout,
    collections::{VecDeque, vec_deque},
    fmt,
    mem::size_of,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
};

use rtrb::{Consumer, Producer, RingBuffer};

pub const DEFAULT_CAP_BYTES: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceConfig {
    pub sample_rate: u32,
    pub channels: u8,
    pub seconds: u32,
    pub queue_blocks: usize,
    /// Initial timestamp in frames at the source sample rate.
    pub first_frame: u64,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            seconds: 300,
            queue_blocks: 8,
            first_frame: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetError {
    ZeroSampleRate,
    InvalidChannelCount,
    ZeroDuration,
    InvalidBlockSize,
    ZeroQueueCapacity,
    SizeOverflow,
    ExceedsCap {
        requested_bytes: usize,
        reserved_bytes: usize,
        cap_bytes: usize,
    },
    AllocationFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    pub bytes_per_second: usize,
    pub audio_bytes: usize,
    /// Block padding, metadata, queue storage, Arc headers and endpoint values.
    /// Excludes allocator bookkeeping and the pool's single shared budget counter.
    pub overhead_bytes: usize,
}

impl Allocation {
    pub fn total_bytes(self) -> usize {
        self.audio_bytes + self.overhead_bytes
    }
}

#[derive(Clone, Copy)]
struct Block<const SAMPLES: usize> {
    sequence: u64,
    frame: u64,
    samples: [f32; SAMPLES],
    withheld: bool,
}

impl<const SAMPLES: usize> Block<SAMPLES> {
    const ZERO: Self = Self {
        sequence: 0,
        frame: 0,
        samples: [0.0; SAMPLES],
        withheld: false,
    };
}

impl<const SAMPLES: usize> fmt::Debug for Block<SAMPLES> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Block")
            .field("sequence", &self.sequence)
            .field("frame", &self.frame)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy)]
struct Geometry {
    config: SourceConfig,
    frames_per_block: u64,
    retained_frames: u64,
    ring_blocks: usize,
    allocation: Allocation,
}

impl Geometry {
    fn new<const SAMPLES: usize>(config: SourceConfig) -> Result<Self, BudgetError> {
        let channels = usize::from(config.channels);
        if config.sample_rate == 0 {
            return Err(BudgetError::ZeroSampleRate);
        }
        if !(1..=2).contains(&channels) {
            return Err(BudgetError::InvalidChannelCount);
        }
        if config.seconds == 0 {
            return Err(BudgetError::ZeroDuration);
        }
        if SAMPLES == 0 || !SAMPLES.is_multiple_of(channels) {
            return Err(BudgetError::InvalidBlockSize);
        }
        if config.queue_blocks == 0 {
            return Err(BudgetError::ZeroQueueCapacity);
        }
        let overflow = BudgetError::SizeOverflow;
        let frames_per_block = SAMPLES / channels;
        let retained_frames = (config.sample_rate as usize)
            .checked_mul(config.seconds as usize)
            .ok_or(overflow)?;
        let ring_blocks = retained_frames.div_ceil(frames_per_block);
        let bytes_per_frame = channels * size_of::<f32>();
        let bytes_per_second = (config.sample_rate as usize)
            .checked_mul(bytes_per_frame)
            .ok_or(overflow)?;
        let audio_bytes = retained_frames
            .checked_mul(bytes_per_frame)
            .ok_or(overflow)?;
        let block_bytes = |count| {
            Layout::array::<Block<SAMPLES>>(count)
                .map(|layout| layout.size())
                .map_err(|_| overflow)
        };
        let total_bytes = block_bytes(ring_blocks)?
            .checked_add(block_bytes(config.queue_blocks)?)
            .and_then(|bytes| bytes.checked_add(arc_bytes::<RingBuffer<Block<SAMPLES>>>()))
            .and_then(|bytes| bytes.checked_add(arc_bytes::<Shared>()))
            .and_then(|bytes| bytes.checked_add(size_of::<CaptureProducer<SAMPLES>>()))
            .and_then(|bytes| bytes.checked_add(size_of::<CaptureWorker<SAMPLES>>()))
            .ok_or(overflow)?;
        Ok(Self {
            config,
            frames_per_block: frames_per_block as u64,
            retained_frames: retained_frames as u64,
            ring_blocks,
            allocation: Allocation {
                bytes_per_second,
                audio_bytes,
                overhead_bytes: total_bytes - audio_bytes,
            },
        })
    }

    fn sequence_frame(self, sequence: u64) -> Option<u64> {
        self.config
            .first_frame
            .checked_add(sequence.checked_mul(self.frames_per_block)?)
    }
}

fn arc_bytes<T>() -> usize {
    Layout::new::<[AtomicUsize; 2]>()
        .extend(Layout::new::<T>())
        .expect("fixed-size Arc layout")
        .0
        .pad_to_align()
        .size()
}

#[derive(Debug)]
struct Budget {
    cap: usize,
    reserved: AtomicUsize,
}

#[derive(Debug)]
struct Reservation {
    budget: Arc<Budget>,
    bytes: usize,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.budget
            .reserved
            .fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

#[derive(Debug)]
struct Shared {
    published: AtomicU64,
    capturing: AtomicBool,
    disconnected: AtomicBool,
    _reservation: Reservation,
}

/// All capture sources belonging to the same service should share one pool.
#[derive(Debug)]
pub struct CapturePool {
    budget: Arc<Budget>,
}

impl Default for CapturePool {
    fn default() -> Self {
        Self::new(DEFAULT_CAP_BYTES)
    }
}

impl CapturePool {
    pub fn new(cap_bytes: usize) -> Self {
        Self {
            budget: Arc::new(Budget {
                cap: cap_bytes,
                reserved: AtomicUsize::new(0),
            }),
        }
    }

    /// Calculate the source's reservation in O(1), without allocating the source.
    pub fn allocation<const SAMPLES: usize>(
        config: SourceConfig,
    ) -> Result<Allocation, BudgetError> {
        Ok(Geometry::new::<SAMPLES>(config)?.allocation)
    }

    pub fn reserved_bytes(&self) -> usize {
        self.budget.reserved.load(Ordering::Relaxed)
    }

    fn reserve(&self, bytes: usize) -> Result<Reservation, BudgetError> {
        let cap = self.budget.cap;
        self.budget
            .reserved
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |reserved| {
                reserved.checked_add(bytes).filter(|&total| total <= cap)
            })
            .map_err(|reserved_bytes| BudgetError::ExceedsCap {
                requested_bytes: bytes,
                reserved_bytes,
                cap_bytes: cap,
            })?;
        Ok(Reservation {
            budget: self.budget.clone(),
            bytes,
        })
    }

    /// Preallocate the capture ring and SPSC queue off the callback thread.
    /// Space is O(ring blocks + queue blocks) for a fixed block size.
    pub fn add_source<const SAMPLES: usize>(
        &self,
        config: SourceConfig,
    ) -> Result<(CaptureProducer<SAMPLES>, CaptureWorker<SAMPLES>), BudgetError> {
        let geometry = Geometry::new::<SAMPLES>(config)?;
        let bytes = geometry.allocation.total_bytes();
        let reservation = self.reserve(bytes)?;
        let mut history = VecDeque::new();
        history
            .try_reserve_exact(geometry.ring_blocks)
            .map_err(|_| BudgetError::AllocationFailed)?;
        let (mut send, mut receive) = RingBuffer::new(config.queue_blocks);
        zero_queue(&mut send, &mut receive);
        let shared = Arc::new(Shared {
            published: AtomicU64::new(0),
            capturing: AtomicBool::new(true),
            disconnected: AtomicBool::new(false),
            _reservation: reservation,
        });
        Ok((
            CaptureProducer {
                queue: send,
                shared: shared.clone(),
                sequence: 0,
                next_frame: config.first_frame,
                frames_per_block: geometry.frames_per_block,
                paused: false,
                permission_blocked: false,
                cleared: false,
                disconnected: false,
            },
            CaptureWorker {
                queue: receive,
                shared,
                geometry,
                history,
                end_frame: config.first_frame,
                stats: CaptureStats::default(),
                disconnect: None,
                generation: 0,
            },
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Queued,
    QueueFull,
    Paused,
    Disconnected,
    ClockExhausted,
    PermissionDenied,
}

/// Callback endpoint. Move it off the callback thread before dropping it.
#[derive(Debug)]
pub struct CaptureProducer<const SAMPLES: usize> {
    queue: Producer<Block<SAMPLES>>,
    shared: Arc<Shared>,
    sequence: u64,
    next_frame: u64,
    frames_per_block: u64,
    paused: bool,
    permission_blocked: bool,
    cleared: bool,
    disconnected: bool,
}

impl<const SAMPLES: usize> CaptureProducer<SAMPLES> {
    /// O(SAMPLES) to copy one fixed-size block, O(1) queue work. No allocations or retries.
    pub fn push(&mut self, samples: &[f32; SAMPLES]) -> PushOutcome {
        self.push_authorized(Some(samples))
    }

    fn push_authorized(&mut self, samples: Option<&[f32; SAMPLES]>) -> PushOutcome {
        if self.disconnected || self.queue.is_abandoned() {
            return PushOutcome::Disconnected;
        }
        self.permission_blocked = samples.is_none();
        self.cleared = false;
        self.shared
            .capturing
            .store(!self.permission_blocked && !self.paused, Ordering::Release);
        if self.paused {
            return if self.permission_blocked {
                PushOutcome::PermissionDenied
            } else {
                PushOutcome::Paused
            };
        }
        let Some(end_frame) = self.next_frame.checked_add(self.frames_per_block) else {
            return PushOutcome::ClockExhausted;
        };
        let outcome = if self.queue.is_full() {
            PushOutcome::QueueFull
        } else {
            let block = Block {
                sequence: self.sequence,
                frame: self.next_frame,
                samples: samples.copied().unwrap_or([0.0; SAMPLES]),
                withheld: samples.is_none(),
            };
            // Only the consumer runs concurrently and can only make more room.
            let result = self.queue.push(block);
            debug_assert!(result.is_ok());
            PushOutcome::Queued
        };
        self.sequence += 1;
        self.next_frame = end_frame;
        // Publish only after the queue operation, so the worker can account for tail drops.
        self.shared
            .published
            .store(self.sequence, Ordering::Release);
        if self.permission_blocked {
            PushOutcome::PermissionDenied
        } else {
            outcome
        }
    }

    /// O(1). Apply at a callback boundary using the producer's exclusive handle.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.shared.capturing.store(
            !paused && !self.disconnected && !self.permission_blocked && !self.cleared,
            Ordering::Release,
        );
    }

    /// End the source at its next frame boundary. Reconnection uses a new source.
    pub fn disconnect(&mut self) {
        self.disconnected = true;
        self.shared.capturing.store(false, Ordering::Release);
        self.shared.disconnected.store(true, Ordering::Release);
    }
}

/// Touch every slot before first use and replace old contents when clearing.
/// Both endpoints are quiescent and owned by the caller.
fn zero_queue<const SAMPLES: usize>(
    producer: &mut Producer<Block<SAMPLES>>,
    consumer: &mut Consumer<Block<SAMPLES>>,
) {
    while consumer.pop().is_ok() {}
    for _ in 0..producer.buffer().capacity() {
        producer.push(Block::ZERO).expect("empty queue has space");
        let _ = consumer.pop();
    }
}

impl<const SAMPLES: usize> Drop for CaptureProducer<SAMPLES> {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Counts are cumulative since clear and count frames per channel.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CaptureStats {
    pub dropped_blocks: u64,
    pub dropped_frames: u64,
    /// Captured frames that have aged out. Queue drops never contribute to this count.
    pub overwritten_frames: u64,
}

/// Instantaneous marker. No audio is inferred after this sequence and frame boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disconnect {
    pub sequence: u64,
    pub frame: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrongProducer;

#[derive(Debug)]
pub struct CaptureWorker<const SAMPLES: usize> {
    queue: Consumer<Block<SAMPLES>>,
    geometry: Geometry,
    history: VecDeque<Block<SAMPLES>>,
    end_frame: u64,
    stats: CaptureStats,
    disconnect: Option<Disconnect>,
    generation: u128,
    // Declared last on purpose: fields drop in declaration order, so the budget
    // reservation inside `shared` is released only after `queue` and `history`
    // have freed their memory. Moving this field up lets a new source reuse the
    // budget while this worker's history is still allocated.
    shared: Arc<Shared>,
}

impl<const SAMPLES: usize> CaptureWorker<SAMPLES> {
    pub fn config(&self) -> SourceConfig {
        self.geometry.config
    }

    pub fn stats(&self) -> CaptureStats {
        self.stats
    }

    pub fn disconnect_marker(&self) -> Option<Disconnect> {
        self.disconnect
    }

    fn retention_start(&self, end: u64) -> u64 {
        end.saturating_sub(self.geometry.retained_frames)
            .max(self.geometry.config.first_frame)
    }

    /// Consume one publication snapshot. O(1 + blocks evicted + blocks drained × SAMPLES).
    /// A concurrent producer may publish more work for the next drain.
    pub fn drain(&mut self) {
        let disconnected = self.shared.disconnected.load(Ordering::Acquire);
        let sequence = self.shared.published.load(Ordering::Acquire);
        let end = self
            .geometry
            .sequence_frame(sequence)
            .expect("producer bounds the clock");
        let old_start = self.retention_start(self.end_frame);
        let start = self.retention_start(end);
        let width = self.geometry.frames_per_block;

        // Count a partially expired block only for the newly expired part.
        while let Some(block) = self.history.front() {
            let block_end = block.frame + width;
            if block.frame >= start {
                break;
            }
            if !block.withheld {
                self.stats.overwritten_frames += block_end.min(start) - block.frame.max(old_start);
            }
            if block_end > start {
                break;
            }
            self.history.pop_front();
        }

        let mut received = 0;
        while self
            .queue
            .peek()
            .is_ok_and(|block| block.sequence < sequence)
        {
            let block = self.queue.pop().expect("only this worker consumes blocks");
            let block_end = block.frame + width;
            if !block.withheld {
                self.stats.overwritten_frames += start.min(block_end).saturating_sub(block.frame);
            }
            if block_end > start {
                self.history.push_back(block);
            }
            received += 1;
        }
        let dropped = (end - self.end_frame) / width - received;
        self.stats.dropped_blocks += dropped;
        self.stats.dropped_frames += dropped * width;
        self.end_frame = end;
        if disconnected {
            self.disconnect = Some(Disconnect {
                sequence,
                frame: end,
            });
        }
    }

    /// Reset the clock, counters and retained audio. The caller must take the matching
    /// producer out of its callback first. Pause and terminal disconnect states are preserved.
    /// O((ring capacity + queue capacity) × SAMPLES), with no reallocation.
    pub fn clear(&mut self, producer: &mut CaptureProducer<SAMPLES>) -> Result<(), WrongProducer> {
        if !Arc::ptr_eq(&self.shared, &producer.shared) {
            return Err(WrongProducer);
        }
        // Visit every ring slot, including currently vacant slots that may contain old audio.
        for block in &mut self.history {
            *block = Block::ZERO;
        }
        self.history.resize(self.geometry.ring_blocks, Block::ZERO);
        std::hint::black_box(&self.history);
        self.history.clear();

        // Overwrite previously used queue slots as well. Cycling exactly the queue capacity
        // from its empty position visits every physical slot.
        zero_queue(&mut producer.queue, &mut self.queue);
        producer.cleared = true;
        self.shared.capturing.store(false, Ordering::Release);
        producer.sequence = 0;
        producer.next_frame = self.geometry.config.first_frame;
        self.shared.published.store(0, Ordering::Release);
        self.end_frame = producer.next_frame;
        self.stats = CaptureStats::default();
        self.generation += 1;
        self.disconnect = producer.disconnected.then_some(Disconnect {
            sequence: 0,
            frame: self.end_frame,
        });
        Ok(())
    }

    /// Read a half-open range of block sequence numbers relative to the source's origin.
    /// Complexity and lifetime are the same as [Self::read_frames].
    pub fn read_sequences(
        &self,
        range: Range<u64>,
    ) -> Result<CaptureRead<'_, SAMPLES>, RangeError> {
        let to_frame = |n| {
            self.geometry
                .sequence_frame(n)
                .ok_or(RangeError::ClockOverflow)
        };
        self.read_frames(to_frame(range.start)?..to_frame(range.end)?)
    }

    /// Read a half-open range of sample-clock frame timestamps. O(log ring blocks) to
    /// seek, then O(number of returned segments) to iterate, without copying samples.
    pub fn read_frames(&self, range: Range<u64>) -> Result<CaptureRead<'_, SAMPLES>, RangeError> {
        if range.start > range.end {
            return Err(RangeError::Reversed);
        }
        let width = self.geometry.frames_per_block;
        let first = self
            .history
            .partition_point(|block| block.frame + width <= range.start);
        let disconnect = self
            .disconnect
            .filter(|marker| (range.start..=range.end).contains(&marker.frame));
        Ok(CaptureRead {
            blocks: self.history.range(first..).peekable(),
            frames: range,
            origin: self.geometry.config.first_frame,
            window_start: self.retention_start(self.end_frame),
            latest: self.end_frame,
            width,
            channels: usize::from(self.geometry.config.channels),
            disconnect,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeError {
    Reversed,
    ClockOverflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapKind {
    /// Outside the capture's retention window. Past queue loss inside this expired
    /// range cannot be distinguished from overwritten audio at individual timestamps.
    Expired,
    /// Missing blocks within the retained window due to queue overflow.
    Dropped,
    /// The capture policy withheld the block.
    PermissionDenied,
    /// Before the source clock origin or after the last drained block boundary.
    Unavailable,
}

#[derive(Debug, PartialEq)]
pub enum Segment<'a> {
    Audio {
        sequence: u64,
        frames: Range<u64>,
        samples: &'a [f32],
    },
    Gap {
        kind: GapKind,
        frames: Range<u64>,
    },
}

#[derive(Debug)]
pub struct CaptureRead<'a, const SAMPLES: usize> {
    blocks: std::iter::Peekable<vec_deque::Iter<'a, Block<SAMPLES>>>,
    frames: Range<u64>,
    origin: u64,
    window_start: u64,
    latest: u64,
    width: u64,
    channels: usize,
    /// Included at either boundary of the read. This marker occupies zero frames.
    pub disconnect: Option<Disconnect>,
}

impl<'a, const SAMPLES: usize> Iterator for CaptureRead<'a, SAMPLES> {
    type Item = Segment<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let start = self.frames.start;
        let stop = self.frames.end;
        if start >= stop {
            return None;
        }

        let gap = if start < self.origin {
            (GapKind::Unavailable, self.origin)
        } else if start < self.window_start {
            (GapKind::Expired, self.window_start)
        } else if start >= self.latest {
            (GapKind::Unavailable, stop)
        } else if let Some(block) = self.blocks.peek() {
            if start >= block.frame {
                let block = self.blocks.next().expect("peeked retained block");
                let end = (block.frame + self.width).min(stop);
                let offset = (start - block.frame) as usize * self.channels;
                let len = (end - start) as usize * self.channels;
                self.frames.start = end;
                if block.withheld {
                    return Some(Segment::Gap {
                        kind: GapKind::PermissionDenied,
                        frames: start..end,
                    });
                }
                return Some(Segment::Audio {
                    sequence: block.sequence,
                    frames: start..end,
                    samples: &block.samples[offset..offset + len],
                });
            }
            (GapKind::Dropped, block.frame)
        } else {
            (GapKind::Dropped, self.latest)
        };
        self.frames.start = gap.1.min(stop);
        Some(Segment::Gap {
            kind: gap.0,
            frames: start..self.frames.start,
        })
    }
}
