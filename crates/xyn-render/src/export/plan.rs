use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::BufReader,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use rustix::fs::{Mode, OFlags, open, openat};
use serde::Deserialize;
use xyn_media::{AssetHash, decode_verified_file};
use xyn_render::{
    Clip, Delay, Fade, FadeCurve, Gain, Instrument, MidiEvent, PanLaw, Point, Polarity, RenderPlan,
    Send, Source, Tap, TempoMeter, TempoPoint, Track,
};

use xyn_sampler::{Channels, Interpolation, Message, SamplerConfig, SamplerZone, TriggerMode};

use crate::Result;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    sample_rate: u32,
    length_frames: usize,
    block_size: Option<usize>,
    centre_pan_db: Option<f32>,
    tempo_map: Option<Vec<Tempo>>,
    #[serde(default)]
    sources: BTreeMap<String, Asset>,
    #[serde(default)]
    tracks: Vec<Channel>,
    master: Option<Channel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    path: PathBuf,
    sha256: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Channel {
    id: Option<String>,
    #[serde(default)]
    kind: Kind,
    instrument: Option<SamplerDocument>,
    #[serde(default)]
    clips: Vec<Region>,
    output: Option<String>,
    #[serde(default)]
    sends: Vec<Route>,
    gain: Option<f32>,
    pan: Option<f32>,
    #[serde(default)]
    gain_automation: Vec<Keyframe>,
    #[serde(default)]
    pan_automation: Vec<Keyframe>,
    #[serde(default)]
    mute: bool,
    #[serde(default)]
    solo: bool,
    #[serde(default)]
    phase_invert: bool,
    #[serde(default, rename = "swapLR")]
    swap_lr: bool,
    #[serde(default)]
    stereo_separation: f32,
    #[serde(default)]
    inserts: Vec<Insert>,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Kind {
    #[default]
    Audio,
    Bus,
    Instrument,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Tempo {
    tick: u64,
    micros_per_quarter: u32,
    numerator: u8,
    denominator: u8,
}

impl From<Tempo> for TempoPoint {
    fn from(point: Tempo) -> Self {
        Self {
            tick: point.tick,
            micros_per_quarter: point.micros_per_quarter,
            meter: TempoMeter {
                numerator: point.numerator,
                denominator: point.denominator,
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SamplerDocument {
    zones: Vec<Zone>,
    events: Vec<MidiDocumentEvent>,
    voice_count: Option<usize>,
    interpolation: Option<InterpolationMode>,
    declick_ms: Option<u64>,
    fade_in: Option<Envelope>,
    fade_out: Option<Envelope>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum InterpolationMode {
    CubicHermite,
    Linear,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Zone {
    source: String,
    root_key: Option<u8>,
    key_range: Option<[u8; 2]>,
    velocity_range: Option<[u8; 2]>,
    gain: Option<f32>,
    pan: Option<f32>,
    coarse_semitones: Option<i16>,
    fine_cents: Option<f32>,
    trim: Option<[usize; 2]>,
    #[serde(default)]
    reverse: bool,
    mode: Option<ZoneMode>,
    loop_points: Option<[usize; 2]>,
    choke_group: Option<u8>,
    envelope: Option<SamplerEnvelope>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum ZoneMode {
    OneShot,
    Gated,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SamplerEnvelope {
    attack_ms: Option<u64>,
    hold_ms: Option<u64>,
    decay_ms: Option<u64>,
    sustain: Option<f32>,
    release_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
enum MidiDocumentEvent {
    NoteOn {
        tick: u64,
        channel: u8,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        tick: u64,
        channel: u8,
        key: u8,
    },
    Sustain {
        tick: u64,
        channel: u8,
        down: bool,
    },
}

impl From<MidiDocumentEvent> for MidiEvent {
    fn from(note: MidiDocumentEvent) -> Self {
        let (tick, message) = match note {
            MidiDocumentEvent::NoteOn {
                tick,
                channel,
                key,
                velocity,
            } => (
                tick,
                Message::NoteOn {
                    channel,
                    key,
                    velocity,
                },
            ),
            MidiDocumentEvent::NoteOff { tick, channel, key } => {
                (tick, Message::NoteOff { channel, key })
            }
            MidiDocumentEvent::Sustain {
                tick,
                channel,
                down,
            } => (tick, Message::Sustain { channel, down }),
        };
        Self { tick, message }
    }
}

impl SamplerDocument {
    fn build(
        self,
        sources: &BTreeMap<String, Source>,
        rates: &BTreeMap<String, u32>,
    ) -> Result<Instrument> {
        let mut config = SamplerConfig::default();
        if let Some(count) = self.voice_count {
            config.voice_count = count;
        }
        if let Some(mode) = self.interpolation {
            config.interpolation = match mode {
                InterpolationMode::Linear => Interpolation::Linear,
                InterpolationMode::CubicHermite => Interpolation::CubicHermite,
            };
        }
        if let Some(ms) = self.declick_ms {
            config.declick = Duration::from_millis(ms);
        }
        let zones = self
            .zones
            .into_iter()
            .map(|zone| zone.build(sources, rates))
            .collect::<Result<_>>()?;
        Ok(Instrument {
            config,
            zones,
            events: self.events.into_iter().map(Into::into).collect(),
            fade_in: self.fade_in.map(Into::into),
            fade_out: self.fade_out.map(Into::into),
        })
    }
}

impl Zone {
    fn build(
        self,
        sources: &BTreeMap<String, Source>,
        rates: &BTreeMap<String, u32>,
    ) -> Result<SamplerZone> {
        let source = sources
            .get(&self.source)
            .ok_or_else(|| format!("missing sampler source {}", self.source))?;
        let channels = if source.channels == 1 {
            Channels::Mono
        } else {
            Channels::Stereo
        };
        let mut zone = SamplerZone::new(Arc::clone(&source.samples), channels, rates[&self.source]);
        if let Some(root) = self.root_key {
            zone.root_key = root;
        }
        if let Some([start, end]) = self.key_range {
            zone.keys = start..=end;
        }
        if let Some([start, end]) = self.velocity_range {
            zone.velocities = start..=end;
        }
        if let Some([start, end]) = self.trim {
            zone.trim = start..end;
        }
        if let Some(mode) = self.mode {
            zone.mode = match mode {
                ZoneMode::OneShot => TriggerMode::OneShot,
                ZoneMode::Gated => TriggerMode::Gated,
            };
        }
        zone.gain = self.gain.unwrap_or(zone.gain);
        zone.pan = self.pan.unwrap_or(zone.pan);
        zone.coarse_semitones = self.coarse_semitones.unwrap_or_default();
        zone.fine_cents = self.fine_cents.unwrap_or_default();
        zone.reverse = self.reverse;
        zone.loop_points = self.loop_points.map(|[start, end]| start..end);
        zone.choke_group = self.choke_group;
        if let Some(envelope) = self.envelope {
            zone.envelope = xyn_sampler::Envelope {
                attack: envelope
                    .attack_ms
                    .map_or(zone.envelope.attack, Duration::from_millis),
                hold: envelope
                    .hold_ms
                    .map_or(zone.envelope.hold, Duration::from_millis),
                decay: envelope
                    .decay_ms
                    .map_or(zone.envelope.decay, Duration::from_millis),
                sustain: envelope.sustain.unwrap_or(zone.envelope.sustain),
                release: envelope
                    .release_ms
                    .map_or(zone.envelope.release, Duration::from_millis),
                ..zone.envelope
            };
        }
        Ok(zone)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Region {
    source: String,
    #[serde(default)]
    source_offset: usize,
    timeline_start: usize,
    length: usize,
    gain: Option<f32>,
    fade_in: Option<Envelope>,
    fade_out: Option<Envelope>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    frames: usize,
    curve: Curve,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Curve {
    Linear,
    EqualPower,
    Exponential,
}

impl From<Envelope> for Fade {
    fn from(value: Envelope) -> Self {
        Self {
            frames: value.frames,
            curve: match value.curve {
                Curve::Linear => FadeCurve::Linear,
                Curve::EqualPower => FadeCurve::EqualPower,
                Curve::Exponential => FadeCurve::Exponential,
            },
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    target: String,
    tap: Tapping,
    gain: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Tapping {
    PreFader,
    PostFader,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Keyframe {
    frame: usize,
    value: f32,
}

impl From<Keyframe> for Point {
    fn from(value: Keyframe) -> Self {
        Self {
            frame: value.frame,
            value: value.value,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
enum Insert {
    Gain { gain: f32 },
    Polarity,
    Delay { samples: usize },
}

impl Channel {
    fn into_track(self, master: bool) -> Result<Track> {
        let id = match self.id {
            Some(id) => id,
            None if master => "master".into(),
            None => return Err("track requires an id".into()),
        };
        Ok(Track {
            id,
            clips: self
                .clips
                .into_iter()
                .map(|clip| Clip {
                    source: clip.source,
                    source_offset: clip.source_offset,
                    timeline_start: clip.timeline_start,
                    length: clip.length,
                    gain: clip.gain.unwrap_or(1.0),
                    fade_in: clip.fade_in.map(Into::into),
                    fade_out: clip.fade_out.map(Into::into),
                })
                .collect(),
            output: self.output,
            sends: self
                .sends
                .into_iter()
                .map(|send| Send {
                    target: send.target,
                    tap: match send.tap {
                        Tapping::PreFader => Tap::PreFader,
                        Tapping::PostFader => Tap::PostFader,
                    },
                    gain: send.gain.unwrap_or(1.0),
                })
                .collect(),
            gain: self.gain.unwrap_or(1.0),
            pan: self.pan.or_else(|| {
                (!master && matches!(self.kind, Kind::Audio | Kind::Instrument)).then_some(0.0)
            }),
            gain_automation: self.gain_automation.into_iter().map(Into::into).collect(),
            pan_automation: self.pan_automation.into_iter().map(Into::into).collect(),
            mute: self.mute,
            solo: self.solo,
            phase_invert: self.phase_invert,
            swap_lr: self.swap_lr,
            stereo_separation: self.stereo_separation,
            inserts: self
                .inserts
                .into_iter()
                .map(|insert| -> Box<dyn xyn_render::Processor> {
                    match insert {
                        Insert::Gain { gain } => Box::new(Gain(gain)),
                        Insert::Polarity => Box::new(Polarity),
                        Insert::Delay { samples } => Box::new(Delay::new(samples)),
                    }
                })
                .collect(),
        })
    }
}

pub(super) fn directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub(super) fn load(path: &Path) -> Result<(RenderPlan, Vec<PathBuf>)> {
    let mut inputs = vec![path.canonicalize()?];
    let document: Document = serde_json::from_reader(BufReader::new(File::open(path)?))?;
    if document.schema_version != 1 {
        return Err(format!(
            "unsupported render plan schema version {}",
            document.schema_version
        )
        .into());
    }
    let base = directory(path).canonicalize()?;
    let root = open(
        &base,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )?;
    let mut plan = RenderPlan::new(
        document.sample_rate,
        document.length_frames,
        document.block_size.unwrap_or(1024),
    );
    if let Some(centre_db) = document.centre_pan_db {
        plan.pan_law = PanLaw { centre_db };
    }
    if let Some(points) = document.tempo_map {
        plan.tempo_map = points.into_iter().map(Into::into).collect();
    }
    let tracks = document.tracks.iter().chain(document.master.iter());
    let clip_sources: std::collections::BTreeSet<_> = tracks
        .clone()
        .flat_map(|track| track.clips.iter().map(|clip| clip.source.as_str()))
        .collect();
    let sampler_sources: std::collections::BTreeSet<_> = tracks
        .filter_map(|track| track.instrument.as_ref())
        .flat_map(|instrument| instrument.zones.iter().map(|zone| zone.source.as_str()))
        .collect();
    let mut rates = BTreeMap::new();
    for (id, asset) in document.sources {
        let must_match =
            clip_sources.contains(id.as_str()) || !sampler_sources.contains(id.as_str());
        let expected_rate = must_match.then_some(document.sample_rate);
        let (source, resolved, rate) = load_source(asset, &base, &root, expected_rate)
            .map_err(|error| format!("source {id}: {error}"))?;
        inputs.push(resolved);
        rates.insert(id.clone(), rate);
        plan.sources.insert(id, source);
    }
    for mut channel in document.tracks {
        let instrument = channel.instrument.take();
        if instrument.is_some() != (channel.kind == Kind::Instrument) {
            return Err(
                "instrument tracks require kind instrument and an instrument object".into(),
            );
        }
        let track = channel.into_track(false)?;
        if let Some(instrument) = instrument {
            plan.instruments
                .insert(track.id.clone(), instrument.build(&plan.sources, &rates)?);
        }
        plan.tracks.push(track);
    }
    if let Some(master) = document.master {
        if master.instrument.is_some() || master.kind == Kind::Instrument {
            return Err("master cannot be an instrument track".into());
        }
        plan.master = master.into_track(true)?;
    }
    Ok((plan, inputs))
}

fn load_source(
    asset: Asset,
    base: &Path,
    root: &rustix::fd::OwnedFd,
    rate: Option<u32>,
) -> Result<(Source, PathBuf, u32)> {
    let non_relative = asset
        .path
        .components()
        .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir));
    if non_relative || asset.path.as_os_str().is_empty() {
        return Err(format!(
            "source path must be relative and contain no '..': {}",
            asset.path.display()
        )
        .into());
    }
    let resolved = fs::canonicalize(base.join(&asset.path))?;
    let relative = resolved.strip_prefix(base).map_err(|_| {
        format!(
            "source path leaves the plan directory: {}",
            asset.path.display()
        )
    })?;
    // Resolve in-root symlinks above, then open beneath the held directory
    // descriptor without following any symlinks installed after resolution.
    let mut dir = root.try_clone()?;
    let mut segments = relative.iter().peekable();
    let file = loop {
        let component = segments.next().ok_or("source must be a regular file")?;
        let common = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        if segments.peek().is_none() {
            break File::from(openat(
                &dir,
                component,
                common | OFlags::NONBLOCK,
                Mode::empty(),
            )?);
        }
        dir = openat(&dir, component, common | OFlags::DIRECTORY, Mode::empty())?;
    };
    if !file.metadata()?.is_file() {
        return Err("source must be a regular file".into());
    }

    let hash = parse_hash(&asset.sha256)?;
    let mut samples = Vec::new();
    let info = decode_verified_file(file, hash, |spec, block| {
        if rate.is_some_and(|rate| spec.sample_rate != rate) || !matches!(spec.channels, 1 | 2) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "source must be mono or stereo at the render plan sample rate",
            ));
        }
        samples
            .try_reserve(block.len())
            .map_err(std::io::Error::other)?;
        samples.extend_from_slice(block);
        Ok(())
    })?;
    Ok((
        Source {
            channels: info.spec.channels,
            samples: samples.into(),
        },
        resolved,
        info.spec.sample_rate,
    ))
}

fn parse_hash(input: &str) -> Result<AssetHash> {
    if input.len() != 64
        || !input
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("sha256 must contain 64 lowercase hexadecimal digits".into());
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&input[i * 2..i * 2 + 2], 16)?;
    }
    Ok(AssetHash(bytes))
}
