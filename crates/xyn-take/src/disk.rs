use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};

use rtrb::Consumer;
use rustix::{
    fs::{FlockOperation, RenameFlags, flock, renameat_with},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::wave::{HEADER_BYTES, Layout, corrupt};
use crate::{
    ABANDON, ACTIVE, DISCONNECTED, Discontinuity, DiscontinuityKind, Entry, STOP, SalvageFailure,
    SalvageReport, Shared, TakeOptions, TakeRecord, invalid,
};

const PREFIX: &str = ".xyn-take-";
const AUDIO: &str = "audio.wav.part";
const JOURNAL: &str = "events.jsonl";
const MAX_JOURNAL_LINE: u64 = 512;
const DRAIN_BATCH: usize = 4096;
const POLL_INTERVAL: Duration = Duration::from_millis(2);

pub(crate) struct Staging {
    directory: File,
    root: PathBuf,
    path: PathBuf,
    stage: File,
    audio: File,
    journal: File,
    layout: Layout,
    name: String,
    interval: Duration,
}

impl Staging {
    pub(crate) fn create(root: &Path, name: &str, options: TakeOptions) -> io::Result<Self> {
        if Path::new(name).components().count() != 1
            || !matches!(
                Path::new(name).components().next(),
                Some(Component::Normal(_))
            )
            || !name.ends_with(".wav")
            || name.starts_with(PREFIX)
        {
            return Err(invalid("take name must be a single .wav filename"));
        }
        let root = root.canonicalize()?;
        let directory = File::open(&root)?;
        let lock = DirectoryLock::new(&directory)?;
        let temp = tempfile::Builder::new().prefix(PREFIX).tempdir_in(&root)?;
        let stage = File::open(temp.path())?;
        let mut audio = create_private(&temp.path().join(AUDIO))?;
        flock(&audio, FlockOperation::NonBlockingLockExclusive)?;
        let journal = create_private(&temp.path().join(JOURNAL))?;
        let layout = Layout::from(options);
        layout.initialize(&mut audio)?;
        audio.sync_data()?;
        journal.sync_data()?;
        stage.sync_all()?;
        directory.sync_all()?;
        let path = temp.keep();
        drop(lock);
        Ok(Self {
            directory,
            root,
            path,
            stage,
            audio,
            journal,
            layout,
            name: name.into(),
            interval: options.commit_interval,
        })
    }
}

fn create_private(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

struct DirectoryLock<'a>(&'a File);

impl<'a> DirectoryLock<'a> {
    fn new(directory: &'a File) -> io::Result<Self> {
        flock(directory, FlockOperation::LockExclusive)?;
        Ok(Self(directory))
    }
}

impl Drop for DirectoryLock<'_> {
    fn drop(&mut self) {
        let _ = flock(self.0, FlockOperation::Unlock);
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum JournalEntry {
    Event { at_frame: u64, event: Discontinuity },
    Seal { data_bytes: u64 },
}

fn journal_entry(writer: &mut impl Write, entry: JournalEntry) -> io::Result<()> {
    serde_json::to_writer(&mut *writer, &entry)?;
    writer.write_all(b"\n")
}

#[derive(Serialize)]
struct Metadata<'a> {
    schema_version: u32,
    start_position: u64,
    salvaged: bool,
    discontinuities: &'a [Discontinuity],
}

struct Recorder {
    audio: BufWriter<File>,
    journal: BufWriter<File>,
    layout: Layout,
    frames: u64,
    position: u64,
    discontinuities: Vec<Discontinuity>,
    waveform: Option<Result<(xyn_media::LiveWaveform, PathBuf), String>>,
}

impl Recorder {
    fn event(&mut self, event: Discontinuity) -> io::Result<()> {
        journal_entry(
            &mut self.journal,
            JournalEntry::Event {
                at_frame: self.frames,
                event,
            },
        )?;
        // Hand the event to the kernel before any PCM that depends on it.
        // The audio buffer can flush on its own, and recovery trusts the
        // file extent, so a gap still buffered here at a crash would place
        // the later frames too early. Events are rare, so this costs little.
        self.journal.flush()?;
        self.discontinuities.push(event);
        self.position = event.position + event.missing_frames;
        Ok(())
    }

    fn check_gap(&mut self, position: u64) -> io::Result<()> {
        if position > self.position {
            self.event(Discontinuity {
                kind: DiscontinuityKind::RingOverflow,
                position: self.position,
                missing_frames: position - self.position,
            })?;
        }
        Ok(())
    }

    fn accept(&mut self, entry: Entry) -> io::Result<()> {
        match entry {
            Entry::Frame {
                position,
                mut samples,
            } => {
                self.check_gap(position)?;
                let samples = &mut samples[..usize::from(self.layout.channels)];
                self.layout.write_frame(&mut self.audio, samples)?;
                if let Some(Ok((builder, _))) = &mut self.waveform
                    && let Err(error) = builder.push(samples)
                {
                    self.waveform = Some(Err(error.to_string()));
                }
                self.frames += 1;
                self.position = position + 1;
            }
            Entry::Event(event) => {
                self.check_gap(event.position)?;
                self.event(event)?;
            }
        }
        Ok(())
    }

    fn checkpoint(&mut self) -> io::Result<()> {
        self.audio.flush()?;
        self.journal.flush()?;
        let bytes = self.frames * u64::from(self.layout.frame_bytes());
        let data_end = HEADER_BYTES + bytes;
        let audio = self.audio.get_mut();
        if bytes % 2 == 1 {
            audio.write_all(&[0])?;
        }
        self.layout
            .update_sizes(audio, bytes, data_end + bytes % 2)?;
        audio.seek(SeekFrom::Start(data_end))?;
        self.journal.get_ref().sync_data()?;
        audio.sync_data()
    }
}

pub(crate) fn record(
    staging: Staging,
    mut consumer: Consumer<Entry>,
    shared: &Shared,
    waveform: Option<(xyn_media::LiveWaveform, PathBuf)>,
) -> io::Result<Option<TakeRecord>> {
    let Staging {
        directory,
        root,
        path,
        stage,
        audio,
        journal,
        layout,
        name,
        interval,
    } = staging;
    let mut recorder = Recorder {
        audio: BufWriter::with_capacity(64 * 1024, audio),
        journal: BufWriter::new(journal),
        layout,
        frames: 0,
        position: layout.start_position,
        discontinuities: Vec::new(),
        waveform: waveform.map(Ok),
    };
    let budget = (interval.as_nanos() * u128::from(layout.sample_rate))
        .div_ceil(1_000_000_000)
        .clamp(1, u128::from(u64::MAX)) as u64;
    let mut last_commit = Instant::now();
    let mut committed_frames = 0;
    loop {
        let state = shared.state.load(Ordering::Acquire);
        if state & ABANDON != 0 {
            return Ok(None);
        }
        // Capture the producer's upper bound before inspecting the queue.
        // Anything published at this position has already reached the queue.
        let position = shared.position.load(Ordering::Acquire);
        let mut empty = false;
        for _ in 0..DRAIN_BATCH {
            let Ok(entry) = consumer.pop() else {
                recorder.check_gap(position)?;
                empty = true;
                break;
            };
            recorder.accept(entry)?;
            if recorder.frames - committed_frames >= budget {
                recorder.checkpoint()?;
                committed_frames = recorder.frames;
                last_commit = Instant::now();
            }
        }
        if last_commit.elapsed() >= interval {
            recorder.checkpoint()?;
            committed_frames = recorder.frames;
            last_commit = Instant::now();
        }
        if empty && state & (STOP | ACTIVE) == STOP {
            if state & DISCONNECTED != 0 {
                recorder.event(Discontinuity {
                    kind: DiscontinuityKind::DeviceDisconnect,
                    position: recorder.position,
                    missing_frames: 0,
                })?;
            }
            recorder.checkpoint()?;
            let Recorder {
                audio,
                journal,
                frames,
                discontinuities,
                waveform,
                ..
            } = recorder;
            let mut audio = audio.into_inner().map_err(|error| error.into_error())?;
            let mut journal = journal.into_inner().map_err(|error| error.into_error())?;
            let bytes = frames * u64::from(layout.frame_bytes());
            let completed = seal(
                &mut audio,
                &mut journal,
                layout,
                bytes,
                discontinuities,
                false,
            )?;
            let target = Publication {
                directory: &directory,
                root: &root,
                path: &path,
                stage: &stage,
            };
            let mut published = target.publish(&name, completed)?;
            published.waveform = waveform.map(|result| {
                result.and_then(|(builder, dir)| {
                    builder
                        .persist(&dir, xyn_media::AssetHash(published.sha256))
                        .map_err(|error| error.to_string())
                })
            });
            return Ok(Some(published));
        }
        if empty {
            thread::sleep(POLL_INTERVAL);
        }
    }
}

fn seal(
    audio: &mut File,
    journal: &mut File,
    layout: Layout,
    data_bytes: u64,
    discontinuities: Vec<Discontinuity>,
    salvaged: bool,
) -> io::Result<TakeRecord> {
    // Durably delimit the PCM before appending metadata. Recovery can then
    // distinguish a partial metadata write from complete audio frames.
    journal_entry(journal, JournalEntry::Seal { data_bytes })?;
    journal.sync_data()?;
    let data_end = HEADER_BYTES + data_bytes;
    audio.set_len(data_end)?;
    audio.seek(SeekFrom::Start(data_end))?;
    if data_bytes % 2 == 1 {
        audio.write_all(&[0])?;
    }
    audio.write_all(b"xYdi")?;
    let size_offset = audio.stream_position()?;
    audio.write_all(&[0; 4])?;
    {
        let mut buffer = BufWriter::new(&mut *audio);
        serde_json::to_writer(
            &mut buffer,
            &Metadata {
                schema_version: 1,
                start_position: layout.start_position,
                salvaged,
                discontinuities: &discontinuities,
            },
        )?;
        buffer.flush()?;
    }
    let metadata_bytes = u32::try_from(audio.stream_position()? - size_offset - 4)
        .map_err(|_| invalid("take metadata too large for a WAV chunk"))?;
    if metadata_bytes % 2 == 1 {
        audio.write_all(&[0])?;
    }
    let end = audio.stream_position()?;
    audio.seek(SeekFrom::Start(size_offset))?;
    audio.write_all(&metadata_bytes.to_le_bytes())?;
    layout.update_sizes(audio, data_bytes, end)?;
    audio.sync_all()?;
    audio.rewind()?;
    let mut sha = Sha256::new();
    io::copy(audio, &mut sha)?;
    Ok(TakeRecord {
        path: PathBuf::new(),
        sha256: sha.finalize().into(),
        frames: data_bytes / u64::from(layout.frame_bytes()),
        sample_rate: layout.sample_rate,
        channels: layout.channels,
        format: layout.format,
        start_position: layout.start_position,
        discontinuities,
        salvaged,
        waveform: None,
    })
}

struct Publication<'a> {
    directory: &'a File,
    root: &'a Path,
    path: &'a Path,
    stage: &'a File,
}

impl Publication<'_> {
    fn publish(&self, name: &str, mut record: TakeRecord) -> io::Result<TakeRecord> {
        let _lock = DirectoryLock::new(self.directory)?;
        let chosen = if record.salvaged {
            let basename = self
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix(PREFIX))
                .ok_or_else(|| corrupt("invalid take staging directory name"))?;
            let mut suffix = 0_u64;
            loop {
                let candidate = format!("salvaged-{basename}-{suffix}.wav");
                match self.rename(&candidate) {
                    Err(Errno::EXIST) => suffix += 1,
                    result => {
                        result?;
                        break candidate;
                    }
                }
            }
        } else {
            self.rename(name)?;
            name.to_owned()
        };
        self.stage.sync_all()?;
        self.directory.sync_all()?;
        // The take is already durable. A cleanup failure should never make a
        // caller retry a publish that succeeded.
        let _ = rustix::fs::unlinkat(self.stage, JOURNAL, rustix::fs::AtFlags::empty());
        let _ = fs::remove_dir(self.path);
        record.path = self.root.join(chosen);
        Ok(record)
    }

    fn rename(&self, name: &str) -> Result<(), Errno> {
        renameat_with(
            self.stage,
            AUDIO,
            self.directory,
            name,
            RenameFlags::NOREPLACE,
        )
    }
}

fn open_stage_file(stage: &File, name: &str) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, openat};
    let file = File::from(openat(
        stage,
        name,
        OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(corrupt(
            "staged take entry must be an unshared regular file",
        ));
    }
    Ok(file)
}

struct JournalContents {
    events: Vec<(u64, Discontinuity)>,
    sealed_bytes: Option<u64>,
}

fn read_journal(journal: &mut File) -> io::Result<JournalContents> {
    let mut events = Vec::new();
    let mut sealed = None::<u64>;
    let mut reader = BufReader::new(&mut *journal);
    let mut line = Vec::new();
    let mut complete_bytes = 0;
    loop {
        line.clear();
        let len = (&mut reader)
            .take(MAX_JOURNAL_LINE)
            .read_until(b'\n', &mut line)?;
        if len == 0 {
            break;
        }
        if line.last() != Some(&b'\n') {
            if len as u64 == MAX_JOURNAL_LINE {
                return Err(corrupt("oversized take journal entry"));
            }
            break;
        }
        match serde_json::from_slice(&line)? {
            JournalEntry::Event { at_frame, event } if sealed.is_none() => {
                events.push((at_frame, event));
            }
            JournalEntry::Event { .. } => return Err(corrupt("take event after seal")),
            JournalEntry::Seal { data_bytes } => {
                sealed = Some(sealed.map_or(data_bytes, |prior| prior.min(data_bytes)));
            }
        }
        complete_bytes += len as u64;
    }
    journal.seek(SeekFrom::Start(complete_bytes))?;
    // Leave any torn trailing entry intact until the entire stage is parsed.
    Ok(JournalContents {
        events,
        sealed_bytes: sealed,
    })
}

fn recover(directory: &File, root: &Path, path: &Path) -> io::Result<Option<TakeRecord>> {
    use rustix::fs::{Mode, OFlags, openat};
    let stage = File::from(openat(
        directory,
        path.file_name()
            .ok_or_else(|| corrupt("invalid take staging path"))?,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let mut audio = open_stage_file(&stage, AUDIO)?;
    match flock(&audio, FlockOperation::NonBlockingLockExclusive) {
        Err(Errno::WOULDBLOCK) => return Ok(None),
        result => result?,
    }
    let layout = Layout::recover(&mut audio)?;
    let mut journal = open_stage_file(&stage, JOURNAL)?;
    let JournalContents {
        events,
        sealed_bytes,
    } = read_journal(&mut journal)?;
    let extent = audio.metadata()?.len() - HEADER_BYTES;
    let extent = sealed_bytes.map_or(extent, |cap| extent.min(cap));
    let frame_bytes = u64::from(layout.frame_bytes());
    let data_bytes = extent - extent % frame_bytes;
    let frames = data_bytes / frame_bytes;
    let discontinuities = events
        .into_iter()
        .filter_map(|(at_frame, event)| (at_frame <= frames).then_some(event))
        .collect();
    let journal_bytes = journal.stream_position()?;
    journal.set_len(journal_bytes)?;
    let record = seal(
        &mut audio,
        &mut journal,
        layout,
        data_bytes,
        discontinuities,
        true,
    )?;
    Publication {
        directory,
        root,
        path,
        stage: &stage,
    }
    .publish("", record)
    .map(Some)
}

pub(crate) fn salvage(root: &Path) -> io::Result<SalvageReport> {
    let root = root.canonicalize()?;
    let directory = File::open(&root)?;
    let paths = {
        // Exclude staging directories still being initialized.
        let _lock = DirectoryLock::new(&directory)?;
        let mut paths = Vec::new();
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            if entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(PREFIX.as_bytes())
            {
                paths.push(entry.path());
            }
        }
        paths
    };
    let mut report = SalvageReport::default();
    for path in paths {
        match recover(&directory, &root, &path) {
            Ok(Some(record)) => report.recovered.push(record),
            Ok(None) => {}
            Err(error) => report.failed.push(SalvageFailure { path, error }),
        }
    }
    Ok(report)
}
