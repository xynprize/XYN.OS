use std::collections::BTreeMap;

use serde_json::{Value, json};
use xyn_protocol::{
    Command, Error, ErrorCode, LaunchPlan, MAX_CAPTURE_CLIPS, SessionCapture, SessionTarget,
};

use super::{EngineControl, EventKind, Session, checkpoint, error};
use crate::project::{LaunchedSource, Project};

const MAX_TRANSITIONS: usize = 4096;

fn is_playing(target: &SessionTarget) -> bool {
    matches!(
        target,
        SessionTarget::Pattern { .. } | SessionTarget::AudioClip { .. }
    )
}

#[derive(Debug, Default)]
pub(super) struct LaunchSchedule {
    tracks: BTreeMap<String, BTreeMap<u32, LaunchedSource>>,
}

impl LaunchSchedule {
    pub(super) fn remove_track(&mut self, track: &str) {
        self.tracks.remove(track);
    }

    /// O(active tracks × log project tracks) after an acknowledged history restore.
    pub(super) fn retain_tracks(&mut self, project: &Project) {
        self.tracks.retain(|id, _| project.has_track(id));
    }

    /// O(tracks + changed transitions). Old entries stay available for capture.
    fn check(&self, plan: &LaunchPlan, now: u32) -> Result<(), Error> {
        let previous = self.tracks.values().map(BTreeMap::len).sum::<usize>();
        let added = plan
            .changes
            .iter()
            .filter(|change| {
                self.tracks
                    .get(&change.track_id)
                    .is_none_or(|track| !track.contains_key(&plan.tick))
            })
            .count();
        // Even a full launch history must leave room for an immediate stop.
        let emergency_stop =
            plan.tick == now && plan.changes.iter().all(|c| !is_playing(&c.target));
        if added != 0 && previous + added > MAX_TRANSITIONS && !emergency_stop {
            return Err(error(
                ErrorCode::ResourceLimit,
                "session launch history is full",
            ));
        }
        Ok(())
    }

    /// O(changes × (log transitions + log clips + log assets) + cancelled future entries).
    fn record(&mut self, project: &Project, plan: &LaunchPlan, now: u32) {
        for change in &plan.changes {
            let track = self.tracks.entry(change.track_id.clone()).or_default();
            if matches!(
                change.target,
                SessionTarget::Stop | SessionTarget::Arrangement
            ) {
                track.split_off(&plan.tick);
                let mut tail = track.iter().rev();
                if let (Some((&last, latest)), Some((_, earlier))) = (tail.next(), tail.next())
                    && last < now
                    && !is_playing(&latest.target)
                    && !is_playing(&earlier.target)
                {
                    // Keep the boundary where playback stopped and the newest
                    // override. Intermediate inactive markers contain no audio.
                    track.remove(&last);
                }
            }
            track.insert(plan.tick, project.launched_source(&change.target));
        }
    }

    /// O(tracks × log transitions) for the acknowledged view at one tick.
    fn snapshot(&self, tick: u32) -> Value {
        let tracks: BTreeMap<_, _> = self
            .tracks
            .iter()
            .filter_map(|(id, track)| {
                let (tick, source) = track.range(..=tick).next_back()?;
                let target = &source.target;
                (!matches!(target, SessionTarget::Arrangement))
                    .then(|| (id, json!({"launchTick":tick,"target":target})))
            })
            .collect();
        json!({"tick":tick, "tracks":tracks})
    }
}

impl<E: EngineControl> Session<E> {
    pub(super) fn session_tick(&self) -> u32 {
        self.transport.map_or(0, |ack| ack.position_ticks)
    }

    pub(super) fn session_snapshot(&self, at: Option<u32>) -> Value {
        self.launches
            .snapshot(at.unwrap_or_else(|| self.session_tick()))
    }

    /// Resolve timing and update the session only after the engine acknowledges.
    pub(super) fn launch(&mut self, command: &Command, next: u64) -> Result<Option<Value>, Error> {
        self.require_writer()?;
        let plan = self.project.session_plan(
            command,
            self.session_tick(),
            self.engine.session_sample_rate(),
        )?;
        let value = serde_json::to_value(&plan)
            .map_err(|err| error(ErrorCode::IoError, err.to_string()))?;
        if !plan.changes.is_empty() {
            let now = self.session_tick();
            self.launches.check(&plan, now)?;
            self.call_engine(|engine| engine.launch_session(&plan))?;
            self.launches.record(&self.project, &plan, now);
            self.revision = next;
            self.publish_transport_with(next, Some(value.clone()));
        }
        Ok(Some(value))
    }

    /// O(transitions + captured clips × model validation). Persist the concrete
    /// arrangement commands rather than runtime-only launch state.
    pub(super) fn capture(
        &mut self,
        args: &SessionCapture,
        next: u64,
    ) -> Result<Option<Value>, Error> {
        self.require_writer()?;
        let end = args.until_tick.unwrap_or_else(|| self.session_tick());
        if end <= args.since_tick
            || end > self.session_tick()
            || args.clip_ids.len() > MAX_CAPTURE_CLIPS
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                "invalid capture interval or clip ID count",
            ));
        }
        let mut commands = Vec::new();
        for (track_id, track) in &self.launches.tracks {
            let prior = track.range(..args.since_tick).next_back();
            let during = track.range(args.since_tick..end);
            let mut records = prior.into_iter().chain(during).peekable();
            while let Some((&launched, target)) = records.next() {
                let start = launched.max(args.since_tick);
                let stop = records.peek().map_or(end, |(tick, _)| **tick);
                if start >= stop {
                    continue;
                }
                let id = args.clip_ids.get(commands.len()).map_or("", String::as_str);
                if let Some(command) = self
                    .project
                    .capture_source(track_id, id, target, launched, start, stop)?
                {
                    if id.is_empty() {
                        return Err(error(
                            ErrorCode::InvalidArgument,
                            "supply one clip ID per captured segment",
                        ));
                    }
                    commands.push(command);
                }
            }
        }
        if commands.is_empty() || commands.len() != args.clip_ids.len() {
            return Err(error(
                ErrorCode::InvalidArgument,
                "capture needs one clip ID per nonempty segment",
            ));
        }
        let mut staged = self.project.clone();
        for (index, cmd) in commands.iter().enumerate() {
            staged
                .apply(cmd)
                .map_err(|err| super::indexed_error(index, err))?;
        }
        checkpoint::check_history_size(&staged)?;
        let (record, delta) = self.prepare_commands(next, &commands)?;
        self.apply_engine_transaction(&commands, &staged)?;
        self.commit_edit(staged, None, &commands);
        let outcome = self.finish_journal(next, record);
        self.events.publish(next, EventKind::Model, delta, None);
        Ok(outcome)
    }
}
