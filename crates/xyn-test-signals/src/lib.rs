//! Generated CC0 fixtures with versioned recipes and encoded file hashes.

use std::{
    fmt,
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use xyn_media::{WavEncoding, WavOptions, export_wav, hash_file};
use xyn_midi_file::{Note, Tempo, Track};

pub const LICENSE: &str = "CC0-1.0";
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    tag = "format",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Spec {
    Wav {
        sample_rate: u32,
        channels: usize,
        frames: u64,
        level_dbfs: f64,
        #[serde(default)]
        seed: u64,
        generator: Audio,
    },
    Midi {
        ticks: u64,
        micros_per_quarter: u32,
        channel: u8,
        velocity: u8,
        #[serde(default)]
        seed: u64,
        generator: Midi,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    tag = "kind",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Audio {
    Sine { hz: f64 },
    LogSweep { start_hz: f64, end_hz: f64 },
    Impulse { at_frame: u64 },
    ClickTrain { micros_per_quarter: u32 },
    WhiteNoise,
    PinkNoise,
    Silence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    tag = "kind",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Midi {
    Chord { pitches: Vec<u8> },
    NoteSweep { first_pitch: u8, last_pitch: u8 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub sha256: String,
    pub license: String,
    pub spec: Spec,
}

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    HashMismatch,
    Io(io::Error),
    Media(xyn_media::Error),
    Midi(xyn_midi_file::Error),
    Json(serde_json::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::HashMismatch => f.write_str("generated fixture does not match manifest SHA-256"),
            Self::Io(error) => error.fmt(f),
            Self::Media(error) => error.fmt(f),
            Self::Midi(error) => error.fmt(f),
            Self::Json(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Media(e) => Some(e),
            Self::Midi(e) => Some(e),
            Self::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Path of the accompanying JSON manifest.
pub fn manifest_path(fixture: &Path) -> PathBuf {
    let mut path = fixture.as_os_str().to_owned();
    path.push(".json");
    path.into()
}

/// Generate the fixture and its manifest beside it. O(frames × channels)
/// for WAV and O(notes log notes) for MIDI, plus hashing the encoded bytes.
pub fn generate(path: &Path, spec: &Spec) -> Result<Manifest, Error> {
    write_fixture(path, spec, None)
}

/// Regenerate from a version-1 CC0 manifest and validate the hash before publishing.
/// Has the same complexity as `generate`.
pub fn regenerate(path: &Path, manifest: &Manifest) -> Result<Manifest, Error> {
    if manifest.schema_version != SCHEMA_VERSION || manifest.license != LICENSE {
        return Err(Error::Invalid(
            "unsupported fixture manifest version or license",
        ));
    }
    write_fixture(path, &manifest.spec, Some(&manifest.sha256))
}

fn write_fixture(path: &Path, spec: &Spec, expected: Option<&str>) -> Result<Manifest, Error> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let directory = File::open(parent)?;
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    match spec {
        Spec::Wav {
            sample_rate,
            channels,
            frames,
            level_dbfs,
            seed,
            generator,
        } => {
            let mut signal = Signal::new(
                generator,
                *sample_rate,
                *channels,
                *frames,
                *level_dbfs,
                *seed,
            )?;
            // The WAV writer atomically replaces the private stage path.
            export_wav(
                output.path(),
                WavOptions::new(*sample_rate, *channels, WavEncoding::Float32),
                |writer| {
                    let mut block = [0.0; 8 * 256];
                    for start in (0..*frames).step_by(256) {
                        let count = (*frames - start).min(256) as usize * channels;
                        for (i, frame) in block[..count].chunks_exact_mut(*channels).enumerate() {
                            frame.fill(signal.sample(start + i as u64));
                        }
                        writer.write(&block[..count])?;
                    }
                    Ok(())
                },
            )
            .map_err(Error::Media)?;
        }
        Spec::Midi {
            ticks,
            micros_per_quarter,
            channel,
            velocity,
            generator,
            ..
        } => {
            let bytes = midi(generator, *ticks, *micros_per_quarter, *channel, *velocity)?;
            output.write_all(&bytes)?;
            output.as_file().sync_all()?;
        }
    }
    let sha256 = hash_file(output.path()).map_err(Error::Media)?.to_string();
    if expected.is_some_and(|expected| sha256 != expected) {
        return Err(Error::HashMismatch);
    }
    let manifest = Manifest {
        schema_version: SCHEMA_VERSION,
        sha256,
        license: LICENSE.into(),
        spec: spec.clone(),
    };
    let mut json = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut json, &manifest).map_err(Error::Json)?;
    json.write_all(b"\n")?;
    json.as_file().sync_all()?;
    // Stage both files before serializing publication with other generators.
    rustix::fs::flock(&directory, rustix::fs::FlockOperation::LockExclusive)
        .map_err(io::Error::from)?;
    let manifest_path = manifest_path(path);
    // A folder at either destination fails its rename after the manifest
    // has been replaced, so refuse one before publishing anything.
    for destination in [path, &manifest_path] {
        if names_folder(destination)? {
            return Err(Error::Invalid("fixture destination is a directory"));
        }
    }
    json.persist(&manifest_path).map_err(|err| err.error)?;
    output
        .into_temp_path()
        .persist(path)
        .map_err(|err| err.error)?;
    directory.sync_all()?;
    Ok(manifest)
}

fn names_folder(path: &Path) -> io::Result<bool> {
    use std::os::unix::ffi::OsStrExt;
    if path.as_os_str().as_bytes().ends_with(b"/") {
        return Ok(true);
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.is_dir()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

struct Signal<'a> {
    generator: &'a Audio,
    rate: f64,
    amplitude: f64,
    sweep_k: f64,
    click_period: u64,
    rng: u64,
    pink: [f64; 16],
}

impl<'a> Signal<'a> {
    fn new(
        generator: &'a Audio,
        sample_rate: u32,
        channels: usize,
        frames: u64,
        dbfs: f64,
        seed: u64,
    ) -> Result<Self, Error> {
        if sample_rate == 0
            || !(1..=xyn_media::MAX_CHANNELS).contains(&channels)
            || frames == 0
            || frames > (u64::from(u32::MAX) - 51) / (4 * channels as u64)
            || !dbfs.is_finite()
            || dbfs > 0.0
        {
            return Err(Error::Invalid("invalid WAV dimensions or peak level"));
        }
        let rate = f64::from(sample_rate);
        let valid_hz = |hz| hz > 0.0 && hz < rate / 2.0;
        let mut sweep_k = 0.0;
        let mut click_period = 0;
        match *generator {
            Audio::Sine { hz } if !valid_hz(hz) => {
                return Err(Error::Invalid("frequency must be between zero and Nyquist"));
            }
            Audio::LogSweep { start_hz, end_hz } => {
                if !valid_hz(start_hz) || !valid_hz(end_hz) || frames < 2 {
                    return Err(Error::Invalid(
                        "sweep requires two samples and valid endpoint frequencies",
                    ));
                }
                sweep_k = (libm::log(end_hz) - libm::log(start_hz)) * rate / (frames - 1) as f64;
            }
            Audio::Impulse { at_frame } if at_frame >= frames => {
                return Err(Error::Invalid("impulse position outside fixture"));
            }
            Audio::ClickTrain { micros_per_quarter } => {
                click_period = u64::from(micros_per_quarter) * u64::from(sample_rate);
                if click_period < 1_000_000 {
                    return Err(Error::Invalid("click interval shorter than one sample"));
                }
            }
            _ => {}
        }
        let mut rng = seed;
        let pink = std::array::from_fn(|_| white(&mut rng));
        Ok(Self {
            generator,
            rate,
            amplitude: libm::pow(10.0, dbfs / 20.0),
            sweep_k,
            click_period,
            rng: if matches!(generator, Audio::PinkNoise) {
                rng
            } else {
                seed
            },
            pink,
        })
    }

    fn sample(&mut self, i: u64) -> f32 {
        let t = i as f64 / self.rate;
        let unit = match *self.generator {
            Audio::Sine { hz } => libm::sin(std::f64::consts::TAU * hz * t),
            Audio::LogSweep { start_hz, .. } => {
                let phase = if self.sweep_k == 0.0 {
                    start_hz * t
                } else {
                    let exponent = self.sweep_k * t;
                    if exponent.abs() < 1.0 {
                        start_hz * libm::expm1(exponent) / self.sweep_k
                    } else {
                        (libm::exp(libm::log(start_hz) + exponent) - start_hz) / self.sweep_k
                    }
                };
                libm::sin(std::f64::consts::TAU * phase)
            }
            Audio::Impulse { at_frame } => {
                if i == at_frame {
                    1.0
                } else {
                    0.0
                }
            }
            Audio::ClickTrain { .. } => {
                let phase = u128::from(i) * 1_000_000;
                let period = u128::from(self.click_period);
                let beat = (phase + period / 2) / period;
                if (beat * period + 500_000) / 1_000_000 == u128::from(i) {
                    1.0
                } else {
                    0.0
                }
            }
            Audio::WhiteNoise => white(&mut self.rng),
            Audio::PinkNoise => {
                let row = i.trailing_zeros() as usize;
                if let Some(value) = self.pink.get_mut(row) {
                    *value = white(&mut self.rng);
                }
                (self.pink.iter().sum::<f64>() + white(&mut self.rng)) / 17.0
            }
            Audio::Silence => 0.0,
        };
        (unit * self.amplitude) as f32
    }
}

fn white(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((value ^ (value >> 31)) >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
}

fn midi(
    generator: &Midi,
    ticks: u64,
    tempo: u32,
    channel: u8,
    velocity: u8,
) -> Result<Vec<u8>, Error> {
    if ticks == 0
        || channel > 15
        || !(1..=127).contains(&velocity)
        || !(1..=0xff_ffff).contains(&tempo)
    {
        return Err(Error::Invalid(
            "invalid MIDI length, channel, velocity or tempo",
        ));
    }
    let note = |pitch, start, length| Note {
        pitch,
        start,
        length,
        channel,
        velocity,
    };
    let notes = match generator {
        Midi::Chord { pitches } => {
            let mut used = [false; 128];
            if pitches.is_empty()
                || pitches.iter().any(|&pitch| {
                    used.get_mut(usize::from(pitch))
                        .is_none_or(|seen| std::mem::replace(seen, true))
                })
            {
                return Err(Error::Invalid("chord requires distinct MIDI pitches"));
            }
            pitches.iter().map(|&pitch| note(pitch, 0, ticks)).collect()
        }
        Midi::NoteSweep {
            first_pitch,
            last_pitch,
        } => {
            let count = u64::from(first_pitch.abs_diff(*last_pitch)) + 1;
            if *first_pitch > 127 || *last_pitch > 127 || ticks < count {
                return Err(Error::Invalid(
                    "note sweep needs valid pitches and at least one tick per note",
                ));
            }
            (0..count)
                .map(|index| {
                    let offset = index as u8;
                    let pitch = if first_pitch <= last_pitch {
                        first_pitch + offset
                    } else {
                        first_pitch - offset
                    };
                    let boundary =
                        |part| (u128::from(part) * u128::from(ticks) / u128::from(count)) as u64;
                    let start = boundary(index);
                    note(pitch, start, boundary(index + 1) - start)
                })
                .collect()
        }
    };
    xyn_midi_file::write(&[Track {
        notes,
        tempos: vec![Tempo {
            tick: 0,
            micros_per_quarter: tempo,
        }],
        meters: Vec::new(),
        end_tick: Some(ticks),
    }])
    .map_err(Error::Midi)
}

// Keep the timebase explicit for users preparing MIDI recipes.
pub use xyn_midi_file::PPQ as MIDI_PPQ;
