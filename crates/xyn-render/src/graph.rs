use std::collections::BTreeMap;

use crate::instrument::InstrumentPlayer;
use crate::processor::DelayLine;
use crate::timeline::{Clips, Lane};
use crate::{Error, Frame, Processor, RenderPlan, Renderer, Source, Tap, Track, add, valid_gain};

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Taps {
    pub(crate) pre: Frame,
    pub(crate) post: Frame,
    gain: f32,
    balance: Frame,
}

#[derive(Debug)]
pub(crate) struct Stem {
    index: usize,
    delay: DelayLine,
    inserts: Vec<Box<dyn Processor>>,
    pub(crate) block: Vec<Frame>,
}

impl Stem {
    pub(crate) fn capture(&mut self, offset: usize, taps: &[Taps], master: Taps) {
        let mut frame = self.delay.push(taps[self.index].post);
        for insert in &mut self.inserts {
            frame = insert.process(frame);
        }
        self.block[offset] = [
            (frame[0] * master.gain) * master.balance[0],
            (frame[1] * master.gain) * master.balance[1],
        ];
    }
}

#[derive(Clone, Copy)]
struct Route {
    from: usize,
    gain: f32,
    tap: Tap,
}

#[derive(Debug)]
struct Input {
    source: usize,
    tap: Tap,
    gain: f32,
    delay: DelayLine,
}

/// The strip's input stage: polarity, channel swap and side scale.
#[derive(Debug, Clone, Copy)]
struct StereoImage {
    polarity: f32,
    swap: bool,
    side_scale: f32,
}

impl StereoImage {
    fn new(phase_invert: bool, swap: bool, separation: f32) -> Option<Self> {
        (phase_invert || swap || separation != 0.0).then_some(Self {
            polarity: if phase_invert { -1.0 } else { 1.0 },
            swap,
            side_scale: 1.0 - separation,
        })
    }

    fn apply(self, [left, right]: Frame) -> Frame {
        let (a, b) = if self.swap {
            (right * self.polarity, left * self.polarity)
        } else {
            (left * self.polarity, right * self.polarity)
        };
        let mid = (a + b) * 0.5;
        let side = (a - b) * 0.5 * self.side_scale;
        [mid + side, mid - side]
    }
}

#[derive(Debug)]
pub(crate) struct Node {
    clips: Clips,
    instrument: Option<InstrumentPlayer>,
    local_delay: DelayLine,
    play_local: bool,
    inputs: Vec<Input>,
    image: Option<StereoImage>,
    inserts: Vec<Box<dyn Processor>>,
    mute: bool,
    gain: Lane,
    pan: Option<Lane>,
    centre_scale: f32,
    latency: usize,
}

impl Node {
    /// O(inputs + inserts + active clips + newly reached automation points).
    pub(crate) fn process(&mut self, frame: usize, playing: bool, taps: &[Taps]) -> Taps {
        let local = if self.play_local && playing {
            match &mut self.instrument {
                Some(instrument) => instrument.sample(frame),
                None => self.clips.sample(frame),
            }
        } else {
            [0.0; 2]
        };
        let mut mixed = self.local_delay.push(local);
        for input in &mut self.inputs {
            let source = taps[input.source];
            let signal = match input.tap {
                Tap::PreFader => source.pre,
                Tap::PostFader => source.post,
            };
            add(&mut mixed, input.delay.push(signal), input.gain);
        }
        if let Some(image) = self.image {
            mixed = image.apply(mixed);
        }
        for insert in &mut self.inserts {
            mixed = insert.process(mixed);
        }
        if self.mute {
            return Taps::default();
        }
        let program_frame = frame.saturating_sub(self.latency);
        let gain = self.gain.sample(program_frame);
        let mut post = mixed.map(|sample| sample * gain);
        let mut balance = [1.0; 2];
        if let Some(pan) = &mut self.pan {
            let pan = pan.sample(program_frame);
            let scale = pan.abs() + self.centre_scale * (1.0 - pan.abs());
            balance = [
                ((1.0 - pan) * 0.5).sqrt() * scale,
                ((1.0 + pan) * 0.5).sqrt() * scale,
            ];
            post[0] *= balance[0];
            post[1] *= balance[1];
        }
        Taps {
            pre: mixed,
            post,
            gain,
            balance,
        }
    }
}

pub(crate) fn prepare(plan: RenderPlan, stem_ids: &[String]) -> Result<Renderer, Error> {
    if plan.sample_rate == 0 || !(1..=8192).contains(&plan.block_size) {
        return Err(Error::InvalidPlan(
            "sample rate must be positive and block size must be 1–8192",
        ));
    }
    let centre = 10_f32.powf(plan.pan_law.centre_db / 20.0) * std::f32::consts::SQRT_2;
    if !centre.is_finite() || centre <= 0.0 {
        return Err(Error::InvalidPlan(
            "pan law must specify a finite, representable centre gain",
        ));
    }
    validate_sources(&plan.sources)?;

    let RenderPlan {
        sample_rate,
        length_frames,
        block_size,
        sources,
        mut tracks,
        mut instruments,
        tempo_map,
        master,
        ..
    } = plan;
    if master.output.is_some() || !master.sends.is_empty() {
        return Err(Error::InvalidTrack {
            id: master.id,
            reason: "master cannot have outgoing routes",
        });
    }
    let master_id = master.id.clone();
    tracks.push(master);
    tracks.sort_unstable_by(|left, right| left.id.cmp(&right.id));
    let mut ids = BTreeMap::new();
    for (index, track) in tracks.iter().enumerate() {
        if track.id.is_empty() {
            return Err(Error::InvalidTrack {
                id: track.id.clone(),
                reason: "track ID must not be empty",
            });
        }
        if ids.insert(track.id.as_str(), index).is_some() {
            return Err(Error::DuplicateTrack(track.id.clone()));
        }
    }
    let master = ids[master_id.as_str()];
    let tempo = if instruments.is_empty() {
        None
    } else {
        for id in instruments.keys() {
            if id == &master_id || !ids.contains_key(id.as_str()) {
                return Err(Error::InvalidInstrument {
                    id: id.clone(),
                    reason: "expected a non-master track".into(),
                });
            }
        }
        Some(
            xyn_midi_sched::TempoMap::new(sample_rate, tempo_map)
                .map_err(|_| Error::InvalidPlan("invalid instrument tempo map"))?,
        )
    };
    let mut incoming = vec![Vec::new(); tracks.len()];
    let mut outgoing = vec![Vec::new(); tracks.len()];
    for (from, track) in tracks.iter().enumerate() {
        if from == master {
            continue;
        }
        let mut route = |target: &str, tap: Tap, gain| -> Result<(), Error> {
            if !valid_gain(gain) {
                return Err(Error::InvalidTrack {
                    id: track.id.clone(),
                    reason: "send gain must be finite and nonnegative",
                });
            }
            let to = *ids.get(target).ok_or_else(|| Error::MissingTrack {
                from: track.id.clone(),
                target: target.into(),
            })?;
            outgoing[from].push(to);
            incoming[to].push(Route { from, gain, tap });
            Ok(())
        };
        route(
            track.output.as_deref().unwrap_or(&master_id),
            Tap::PostFader,
            1.0,
        )?;
        for send in &track.sends {
            route(&send.target, send.tap, send.gain)?;
        }
    }

    let mut seen = std::collections::BTreeSet::new();
    let mut stem_indices = Vec::with_capacity(stem_ids.len());
    for id in stem_ids {
        let index = *ids
            .get(id.as_str())
            .filter(|&&index| index != master)
            .ok_or_else(|| Error::InvalidTrack {
                id: id.clone(),
                reason: "stem must select a non-master track or bus",
            })?;
        if !seen.insert(index) {
            return Err(Error::InvalidTrack {
                id: id.clone(),
                reason: "duplicate stem selection",
            });
        }
        stem_indices.push(index);
    }

    let order = graph_order(&tracks, &outgoing)?;
    let solos = Solo::new(&tracks, &outgoing, &order);
    let mut latencies = vec![0; tracks.len()];
    for &index in &order {
        let track = &mut tracks[index];
        let mut latency = input_latency(&incoming[index], &latencies);
        for insert in &mut track.inserts {
            insert.prepare(sample_rate)?;
            latency = latency
                .checked_add(insert.latency_samples())
                .ok_or_else(|| Error::LatencyOverflow(track.id.clone()))?;
        }
        latencies[index] = latency;
    }

    let mut stems = Vec::with_capacity(stem_indices.len());
    let master_input_latency = input_latency(&incoming[master], &latencies);
    for index in stem_indices {
        let mut inserts = Vec::with_capacity(tracks[master].inserts.len());
        for insert in &tracks[master].inserts {
            let mut replica = insert.stem_copy().ok_or(Error::InvalidPlan(
                "master insert does not support linear stem export",
            ))?;
            replica.prepare(sample_rate)?;
            inserts.push(replica);
        }
        stems.push(Stem {
            index,
            delay: DelayLine::new(master_input_latency - latencies[index])?,
            inserts,
            block: vec![[0.0; 2]; block_size],
        });
    }

    let count = tracks.len();
    // Every local source frame reaches the output after the master's
    // compensated latency, and the output stops at length_frames, so
    // instrument fade-outs end where the audible programme does.
    let audible_frames = length_frames.saturating_sub(latencies[master]);
    let context = NodeContext {
        latencies: &latencies,
        solos: &solos,
        sources: &sources,
        centre_scale: centre,
    };
    let nodes = tracks
        .into_iter()
        .zip(incoming)
        .enumerate()
        .map(|(index, (track, routes))| {
            let instrument = instruments
                .remove(&track.id)
                .map(|instrument| {
                    if !track.clips.is_empty() {
                        return Err(Error::InvalidInstrument {
                            id: track.id.clone(),
                            reason: "instrument track cannot contain audio clips".into(),
                        });
                    }
                    InstrumentPlayer::prepare(
                        instrument,
                        tempo.as_ref().expect("instrument tempo"),
                        audible_frames,
                    )
                    .map_err(|reason| Error::InvalidInstrument {
                        id: track.id.clone(),
                        reason,
                    })
                })
                .transpose()?;
            prepare_node(track, instrument, routes, index, &context)
        })
        .collect::<Result<_, _>>()?;
    Ok(Renderer {
        sample_rate,
        length_frames,
        programme_frames: length_frames,
        position: 0,
        program_end: length_frames,
        last_block: 0,
        master,
        latency: latencies[master],
        order,
        nodes,
        taps: vec![Taps::default(); count],
        block: vec![[0.0; 2]; block_size],
        stems,
    })
}

fn validate_sources(sources: &BTreeMap<String, Source>) -> Result<(), Error> {
    for (id, source) in sources {
        if !matches!(source.channels, 1 | 2)
            || !source.samples.len().is_multiple_of(source.channels)
        {
            return Err(Error::InvalidSource {
                id: id.clone(),
                reason: "expected frame-aligned mono or stereo data",
            });
        }
        if source.samples.iter().any(|sample| !sample.is_finite()) {
            return Err(Error::InvalidSource {
                id: id.clone(),
                reason: "source samples must be finite",
            });
        }
    }
    Ok(())
}

fn input_latency(incoming: &[Route], latencies: &[usize]) -> usize {
    incoming
        .iter()
        .map(|route| latencies[route.from])
        .max()
        .unwrap_or(0)
}

struct NodeContext<'a> {
    latencies: &'a [usize],
    solos: &'a Solo,
    sources: &'a BTreeMap<String, Source>,
    centre_scale: f32,
}

fn prepare_node(
    track: Track,
    instrument: Option<InstrumentPlayer>,
    routes: Vec<Route>,
    index: usize,
    context: &NodeContext<'_>,
) -> Result<Node, Error> {
    let NodeContext {
        latencies,
        solos,
        sources,
        centre_scale,
    } = *context;
    let Track {
        id,
        clips,
        gain,
        pan,
        gain_automation,
        pan_automation,
        mute,
        phase_invert,
        swap_lr,
        stereo_separation,
        inserts,
        ..
    } = track;
    let valid_pan = |value| (-1.0..=1.0).contains(&value);
    if !valid_gain(gain) || pan.is_some_and(|value| !valid_pan(value)) {
        return Err(Error::InvalidTrack {
            id,
            reason: "expected finite nonnegative gain and pan in [-1, 1]",
        });
    }
    if !(-1.0..=1.0).contains(&stereo_separation) {
        return Err(Error::InvalidTrack {
            id,
            reason: "expected stereo separation in [-1, 1]",
        });
    }
    let image = StereoImage::new(phase_invert, swap_lr, stereo_separation);
    let gain = Lane::new(gain_automation, gain, valid_gain, &id)?;
    let pan = if pan.is_some() || !pan_automation.is_empty() {
        Some(Lane::new(
            pan_automation,
            pan.unwrap_or(0.0),
            valid_pan,
            &id,
        )?)
    } else {
        None
    };
    let clips = Clips::new(clips, &id, sources)?;
    let play_local = (!clips.is_empty() || instrument.is_some()) && solos.local(index);
    let latency = input_latency(&routes, latencies);
    let local_delay = DelayLine::new(if play_local { latency } else { 0 })?;
    // Routes arrived in source track ID order. Primary output precedes sends
    // on ties and sends retain the order specified by the source.
    let inputs = routes
        .into_iter()
        .filter(|route| solos.route(route.from, index))
        .map(|route| {
            Ok(Input {
                source: route.from,
                tap: route.tap,
                gain: route.gain,
                delay: DelayLine::new(latency - latencies[route.from])?,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(Node {
        clips,
        instrument,
        local_delay,
        play_local,
        inputs,
        image,
        inserts,
        mute,
        gain,
        pan,
        centre_scale,
        latency: latencies[index],
    })
}

/// Iterative depth-first traversal, O(tracks + routes), including cycle reporting.
fn graph_order(tracks: &[Track], outgoing: &[Vec<usize>]) -> Result<Vec<usize>, Error> {
    #[derive(Clone, Copy, PartialEq)]
    enum Visit {
        New,
        Active,
        Finished,
    }
    let mut visited = vec![Visit::New; tracks.len()];
    let mut order = Vec::with_capacity(tracks.len());
    let mut stack = Vec::new();
    for start in 0..tracks.len() {
        if visited[start] != Visit::New {
            continue;
        }
        visited[start] = Visit::Active;
        stack.push((start, 0));
        while let Some((node, next)) = stack.last_mut() {
            let Some(&target) = outgoing[*node].get(*next) else {
                visited[*node] = Visit::Finished;
                order.push(*node);
                stack.pop();
                continue;
            };
            *next += 1;
            match visited[target] {
                Visit::New => {
                    visited[target] = Visit::Active;
                    stack.push((target, 0));
                }
                Visit::Active => {
                    let path = stack
                        .iter()
                        .skip_while(|&&(node, _)| node != target)
                        .map(|&(node, _)| tracks[node].id.clone())
                        .chain(std::iter::once(tracks[target].id.clone()))
                        .collect();
                    return Err(Error::Cycle(path));
                }
                Visit::Finished => {}
            }
        }
    }
    order.reverse();
    Ok(order)
}

struct Solo {
    enabled: bool,
    downstream: Vec<bool>,
    upstream: Vec<bool>,
}

impl Solo {
    fn new(tracks: &[Track], outgoing: &[Vec<usize>], order: &[usize]) -> Self {
        let mut downstream: Vec<_> = tracks.iter().map(|track| track.solo).collect();
        let enabled = downstream.contains(&true);
        let mut upstream = downstream.clone();
        for &node in order {
            if downstream[node] && !tracks[node].mute {
                for &target in &outgoing[node] {
                    downstream[target] = true;
                }
            }
        }
        for &node in order.iter().rev() {
            upstream[node] |= outgoing[node]
                .iter()
                .any(|&target| upstream[target] && !tracks[target].mute);
        }
        Self {
            enabled,
            downstream,
            upstream,
        }
    }

    fn local(&self, node: usize) -> bool {
        !self.enabled || self.upstream[node]
    }

    fn route(&self, from: usize, to: usize) -> bool {
        !self.enabled || self.downstream[from] || self.upstream[to]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_muted_solo_bus_does_not_open_its_sources_for_stems() {
        let source = Track::audio("source");
        let mut bus = Track::bus("bus");
        bus.solo = true;
        bus.mute = true;
        let tracks = [source, bus, Track::bus("master")];
        let solo = Solo::new(&tracks, &[vec![1], vec![2], vec![]], &[0, 1, 2]);
        assert!(!solo.local(0));
        assert!(!solo.downstream[2]);
    }
}
