//! Shared, revision-aware Unix socket client for XynOS terminals.
use std::{env, error::Error, path::PathBuf};

use serde_json::{Value, json};
use xyn_protocol::{Request, Response, Status, tool_request};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Resolve the explicit socket or the per-user default.
pub fn socket_path(path: Option<PathBuf>) -> Result<PathBuf> {
    path.or_else(|| {
        env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("xyn/control.sock"))
    })
    .filter(|path| path.is_absolute())
    .ok_or_else(|| "set XDG_RUNTIME_DIR or pass an absolute --socket path".into())
}

#[derive(Debug)]
pub struct SocketClient {
    socket: PathBuf,
}

impl SocketClient {
    pub fn new(socket: PathBuf) -> Self {
        Self { socket }
    }

    pub fn command(&self, route: &str, args: Value, revision: Option<u64>) -> Result<Response> {
        self.send(&tool_request(fresh_id()?, route.into(), args, revision))
    }

    pub fn query(&self, route: &str) -> Result<Response> {
        let mut response = self.send(&tool_request(fresh_id()?, route.into(), json!({}), None))?;
        if route != "project.get"
            || response
                .result
                .as_ref()
                .and_then(|value| value.get("projectChunks"))
                .is_none()
        {
            return Ok(response);
        }
        let mut encoded = String::new();
        let mut page = response.result.take().ok_or("missing project page")?;
        let warning = page.get("journalWarning").cloned();
        loop {
            let strings = page["projectChunks"]
                .as_array()
                .ok_or("invalid project page")?;
            for chunk in strings {
                encoded.push_str(chunk.as_str().ok_or("invalid project page chunk")?);
            }
            // The server's migrated model may exceed a single frame, but remains
            // bounded by the checkpoint and model limits.
            if encoded.len() > 4 * xyn_control::storage::MAX_CHECKPOINT_BYTES {
                return Err("paged project exceeds client size limit".into());
            }
            if page["nextCursor"].is_null() {
                let mut value: Value = serde_json::from_str(&encoded)?;
                if let Some(warning) = warning {
                    value["journalWarning"] = warning;
                }
                response.result = Some(value);
                return Ok(response);
            }
            let cursor = page["nextCursor"]
                .as_u64()
                .ok_or("invalid project page cursor")?;
            if cursor != encoded.len() as u64 || strings.is_empty() {
                return Err("invalid project page cursor".into());
            }
            page = self
                .send(&tool_request(
                    fresh_id()?,
                    route.into(),
                    json!({"cursor":cursor}),
                    Some(response.revision),
                ))?
                .result
                .ok_or("missing project page")?;
        }
    }

    /// Connect to the native feed before reading the initial paged snapshot.
    pub fn subscribe(&self) -> Result<xyn_control::unix::EventStream> {
        self.subscribe_with(json!({}), None, None)
            .map(|(_, stream)| stream)
    }

    /// Subscribe with caller arguments (`kinds`, `fromSequence`) and return
    /// the acknowledgment with the stream that carries replay and live events.
    /// An expected revision makes the service refuse the feed if the project
    /// has moved on.
    pub fn subscribe_with(
        &self,
        args: Value,
        request_id: Option<String>,
        expected_revision: Option<u64>,
    ) -> Result<(Response, xyn_control::unix::EventStream)> {
        let until = std::time::Instant::now() + std::time::Duration::from_millis(300);
        loop {
            let id = match &request_id {
                Some(id) => id.clone(),
                None => fresh_id()?,
            };
            let request = tool_request(
                id,
                "events.subscribe".into(),
                args.clone(),
                expected_revision,
            );
            let (response, stream) = xyn_control::unix::subscribe(&self.socket, &request)
                .map_err(|error| format!("{}: {error}", self.socket.display()))?;
            if response.request_id != request.request_id {
                return Err("control service returned a different request ID".into());
            }
            if let Some(stream) = stream {
                return Ok((response, stream));
            }
            let error = response
                .error
                .ok_or("control service omitted its event stream")?;
            // A prior connection can still be releasing its native slot after resync.
            if error.code != xyn_protocol::ErrorCode::ResourceLimit
                || std::time::Instant::now() >= until
            {
                return Err(format!(
                    "{} at revision {}: {}",
                    serde_json::to_value(error.code)?
                        .as_str()
                        .unwrap_or("control error"),
                    response.revision,
                    error.message
                )
                .into());
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    /// O(request bytes + response bytes) using the native framing implementation.
    pub fn send(&self, request: &Request) -> Result<Response> {
        let response = xyn_control::unix::call(&self.socket, request)
            .map_err(|error| format!("{}: {error}", self.socket.display()))?;
        if response.request_id != request.request_id {
            return Err("control service returned a different request ID".into());
        }
        match response.status {
            Status::Applied => Ok(response),
            Status::Accepted => Err(format!(
                "request {} was accepted and is awaiting application",
                request.request_id
            )
            .into()),
            Status::Failed => {
                let error = response
                    .error
                    .ok_or("control service omitted error details")?;
                Err(format!(
                    "{} at revision {}: {}",
                    serde_json::to_value(error.code)?
                        .as_str()
                        .unwrap_or("control error"),
                    response.revision,
                    error.message
                )
                .into())
            }
        }
    }
}

pub use xyn_control::fresh_id;
