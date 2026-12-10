use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering},
};

use crate::audio;
use crate::{
    AssetHash, AudioFormat, AudioInfo, AudioSpec, Error, MAX_CHANNELS, ensure_unchanged,
    hash_reader,
};

const VERSION: u32 = 2;
const MAGIC: &[u8; 4] = b"XYNW";
const HEADER_BYTES: usize = 64;
const PEAK_BYTES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Zoom {
    Frames256,
    Frames1024,
    Frames4096,
}

impl Zoom {
    pub const ALL: [Self; 3] = [Self::Frames256, Self::Frames1024, Self::Frames4096];

    pub const fn frames(self) -> u64 {
        match self {
            Self::Frames256 => 256,
            Self::Frames1024 => 1024,
            Self::Frames4096 => 4096,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Peak {
    pub min: f32,
    pub max: f32,
}

impl Peak {
    const EMPTY: Self = Self {
        min: f32::INFINITY,
        max: f32::NEG_INFINITY,
    };

    fn include(&mut self, value: f32) {
        self.min = self.min.min(value);
        self.max = self.max.max(value);
    }
}

/// A random-access handle to a complete cache file. Holding it open keeps its
/// contents stable if another importer atomically replaces the path.
#[derive(Debug)]
pub struct Waveform {
    file: File,
    hash: AssetHash,
    info: AudioInfo,
    path: PathBuf,
}

impl Waveform {
    pub fn hash(&self) -> AssetHash {
        self.hash
    }

    pub fn info(&self) -> AudioInfo {
        self.info
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn point_count(&self, zoom: Zoom) -> u64 {
        self.info.frames.div_ceil(zoom.frames())
    }

    /// Read one min/max pair per channel at the selected zoom and point.
    /// O(channels) time and one seek. `peaks` must have exactly one slot per channel.
    pub fn read_point(&mut self, zoom: Zoom, point: u64, peaks: &mut [Peak]) -> Result<(), Error> {
        let channels = self.info.spec.channels;
        if peaks.len() != channels || point >= self.point_count(zoom) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid waveform point or channel buffer",
            )
            .into());
        }
        let index = record_index(self.info.frames, zoom, point);
        let offset = HEADER_BYTES as u64 + index * (channels * PEAK_BYTES) as u64;
        self.file.seek(SeekFrom::Start(offset))?;
        let mut bytes = [0; MAX_CHANNELS * PEAK_BYTES];
        self.file.read_exact(&mut bytes[..channels * PEAK_BYTES])?;
        let (pairs, _) = bytes.as_chunks::<PEAK_BYTES>();
        for (pair, peak) in pairs.iter().zip(peaks) {
            let min = f32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]);
            let max = f32::from_le_bytes([pair[4], pair[5], pair[6], pair[7]]);
            if !min.is_finite() || !max.is_finite() || min > max {
                return Err(Error::InvalidCache("invalid peak pair"));
            }
            *peak = Peak { min, max };
        }
        Ok(())
    }
}

/// Open a cache by the asset's SHA-256 or build it atomically in `cache_dir`.
/// Cache hits take O(encoded bytes) for hashing. Misses add one streaming
/// decode and O(frames × channels) peak work with fixed-size peak accumulators.
pub fn open_waveform(
    source: impl AsRef<Path>,
    cache_dir: impl AsRef<Path>,
) -> Result<Waveform, Error> {
    open_waveform_file(File::open(source)?, cache_dir)
}

/// Build or open a waveform using an already opened asset descriptor.
/// Same complexity as `open_waveform`; the descriptor is rewound.
pub fn open_waveform_file(source: File, cache_dir: impl AsRef<Path>) -> Result<Waveform, Error> {
    open_with(source, cache_dir.as_ref(), |file, builder| {
        audio::decode(file, |spec, samples| builder.push(spec.channels, samples))
    })
}

fn open_with(
    mut source: File,
    cache_dir: &Path,
    decode: impl FnOnce(File, &mut PeakBuilder<BufWriter<&mut File>>) -> Result<AudioInfo, Error>,
) -> Result<Waveform, Error> {
    let original = source.metadata()?;
    source.rewind()?;
    let hash = hash_reader(&mut source)?;
    ensure_unchanged(&source, &original)?;

    let path = cache_dir.join(format!("{hash}.xynwave"));
    match File::open(&path) {
        Ok(mut file) => match read_header(&mut file, hash) {
            Ok(info) => {
                ensure_unchanged(&source, &original)?;
                return Ok(Waveform {
                    file,
                    hash,
                    info,
                    path,
                });
            }
            Err(Error::InvalidCache(_)) => {}
            Err(error) => return Err(error),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    fs::create_dir_all(cache_dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(cache_dir)?;
    source.rewind()?;
    let mut builder = PeakBuilder::new(BufWriter::new(temp.as_file_mut()))?;
    let info = decode(source.try_clone()?, &mut builder)?;
    builder.finish(info, hash)?;
    ensure_unchanged(&source, &original)?;
    temp.as_file().sync_all()?;

    let file = temp.persist(&path).map_err(|err| err.error)?;
    File::open(cache_dir)?.sync_all()?;
    Ok(Waveform {
        file,
        hash,
        info,
        path,
    })
}

// Points are written in order of the frame completing each window. Ties
// break from finest to coarsest. Any final partial windows follow all
// complete points, also from finest to coarsest.
fn record_index(frames: u64, zoom: Zoom, point: u64) -> u64 {
    let width = zoom.frames();
    let preceding_zooms = &Zoom::ALL[..zoom as usize];
    if point < frames / width {
        let end = (point + 1) * width;
        let prior: u64 = Zoom::ALL.iter().map(|zoom| (end - 1) / zoom.frames()).sum();
        let ties = preceding_zooms
            .iter()
            .filter(|zoom| end.is_multiple_of(zoom.frames()))
            .count();
        prior + ties as u64
    } else {
        let complete: u64 = Zoom::ALL.iter().map(|zoom| frames / zoom.frames()).sum();
        let partial = preceding_zooms
            .iter()
            .filter(|zoom| !frames.is_multiple_of(zoom.frames()))
            .count();
        complete + partial as u64
    }
}

#[derive(Debug)]
struct Accumulator {
    frames: u64,
    peaks: [[Peak; MAX_CHANNELS]; Zoom::ALL.len()],
}

impl Accumulator {
    fn new() -> Self {
        Self {
            frames: 0,
            peaks: [[Peak::EMPTY; MAX_CHANNELS]; Zoom::ALL.len()],
        }
    }

    fn push(
        &mut self,
        channels: usize,
        samples: &[f32],
        mut emit: impl FnMut(Zoom, &[Peak]) -> io::Result<()>,
    ) -> io::Result<()> {
        for frame in samples.chunks_exact(channels) {
            self.frames += 1;
            for zoom in Zoom::ALL {
                let peaks = &mut self.peaks[zoom as usize][..channels];
                for (peak, &value) in peaks.iter_mut().zip(frame) {
                    peak.include(value);
                }
                if self.frames.is_multiple_of(zoom.frames()) {
                    emit(zoom, peaks)?;
                    peaks.fill(Peak::EMPTY);
                }
            }
        }
        Ok(())
    }

    fn partials(
        &self,
        channels: usize,
        mut emit: impl FnMut(&[Peak]) -> io::Result<()>,
    ) -> io::Result<()> {
        for zoom in Zoom::ALL {
            if !self.frames.is_multiple_of(zoom.frames()) {
                emit(&self.peaks[zoom as usize][..channels])?;
            }
        }
        Ok(())
    }
}

struct PeakBuilder<W> {
    output: W,
    accumulator: Accumulator,
}

impl<W: Write + Seek> PeakBuilder<W> {
    fn new(mut output: W) -> io::Result<Self> {
        output.write_all(&[0; HEADER_BYTES])?;
        Ok(Self {
            output,
            accumulator: Accumulator::new(),
        })
    }

    fn push(&mut self, channels: usize, samples: &[f32]) -> io::Result<()> {
        self.accumulator.push(channels, samples, |_, peaks| {
            write_point(&mut self.output, peaks)
        })
    }

    fn finish(mut self, info: AudioInfo, hash: AssetHash) -> io::Result<()> {
        self.accumulator.partials(info.spec.channels, |peaks| {
            write_point(&mut self.output, peaks)
        })?;
        self.output.seek(SeekFrom::Start(0))?;
        self.output.write_all(&encode_header(info, hash))?;
        self.output.flush()
    }
}

fn write_point(output: &mut impl Write, peaks: &[Peak]) -> io::Result<()> {
    for peak in peaks {
        output.write_all(&peak.min.to_le_bytes())?;
        output.write_all(&peak.max.to_le_bytes())?;
    }
    Ok(())
}

#[derive(Debug)]
struct Level {
    // Pages hold 1, 2, 4, ... pairs at direct-computable indices.
    pages: [OnceLock<Box<[AtomicU64]>>; usize::BITS as usize],
}

impl Default for Level {
    fn default() -> Self {
        Self {
            pages: std::array::from_fn(|_| OnceLock::new()),
        }
    }
}

impl Level {
    fn cell(&self, index: usize, create: bool) -> &AtomicU64 {
        let page = (index + 1).ilog2();
        let size = 1 << page;
        let offset = index + 1 - size;
        let slot = &self.pages[page as usize];
        let cells = if create {
            slot.get_or_init(|| (0..size).map(|_| AtomicU64::new(0)).collect())
        } else {
            slot.get().expect("published waveform page")
        };
        &cells[offset]
    }

    fn store(&self, index: usize, peak: Peak) {
        let bits = u64::from(peak.min.to_bits()) | (u64::from(peak.max.to_bits()) << 32);
        self.cell(index, true).store(bits, Ordering::Relaxed);
    }

    fn get(&self, index: usize) -> Peak {
        let bits = self.cell(index, false).load(Ordering::Relaxed);
        Peak {
            min: f32::from_bits(bits as u32),
            max: f32::from_bits((bits >> 32) as u32),
        }
    }
}

#[derive(Debug, Default)]
struct LivePeaks {
    levels: [Level; Zoom::ALL.len()],
    frames: AtomicU64,
}

/// A live reader can be cloned and polled independently of the recording writer.
#[derive(Debug, Clone)]
pub struct LiveWaveformReader {
    shared: Arc<LivePeaks>,
    spec: AudioSpec,
}

impl LiveWaveformReader {
    /// O(1) snapshot of a prefix shared by all zoom levels. Only complete
    /// windows are exposed, and the prefix remains readable after recording.
    pub fn snapshot(&self) -> LiveWaveformSnapshot<'_> {
        LiveWaveformSnapshot {
            reader: self,
            info: AudioInfo {
                spec: self.spec,
                frames: self.shared.frames.load(Ordering::Acquire),
            },
        }
    }
}

#[derive(Debug)]
pub struct LiveWaveformSnapshot<'a> {
    reader: &'a LiveWaveformReader,
    info: AudioInfo,
}

impl LiveWaveformSnapshot<'_> {
    pub fn info(&self) -> AudioInfo {
        self.info
    }

    pub fn point_count(&self, zoom: Zoom) -> u64 {
        self.info.frames / zoom.frames()
    }

    /// Read a complete point in O(channels) time with no writer synchronization.
    pub fn read_point(&self, zoom: Zoom, point: u64, peaks: &mut [Peak]) -> io::Result<()> {
        let channels = self.info.spec.channels;
        if point >= self.point_count(zoom) || peaks.len() != channels {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid live waveform point",
            ));
        }
        let level = &self.reader.shared.levels[zoom as usize];
        for (channel, peak) in peaks.iter_mut().enumerate() {
            *peak = level.get(point as usize * channels + channel);
        }
        Ok(())
    }
}

/// Single-writer peak builder for decoded interleaved PCM. Push and persist
/// belong on a worker thread. Only min/max pairs are retained, with geometric
/// allocation below twice the number of pairs and fixed per-level metadata.
#[derive(Debug)]
pub struct LiveWaveform {
    reader: LiveWaveformReader,
    accumulator: Accumulator,
    next_point: [usize; Zoom::ALL.len()],
}

impl LiveWaveform {
    pub fn new(spec: AudioSpec) -> io::Result<Self> {
        if !(1..=MAX_CHANNELS).contains(&spec.channels)
            || spec.sample_rate == 0
            || spec.bit_depth.is_some_and(|bits| !(1..=64).contains(&bits))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid live audio spec",
            ));
        }
        Ok(Self {
            reader: LiveWaveformReader {
                shared: Arc::default(),
                spec,
            },
            accumulator: Accumulator::new(),
            next_point: [0; Zoom::ALL.len()],
        })
    }

    pub fn reader(&self) -> LiveWaveformReader {
        self.reader.clone()
    }

    /// Append O(frames × channels) work, amortized. An invalid block leaves
    /// the prefix unchanged. Readers never hold a lock needed by this writer.
    pub fn push(&mut self, samples: &[f32]) -> io::Result<()> {
        let channels = self.reader.spec.channels;
        if !samples.len().is_multiple_of(channels)
            || samples.iter().any(|sample| !sample.is_finite())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid live audio samples",
            ));
        }
        self.accumulator.push(channels, samples, |zoom, peaks| {
            let index = &mut self.next_point[zoom as usize];
            let level = &self.reader.shared.levels[zoom as usize];
            for &peak in peaks {
                level.store(*index, peak);
                *index += 1;
            }
            Ok(())
        })?;
        self.reader
            .shared
            .frames
            .store(self.accumulator.frames, Ordering::Release);
        Ok(())
    }

    /// Persist a standard cache without decoding the original audio.
    /// Cost is O(completed points × channels).
    pub fn persist(self, cache_dir: &Path, hash: AssetHash) -> Result<PathBuf, Error> {
        let snapshot = self.reader.snapshot();
        let frames = snapshot.info.frames;
        if frames == 0 {
            return Err(Error::Empty);
        }
        fs::create_dir_all(cache_dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(cache_dir)?;
        let channels = snapshot.info.spec.channels;
        let mut peaks = [Peak::EMPTY; MAX_CHANNELS];
        {
            let mut output = BufWriter::new(temp.as_file_mut());
            output.write_all(&encode_header(snapshot.info, hash))?;
            for end in (Zoom::Frames256.frames()..=frames).step_by(256) {
                for zoom in Zoom::ALL {
                    if end.is_multiple_of(zoom.frames()) {
                        snapshot.read_point(
                            zoom,
                            end / zoom.frames() - 1,
                            &mut peaks[..channels],
                        )?;
                        write_point(&mut output, &peaks[..channels])?;
                    }
                }
            }
            self.accumulator
                .partials(channels, |peaks| write_point(&mut output, peaks))?;
            output.flush()?;
        }
        temp.as_file().sync_all()?;
        let path = cache_dir.join(format!("{hash}.xynwave"));
        temp.persist(&path).map_err(|error| error.error)?;
        File::open(cache_dir)?.sync_all()?;
        Ok(path)
    }
}

fn encode_header(info: AudioInfo, hash: AssetHash) -> [u8; HEADER_BYTES] {
    let mut header = [0; HEADER_BYTES];
    header[..4].copy_from_slice(MAGIC);
    header[4..8].copy_from_slice(&VERSION.to_le_bytes());
    header[8..40].copy_from_slice(&hash.0);
    header[40] = info.spec.format as u8;
    header[41] = info.spec.channels as u8;
    header[42..44].copy_from_slice(&(info.spec.bit_depth.unwrap_or(0) as u16).to_le_bytes());
    header[44..48].copy_from_slice(&info.spec.sample_rate.to_le_bytes());
    header[48..56].copy_from_slice(&info.frames.to_le_bytes());
    header
}

fn read_header(file: &mut File, hash: AssetHash) -> Result<AudioInfo, Error> {
    let mut header = [0; HEADER_BYTES];
    file.read_exact(&mut header).map_err(|err| {
        if err.kind() == io::ErrorKind::UnexpectedEof {
            Error::InvalidCache("short header")
        } else {
            Error::Io(err)
        }
    })?;
    if &header[..4] != MAGIC || header[4..8] != VERSION.to_le_bytes() || header[8..40] != hash.0 {
        return Err(Error::InvalidCache("magic, version or hash mismatch"));
    }
    let format =
        AudioFormat::from_tag(header[40]).ok_or(Error::InvalidCache("unknown audio format"))?;
    let channels = usize::from(header[41]);
    let bits = u32::from(u16::from_le_bytes([header[42], header[43]]));
    let sample_rate = u32::from_le_bytes(header[44..48].try_into().expect("four header bytes"));
    let frames = u64::from_le_bytes(header[48..56].try_into().expect("eight header bytes"));
    if !(1..=MAX_CHANNELS).contains(&channels) || bits > 64 || sample_rate == 0 || frames == 0 {
        return Err(Error::InvalidCache("invalid audio properties"));
    }
    let points: u64 = Zoom::ALL
        .iter()
        .map(|zoom| frames.div_ceil(zoom.frames()))
        .sum();
    let expected_bytes = points
        .checked_mul((channels * PEAK_BYTES) as u64)
        .and_then(|bytes| bytes.checked_add(HEADER_BYTES as u64));
    if expected_bytes != Some(file.metadata()?.len()) {
        return Err(Error::InvalidCache("unexpected length"));
    }
    Ok(AudioInfo {
        spec: AudioSpec {
            format,
            channels,
            sample_rate,
            bit_depth: (bits != 0).then_some(bits),
        },
        frames,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WavEncoding, WavOptions, export_wav};
    use std::{cell::Cell, thread};

    fn spec() -> AudioSpec {
        AudioSpec {
            format: AudioFormat::Wav,
            sample_rate: 48_000,
            channels: 2,
            bit_depth: Some(32),
        }
    }

    #[test]
    fn live_cache_is_byte_identical_and_has_no_decode_on_open() {
        let root = tempfile::tempdir().unwrap();
        let samples: Vec<_> = (0..10_018)
            .map(|i| ((i % 145) as f32 - 72.0) / 128.0)
            .collect();
        let source = root.path().join("source.wav");
        export_wav(
            &source,
            WavOptions::new(48_000, 2, WavEncoding::Float32),
            |wav| wav.write(&samples),
        )
        .unwrap();
        let mut live = LiveWaveform::new(spec()).unwrap();
        for chunk in samples.chunks(266) {
            live.push(chunk).unwrap();
        }
        let fresh = root.path().join("fresh");
        let cached = root.path().join("cached");
        let calls = Cell::new(0);
        let decode = |file, builder: &mut PeakBuilder<BufWriter<&mut File>>| {
            calls.set(calls.get() + 1);
            audio::decode(file, |spec, samples| builder.push(spec.channels, samples))
        };
        let reference = open_with(File::open(&source).unwrap(), &fresh, decode).unwrap();
        let path = live.persist(&cached, reference.hash()).unwrap();
        let hit = open_with(File::open(&source).unwrap(), &cached, decode).unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(hit.info(), reference.info());
        assert_eq!(hit.path(), path);
        assert_eq!(fs::read(reference.path()).unwrap(), fs::read(path).unwrap());
    }

    #[test]
    fn concurrent_readers_hold_an_immutable_prefix_of_every_zoom() {
        let mut live = LiveWaveform::new(spec()).unwrap();
        let reader = live.reader();
        thread::scope(|scope| {
            let writer = scope.spawn(|| {
                for i in 0..96 {
                    live.push(&[i as f32; 256 * 2]).unwrap();
                    thread::yield_now();
                }
            });
            let first = reader.snapshot();
            let mut seen: [Vec<[Peak; 2]>; 3] = Default::default();
            loop {
                let snapshot = reader.snapshot();
                for (zoom, seen) in Zoom::ALL.into_iter().zip(&mut seen) {
                    let count = snapshot.point_count(zoom);
                    assert!(count >= seen.len() as u64);
                    for point in 0..count {
                        let mut peaks = [Peak::default(); 2];
                        snapshot.read_point(zoom, point, &mut peaks).unwrap();
                        let blocks = (zoom.frames() / 256) as f32;
                        assert_eq!(
                            peaks,
                            [Peak {
                                min: point as f32 * blocks,
                                max: (point + 1) as f32 * blocks - 1.0
                            }; 2]
                        );
                        if let Some(prior) = seen.get(point as usize) {
                            assert_eq!(*prior, peaks);
                        } else {
                            seen.push(peaks);
                        }
                    }
                }
                if snapshot.info().frames == 96 * 256 {
                    break;
                }
                thread::yield_now();
            }
            assert!(first.info().frames <= reader.snapshot().info().frames);
            writer.join().unwrap();
            let final_snapshot = reader.snapshot();
            for zoom in Zoom::ALL {
                let level = &reader.shared.levels[zoom as usize];
                let allocated: usize = level
                    .pages
                    .iter()
                    .filter_map(OnceLock::get)
                    .map(|page| page.len())
                    .sum();
                let used = final_snapshot.point_count(zoom) as usize * spec().channels;
                assert!((used..used * 2).contains(&allocated));
            }
        });
    }
}
