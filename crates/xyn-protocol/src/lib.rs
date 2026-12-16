//! Wire envelopes for the Xyn Control API, draft v0 (contracts/control-api.md).
//!
//! The wire envelope stays compatible with the draft contract. Decode its command and arguments
//! into a typed route before dispatch.

mod actions;
pub use actions::*;
mod arrangement;
pub use arrangement::*;
mod automation;
pub use automation::*;
mod engine;
pub use engine::*;
mod events;
pub use events::*;
mod instrument;
pub use instrument::*;
mod json_limits;
pub use json_limits::*;
mod libraries;
pub use libraries::*;
mod mixer;
pub use mixer::*;
mod notes;
pub use notes::*;
mod manifest;
pub use manifest::*;
mod render;
pub use render::*;
mod routes;
pub use routes::*;
mod scope;
pub use scope::*;
mod scenes;
pub use scenes::*;
mod transport;
pub use transport::*;

use serde::{Deserialize, Serialize};

/// Protocol version this build speaks.
pub const API_VERSION: u32 = 1;

/// Largest framed message accepted, in bytes. The draft contract requires a bound; the value is
/// provisional until ratified.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;

/// A client request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub api_version: u32,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<u64>,
    pub command: String,
    #[serde(default)]
    pub args: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transaction_id: Option<String>,
}

/// Outcome of a request. Clients must not show success until `Applied`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Accepted,
    Applied,
    Failed,
}

/// Error codes from the draft contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidArgument,
    NotFound,
    Ambiguous,
    RevisionConflict,
    Unsupported,
    PermissionDenied,
    RtBusy,
    EngineUnavailable,
    Busy,
    LoadFailed,
    ProjectLocked,
    StaleProjectLock,
    ResourceLimit,
    IoError,
}

/// Structured error carried in a failed response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Error {
    pub code: ErrorCode,
    pub message: String,
    /// Closed sequence of track IDs when a mixer edge would create a cycle.
    #[serde(default, rename = "cyclePath", skip_serializing_if = "Vec::is_empty")]
    pub cycle_path: Vec<String>,
}

/// Server response to one request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub request_id: String,
    pub status: Status,
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Error>,
}

/// Why a frame was rejected before reaching command dispatch.
#[derive(Debug)]
pub enum DecodeError {
    TooLarge(usize),
    StructuralLimit(JsonLimit),
    Malformed(serde_json::Error),
    UnsupportedVersion(u32),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(n) => write!(f, "message of {n} bytes exceeds {MAX_MESSAGE_BYTES}"),
            Self::StructuralLimit(limit) => limit.fmt(f),
            Self::Malformed(e) => write!(f, "malformed request: {e}"),
            Self::UnsupportedVersion(v) => {
                write!(f, "apiVersion {v} unsupported, server speaks {API_VERSION}")
            }
        }
    }
}

impl std::error::Error for DecodeError {}

/// Decodes one request frame: size bound first, then JSON, then version check.
pub fn decode_request(frame: &[u8]) -> Result<Request, DecodeError> {
    if frame.len() > MAX_MESSAGE_BYTES {
        return Err(DecodeError::TooLarge(frame.len()));
    }
    check_json_limits(frame).map_err(DecodeError::StructuralLimit)?;
    let req: Request = serde_json::from_slice(frame).map_err(DecodeError::Malformed)?;
    if req.api_version != API_VERSION {
        return Err(DecodeError::UnsupportedVersion(req.api_version));
    }
    Ok(req)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"{"apiVersion":1,"requestId":"req-42","expectedRevision":17,"command":"fx.add","args":{"trackId":"5f845e90-2f87-4832-89ca-373045cfee01","instanceId":"5f845e90-2f87-4832-89ca-373045cfee02","pluginId":"registry:eggplant","slot":1}}"#;

    #[test]
    fn decodes_contract_example() {
        let req = decode_request(EXAMPLE.as_bytes()).unwrap();
        assert_eq!(req.command, "fx.add");
        assert_eq!(req.expected_revision, Some(17));
        assert!(matches!(
            Command::decode(&req),
            Ok(Command::FxAdd(FxAdd { slot: Some(1), .. }))
        ));
    }

    #[test]
    fn roundtrips() {
        let req = decode_request(EXAMPLE.as_bytes()).unwrap();
        let again = decode_request(&serde_json::to_vec(&req).unwrap()).unwrap();
        assert_eq!(req, again);
    }

    #[test]
    fn rejects_wrong_version() {
        let frame = EXAMPLE.replace(r#""apiVersion":1"#, r#""apiVersion":2"#);
        assert!(matches!(
            decode_request(frame.as_bytes()),
            Err(DecodeError::UnsupportedVersion(2))
        ));
    }

    #[test]
    fn rejects_oversize_before_parsing() {
        let frame = vec![b' '; MAX_MESSAGE_BYTES + 1];
        assert!(matches!(
            decode_request(&frame),
            Err(DecodeError::TooLarge(_))
        ));
    }

    #[test]
    fn rejects_unknown_fields() {
        let frame = EXAMPLE.replace(r#""command""#, r#""bogus":0,"command""#);
        assert!(matches!(
            decode_request(frame.as_bytes()),
            Err(DecodeError::Malformed(_))
        ));
    }

    #[test]
    fn error_codes_use_contract_spelling() {
        let resp = Response {
            request_id: "req-1".into(),
            status: Status::Failed,
            revision: 3,
            result: None,
            error: Some(Error {
                code: ErrorCode::RevisionConflict,
                message: "stale".into(),
                cycle_path: Vec::new(),
            }),
        };
        let json = serde_json::to_string(&resp).unwrap();
        assert!(json.contains(r#""status":"failed""#), "{json}");
        assert!(json.contains(r#""code":"REVISION_CONFLICT""#), "{json}");
        assert!(json.contains(r#""requestId":"req-1""#), "{json}");
    }
}
