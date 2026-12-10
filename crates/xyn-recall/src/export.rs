//! Explicit WAV export. Prepare storage off-thread, copy bounded chunks between drains,
//! then move the sealed snapshot onto an I/O thread. The capture worker never waits for I/O.

use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use sha2::{Digest, Sha256};

use crate::{BudgetError, CaptureWorker, GapKind, Reservation, Segment, registry::ExportAccess};

const COPY_FRAMES: u64 = 4096;

#[derive(Debug, Clone)]
pub enum Selection {
    LastSeconds(u32),
    Sequences(std::ops::Range<u64>),
    Frames(std::ops::Range<u64>),
}

#[derive(Debug, Clone, Copy)]
pub enum WavFormat {
    Float32,
    Pcm24,
}

#[derive(Debug)]
pub enum ExportError {
    PermissionDenied,
    InvalidRange,
    FutureAudio,
    InvalidSamplerRate,
    TooLarge,
    WrongSource,
    Cleared,
    Incomplete,
    PathEscape,
    Budget(BudgetError),
    Io(io::Error),
}

impl From<io::Error> for ExportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Gap {
    pub kind: GapKind,
    pub frames: std::ops::Range<u64>,
}

#[derive(Debug)]
pub struct ExportReport {
    pub frames: u64,
    pub sample_rate: u32,
    pub gaps: Vec<Gap>,
    pub disconnect: Option<crate::Disconnect>,
}

struct Audio(Vec<f32>);

/// Metadata from the WAV bytes published by a sampler export.
#[derive(Debug)]
pub struct SamplerAsset {
    pub sha256: String,
    pub report: ExportReport,
}

pub struct Export<'a> {
    access: ExportAccess<'a>,
    generation: u128,
    start: u64,
    end: u64,
    next: u64,
    samples: Audio,
    channels: u8,
    sample_rate: u32,
    gaps: Vec<Gap>,
    _reservation: Reservation,
}

pub struct SealedExport<'a> {
    export: Export<'a>,
    expired_until: u64,
    disconnect: Option<crate::Disconnect>,
}

impl std::fmt::Debug for Export<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Export")
            .field("frames", &(self.start..self.end))
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for SealedExport<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedExport")
            .field("export", &self.export)
            .finish_non_exhaustive()
    }
}

/// Captures only source identity, geometry and generation. Holds no worker borrow.
#[derive(Debug)]
pub struct ExportPlan<'a> {
    access: ExportAccess<'a>,
    generation: u128,
    start: u64,
    end: u64,
    samples: usize,
    gap_count: usize,
    bytes: usize,
    channels: u8,
    sample_rate: u32,
}

impl<'a> ExportAccess<'a> {
    fn check_authority(&self) -> Result<(), ExportError> {
        if self.authority.is_some_and(|authority| !authority.allowed()) {
            return Err(ExportError::PermissionDenied);
        }
        Ok(())
    }

    /// O(1). Select a range without reserving or initializing memory.
    pub fn begin<const N: usize>(
        self,
        worker: &CaptureWorker<N>,
        selection: Selection,
    ) -> Result<ExportPlan<'a>, ExportError> {
        self.check_authority()?;
        if !Arc::ptr_eq(self.shared, &worker.shared) {
            return Err(ExportError::WrongSource);
        }
        let config = worker.config();
        let (start, end) = match selection {
            Selection::LastSeconds(seconds) => (
                worker
                    .end_frame
                    .saturating_sub(u64::from(seconds) * u64::from(config.sample_rate))
                    .max(config.first_frame),
                worker.end_frame,
            ),
            Selection::Frames(range) => {
                if range.start < config.first_frame {
                    return Err(ExportError::InvalidRange);
                }
                (range.start, range.end)
            }
            Selection::Sequences(range) => {
                let frame = |sequence| {
                    worker
                        .geometry
                        .sequence_frame(sequence)
                        .ok_or(ExportError::InvalidRange)
                };
                (frame(range.start)?, frame(range.end)?)
            }
        };
        let frames = end
            .checked_sub(start)
            .filter(|&count| count > 0)
            .ok_or(ExportError::InvalidRange)?;
        if end > worker.end_frame {
            return Err(ExportError::FutureAudio);
        }
        let samples = usize::try_from(frames)
            .ok()
            .and_then(|n| n.checked_mul(usize::from(config.channels)))
            .ok_or(ExportError::TooLarge)?;
        let pcm_bytes = samples
            .checked_mul(size_of::<f32>())
            .filter(|&n| n <= u32::MAX as usize - 64)
            .ok_or(ExportError::TooLarge)?;
        // At most one gap per intersected block, plus the expired prefix and boundary slots.
        let gap_count = usize::try_from(frames.div_ceil(worker.geometry.frames_per_block) + 3)
            .map_err(|_| ExportError::TooLarge)?;
        let bytes = gap_count
            .checked_mul(size_of::<Gap>())
            .and_then(|n| n.checked_add(pcm_bytes))
            .ok_or(ExportError::TooLarge)?;
        Ok(ExportPlan {
            access: self,
            generation: worker.generation,
            start,
            end,
            samples,
            gap_count,
            bytes,
            channels: config.channels,
            sample_rate: config.sample_rate,
        })
    }
}

impl<'a> ExportPlan<'a> {
    /// O(selected samples), off the capture worker. Can run while that worker drains.
    pub fn allocate(self) -> Result<Export<'a>, ExportError> {
        self.access.check_authority()?;
        let reservation = self
            .access
            .pool
            .reserve(self.bytes)
            .map_err(ExportError::Budget)?;
        let mut pcm = Vec::new();
        pcm.try_reserve_exact(self.samples)
            .map_err(|_| ExportError::Budget(BudgetError::AllocationFailed))?;
        pcm.resize(self.samples, 0.0);
        let mut gaps = Vec::new();
        gaps.try_reserve_exact(self.gap_count)
            .map_err(|_| ExportError::Budget(BudgetError::AllocationFailed))?;
        Ok(Export {
            access: self.access,
            generation: self.generation,
            start: self.start,
            end: self.end,
            next: self.start,
            samples: Audio(pcm),
            channels: self.channels,
            sample_rate: self.sample_rate,
            gaps,
            _reservation: reservation,
        })
    }
}

impl<'a> Export<'a> {
    fn check<const N: usize>(&self, worker: &CaptureWorker<N>) -> Result<(), ExportError> {
        self.access.check_authority()?;
        if !Arc::ptr_eq(self.access.shared, &worker.shared) {
            return Err(ExportError::WrongSource);
        }
        if self.generation != worker.generation {
            return Err(ExportError::Cleared);
        }
        Ok(())
    }

    /// Copy up to 4096 frames with no allocation. O(log ring blocks + copied samples).
    /// Drain between calls so writers can progress. Returns true when the range is copied.
    pub fn copy_next<const N: usize>(
        &mut self,
        worker: &CaptureWorker<N>,
    ) -> Result<bool, ExportError> {
        self.check(worker)?;
        let end = self.next.saturating_add(COPY_FRAMES).min(self.end);
        for segment in worker
            .read_frames(self.next..end)
            .expect("ordered export range")
        {
            match segment {
                Segment::Audio {
                    frames, samples, ..
                } => {
                    let offset = (frames.start - self.start) as usize * usize::from(self.channels);
                    self.samples.0[offset..offset + samples.len()].copy_from_slice(samples);
                }
                Segment::Gap { kind, frames } => {
                    if let Some(last) = self.gaps.last_mut()
                        && last.kind == kind
                        && last.frames.end == frames.start
                    {
                        last.frames.end = frames.end;
                    } else {
                        self.gaps.push(Gap { kind, frames });
                    }
                }
            }
        }
        self.next = end;
        Ok(end == self.end)
    }

    /// O(1) apart from reclamation if abandoned. Revalidate the retention boundary so
    /// a block copied earlier but overwritten during copying is disclosed as expired.
    pub fn seal<const N: usize>(
        self,
        worker: &CaptureWorker<N>,
    ) -> Result<SealedExport<'a>, ExportError> {
        self.check(worker)?;
        if self.next != self.end {
            return Err(ExportError::Incomplete);
        }
        let expired_until = worker
            .retention_start(worker.end_frame)
            .clamp(self.start, self.end);
        let disconnect = worker
            .disconnect_marker()
            .filter(|marker| (self.start..=self.end).contains(&marker.frame));
        Ok(SealedExport {
            export: self,
            expired_until,
            disconnect,
        })
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.0.fill(0.0);
        std::hint::black_box(&self.0);
    }
}

impl SealedExport<'_> {
    /// O(samples + gaps). Writes only on this call. Gaps are silence of the reported length.
    /// Pass a single filename within the caller's directory. The directory is pinned on Linux.
    /// Run on an I/O thread so capture and drain can continue after sealing.
    pub fn write(
        self,
        directory: &Path,
        name: &OsStr,
        format: WavFormat,
    ) -> Result<ExportReport, ExportError> {
        self.write_inner(directory, name, format, publish_wav, File::sync_all, None)
    }

    /// O(samples + gaps). Publish a PCM24 WAV and hash its actual encoded
    /// bytes. Returns metadata for a caller to register with the sampler.
    pub fn write_for_sampler(
        self,
        directory: &Path,
        name: &OsStr,
    ) -> Result<SamplerAsset, ExportError> {
        if !(8_000..=384_000).contains(&self.export.sample_rate) {
            return Err(ExportError::InvalidSamplerRate);
        }
        // Canonical PCM24 RIFF header, samples and at most one pad byte.
        if self.export.samples.0.len() as u64 * 3 + 45 > (1 << 30) {
            return Err(ExportError::TooLarge);
        }
        let mut digest = Sha256::new();
        let report = self.write_inner(
            directory,
            name,
            WavFormat::Pcm24,
            publish_wav,
            File::sync_all,
            Some(&mut digest),
        )?;
        Ok(SamplerAsset {
            sha256: format!("{:x}", digest.finalize()),
            report,
        })
    }

    fn write_inner(
        mut self,
        directory: &Path,
        name: &OsStr,
        format: WavFormat,
        publish: impl FnOnce(&Path, &Path, bool) -> io::Result<()>,
        sync_directory: impl FnOnce(&File) -> io::Result<()>,
        digest: Option<&mut Sha256>,
    ) -> Result<ExportReport, ExportError> {
        let publication = self
            .export
            .access
            .authority
            .map(|authority| authority.publication().ok_or(ExportError::PermissionDenied))
            .transpose()?;
        let path = destination_name(name)?;
        let dir = File::open(directory)?;
        if !dir.metadata()?.is_dir() {
            return Err(ExportError::PathEscape);
        }
        let pinned = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        let target = pinned.join(path);
        if fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.is_symlink()) {
            return Err(ExportError::PathEscape);
        }

        let export = &mut self.export;
        if self.expired_until > export.start {
            let samples =
                (self.expired_until - export.start) as usize * usize::from(export.channels);
            export.samples.0[..samples].fill(0.0);
            export
                .gaps
                .retain(|gap| gap.frames.end > self.expired_until);
            if let Some(first) = export.gaps.first_mut() {
                first.frames.start = first.frames.start.max(self.expired_until);
            }
            export.gaps.insert(
                0,
                Gap {
                    kind: GapKind::Expired,
                    frames: export.start..self.expired_until,
                },
            );
        }

        let (temp, file) = Temp::create(&pinned, path)?;
        let mut writer = BufWriter::new(WavFile { file, digest });
        write_wav(
            &mut writer,
            &export.samples.0,
            export.channels,
            export.sample_rate,
            format,
        )?;
        writer.flush()?;
        writer.get_ref().file.sync_all()?;
        if publication.as_ref().is_some_and(|lease| !lease.allowed()) {
            return Err(ExportError::PermissionDenied);
        }
        publish(&temp.0, &target, publication.is_some())?;
        drop(temp);
        if let Some(lease) = &publication
            && !lease.allowed()
        {
            return withdraw(&target, &dir, lease);
        }
        let synced = sync_directory(&dir);
        if let Some(lease) = &publication
            && !lease.allowed()
        {
            return withdraw(&target, &dir, lease);
        }
        synced?;
        Ok(ExportReport {
            frames: export.end - export.start,
            sample_rate: export.sample_rate,
            gaps: std::mem::take(&mut export.gaps),
            disconnect: self.disconnect,
        })
    }
}

struct WavFile<'a> {
    file: File,
    digest: Option<&'a mut Sha256>,
}

impl Write for WavFile<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        if let Some(digest) = &mut self.digest {
            digest.update(&bytes[..written]);
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn publish_wav(from: &Path, to: &Path, managed: bool) -> io::Result<()> {
    if managed {
        // A withdrawable publication must not replace the caller's earlier export.
        // A same-directory hard link publishes the complete inode without clobbering.
        fs::hard_link(from, to)
    } else {
        fs::rename(from, to)
    }
}

fn withdraw<T>(
    target: &Path,
    directory: &File,
    lease: &crate::policy::Publication<'_>,
) -> Result<T, ExportError> {
    match fs::remove_file(target) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    directory.sync_all()?;
    lease.withdraw();
    Err(ExportError::PermissionDenied)
}

fn destination_name(name: &OsStr) -> Result<&Path, ExportError> {
    let path = Path::new(name);
    if !matches!(path.components().next(), Some(Component::Normal(n)) if n == name) {
        return Err(ExportError::PathEscape);
    }
    Ok(path)
}

struct Temp(PathBuf);

impl Temp {
    fn create(directory: &Path, target: &Path) -> io::Result<(Self, File)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let name = format!(
                ".xyn-recall-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            if Path::new(&name) == target {
                continue;
            }
            let path = directory.join(name);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(file) => return Ok((Self(path), file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn write_wav(
    mut w: impl Write,
    samples: &[f32],
    channels: u8,
    rate: u32,
    format: WavFormat,
) -> Result<(), ExportError> {
    let (code, bytes, fact) = match format {
        WavFormat::Float32 => (3u16, 4u16, 12u32),
        WavFormat::Pcm24 => (1, 3, 0),
    };
    let align = bytes * u16::from(channels);
    let byte_rate = rate
        .checked_mul(u32::from(align))
        .ok_or(ExportError::TooLarge)?;
    let data = u32::try_from(samples.len()).map_err(|_| ExportError::TooLarge)? * u32::from(bytes);
    let padding = data % 2;
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + fact + data + padding).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&code.to_le_bytes())?;
    w.write_all(&u16::from(channels).to_le_bytes())?;
    w.write_all(&rate.to_le_bytes())?;
    w.write_all(&byte_rate.to_le_bytes())?;
    w.write_all(&align.to_le_bytes())?;
    w.write_all(&(bytes * 8).to_le_bytes())?;
    if fact != 0 {
        w.write_all(b"fact")?;
        w.write_all(&4u32.to_le_bytes())?;
        w.write_all(&(data / u32::from(align)).to_le_bytes())?;
    }
    w.write_all(b"data")?;
    w.write_all(&data.to_le_bytes())?;
    for &sample in samples {
        match format {
            WavFormat::Float32 => w.write_all(&sample.to_le_bytes())?,
            WavFormat::Pcm24 => {
                let pcm = (sample * 8_388_608.0).round() as i32;
                w.write_all(&pcm.clamp(-8_388_608, 8_388_607).to_le_bytes()[..3])?;
            }
        }
    }
    if padding != 0 {
        w.write_all(&[0])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SourceConfig,
        registry::{Consent, RegistryError, SourceKind, SourceRegistry},
    };

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "xyn-export-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn registry(rate: u32) -> SourceRegistry<1> {
        let mut registry = SourceRegistry::new(crate::DEFAULT_CAP_BYTES);
        registry
            .register(
                1,
                SourceKind::System,
                SourceConfig {
                    sample_rate: rate,
                    seconds: 1,
                    channels: 1,
                    queue_blocks: 1,
                    first_frame: 50,
                },
            )
            .unwrap();
        registry.enable(1, Consent::Enable).unwrap();
        registry
    }

    fn managed_source() -> (crate::policy::PolicyRegistry<1>, crate::policy::GrantHandle) {
        use crate::policy::{Descriptor, PolicyRegistry, SourceClass, SourceId};
        let mut registry = PolicyRegistry::new(1 << 20, 16);
        let grant = registry
            .register(
                Descriptor {
                    id: SourceId(1),
                    class: SourceClass::Microphone,
                },
                SourceConfig {
                    sample_rate: 8,
                    seconds: 1,
                    channels: 1,
                    queue_blocks: 2,
                    first_frame: 0,
                },
            )
            .unwrap();
        grant.grant(0, Some(10)).unwrap();
        registry.start(SourceId(1), 0).unwrap();
        (registry, grant)
    }

    fn seal_first(worker: crate::policy::PolicyWorker<'_, 1>) -> SealedExport<'_> {
        worker.worker.drain();
        let mut export = worker
            .access
            .begin(worker.worker, Selection::Sequences(0..1))
            .unwrap()
            .allocate()
            .unwrap();
        assert!(export.copy_next(worker.worker).unwrap());
        export.seal(worker.worker).unwrap()
    }

    #[test]
    fn revocation_stops_capture_while_publication_is_blocked() {
        use crate::{PushOutcome, policy::SourceId};
        use std::{sync::mpsc, thread, time::Duration};

        let dir = Directory::new();
        let (mut registry, grant) = managed_source();
        let mut session = registry.session(SourceId(1)).unwrap();
        let (mut producer, worker) = session.split();
        assert_eq!(producer.push(1, &[0.5]), PushOutcome::Queued);
        let sealed = seal_first(worker);
        thread::scope(|scope| {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let (revoked_tx, revoked_rx) = mpsc::channel();
            let directory = &dir.0;
            let writer = scope.spawn(move || {
                sealed.write_inner(
                    directory,
                    OsStr::new("clip.wav"),
                    WavFormat::Pcm24,
                    |from, to, managed| {
                        entered_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        publish_wav(from, to, managed)
                    },
                    File::sync_all,
                    None,
                )
            });
            entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            scope.spawn(move || {
                grant.revoke(2);
                revoked_tx.send(()).unwrap();
            });
            let revoked = revoked_rx.recv_timeout(Duration::from_secs(2));
            let pushed = producer.push(2, &[1.0]);
            release_tx.send(()).unwrap();
            assert!(matches!(
                writer.join().unwrap(),
                Err(ExportError::PermissionDenied)
            ));
            assert!(revoked.is_ok());
            assert_eq!(pushed, PushOutcome::PermissionDenied);
        });
    }

    #[test]
    fn expiry_during_publication_withdraws_file_and_audits() {
        use crate::{
            PushOutcome,
            policy::{AuditKind, SourceId},
        };
        use std::{sync::mpsc, thread, time::Duration};

        let dir = Directory::new();
        let (mut registry, grant) = managed_source();
        let mut session = registry.session(SourceId(1)).unwrap();
        let (mut producer, worker) = session.split();
        assert_eq!(producer.push(1, &[0.5]), PushOutcome::Queued);
        let sealed = seal_first(worker);
        thread::scope(|scope| {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let directory = &dir.0;
            let writer = scope.spawn(move || {
                sealed.write_inner(
                    directory,
                    OsStr::new("clip.wav"),
                    WavFormat::Pcm24,
                    |from, to, managed| {
                        entered_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                        publish_wav(from, to, managed)
                    },
                    File::sync_all,
                    None,
                )
            });
            entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(producer.push(10, &[1.0]), PushOutcome::PermissionDenied);
            grant.grant(10, None).unwrap();
            release_tx.send(()).unwrap();
            assert!(matches!(
                writer.join().unwrap(),
                Err(ExportError::PermissionDenied)
            ));
        });
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
        assert_eq!(
            registry.audit().last().unwrap().kind,
            AuditKind::PublicationWithdrawn
        );
    }

    #[test]
    fn expiry_during_failed_directory_sync_withdraws_and_audits() {
        use crate::policy::{AuditKind, SourceId};

        let directory = Directory::new();
        let target = directory.0.join("clip.wav");
        let (mut registry, grant) = managed_source();
        let mut session = registry.session(SourceId(1)).unwrap();
        let (mut producer, worker) = session.split();
        producer.push(1, &[0.5]);
        let result = seal_first(worker).write_inner(
            &directory.0,
            OsStr::new("clip.wav"),
            WavFormat::Pcm24,
            publish_wav,
            |_| {
                assert!(target.is_file());
                grant.advance_clock(10);
                Err(io::Error::other("simulated directory sync failure"))
            },
            None,
        );
        assert!(!target.exists());
        assert!(matches!(result, Err(ExportError::PermissionDenied)));
        assert_eq!(
            registry.audit().last().unwrap().kind,
            AuditKind::PublicationWithdrawn
        );
    }

    #[test]
    fn managed_withdrawal_cannot_clobber_an_existing_file() {
        use crate::policy::SourceId;

        let dir = Directory::new();
        let target = dir.0.join("clip.wav");
        fs::write(&target, b"prior export").unwrap();
        let (mut registry, _) = managed_source();
        let mut session = registry.session(SourceId(1)).unwrap();
        let (mut producer, worker) = session.split();
        producer.push(1, &[0.5]);
        let result = seal_first(worker).write(&dir.0, OsStr::new("clip.wav"), WavFormat::Pcm24);
        assert!(
            matches!(result, Err(ExportError::Io(error)) if error.kind() == io::ErrorKind::AlreadyExists)
        );
        assert_eq!(fs::read(target).unwrap(), b"prior export");
    }

    #[test]
    fn consent_is_per_source_and_logout_or_drop_releases_capture() {
        let mut registry = registry(4);
        for (id, kind) in [
            (2, SourceKind::Microphone),
            (3, SourceKind::Call),
            (4, SourceKind::Unknown),
            (5, SourceKind::Instrument),
        ] {
            registry
                .register(
                    id,
                    kind,
                    SourceConfig {
                        channels: 1,
                        ..SourceConfig::default()
                    },
                )
                .unwrap();
            assert!(!registry.is_capturing(id));
            assert!(matches!(registry.capture(id), Err(RegistryError::Disabled)));
        }
        for id in [2, 3, 4] {
            assert_eq!(
                registry.enable(id, Consent::Enable),
                Err(RegistryError::ConsentRequired)
            );
        }
        registry.enable(2, Consent::AllowSensitiveSource).unwrap();
        assert!(registry.is_capturing(2));
        assert!(!registry.is_capturing(3));
        let capture = registry.capture(1).unwrap();
        let indicator = capture.indicator();
        capture.producer.push(&[0.5]);
        capture.worker.drain();
        capture.producer.set_paused(true);
        assert!(!indicator.is_capturing());
        capture.producer.set_paused(false);
        assert!(indicator.is_capturing());
        registry.logout();
        assert!(!indicator.is_capturing());
        registry.enable(1, Consent::Enable).unwrap();
        let capture = registry.capture(1).unwrap();
        assert_eq!(capture.worker.end_frame, 50);
        let indicator = capture.indicator();
        drop(registry);
        assert!(!indicator.is_capturing());
    }

    #[test]
    fn writes_exact_duration_and_reports_drops_in_both_formats() {
        for format in [WavFormat::Float32, WavFormat::Pcm24] {
            let directory = Directory::new();
            let mut registry = registry(3);
            let capture = registry.capture(1).unwrap();
            capture.producer.push(&[0.5]);
            capture.producer.push(&[0.7]); // queue full
            capture.worker.drain();
            capture.producer.push(&[-0.5]);
            capture.worker.drain();
            let mut job = capture
                .export
                .begin(capture.worker, Selection::LastSeconds(1))
                .unwrap()
                .allocate()
                .unwrap();
            assert!(job.copy_next(capture.worker).unwrap());
            let sealed = job.seal(capture.worker).unwrap();
            let report = std::thread::scope(|scope| {
                let path = &directory.0;
                let io = scope
                    .spawn(move || sealed.write(path, OsStr::new("clip.wav"), format).unwrap());
                capture.producer.push(&[1.0]);
                capture.worker.drain();
                io.join().unwrap()
            });
            assert_eq!((report.frames, report.sample_rate), (3, 3));
            assert_eq!(
                report.gaps,
                [Gap {
                    kind: GapKind::Dropped,
                    frames: 51..52
                }]
            );
            let wav = fs::read(directory.0.join("clip.wav")).unwrap();
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(
                u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize,
                wav.len() - 8
            );
            match format {
                WavFormat::Float32 => {
                    assert_eq!(&wav[48..52], b"data");
                    assert_eq!(
                        &wav[56..],
                        [0.5f32, 0.0, -0.5].map(f32::to_le_bytes).as_flattened()
                    );
                }
                WavFormat::Pcm24 => {
                    assert_eq!(&wav[36..40], b"data");
                    assert_eq!(&wav[44..], &[0, 0, 64, 0, 0, 0, 0, 0, 192, 0]);
                }
            }
        }
    }

    #[test]
    fn detects_overwrite_of_an_already_copied_block() {
        let mut registry = registry(4097);
        let capture = registry.capture(1).unwrap();
        for _ in 0..4097 {
            capture.producer.push(&[0.5]);
            capture.worker.drain();
        }
        let mut job = capture
            .export
            .begin(capture.worker, Selection::Sequences(0..4097))
            .unwrap()
            .allocate()
            .unwrap();
        assert!(!job.copy_next(capture.worker).unwrap());
        capture.producer.push(&[1.0]);
        capture.worker.drain();
        assert!(job.copy_next(capture.worker).unwrap());
        let directory = Directory::new();
        let report = job
            .seal(capture.worker)
            .unwrap()
            .write(&directory.0, OsStr::new("clip.wav"), WavFormat::Float32)
            .unwrap();
        assert_eq!(
            report.gaps,
            [Gap {
                kind: GapKind::Expired,
                frames: 50..51
            }]
        );
        let wav = fs::read(directory.0.join("clip.wav")).unwrap();
        assert_eq!(
            &wav[56..64],
            [0.0f32, 0.5].map(f32::to_le_bytes).as_flattened()
        );
        assert_eq!(&wav[wav.len() - 4..], &0.5f32.to_le_bytes());
    }

    #[test]
    fn rejects_escapes_and_cleans_up_an_interrupted_publication() {
        use std::os::unix::fs::symlink;
        let directory = Directory::new();
        let outside = Directory::new();
        let destination = outside.0.join("outside.wav");
        symlink(&destination, directory.0.join("link.wav")).unwrap();
        let mut registry = registry(4);
        fn make(registry: &mut SourceRegistry<1>) -> SealedExport<'_> {
            // Each attempt starts with independent capture state.
            let capture = registry.capture(1).unwrap();
            capture.producer.push(&[0.5]);
            capture.worker.drain();
            let mut export = capture
                .export
                .begin(capture.worker, Selection::LastSeconds(1))
                .unwrap()
                .allocate()
                .unwrap();
            export.copy_next(capture.worker).unwrap();
            export.seal(capture.worker).unwrap()
        }
        for name in [
            "../outside.wav",
            "/tmp/escape.wav",
            "link.wav",
            "nested/clip.wav",
        ] {
            assert!(matches!(
                make(&mut registry).write(&directory.0, OsStr::new(name), WavFormat::Pcm24),
                Err(ExportError::PathEscape)
            ));
        }
        let result = make(&mut registry).write_inner(
            &directory.0,
            OsStr::new("clip.wav"),
            WavFormat::Pcm24,
            |_, _, _| {
                Err(io::Error::other(
                    "simulated failure immediately before rename",
                ))
            },
            File::sync_all,
            None,
        );
        assert!(matches!(result, Err(ExportError::Io(_))));
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    }
}

#[cfg(test)]
mod bounded_inputs {
    use std::os::unix::ffi::OsStrExt;

    use proptest::prelude::*;

    use super::*;
    use crate::{
        SourceConfig,
        registry::{Consent, SourceKind, SourceRegistry},
    };

    fn config() -> ProptestConfig {
        let mut config = ProptestConfig::with_source_file(file!());
        if std::env::var_os("PROPTEST_CASES").is_none() {
            config.cases = 32;
        }
        config
    }

    proptest! {
        #![proptest_config(config())]
        #[test]
        fn ranges_reserve_only_bounded_capture_bytes(
            start in prop_oneof![0u64..8, any::<u64>()],
            end in prop_oneof![0u64..8, any::<u64>()],
        ) {
            let mut registry = SourceRegistry::<1>::new(1 << 20);
            registry.register(1,SourceKind::System,SourceConfig {
                sample_rate:4,channels:1,seconds:1,queue_blocks:4,first_frame:0,
            }).unwrap();
            registry.enable(1,Consent::Enable).unwrap();
            let capture = registry.capture(1).unwrap();
            for _ in 0..4 { capture.producer.push(&[0.5]); }
            capture.worker.drain();
            let measured = allocation_counter::measure(|| {
                match capture.export.begin(capture.worker,Selection::Sequences(start..end)) {
                    Ok(plan) => {
                        let mut export = plan.allocate().unwrap();
                        assert!(start < end && end <= 4);
                        assert!(export.copy_next(capture.worker).unwrap());
                        assert!(export.seal(capture.worker).is_ok());
                    }
                    Err(ExportError::InvalidRange) => assert!(start >= end),
                    Err(ExportError::FutureAudio) => assert!(end > 4),
                    Err(error) => panic!("unexpected selection error: {error:?}"),
                }
            });
            prop_assert!(measured.bytes_max < 4096);
        }

        #[test]
        fn filenames_are_single_components_or_typed_rejections(bytes in prop::collection::vec(any::<u8>(),0..256)) {
            let name = OsStr::from_bytes(&bytes);
            let measured = allocation_counter::measure(|| match destination_name(name) {
                Ok(path) => {
                    assert_eq!(path.file_name(), Some(name));
                    assert_eq!(path.parent(), Some(Path::new("")));
                    assert!(!bytes.contains(&b'/'));
                }
                Err(ExportError::PathEscape) => assert!(
                    bytes.is_empty() || bytes.contains(&b'/') || bytes == b"." || bytes == b".."
                ),
                Err(error) => panic!("unexpected filename error: {error:?}"),
            });
            prop_assert_eq!(measured.count_total,0);
        }
    }
}

#[cfg(test)]
#[test]
fn clearing_after_planning_invalidates_prepared_export() {
    let mut registry = crate::registry::SourceRegistry::<1>::new(1 << 20);
    registry
        .register(
            1,
            crate::registry::SourceKind::System,
            crate::SourceConfig {
                channels: 1,
                sample_rate: 4,
                seconds: 1,
                queue_blocks: 4,
                first_frame: 0,
            },
        )
        .unwrap();
    registry
        .enable(1, crate::registry::Consent::Enable)
        .unwrap();
    let capture = registry.capture(1).unwrap();
    capture.producer.push(&[0.5]);
    capture.worker.drain();
    let plan = capture
        .export
        .begin(capture.worker, Selection::Sequences(0..1))
        .unwrap();
    capture.worker.clear(capture.producer).unwrap();
    let mut export = plan.allocate().unwrap();
    assert!(matches!(
        export.copy_next(capture.worker),
        Err(ExportError::Cleared)
    ));
}
