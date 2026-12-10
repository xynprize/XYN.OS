use super::audio::AudioClip;
use super::{Project, TrackKind, error, invalid, require_space, validate_id, validate_label};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use xyn_protocol::{
    AudioClipPlace, ClipPlace, Command, Error, ErrorCode, LaunchChange, LaunchPlan, MAX_SCENES,
    Quantum, SceneCreate, SessionTarget, SlotContent, SlotSet, TICK_TIME_DENOMINATOR,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scene {
    pub(super) name: String,
    pub(super) slots: BTreeMap<String, SlotContent>,
}

#[derive(Debug)]
pub(crate) struct LaunchedSource {
    pub target: SessionTarget,
    audio: Option<(AudioClip, u32)>,
}

impl Project {
    /// O(log scenes + log tracks) for lookup, O(scenes) for changing order.
    pub(super) fn edit_scene(&mut self, command: &Command) -> Result<(), Error> {
        match command {
            Command::SceneCreate(args) => self.create_scene(args)?,
            Command::SceneRemove(args) => {
                self.scenes
                    .remove(&args.scene_id)
                    .ok_or_else(scene_missing)?;
                self.scene_order.retain(|id| id != &args.scene_id);
            }
            Command::SceneRename(args) => {
                validate_label(&args.name)?;
                self.scenes
                    .get_mut(&args.scene_id)
                    .ok_or_else(scene_missing)?
                    .name
                    .clone_from(&args.name);
            }
            Command::SceneReorder(args) => {
                if args.index >= self.scene_order.len() {
                    return Err(invalid("scene order index out of range"));
                }
                let old = self
                    .scene_order
                    .iter()
                    .position(|id| id == &args.scene_id)
                    .ok_or_else(scene_missing)?;
                self.scene_order.remove(old);
                self.scene_order.insert(args.index, args.scene_id.clone());
            }
            Command::SlotSet(args) => self.set_slot(args)?,
            Command::SlotClear(args) => {
                self.require_session_track(&args.track_id)?;
                self.scenes
                    .get_mut(&args.scene_id)
                    .ok_or_else(scene_missing)?
                    .slots
                    .remove(&args.track_id)
                    .ok_or_else(|| error(ErrorCode::NotFound, "scene slot is empty"))?;
            }
            _ => unreachable!("classified scene command"),
        }
        Ok(())
    }

    fn create_scene(&mut self, args: &SceneCreate) -> Result<(), Error> {
        validate_id(&args.scene_id)?;
        validate_label(&args.name)?;
        if self.scenes.contains_key(&args.scene_id) {
            return Err(invalid("scene ID already exists"));
        }
        require_space(self.scenes.len(), MAX_SCENES)?;
        self.scenes.insert(
            args.scene_id.clone(),
            Scene {
                name: args.name.clone(),
                slots: BTreeMap::new(),
            },
        );
        self.scene_order.push(args.scene_id.clone());
        Ok(())
    }

    fn set_slot(&mut self, args: &SlotSet) -> Result<(), Error> {
        self.require_session_track(&args.track_id)?;
        match &args.content {
            SlotContent::Pattern { pattern_id } if !self.patterns.contains_key(pattern_id) => {
                return Err(error(ErrorCode::NotFound, "slot pattern not found"));
            }
            SlotContent::AudioClip { clip_id } if !self.audio_clips.contains_key(clip_id) => {
                return Err(error(ErrorCode::NotFound, "slot audio clip not found"));
            }
            _ => {}
        }
        self.scenes
            .get_mut(&args.scene_id)
            .ok_or_else(scene_missing)?
            .slots
            .insert(args.track_id.clone(), args.content.clone());
        Ok(())
    }

    pub(crate) fn has_track(&self, id: &str) -> bool {
        self.tracks.contains_key(id)
    }

    fn require_session_track(&self, id: &str) -> Result<(), Error> {
        match self.tracks.get(id).map(|track| track.kind) {
            Some(TrackKind::Audio | TrackKind::Instrument) => Ok(()),
            Some(_) => Err(invalid(
                "session slots require an audio or instrument track",
            )),
            None => Err(error(ErrorCode::NotFound, "session track not found")),
        }
    }

    /// O(scene slots × log clips) to check references and remove a track column.
    pub(super) fn remove_session_track(&mut self, track: &str) -> Result<(), Error> {
        for scene in self.scenes.values() {
            if scene.slots.iter().any(|(target, slot)| {
                target != track
                    && matches!(slot, SlotContent::AudioClip { clip_id }
                        if self.audio_clips.get(clip_id).is_some_and(|clip| clip.track_id == track))
            }) {
                return Err(invalid(
                    "clear session references to the track's audio clips before removing it",
                ));
            }
        }
        for scene in self.scenes.values_mut() {
            scene.slots.remove(track);
        }
        Ok(())
    }

    pub(super) fn require_unused_session_clip(&self, id: &str) -> Result<(), Error> {
        if self.scenes.values().any(|scene| {
            scene
                .slots
                .values()
                .any(|slot| matches!(slot, SlotContent::AudioClip { clip_id } if clip_id == id))
        }) {
            return Err(invalid(
                "clear session references before splitting the audio clip",
            ));
        }
        Ok(())
    }

    /// O(scenes and slots times their lookup cost) to rebuild a validated view.
    pub(super) fn restore_scenes(
        &mut self,
        mut scenes: BTreeMap<String, Scene>,
        order: Vec<String>,
    ) -> Result<(), Error> {
        if scenes.len() != order.len() || order.iter().collect::<BTreeSet<_>>().len() != order.len()
        {
            return Err(invalid("scene order must contain each scene exactly once"));
        }
        for id in order {
            let scene = scenes.remove(&id).ok_or_else(scene_missing)?;
            self.create_scene(&SceneCreate {
                scene_id: id.clone(),
                name: scene.name,
            })?;
            for (track_id, content) in scene.slots {
                self.set_slot(&SlotSet {
                    scene_id: id.clone(),
                    track_id,
                    content,
                })?;
            }
        }
        Ok(())
    }

    /// O(tracks + tempo points). One atomic transition per track at the chosen boundary.
    pub(crate) fn session_plan(
        &self,
        command: &Command,
        now: u32,
        rate: u32,
    ) -> Result<LaunchPlan, Error> {
        let (at, quantum, changes) = match command {
            Command::LaunchSlot(args) => {
                self.require_session_track(&args.track_id)?;
                let slot = self
                    .scenes
                    .get(&args.scene_id)
                    .ok_or_else(scene_missing)?
                    .slots
                    .get(&args.track_id);
                (
                    args.at_tick,
                    args.quantum,
                    slot.and_then(SlotContent::launch_target)
                        .map(|target| change(&args.track_id, target))
                        .into_iter()
                        .collect(),
                )
            }
            Command::LaunchScene(args) => {
                let scene = self.scenes.get(&args.scene_id).ok_or_else(scene_missing)?;
                (
                    args.at_tick,
                    args.quantum,
                    scene
                        .slots
                        .iter()
                        .filter_map(|(id, slot)| {
                            slot.launch_target().map(|target| change(id, target))
                        })
                        .collect(),
                )
            }
            Command::StopTrack(args) => {
                self.require_session_track(&args.track_id)?;
                (
                    args.at_tick,
                    args.quantum,
                    vec![change(&args.track_id, SessionTarget::Stop)],
                )
            }
            Command::StopAll(args) => (
                args.at_tick,
                args.quantum,
                self.session_tracks(SessionTarget::Stop),
            ),
            Command::BackToArrangement(args) => {
                let changes = if let Some(id) = &args.track_id {
                    self.require_session_track(id)?;
                    vec![change(id, SessionTarget::Arrangement)]
                } else {
                    self.session_tracks(SessionTarget::Arrangement)
                };
                (args.at_tick, Quantum::None, changes)
            }
            _ => unreachable!("classified launch command"),
        };
        let tick = self
            .tempo_map
            .session_boundary(at.unwrap_or(now).max(now), quantum)
            .ok_or_else(|| invalid("quantized launch exceeds the timeline"))?;
        let sample = self
            .tempo_map
            .tick_to_sample(tick, rate)
            .ok_or_else(|| invalid("invalid session sample rate"))?;
        Ok(LaunchPlan {
            tick,
            sample,
            sample_rate: rate,
            changes,
        })
    }

    fn session_tracks(&self, target: SessionTarget) -> Vec<LaunchChange> {
        self.tracks
            .iter()
            .filter(|(_, track)| matches!(track.kind, TrackKind::Audio | TrackKind::Instrument))
            .map(|(id, _)| change(id, target.clone()))
            .collect()
    }

    /// O(log clips + log assets). Capture the audio source exactly as acknowledged.
    pub(crate) fn launched_source(&self, target: &SessionTarget) -> LaunchedSource {
        let audio = match target {
            SessionTarget::AudioClip { clip_id } => {
                let clip = &self.audio_clips[clip_id];
                Some((clip.clone(), self.assets[&clip.asset_sha256].sample_rate))
            }
            _ => None,
        };
        LaunchedSource {
            target: target.clone(),
            audio,
        }
    }

    /// O(log patterns + tempo points). Capture the one-shot portion
    /// actually inside the requested interval using original source offsets.
    pub(crate) fn capture_source(
        &self,
        track: &str,
        id: &str,
        source: &LaunchedSource,
        launch: u32,
        start: u32,
        end: u32,
    ) -> Result<Option<Command>, Error> {
        match &source.target {
            SessionTarget::Pattern { pattern_id } => {
                let duration = self.pattern_ticks(pattern_id)?;
                let offset = start - launch;
                let length = (end - start).min(duration.saturating_sub(offset));
                Ok((length != 0).then(|| {
                    Command::ClipPlace(ClipPlace {
                        clip_id: id.into(),
                        track_id: track.into(),
                        pattern_id: pattern_id.clone(),
                        start_tick: Some(start),
                        bar: None,
                        bar_in_meter: None,
                        offset_ticks: Some(offset),
                        length_ticks: Some(length),
                    })
                }))
            }
            SessionTarget::AudioClip { .. } => {
                let (clip, rate) = source.audio.as_ref().expect("acknowledged audio source");
                let rate = u128::from(*rate);
                let denominator = u128::from(TICK_TIME_DENOMINATOR);
                let time = |tick| u128::from(self.tempo_map.time_numerator(tick));
                let start_time = time(start);
                let start_sample = (start_time * rate).div_ceil(denominator) as u64;
                let end_sample = (time(end) * rate / denominator) as u64;
                // Source frames advance from launch, independently of the
                // inward rounding used for the arrangement's absolute times.
                let offset = ((start_time - time(launch)) * rate / denominator) as u64;
                let length = end_sample
                    .saturating_sub(start_sample)
                    .min(clip.length_samples.saturating_sub(offset));
                Ok((length != 0).then(|| {
                    Command::AudioClipPlace(AudioClipPlace {
                        clip_id: id.into(),
                        track_id: track.into(),
                        asset_sha256: clip.asset_sha256.clone(),
                        start_sample,
                        offset_samples: clip.offset_samples + offset,
                        length_samples: length,
                        fades: clip.fades,
                    })
                }))
            }
            SessionTarget::Stop | SessionTarget::Arrangement => Ok(None),
        }
    }
}

fn change(id: &str, target: SessionTarget) -> LaunchChange {
    LaunchChange {
        track_id: id.into(),
        target,
    }
}

fn scene_missing() -> Error {
    error(ErrorCode::NotFound, "scene not found")
}
