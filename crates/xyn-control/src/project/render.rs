use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde_json::{Value, json};
use xyn_model::GainDb;
use xyn_protocol::{
    AutomationTarget, Error, ErrorCode, InstrumentZone, RenderRange, RenderRequest,
    SamplerDefinition, SendTap,
};
use xyn_render::{
    Clip, Fade, FadeCurve, Instrument, MidiEvent, RenderPlan, Send, Tap, TempoMeter, TempoPoint,
    Track,
};
use xyn_sampler::Message;

use super::{Project, TrackKind, error, rooted_asset_path};
use crate::storage::BundleAsset;

const MAX_RENDER_SECONDS: usize = 60 * 60;
const MAX_INSTRUMENT_EVENTS: usize = 65_536;

fn unsupported(track: &str, feature: &str) -> Error {
    error(
        ErrorCode::Unsupported,
        format!("track {track}: offline render cannot represent {feature}"),
    )
}

fn gain(db: f32) -> f32 {
    GainDb::new(db).expect("validated project gain").linear()
}

fn frame(sample: u64) -> Result<usize, Error> {
    usize::try_from(sample)
        .map_err(|_| error(ErrorCode::ResourceLimit, "render frame out of range"))
}

fn tick_frame(project: &Project, tick: u32, rate: u32) -> Result<usize, Error> {
    frame(
        project
            .tempo_map
            .tick_to_sample(tick, rate)
            .expect("validated export sample rate"),
    )
}

pub(crate) fn range(
    project: &Project,
    request: &RenderRequest,
    rate: u32,
) -> Result<Option<Range<usize>>, Error> {
    if request.range == RenderRange::Song {
        return Ok(None);
    }
    let region = project
        .loop_region()
        .filter(|region| region.enabled)
        .ok_or_else(|| {
            error(
                ErrorCode::InvalidArgument,
                "set an enabled loop before rendering its region",
            )
        })?;
    let start = tick_frame(project, region.start_tick, rate)?;
    let end = tick_frame(project, region.end_tick, rate)?;
    if start == end {
        return Err(error(
            ErrorCode::InvalidArgument,
            "loop is shorter than one render frame",
        ));
    }
    Ok(Some(start..end))
}

/// O(tracks + routes + effects + automation + clips + emitted notes log
/// notes), plus tempo conversions and indexed lookups. This plan carries
/// source IDs and frame geometry. The renderer loads verified bytes and
/// constructs the sampler zones from the same registered IDs on the worker.
pub(crate) fn render_plan(project: &Project, request: &RenderRequest) -> Result<RenderPlan, Error> {
    let rate = request.sample_rate.unwrap_or(48_000);
    if !matches!(rate, 44_100 | 48_000 | 96_000) {
        return Err(error(
            ErrorCode::InvalidArgument,
            "render sampleRate must be 44100, 48000 or 96000",
        ));
    }
    let mut plan = RenderPlan::new(rate, 1, 1024);
    let master = project.master_track_id();
    if !request.bypass_plugins {
        let plugins: Vec<_> = project
            .tracks
            .iter()
            .flat_map(|(id, track)| {
                track.effect_chain.iter().map(move |instance| {
                    format!("{id}/{instance} ({})", track.effects[instance].plugin_id)
                })
            })
            .collect();
        if !plugins.is_empty() {
            return Err(error(
                ErrorCode::Unsupported,
                format!(
                    "plug-in inserts require bypassPlugins: true: {}",
                    plugins.join(", ")
                ),
            ));
        }
    }
    if let Some(route) = project.routes.values().next() {
        return Err(unsupported(
            super::destination_track(&route.destination),
            "channel routes",
        ));
    }
    let mut tracks = BTreeMap::new();
    let solo_engaged = project.tracks.values().any(|track| track.solo);
    for (id, model) in &project.tracks {
        let mut track = if matches!(model.kind, TrackKind::Audio | TrackKind::Instrument) {
            Track::audio(id)
        } else {
            Track::bus(id)
        };
        let unsupported_field = if model.solo_safe && solo_engaged {
            Some("soloSafe")
        } else if model.input_monitor != xyn_protocol::InputMonitor::Off {
            Some("inputMonitor")
        } else if id == master && model.phase_invert {
            // The live engine's hardware output has no polarity, swap or width stage; exports
            // match it rather than play something the session cannot.
            Some("phaseInvert on the master")
        } else if id == master && model.swap_lr {
            Some("swapLR on the master")
        } else if id == master && model.stereo_separation != 0.0 {
            Some("stereoSeparation on the master")
        } else {
            None
        };
        if let Some(feature) = unsupported_field {
            return Err(unsupported(id, feature));
        }
        track.gain = gain(model.gain_db);
        track.mute = model.muted;
        track.solo = model.solo;
        track.pan = model.pan.or(track.pan);
        track.phase_invert = model.phase_invert;
        track.swap_lr = model.swap_lr;
        track.stereo_separation = model.stereo_separation;
        track.output = project.main_target(model, master).map(str::to_owned);
        tracks.insert(id.as_str(), track);
    }
    for send in project.sends.values() {
        tracks
            .get_mut(send.source_track_id.as_str())
            .expect("validated send")
            .sends
            .push(Send {
                target: send.target_bus_id.clone(),
                tap: match send.tap {
                    SendTap::PreFader => Tap::PreFader,
                    SendTap::PostFader => Tap::PostFader,
                },
                gain: gain(send.gain_db),
            });
    }
    for lane in project.automation_lanes.values() {
        let (AutomationTarget::TrackGain { track_id }
        | AutomationTarget::PluginParameter { track_id, .. }) = &lane.target;
        if request.bypass_plugins && matches!(lane.target, AutomationTarget::PluginParameter { .. })
        {
            continue;
        }
        return Err(unsupported(track_id, "automation"));
    }
    for clip in project.audio_clips.values() {
        let asset = &project.assets[&clip.asset_sha256];
        if asset.sample_rate != rate {
            return Err(unsupported(
                &clip.track_id,
                "audio clips at a different sample rate",
            ));
        }
        let mut rendered = Clip::new(
            &clip.asset_sha256,
            frame(clip.start_sample)?,
            frame(clip.length_samples)?,
        );
        rendered.source_offset = frame(clip.offset_samples)?;
        if let Some(fades) = clip.fades {
            if (fades.fade_in.is_some() && fades.start_sample != clip.offset_samples)
                || (fades.fade_out.is_some()
                    && fades.end_sample != clip.offset_samples + clip.length_samples)
            {
                return Err(unsupported(
                    &clip.track_id,
                    "trimmed or split fade envelopes",
                ));
            }
            rendered.fade_in = fades.fade_in.map(to_fade).transpose()?;
            rendered.fade_out = fades.fade_out.map(to_fade).transpose()?;
        }
        plan.length_frames = plan
            .length_frames
            .max(frame(clip.start_sample + clip.length_samples)?);
        tracks
            .get_mut(clip.track_id.as_str())
            .expect("validated audio track")
            .clips
            .push(rendered);
    }
    for (id, hash) in &request.sampler_assets {
        if !project
            .tracks
            .get(id)
            .is_some_and(|track| track.kind == TrackKind::Instrument)
        {
            return Err(unsupported(id, "sampler source on a non-instrument track"));
        }
        if !project.assets.contains_key(hash) {
            return Err(error(
                ErrorCode::NotFound,
                format!("track {id}: sampler asset {hash} is not registered"),
            ));
        }
    }
    for id in project.tracks.keys() {
        // A saved sound nothing plays stays out of the render, so its samples are not needed.
        let plays = request.sampler_assets.contains_key(id)
            || project.clips.values().any(|clip| &clip.track_id == id);
        let Some(sound) = sampler(project, request, id).filter(|_| plays) else {
            continue;
        };
        if let Some(field) = sound
            .zones
            .iter()
            .find_map(InstrumentZone::plugin_only_field)
        {
            return Err(unsupported(
                id,
                &format!(
                    "the sampler field `{field}` (the live engine plays it; the export does not yet)"
                ),
            ));
        }
        if !tracks[id.as_str()].clips.is_empty() {
            return Err(unsupported(id, "sampler and audio clips on the same track"));
        }
        let instrument = Instrument {
            config: Default::default(),
            zones: Vec::new(),
            events: Vec::new(),
            fade_in: None,
            fade_out: None,
        };
        plan.instruments.insert(id.clone(), instrument);
    }
    let mut event_count = 0;
    for (id, clip) in &project.clips {
        let Some(instrument) = plan.instruments.get_mut(&clip.track_id) else {
            return Err(unsupported(
                &clip.track_id,
                "pattern clips before the instrument's sound is set (instrument.set)",
            ));
        };
        let placed = placed_pattern(project, id)?;
        plan.length_frames = plan.length_frames.max(tick_frame(
            project,
            clip.start_tick + placed.length_ticks,
            rate,
        )?);
        if event_count + placed.events.len() > MAX_INSTRUMENT_EVENTS {
            return Err(error(
                ErrorCode::ResourceLimit,
                "too many offline sampler events",
            ));
        }
        event_count += placed.events.len();
        instrument
            .events
            .extend(placed.events.iter().map(|event| MidiEvent {
                tick: u64::from(placed.start_tick + event.tick),
                message: if event.velocity == 0 {
                    Message::NoteOff {
                        channel: event.channel,
                        key: event.key,
                    }
                } else {
                    Message::NoteOn {
                        channel: event.channel,
                        key: event.key,
                        velocity: event.velocity,
                    }
                },
            }));
    }
    for instrument in plan.instruments.values_mut() {
        instrument
            .events
            .sort_by_key(|event| (event.tick, matches!(event.message, Message::NoteOn { .. })));
    }
    plan.tempo_map = Vec::from(project.tempo_map.clone())
        .into_iter()
        .map(|point| TempoPoint {
            tick: u64::from(point.tick),
            micros_per_quarter: point.micros_per_quarter,
            meter: TempoMeter {
                numerator: point.numerator,
                denominator: point.denominator,
            },
        })
        .collect();
    let end = if let Some(range) = range(project, request, rate)? {
        plan.length_frames = plan.length_frames.max(range.end);
        range.end
    } else {
        plan.length_frames
    };
    if end > rate as usize * MAX_RENDER_SECONDS {
        return Err(error(ErrorCode::ResourceLimit, "render exceeds one hour"));
    }
    plan.master = tracks.remove(master).expect("validated master");
    plan.tracks = tracks.into_values().collect();
    Ok(plan)
}

fn to_fade(fade: xyn_protocol::Fade) -> Result<Fade, Error> {
    Ok(Fade {
        frames: frame(fade.length_samples)?,
        curve: match fade.curve {
            xyn_protocol::FadeCurve::Linear => FadeCurve::Linear,
            xyn_protocol::FadeCurve::EqualPower => FadeCurve::EqualPower,
        },
    })
}

fn fade_json(fade: Fade) -> Value {
    let curve = match fade.curve {
        FadeCurve::Linear => "linear",
        FadeCurve::EqualPower => "equalPower",
        FadeCurve::Exponential => "exponential",
    };
    json!({"frames":fade.frames,"curve":curve})
}

pub(crate) struct FilePlan {
    pub document: Value,
    pub assets: Vec<BundleAsset>,
    pub range: Option<Range<usize>>,
    pub frames: usize,
    pub rate: u32,
}

pub(crate) fn file_plan(
    project: &Project,
    request: &RenderRequest,
    bundle: Option<&str>,
) -> Result<FilePlan, Error> {
    let plan = render_plan(project, request)?;
    let ids: BTreeSet<_> = plan
        .tracks
        .iter()
        .flat_map(|track| track.clips.iter().map(|clip| clip.source.as_str()))
        .chain(plan.instruments.keys().flat_map(|id| {
            sampler(project, request, id)
                .expect("planned instrument has a sound")
                .zones
                .into_iter()
                .map(|zone| {
                    project
                        .assets
                        .get_key_value(&zone.sha256)
                        .expect("registered")
                        .0
                        .as_str()
                })
        }))
        .collect();
    let assets = ids
        .iter()
        .map(|&hash| {
            let asset = &project.assets[hash];
            BundleAsset {
                sha256: hash.to_owned(),
                source: rooted_asset_path(bundle, &asset.path, asset.root_relative),
            }
        })
        .collect();
    let sources: BTreeMap<_, _> = ids
        .into_iter()
        .map(|hash| (hash, json!({"path":hash,"sha256":hash})))
        .collect();
    let tracks = plan.tracks.iter().map(|track| {
        let kind = if plan.instruments.contains_key(&track.id) { "instrument" }
            else if project.tracks[&track.id].kind == TrackKind::Bus { "bus" }
            else { "audio" };
        let mut channel = track_json(track);
        channel["kind"] = json!(kind);
        if let Some(instrument) = plan.instruments.get(&track.id) {
            let events: Vec<_> = instrument.events.iter().map(|event| match event.message {
                Message::NoteOn { channel, key, velocity } => json!({"kind":"noteOn","tick":event.tick,"channel":channel,"key":key,"velocity":velocity}),
                Message::NoteOff { channel, key } => json!({"kind":"noteOff","tick":event.tick,"channel":channel,"key":key}),
                _ => unreachable!("plan only generates note messages"),
            }).collect();
            let zones: Vec<_> = sampler(project, request, &track.id)
                .expect("planned instrument has a sound")
                .zones
                .iter()
                .map(zone_json)
                .collect();
            channel["instrument"] = json!({"zones":zones,"events":events});
        }
        channel
    }).collect::<Vec<_>>();
    let tempo = plan
        .tempo_map
        .iter()
        .map(|point| {
            json!({
                "tick":point.tick,"microsPerQuarter":point.micros_per_quarter,
                "numerator":point.meter.numerator,"denominator":point.meter.denominator
            })
        })
        .collect::<Vec<_>>();
    let cut = range(project, request, plan.sample_rate)?;
    Ok(FilePlan {
        document: json!({
            "schemaVersion":1,"sampleRate":plan.sample_rate,"lengthFrames":plan.length_frames,
            "blockSize":plan.block_size,"tempoMap":tempo,"sources":sources,"tracks":tracks,"master":track_json(&plan.master)
        }),
        assets,
        range: cut,
        frames: plan.length_frames,
        rate: plan.sample_rate,
    })
}

/// The sound of an instrument track for this render: the request's `samplerAssets` override
/// (one whole-range zone, as exports did before instruments were saved), else the project's own
/// definition. O(log tracks).
fn sampler(project: &Project, request: &RenderRequest, track: &str) -> Option<SamplerDefinition> {
    if let Some(hash) = request.sampler_assets.get(track) {
        return Some(SamplerDefinition {
            zones: vec![InstrumentZone::whole(hash.clone())],
        });
    }
    project.instrument(track).cloned()
}

/// The export document's zone (camelCase, `source` for the hash, the mode spelled out) from
/// the model's plug-in-shaped zone. Callers refuse plug-in-only fields first.
fn zone_json(zone: &InstrumentZone) -> Value {
    let mut value = json!({
        "source": zone.sha256,
        "mode": if zone.gated { "gated" } else { "oneShot" },
    });
    let object = value.as_object_mut().expect("zone object");
    let mut put = |key: &str, field: Option<Value>| {
        if let Some(field) = field {
            object.insert(key.into(), field);
        }
    };
    put("rootKey", zone.root_key.map(Value::from));
    put("keyRange", zone.keys.map(|range| json!(range)));
    put("velocityRange", zone.velocities.map(|range| json!(range)));
    put("gain", zone.gain.map(Value::from));
    put("pan", zone.pan.map(Value::from));
    put("coarseSemitones", zone.coarse_semitones.map(Value::from));
    put("fineCents", zone.fine_cents.map(Value::from));
    put("trim", zone.trim.map(|range| json!(range)));
    put("reverse", zone.reverse.then_some(Value::Bool(true)));
    put("loopPoints", zone.loop_points.map(|range| json!(range)));
    put("chokeGroup", zone.choke_group.map(Value::from));
    put(
        "envelope",
        zone.envelope.map(|env| {
            json!({"attackMs": env.attack_ms, "holdMs": env.hold_ms, "decayMs": env.decay_ms,
                "sustain": env.sustain, "releaseMs": env.release_ms})
        }),
    );
    value
}

/// One note message of a placed pattern clip. `tick` counts from the clip's start on the
/// timeline; `velocity` 0 is a note-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatternEvent {
    pub tick: u32,
    pub channel: u8,
    pub key: u8,
    pub velocity: u8,
}

/// A pattern clip as its instrument hears it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedPattern {
    pub clip_id: String,
    pub track_id: String,
    pub start_tick: u32,
    pub length_ticks: u32,
    /// Ordered by tick, note-offs before note-ons at the same tick.
    pub events: Vec<PatternEvent>,
}

/// The single source of a pattern clip's note events, for the export and the live engine:
/// steps are key 60 on channel 0, a 16th each; piano-roll notes are on channel 1; both are cut
/// to the clip's offset and length. O(steps + notes log notes).
pub(crate) fn placed_pattern(project: &Project, clip_id: &str) -> Result<PlacedPattern, Error> {
    let clip = &project.clips[clip_id];
    let pattern = &project.patterns[&clip.pattern_id];
    let length = match clip.length_ticks {
        Some(length) => length,
        None => project.pattern_ticks(&clip.pattern_id)? - clip.offset_ticks,
    };
    let end = clip.offset_ticks + length;
    let duration = xyn_protocol::TICKS_PER_BEAT / 4;
    let steps = pattern
        .steps
        .iter()
        .enumerate()
        .filter(|(_, velocity)| **velocity != 0)
        .map(|(index, &velocity)| (index as u32 * duration, duration, 0, 60, velocity));
    let notes = pattern.notes.iter().map(|note| {
        (
            note.start_tick,
            note.length_ticks,
            1,
            note.pitch,
            note.velocity,
        )
    });
    let mut events = Vec::new();
    for (start, duration, channel, key, velocity) in steps.chain(notes) {
        let first = start.max(clip.offset_ticks);
        let last = (start + duration).min(end);
        if first >= last {
            continue;
        }
        events.push(PatternEvent {
            tick: first - clip.offset_ticks,
            channel,
            key,
            velocity,
        });
        events.push(PatternEvent {
            tick: last - clip.offset_ticks,
            channel,
            key,
            velocity: 0,
        });
    }
    events.sort_by_key(|event| (event.tick, event.velocity != 0));
    Ok(PlacedPattern {
        clip_id: clip_id.to_owned(),
        track_id: clip.track_id.clone(),
        start_tick: clip.start_tick,
        length_ticks: length,
        events,
    })
}

/// Every placed pattern clip of an engine snapshot (the value `EngineControl::restore_project`
/// and `apply_with_project` receive), with its notes exactly as the export plays them.
/// O(clips × (steps + notes log notes)).
pub fn placed_patterns(snapshot: &Value) -> Result<Vec<PlacedPattern>, Error> {
    let field = |name: &str| snapshot.get(name).cloned().unwrap_or_else(|| json!({}));
    let project = Project {
        patterns: serde_json::from_value(field("patterns")).map_err(|err| {
            error(
                ErrorCode::InvalidArgument,
                format!("snapshot patterns: {err}"),
            )
        })?,
        clips: serde_json::from_value(field("clips"))
            .map_err(|err| error(ErrorCode::InvalidArgument, format!("snapshot clips: {err}")))?,
        ..Project::default()
    };
    if let Some(clip) = project
        .clips
        .values()
        .find(|clip| !project.patterns.contains_key(&clip.pattern_id))
    {
        return Err(error(
            ErrorCode::InvalidArgument,
            format!("snapshot clip plays unknown pattern {}", clip.pattern_id),
        ));
    }
    project
        .clips
        .keys()
        .map(|id| placed_pattern(&project, id))
        .collect()
}

fn track_json(track: &Track) -> Value {
    let clips = track.clips.iter().map(|clip| json!({
        "source":clip.source,"sourceOffset":clip.source_offset,"timelineStart":clip.timeline_start,
        "length":clip.length,"gain":clip.gain,"fadeIn":clip.fade_in.map(fade_json),
        "fadeOut":clip.fade_out.map(fade_json)
    })).collect::<Vec<_>>();
    let sends = track.sends.iter().map(|send| json!({
        "target":send.target,"tap":match send.tap { Tap::PreFader => "preFader", Tap::PostFader => "postFader" },
        "gain":send.gain
    })).collect::<Vec<_>>();
    json!({"id":track.id,"output":track.output,"gain":track.gain,"mute":track.mute,"pan":track.pan,
        "solo":track.solo,"phaseInvert":track.phase_invert,"swapLR":track.swap_lr,
        "stereoSeparation":track.stereo_separation,"clips":clips,"sends":sends})
}

#[cfg(test)]
mod tests {
    use super::*;
    use xyn_protocol::{Command, tool_request};

    #[test]
    fn a_short_loop_ignores_the_song_limit_and_splits_sampler_channels() {
        let mut project = Project::default();
        let id = "00000000-0000-4000-8000-000000000001";
        let pattern = "00000000-0000-4000-8000-000000000002";
        let hash = "a".repeat(64);
        for (route, args) in [
            (
                "track.create",
                json!({"trackId":id,"name":"Sampler","kind":"instrument"}),
            ),
            (
                "asset.register",
                json!({"sha256":hash,"path":"sample.wav","frames":48000,"sampleRate":48000}),
            ),
            (
                "pattern.create",
                json!({"patternId":pattern,"name":"Pattern","lengthSteps":4}),
            ),
            (
                "pattern.setSteps",
                json!({"patternId":pattern,"steps":[100,0,0,0]}),
            ),
            (
                "pattern.setNotes",
                json!({"patternId":pattern,"notes":[{"startTick":0,"lengthTicks":480,"pitch":60,"velocity":100}]}),
            ),
            (
                "clip.place",
                json!({"patternId":pattern,"trackId":id,"clipId":"00000000-0000-4000-8000-000000000003","startTick":0}),
            ),
            (
                "clip.place",
                json!({"patternId":pattern,"trackId":id,"clipId":"00000000-0000-4000-8000-000000000004","startTick":8000000}),
            ),
            (
                "loop.set",
                json!({"startTick":0,"endTick":960,"enabled":true}),
            ),
        ] {
            let cmd =
                Command::decode(&tool_request(route.into(), route.into(), args, None)).unwrap();
            project.apply(&cmd).unwrap();
        }
        let mut request: RenderRequest =
            serde_json::from_value(json!({"path":"Mix","range":"loop","samplerAssets":{id:hash}}))
                .unwrap();
        let plan = render_plan(&project, &request).unwrap();
        let channels: Vec<_> = plan.instruments[id].events[..4]
            .iter()
            .map(|event| match event.message {
                Message::NoteOn { channel, .. } | Message::NoteOff { channel, .. } => channel,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(channels, [0, 1, 0, 1]);
        request.range = RenderRange::Song;
        assert_eq!(
            render_plan(&project, &request).unwrap_err().code,
            ErrorCode::ResourceLimit
        );
    }

    #[test]
    fn strip_image_reaches_the_plan_and_is_refused_on_the_master() {
        let mut project = Project::default();
        let id = "00000000-0000-4000-8000-000000000001";
        let apply = |project: &mut Project, route: &str, args: Value| {
            let cmd =
                Command::decode(&tool_request(route.into(), route.into(), args, None)).unwrap();
            project.apply(&cmd)
        };
        apply(
            &mut project,
            "track.create",
            json!({"trackId":id,"name":"Audio","kind":"audio"}),
        )
        .unwrap();
        apply(
            &mut project,
            "track.set",
            json!({"trackId":id,"phaseInvert":true,"swapLR":true,"stereoSeparation":-0.5}),
        )
        .unwrap();
        let request: RenderRequest = serde_json::from_value(json!({"path":"Mix"})).unwrap();
        let plan = render_plan(&project, &request).unwrap();
        let track = plan.tracks.iter().find(|track| track.id == id).unwrap();
        assert!(track.phase_invert && track.swap_lr);
        assert_eq!(track.stereo_separation, -0.5);

        let master = project.master_track_id().to_owned();
        for args in [
            json!({"trackId":master,"swapLR":true}),
            json!({"trackId":master,"swapLR":false,"stereoSeparation":0.25}),
        ] {
            apply(&mut project, "track.set", args).unwrap();
            let err = render_plan(&project, &request).unwrap_err();
            assert_eq!(err.code, ErrorCode::Unsupported);
            assert!(err.message.contains("on the master"), "{}", err.message);
        }
    }

    fn apply_all(project: &mut Project, edits: Vec<(&str, Value)>) {
        for (route, args) in edits {
            let cmd =
                Command::decode(&tool_request(route.into(), route.into(), args, None)).unwrap();
            project.apply(&cmd).unwrap();
        }
    }

    #[test]
    fn the_saved_sound_renders_exactly_like_the_old_override() {
        let mut project = Project::default();
        let id = "00000000-0000-4000-8000-000000000001";
        let pattern = "00000000-0000-4000-8000-000000000002";
        let hash = "b".repeat(64);
        apply_all(
            &mut project,
            vec![
                (
                    "track.create",
                    json!({"trackId":id,"name":"Drums","kind":"instrument"}),
                ),
                (
                    "asset.register",
                    json!({"sha256":hash,"path":"kick.wav","frames":4800,"sampleRate":48000}),
                ),
                (
                    "pattern.create",
                    json!({"patternId":pattern,"name":"Beat","lengthSteps":16}),
                ),
                (
                    "pattern.setSteps",
                    json!({"patternId":pattern,"steps":[100,0,0,0,90,0,0,0,100,0,0,0,90,0,0,0]}),
                ),
                (
                    "clip.place",
                    json!({"patternId":pattern,"trackId":id,"clipId":"00000000-0000-4000-8000-000000000003","startTick":0,"offsetTicks":240,"lengthTicks":3000}),
                ),
            ],
        );
        let song: RenderRequest = serde_json::from_value(json!({"path":"Mix"})).unwrap();
        let refused = render_plan(&project, &song).unwrap_err();
        assert_eq!(refused.code, ErrorCode::Unsupported);
        assert!(
            refused.message.contains("instrument.set"),
            "{}",
            refused.message
        );
        assert!(!refused.message.contains("samplerAssets"));

        let overridden: RenderRequest =
            serde_json::from_value(json!({"path":"Mix","samplerAssets":{id:hash}})).unwrap();
        let before = file_plan(&project, &overridden, None).unwrap();
        apply_all(
            &mut project,
            vec![("instrument.setSample", json!({"trackId":id,"asset":hash}))],
        );
        let after = file_plan(&project, &song, None).unwrap();
        // The worker renders the document alone, so the same document is the same audio. Its
        // zone leaves the ranges to `SamplerZone::new`, as the old one-zone document did.
        assert_eq!(before.document, after.document);
        let zone = &after.document["tracks"][0]["instrument"]["zones"][0];
        assert_eq!(zone, &json!({"source":hash,"mode":"gated"}));
        let defaults = xyn_sampler::SamplerZone::new(
            std::sync::Arc::from([0.0_f32; 2]),
            xyn_sampler::Channels::Mono,
            48_000,
        );
        assert_eq!((defaults.keys, defaults.velocities), (0..=127, 1..=127));
        assert_eq!(before.assets.len(), after.assets.len());

        // The override still wins over the model's definition.
        apply_all(
            &mut project,
            vec![(
                "instrument.set",
                json!({"trackId":id,"sampler":{"zones":[{"sha256":hash,"root_key":48}]}}),
            )],
        );
        let model = file_plan(&project, &song, None).unwrap();
        assert_eq!(
            model.document["tracks"][0]["instrument"]["zones"][0]["rootKey"],
            48
        );
        // A zone without `gated` is one-shot, as in the plug-in.
        assert_eq!(
            model.document["tracks"][0]["instrument"]["zones"][0]["mode"],
            "oneShot"
        );
        let wins = file_plan(&project, &overridden, None).unwrap();
        assert_eq!(wins.document, before.document);
    }
}
