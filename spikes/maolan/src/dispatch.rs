//! Control API dispatcher over any [`EngineBackend`]. Owns the project revision and the Xyn-side
//! project record; the engine holds only derived runtime state (ADR 008).

use crate::port::{BackendError, ClipSpec, EngineBackend, TrackSpec, Transport};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
};
use uuid::Uuid;
use xyn_model::GainDb;
use xyn_protocol::{Error, ErrorCode, Request, Response, Status};

/// How many request IDs are remembered for idempotent replay (contract: "bounded session").
const IDEMPOTENCY_WINDOW: usize = 256;

/// Xyn's record of one track. This, not the engine, is what gets saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackState {
    pub spec: TrackSpec,
    pub gain_db: f32,
    pub clips: Vec<ClipSpec>,
    pub to_device: bool,
    pub from_device: bool,
}

/// Saved project, independent of the engine (`project.save` / restart restore).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectState {
    pub revision: u64,
    pub tracks: Vec<TrackState>,
}

/// Bounded request-ID cache: O(1) lookup, oldest evicted first.
#[derive(Debug, Default)]
struct ReplayCache {
    order: VecDeque<String>,
    responses: HashMap<String, Response>,
}

impl ReplayCache {
    fn get(&self, id: &str) -> Option<&Response> {
        self.responses.get(id)
    }

    fn put(&mut self, response: Response) {
        if self.order.len() == IDEMPOTENCY_WINDOW
            && let Some(old) = self.order.pop_front()
        {
            self.responses.remove(&old);
        }
        self.order.push_back(response.request_id.clone());
        self.responses.insert(response.request_id.clone(), response);
    }
}

#[derive(Debug)]
pub struct ControlDispatcher<B: EngineBackend> {
    backend: B,
    project: ProjectState,
    index: HashMap<Uuid, usize>,
    replay: ReplayCache,
}

/// A dispatch failure before it becomes a wire error.
#[derive(Debug)]
struct Failure(ErrorCode, String);

impl From<BackendError> for Failure {
    fn from(e: BackendError) -> Self {
        let code = match e {
            BackendError::NotFound(_) => ErrorCode::NotFound,
            BackendError::Rejected(_) => ErrorCode::LoadFailed,
            BackendError::Timeout(_) => ErrorCode::RtBusy,
            BackendError::Unsupported(_) => ErrorCode::Unsupported,
            BackendError::Disconnected => ErrorCode::IoError,
        };
        Self(code, e.to_string())
    }
}

fn invalid(msg: impl Into<String>) -> Failure {
    Failure(ErrorCode::InvalidArgument, msg.into())
}

fn arg<'a>(args: &'a Value, key: &str) -> Result<&'a Value, Failure> {
    args.get(key)
        .ok_or_else(|| invalid(format!("missing `{key}`")))
}

fn arg_uuid(args: &Value, key: &str) -> Result<Uuid, Failure> {
    arg(args, key)?
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| invalid(format!("`{key}` is not a UUID")))
}

fn arg_usize(args: &Value, key: &str) -> Result<usize, Failure> {
    arg(args, key)?
        .as_u64()
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| invalid(format!("`{key}` is not a non-negative integer")))
}

impl<B: EngineBackend> ControlDispatcher<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            project: ProjectState::default(),
            index: HashMap::new(),
            replay: ReplayCache::default(),
        }
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn into_backend(self) -> B {
        self.backend
    }

    pub fn project(&self) -> &ProjectState {
        &self.project
    }

    /// Handles one request. Mutations bump the revision only when the engine confirmed them.
    pub async fn handle(&mut self, req: Request) -> Response {
        if let Some(previous) = self.replay.get(&req.request_id) {
            return previous.clone();
        }
        let response = match self.check_revision(&req) {
            Err(f) => self.failed(&req, f),
            Ok(()) => match self.execute(&req).await {
                Ok((mutated, result)) => {
                    if mutated {
                        self.project.revision += 1;
                    }
                    Response {
                        request_id: req.request_id.clone(),
                        status: Status::Applied,
                        revision: self.project.revision,
                        result,
                        error: None,
                    }
                }
                Err(f) => self.failed(&req, f),
            },
        };
        self.replay.put(response.clone());
        response
    }

    fn check_revision(&self, req: &Request) -> Result<(), Failure> {
        match req.expected_revision {
            Some(expected) if expected != self.project.revision => Err(Failure(
                ErrorCode::RevisionConflict,
                format!(
                    "expected revision {expected}, project is at {}",
                    self.project.revision
                ),
            )),
            _ => Ok(()),
        }
    }

    fn failed(&self, req: &Request, Failure(code, message): Failure) -> Response {
        Response {
            request_id: req.request_id.clone(),
            status: Status::Failed,
            revision: self.project.revision,
            result: None,
            error: Some(Error {
                code,
                message,
                cycle_path: Vec::new(),
            }),
        }
    }

    fn track_mut(&mut self, id: Uuid) -> Result<&mut TrackState, Failure> {
        let i = *self
            .index
            .get(&id)
            .ok_or_else(|| Failure(ErrorCode::NotFound, format!("track {id}")))?;
        Ok(&mut self.project.tracks[i])
    }

    async fn execute(&mut self, req: &Request) -> Result<(bool, Option<Value>), Failure> {
        let a = &req.args;
        match req.command.as_str() {
            "track.create" => {
                let name = arg(a, "name")?
                    .as_str()
                    .ok_or_else(|| invalid("`name` is not a string"))?;
                let spec = TrackSpec {
                    id: Uuid::new_v4(),
                    name: name.to_owned(),
                    inputs: a.get("inputs").and_then(Value::as_u64).unwrap_or(1) as usize,
                    outputs: a.get("outputs").and_then(Value::as_u64).unwrap_or(2) as usize,
                };
                self.backend.create_track(&spec).await?;
                self.index.insert(spec.id, self.project.tracks.len());
                let id = spec.id;
                self.project.tracks.push(TrackState {
                    spec,
                    gain_db: 0.0,
                    clips: vec![],
                    to_device: false,
                    from_device: false,
                });
                Ok((true, Some(json!({ "trackId": id }))))
            }
            "track.set" => {
                let id = arg_uuid(a, "trackId")?;
                let db = arg(a, "gainDb")?
                    .as_f64()
                    .ok_or_else(|| invalid("`gainDb` is not a number"))?;
                let gain = GainDb::new(db as f32).map_err(|e| invalid(e.to_string()))?;
                self.track_mut(id)?;
                self.backend.set_gain(id, gain).await?;
                self.track_mut(id)?.gain_db = gain.db();
                Ok((true, None))
            }
            "clip.place" => {
                let id = arg_uuid(a, "trackId")?;
                let clip = ClipSpec {
                    id: Uuid::new_v4(),
                    source: PathBuf::from(
                        arg(a, "path")?
                            .as_str()
                            .ok_or_else(|| invalid("`path` is not a string"))?,
                    ),
                    start: arg_usize(a, "start")?,
                    length: arg_usize(a, "length")?,
                };
                self.track_mut(id)?;
                self.backend.place_clip(id, &clip).await?;
                let clip_id = clip.id;
                self.track_mut(id)?.clips.push(clip);
                Ok((true, Some(json!({ "clipId": clip_id }))))
            }
            "route.connect" => {
                let id = arg_uuid(a, "trackId")?;
                self.track_mut(id)?;
                match arg(a, "endpoint")?.as_str() {
                    Some("device.out") => {
                        self.backend.route_to_device(id).await?;
                        self.track_mut(id)?.to_device = true;
                    }
                    Some("device.in") => {
                        self.backend.route_from_device(id).await?;
                        self.track_mut(id)?.from_device = true;
                    }
                    _ => return Err(invalid("`endpoint` must be device.out or device.in")),
                }
                Ok((true, None))
            }
            "transport.seek" => {
                self.backend.seek(arg_usize(a, "sample")?).await?;
                Ok((false, None))
            }
            "transport.play" | "transport.stop" | "transport.record" => {
                let cmd = match req.command.as_str() {
                    "transport.play" => Transport::Play,
                    "transport.stop" => Transport::Stop,
                    _ => {
                        for track in arg(a, "trackIds")?
                            .as_array()
                            .ok_or_else(|| invalid("`trackIds` is not an array"))?
                        {
                            let id = track
                                .as_str()
                                .and_then(|s| Uuid::parse_str(s).ok())
                                .ok_or_else(|| invalid("bad track ID"))?;
                            self.track_mut(id)?;
                            self.backend.set_armed(id, true).await?;
                        }
                        Transport::Record
                    }
                };
                self.backend.transport(cmd).await?;
                Ok((false, None))
            }
            "project.get" => Ok((
                false,
                Some(serde_json::to_value(&self.project).map_err(|e| invalid(e.to_string()))?),
            )),
            "project.render" => {
                let id = arg_uuid(a, "trackId")?;
                self.track_mut(id)?;
                let out = PathBuf::from(
                    arg(a, "path")?
                        .as_str()
                        .ok_or_else(|| invalid("`path` is not a string"))?,
                );
                let path = self
                    .backend
                    .render(id, &out, arg_usize(a, "start")?, arg_usize(a, "length")?)
                    .await?;
                Ok((false, Some(json!({ "path": path }))))
            }
            other => Err(Failure(
                ErrorCode::Unsupported,
                format!("unknown command {other}"),
            )),
        }
    }

    /// Rebuilds the engine from a saved project (restart/reconnect). The project keeps its IDs and
    /// revision; only engine runtime state is recreated.
    pub async fn restore(&mut self, project: ProjectState) -> Result<(), BackendError> {
        for track in &project.tracks {
            self.backend.create_track(&track.spec).await?;
            if track.gain_db != 0.0 {
                let gain = GainDb::new(track.gain_db)
                    .map_err(|e| BackendError::Rejected(e.to_string()))?;
                self.backend.set_gain(track.spec.id, gain).await?;
            }
            for clip in &track.clips {
                self.backend.place_clip(track.spec.id, clip).await?;
            }
            if track.to_device {
                self.backend.route_to_device(track.spec.id).await?;
            }
            if track.from_device {
                self.backend.route_from_device(track.spec.id).await?;
            }
        }
        self.index = project
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.spec.id, i))
            .collect();
        self.project = project;
        Ok(())
    }
}
