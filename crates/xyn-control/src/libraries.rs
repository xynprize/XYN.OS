//! Control-thread adapters for host-configured audio services.
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::File,
    io::{self, Read},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    time::Instant,
};

use rustix::fs::{Mode, OFlags, open};
use serde::Deserialize;
use serde_json::{Value, json};
use xyn_plugin_scan::{
    discovery::Candidate,
    queue::{QueueStatus, ScanQueue, Submit},
};
use xyn_protocol::{Error, ErrorCode, PatchDestinations, RecallQuery, RecallSave};
use xyn_recall::{
    export::{ExportError, ExportReport, Gap, Selection, WavFormat},
    policy::{PolicyRegistry, SourceId},
};
use xyn_trace::{
    Graph, NodeKey, PortKey,
    patch::{DestinationStatus, LinkOptions},
};

use crate::project::error;

const MAX_CATALOG_BYTES: u64 = 1024 * 1024;
const PAGE: usize = 32;
const SCAN_BATCH_INTERVAL_MS: u64 = 1_000;
const MAX_RECALL_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct LibraryServices {
    recall: Option<Box<dyn RecallAccess>>,
    trace: Option<Graph>,
    catalog: BTreeMap<String, String>,
    installed: Option<BTreeMap<String, Vec<PluginLocation>>>,
    lab: Option<xyn_plugin_lab::Registry>,
    scans: Option<Scans>,
}

#[derive(Debug)]
struct Scans {
    queue: ScanQueue,
    candidates: BTreeMap<String, Candidate>,
    epoch: Instant,
    next_batch_at: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegistryFile {
    schema_version: u32,
    plugins: Vec<Descriptor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Descriptor {
    plugin_id: String,
    name: String,
}

/// Installed plug-in location supplied to adapters, never to socket clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginLocation {
    pub plugin_id: String,
    pub format: xyn_plugin_scan::Format,
    pub path: PathBuf,
    pub sha256: [u8; 32],
    pub quarantined: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstalledRegistry {
    version: u32,
    entries: Vec<InstalledPlugin>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstalledPlugin {
    path: Vec<u8>,
    hash: [u8; 32],
    manifest: xyn_plugin_scan::Manifest,
}

impl LibraryServices {
    /// O(file bytes + descriptors log descriptors). A missing file represents
    /// an empty inventory until the scanner publishes one.
    pub fn load_registry(&mut self, path: &Path) -> io::Result<()> {
        let file: File = match open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(file) => file.into(),
            Err(rustix::io::Errno::NOENT) => return Ok(()),
            Err(err) => return Err(err.into()),
        };
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("plugin registry must be a regular file"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_CATALOG_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_CATALOG_BYTES {
            return Err(io::Error::other("plugin registry exceeds its byte limit"));
        }
        if let Ok(registry) = serde_json::from_slice::<InstalledRegistry>(&bytes) {
            return self.load_installed(registry);
        }
        let config: RegistryFile = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if config.schema_version != 1 {
            return Err(io::Error::other("unsupported plugin registry version"));
        }
        let mut catalog = BTreeMap::new();
        for entry in config.plugins {
            crate::project::validate_label(&entry.plugin_id)
                .and_then(|()| crate::project::validate_label(&entry.name))
                .map_err(|err| io::Error::other(err.message))?;
            if catalog.insert(entry.plugin_id, entry.name).is_some() {
                return Err(io::Error::other("duplicate plugin registry ID"));
            }
        }
        self.catalog = catalog;
        self.installed = None;
        Ok(())
    }

    fn load_installed(&mut self, registry: InstalledRegistry) -> io::Result<()> {
        if registry.version != 1 {
            return Err(io::Error::other(
                "unsupported installed plug-in registry version",
            ));
        }
        let mut paths = BTreeSet::new();
        let mut catalog = BTreeMap::new();
        let mut locations = BTreeMap::<String, Vec<PluginLocation>>::new();
        for entry in registry.entries {
            let path = PathBuf::from(std::ffi::OsString::from_vec(entry.path));
            if !xyn_plugin_scan::valid_path(&path)
                || !paths.insert(path.clone())
                || !xyn_plugin_scan::valid_manifest(&entry.manifest)
            {
                return Err(io::Error::other("invalid installed plug-in registry entry"));
            }
            let id = entry.manifest.uid;
            catalog.entry(id.clone()).or_insert(entry.manifest.name);
            locations
                .entry(id.clone())
                .or_default()
                .push(PluginLocation {
                    plugin_id: id,
                    format: entry.manifest.format,
                    path,
                    sha256: entry.hash,
                    quarantined: false,
                });
        }
        self.catalog = catalog;
        self.installed = Some(locations);
        Ok(())
    }

    pub fn has_installed_registry(&self) -> bool {
        self.installed.is_some()
    }

    pub(crate) fn plugin_location(&self, id: &str) -> Option<PluginLocation> {
        let mut first_quarantined = None;
        for location in self.installed.as_ref()?.get(id)? {
            if self.scans.as_ref().is_some_and(|scan| {
                matches!(
                    scan.queue.status(&location.path),
                    Some(QueueStatus::Quarantined { .. })
                )
            }) {
                first_quarantined.get_or_insert(location);
            } else {
                return Some(location.clone());
            }
        }
        first_quarantined.map(|location| PluginLocation {
            quarantined: true,
            ..location.clone()
        })
    }

    pub fn set_trace(&mut self, graph: Graph) {
        self.trace = Some(graph);
    }
    pub fn set_lab(&mut self, registry: xyn_plugin_lab::Registry) {
        self.lab = Some(registry);
    }

    /// O(sources). The host explicitly supplies its own configured capture
    /// registry and stable IDs. Routes do not register or enable capture.
    pub fn set_recall<const N: usize>(
        &mut self,
        registry: PolicyRegistry<N>,
        sources: Vec<SourceId>,
    ) {
        self.recall = Some(Box::new(Recall { registry, sources }));
    }

    /// O(candidates log candidates). Only IDs from this host inventory may be
    /// submitted to the supervisor, whose hash checks still apply.
    pub fn set_scanner(&mut self, queue: ScanQueue, candidates: BTreeMap<String, Candidate>) {
        self.scans = Some(Scans {
            queue,
            candidates,
            epoch: Instant::now(),
            next_batch_at: SCAN_BATCH_INTERVAL_MS,
        });
    }

    pub(crate) fn display_name(&self, id: &str) -> Option<&str> {
        self.catalog.get(id).map(String::as_str)
    }

    pub fn has_descriptor(&self, id: &str) -> bool {
        self.catalog.contains_key(id)
    }

    pub(crate) fn poll(&mut self) {
        if let Some(scan) = &mut self.scans {
            let now = scan.epoch.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
            if now >= scan.next_batch_at && scan.queue.begin_batch_if_exhausted() {
                scan.next_batch_at = now.saturating_add(SCAN_BATCH_INTERVAL_MS);
            }
            scan.queue.poll(now);
        }
    }

    pub(crate) fn recall_status(&mut self) -> Value {
        json!({"available":self.recall.is_some(),"sources":self.recall.as_mut().map_or_else(Vec::new, |recall| recall.status())})
    }

    pub(crate) fn recall_timeline(&mut self, request: &RecallQuery) -> Result<Value, Error> {
        if request.source_ids.len() > PAGE || request.start_frame >= request.end_frame {
            return Err(error(
                ErrorCode::InvalidArgument,
                "expected a nonempty viewport and up to 32 sourceIds",
            ));
        }
        self.recall
            .as_mut()
            .ok_or_else(|| unavailable("Recall"))?
            .timeline(request)
    }

    pub(crate) fn recall_save(
        &mut self,
        request: &RecallSave,
        root: &Path,
        sampler: bool,
    ) -> Result<Value, Error> {
        self.recall
            .as_mut()
            .ok_or_else(|| unavailable("Recall"))?
            .save(request, root, sampler)
    }

    /// O(cursor + page + encoded results). Paginate the ordered graph
    /// without constructing a second complete graph snapshot.
    pub(crate) fn trace_graph(&self, cursor: usize) -> Result<Value, Error> {
        let graph = self.trace.as_ref().ok_or_else(|| unavailable("Trace"))?;
        let nodes = graph.nodes().iter().map(|(key, node)| json!({
            "kind":"node","key":node_key(key),"description":node.description,"mediaClass":node.media_class,
            "mediaName":node.media_name,"sampleRate":node.sample_rate,"recallCapture":node.recall_capture,
        }));
        let ports = graph.ports().iter().map(|(key, port)| json!({
            "kind":"port","key":port_key(key),"media":format!("{:?}",port.media),
            "channel":port.channel,"positions":port.positions,"channels":port.channels,"sampleRate":port.sample_rate,
        }));
        let links = graph.links().iter().map(|(key, link)| {
            json!({
                "kind":"link","output":port_key(&key.output),"input":port_key(&key.input),
                "state":link.state,"delayFrames":link.delay_frames,
            })
        });
        let mut result = page(nodes.chain(ports).chain(links), cursor);
        result["ambiguousNodes"] = json!(graph.ambiguous_nodes().len());
        result["ambiguousLinks"] = json!(graph.ambiguous_links().len());
        Ok(result)
    }

    pub(crate) fn patch_destinations(&self, request: &PatchDestinations) -> Result<Value, Error> {
        let graph = self.trace.as_ref().ok_or_else(|| unavailable("Trace"))?;
        let key = PortKey {
            node: NodeKey {
                name: request.node_name.clone(),
                object_path: request.object_path.clone(),
                application_name: request.application_name.clone(),
            },
            direction: xyn_trace::Direction::Output,
            name: request.port_name.clone(),
        };
        let options = LinkOptions {
            allow_downmix: request.allow_downmix,
            delay_frames: request.delay_frames,
            consent: None,
        };
        let destinations = graph
            .patch_destinations(&key, &options)
            .map_err(library_error)?;
        Ok(page(
            destinations.into_iter().map(|destination| {
                let (status, reason) = match destination.status {
                    DestinationStatus::Allowed => ("allowed", None),
                    DestinationStatus::NeedsDelay => ("needsDelay", None),
                    DestinationStatus::NeedsConsent(kind) => {
                        ("needsConsent", Some(format!("{kind:?}")))
                    }
                    DestinationStatus::Refused(reason) => ("refused", Some(format!("{reason:?}"))),
                };
                json!({"port":port_key(&destination.port),"status":status,"reason":reason})
            }),
            request.cursor.unwrap_or_default(),
        ))
    }

    pub(crate) fn plugin_list(&self, cursor: usize) -> Value {
        let descriptors = self
            .catalog
            .iter()
            .map(|(id, name)| json!({"kind":"installed","pluginId":id,"name":name}));
        let builds = self.lab.iter().flat_map(|lab| lab.builds()).map(|record| {
            json!({"kind":"labBuild","hash":record.hash,"format":record.format,
                "version":record.vendor_version,"classUids":record.class_uids})
        });
        let candidates = self.scans.iter().flat_map(|scans| {
            scans.candidates.iter().map(move |(id, candidate)| {
                let state = match scans.queue.status(&candidate.path) {
                    None => "unsubmitted",
                    Some(QueueStatus::Waiting { .. }) => "waiting",
                    Some(QueueStatus::Running { .. }) => "running",
                    Some(QueueStatus::Succeeded(_)) => "succeeded",
                    Some(QueueStatus::Quarantined { .. }) => "quarantined",
                    Some(QueueStatus::Cancelled) => "cancelled",
                    Some(QueueStatus::Changed) => "changed",
                    Some(QueueStatus::StartFailed(_)) => "startFailed",
                };
                json!({"kind":"scanCandidate","candidateId":id,"format":candidate.format,"scanStatus":state})
            })
        });
        let mut result = page(descriptors.chain(builds).chain(candidates), cursor);
        if let Some(scans) = &self.scans {
            result["scanBudgetExhausted"] = json!(scans.queue.budget_exhausted());
        }
        result
    }

    pub(crate) fn plugin_scan(&mut self, id: &str) -> Result<Value, Error> {
        let scans = self
            .scans
            .as_mut()
            .ok_or_else(|| unavailable("Plugin scanner"))?;
        let candidate = scans
            .candidates
            .get(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "scan candidate not found"))?;
        let result = match scans.queue.submit(candidate.path.clone(), candidate.hash) {
            Submit::Accepted => "queued",
            Submit::AlreadyKnown => "alreadyKnown",
            Submit::Quarantined => {
                return Err(error(
                    ErrorCode::PermissionDenied,
                    "candidate is quarantined",
                ));
            }
            Submit::Busy => return Err(error(ErrorCode::Busy, "candidate scan is running")),
            Submit::Full => return Err(error(ErrorCode::ResourceLimit, "scanner queue is full")),
            Submit::InvalidPath => {
                return Err(error(
                    ErrorCode::InvalidArgument,
                    "host scan candidate path is invalid",
                ));
            }
        };
        Ok(json!({"candidateId":id,"status":result,
            "scanBudgetExhausted":scans.queue.budget_exhausted()}))
    }
}

fn page(items: impl Iterator<Item = Value>, cursor: usize) -> Value {
    let mut entries: Vec<_> = items.skip(cursor).take(PAGE + 1).collect();
    // The cursor refers to a snapshot, which the host may replace between calls.
    let next = (entries.len() > PAGE).then(|| cursor.saturating_add(PAGE));
    entries.truncate(PAGE);
    json!({"entries":entries,"nextCursor":next})
}

fn node_key(key: &NodeKey) -> Value {
    json!({"nodeName":key.name,"objectPath":key.object_path,"applicationName":key.application_name})
}

fn port_key(key: &PortKey) -> Value {
    json!({"node":node_key(&key.node),"name":key.name,"direction":match key.direction {
        xyn_trace::Direction::Input => "input", xyn_trace::Direction::Output => "output",
    }})
}

fn unavailable(service: &str) -> Error {
    error(
        ErrorCode::Unsupported,
        format!("{service} is not configured"),
    )
}
fn library_error(err: impl std::fmt::Debug) -> Error {
    error(ErrorCode::InvalidArgument, format!("{err:?}"))
}

fn gaps(gaps: &[Gap]) -> Vec<Value> {
    gaps.iter().take(256).map(|gap| json!({"kind":format!("{:?}",gap.kind),"startFrame":gap.frames.start,"endFrame":gap.frames.end})).collect()
}

fn report(value: &ExportReport) -> Value {
    json!({"sampleRate":value.sample_rate,"frames":value.frames,"gaps":gaps(&value.gaps),"gapCount":value.gaps.len()})
}

trait RecallAccess: std::fmt::Debug + Send {
    fn status(&mut self) -> Vec<Value>;
    fn timeline(&mut self, request: &RecallQuery) -> Result<Value, Error>;
    fn save(&mut self, request: &RecallSave, root: &Path, sampler: bool) -> Result<Value, Error>;
}

#[derive(Debug)]
struct Recall<const N: usize> {
    registry: PolicyRegistry<N>,
    sources: Vec<SourceId>,
}

impl<const N: usize> RecallAccess for Recall<N> {
    fn status(&mut self) -> Vec<Value> {
        self.sources.iter().take(PAGE).map(|id| {
            let indicator = self.registry.session(*id).map(|session| session.indicator());
            json!({"sourceId":id.0,"indicator":indicator.map_or_else(|_| "Off".into(), |state| format!("{state:?}"))})
        }).collect()
    }

    fn timeline(&mut self, request: &RecallQuery) -> Result<Value, Error> {
        let ids: Vec<_> = request.source_ids.iter().copied().map(SourceId).collect();
        let timeline = self
            .registry
            .timeline(&ids, request.start_frame..request.end_frame)
            .map_err(library_error)?;
        let streams: Vec<_> = timeline.streams().map(|stream| json!({
            "sourceId":stream.descriptor.id.0,"class":format!("{:?}",stream.descriptor.class),
            "authorized":stream.authorized,"started":stream.started,"bufferedFrames":stream.buffered_frames,
            "retained":{"startFrame":stream.retained.start,"endFrame":stream.retained.end},
            "gaps":gaps(&stream.gaps),"gapCount":stream.gaps.len(),
        })).collect();
        Ok(json!({"streams":streams}))
    }

    /// O(selected samples + gaps). Preserve the policy's grant checks at
    /// allocation, copy, sealing and publication.
    fn save(&mut self, request: &RecallSave, root: &Path, sampler: bool) -> Result<Value, Error> {
        let range = request.start_frame..request.end_frame;
        let mut session = self
            .registry
            .session(SourceId(request.source_id))
            .map_err(library_error)?;
        let (worker, access) = session.export();
        worker.drain();
        if range.is_empty()
            || (range.end - range.start).saturating_mul(u64::from(worker.config().channels) * 4)
                > MAX_RECALL_BYTES
        {
            return Err(error(
                ErrorCode::ResourceLimit,
                "Recall selection exceeds its export budget",
            ));
        }
        let mut export = access
            .begin(worker, Selection::Frames(range))
            .and_then(|plan| plan.allocate())
            .map_err(export_error)?;
        while !export.copy_next(worker).map_err(export_error)? {}
        let sealed = export.seal(worker).map_err(export_error)?;
        let name = OsStr::new(&request.path);
        if sampler {
            let asset = sealed.write_for_sampler(root, name).map_err(export_error)?;
            Ok(
                json!({"path":request.path,"sha256":asset.sha256,"sampleRate":asset.report.sample_rate,"frames":asset.report.frames}),
            )
        } else {
            let mut result = report(
                &sealed
                    .write(root, name, WavFormat::Pcm24)
                    .map_err(export_error)?,
            );
            result["path"] = json!(request.path);
            Ok(result)
        }
    }
}

fn export_error(err: ExportError) -> Error {
    let code = match err {
        ExportError::PermissionDenied | ExportError::PathEscape => ErrorCode::PermissionDenied,
        ExportError::TooLarge | ExportError::Budget(_) => ErrorCode::ResourceLimit,
        ExportError::Io(_) => ErrorCode::IoError,
        _ => ErrorCode::InvalidArgument,
    };
    error(code, format!("{err:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EngineControl, Session, storage::RootedProjectStore};
    use xyn_protocol::{Command, Status, tool_request};
    use xyn_recall::{
        SourceConfig,
        policy::{Descriptor, SourceClass},
    };

    struct Mock;
    impl EngineControl for Mock {
        fn apply(&mut self, _: &Command) -> Result<(), Error> {
            Ok(())
        }
        fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
            Ok(())
        }
    }

    #[test]
    fn library_routes_use_a_policy_capture_graph_inventory_and_catalog() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let registry_path = root.join("registry.json");
        std::fs::write(
            &registry_path,
            br#"{"schemaVersion":1,"plugins":[{"pluginId":"fixture:known","name":"Fixture"}]}"#,
        )
        .unwrap();

        let mut session =
            Session::new(Mock).with_project_store(RootedProjectStore::new(root).unwrap());
        let libraries = session.libraries_mut();
        libraries.load_registry(&registry_path).unwrap();
        libraries.set_trace(Graph::parse(br#"[
            {"id":1,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"output"}}},
            {"id":2,"type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":1,"port.name":"out","media.type":"Audio"}}}
        ]"#).unwrap());
        let id = SourceId(7);
        let mut recall = PolicyRegistry::<64>::new(4 * 1024 * 1024, 16);
        recall
            .register(
                Descriptor {
                    id,
                    class: SourceClass::Instrument,
                },
                SourceConfig {
                    seconds: 1,
                    channels: 1,
                    sample_rate: 8000,
                    ..Default::default()
                },
            )
            .unwrap();
        recall.start(id, 0).unwrap();
        let mut capture = recall.session(id).unwrap();
        capture.push(0, &[0.25; 64]);
        capture.worker().drain();
        libraries.set_recall(recall, vec![id]);
        let supervisor =
            xyn_plugin_scan::Supervisor::new("/bin/false".into(), Default::default()).unwrap();
        let queue = ScanQueue::new(
            supervisor,
            xyn_plugin_scan::queue::Limits {
                max_jobs: 4,
                max_attempts: 1,
                initial_backoff_ms: 10,
                max_backoff_ms: 100,
                batch_attempt_budget: 4,
            },
        );
        libraries.set_scanner(
            queue,
            BTreeMap::from([(
                "clip".into(),
                Candidate {
                    path: root.join("approved.clap"),
                    bundle: None,
                    hash: [3; 32],
                    format: xyn_plugin_scan::Format::Clap,
                    moduleinfo: None,
                },
            )]),
        );
        let mut serial = 0;
        let mut apply = |route: &str, args| {
            serial += 1;
            let response = session.dispatch(tool_request(
                format!("fixture-{serial}"),
                route.into(),
                args,
                None,
            ));
            assert_eq!(response.status, Status::Applied, "{route}: {response:?}");
            response.result.unwrap_or(Value::Null)
        };
        assert_eq!(
            apply("recall.status", json!({}))["sources"][0]["indicator"],
            "Capturing"
        );
        assert_eq!(
            apply(
                "recall.timeline",
                json!({"sourceIds":[7],"startFrame":0,"endFrame":64})
            )["streams"][0]["bufferedFrames"],
            64
        );
        assert_eq!(
            apply(
                "recall.export",
                json!({"sourceId":7,"startFrame":0,"endFrame":64,"path":"Recall.wav"})
            )["frames"],
            64
        );
        let asset = apply(
            "recall.send_to_sampler",
            json!({"sourceId":7,"startFrame":0,"endFrame":64,"path":"Sampler.wav"}),
        );
        assert_eq!(asset["frames"], 64);
        apply("asset.register", asset);
        assert_eq!(
            apply("trace.graph", json!({}))["entries"][0]["key"]["nodeName"],
            "output"
        );
        assert!(
            apply(
                "patch.destinations",
                json!({"nodeName":"output","portName":"out"})
            )["entries"]
                .is_array()
        );
        let scan = apply("plugin.scan", json!({"candidateId":"clip"}));
        assert_eq!(scan["status"], "queued");
        assert_eq!(scan["scanBudgetExhausted"], false);
        let plugins = apply("plugin.list", json!({}));
        assert_eq!(plugins["scanBudgetExhausted"], false);
        assert_eq!(plugins["entries"][0]["pluginId"], "fixture:known");
        assert_eq!(plugins["entries"][1]["scanStatus"], "waiting");
        let track = "00000000-0000-4000-8000-000000000001";
        let known = "00000000-0000-4000-8000-000000000002";
        let missing = "00000000-0000-4000-8000-000000000003";
        apply("track.create", json!({"trackId":track,"name":"Fixture"}));
        apply(
            "fx.add",
            json!({"trackId":track,"instanceId":known,"pluginId":"fixture:known"}),
        );
        apply(
            "fx.add",
            json!({"trackId":track,"instanceId":missing,"pluginId":"fixture:missing"}),
        );
        apply("project.save", json!({"path":"Song.json"}));
        apply("project.open", json!({"path":"Song.json"}));
        let state = apply("project.get", json!({}));
        assert!(state["tracks"][track]["effects"][known]["missing"].is_null());
        assert_eq!(state["tracks"][track]["effects"][missing]["missing"], true);
    }

    #[test]
    fn scan_routes_report_an_exhausted_budget_and_keep_candidates_waiting() {
        let directory = tempfile::tempdir().unwrap();
        let mut libraries = LibraryServices::default();
        let supervisor =
            xyn_plugin_scan::Supervisor::new("/bin/false".into(), Default::default()).unwrap();
        let queue = ScanQueue::new(
            supervisor,
            xyn_plugin_scan::queue::Limits {
                max_jobs: 1,
                max_attempts: 1,
                initial_backoff_ms: 10,
                max_backoff_ms: 100,
                batch_attempt_budget: 0,
            },
        );
        libraries.set_scanner(
            queue,
            BTreeMap::from([(
                "approved".into(),
                Candidate {
                    path: directory.path().join("approved.clap"),
                    bundle: None,
                    hash: [3; 32],
                    format: xyn_plugin_scan::Format::Clap,
                    moduleinfo: None,
                },
            )]),
        );

        let queued = libraries.plugin_scan("approved").unwrap();
        assert_eq!(queued["status"], "queued");
        assert_eq!(queued["scanBudgetExhausted"], true);
        libraries.poll();
        let listed = libraries.plugin_list(0);
        assert_eq!(listed["scanBudgetExhausted"], true);
        assert_eq!(listed["entries"][0]["scanStatus"], "waiting");
    }

    #[test]
    fn lab_only_builds_are_individually_pageable_and_unavailable_for_restore() {
        use xyn_plugin_lab::{Format, Limits, Metadata, Registration, Registry};
        let directory = tempfile::tempdir().unwrap();
        let mut lab = Registry::new(Limits {
            settle_ticks: 1,
            ..Limits::default()
        });
        let uid = "00112233445566778899AABBCCDDEEFF";
        let mut registered = Vec::new();
        for n in 0..(PAGE + 1) {
            let path = directory.path().join(format!("Build{n}.vst3"));
            let contents = path.join("Contents");
            let architecture = contents.join("x86_64-linux");
            std::fs::create_dir_all(&architecture).unwrap();
            std::fs::write(architecture.join("module.so"), n.to_le_bytes()).unwrap();
            std::fs::write(
                contents.join("moduleinfo.json"),
                json!({
                    "Name":"Example", "Version":"1.2.3", "Factory Info":{"Vendor":"Test"},
                    "Classes":[{"CID":uid,"Category":"Audio Module Class"}]
                })
                .to_string(),
            )
            .unwrap();
            let tick = (2 * n) as u64;
            assert!(matches!(
                lab.register(&path, Format::Vst3, &Metadata::default(), tick)
                    .unwrap(),
                Registration::Pending
            ));
            let Registration::Registered(build) = lab
                .register(&path, Format::Vst3, &Metadata::default(), tick + 1)
                .unwrap()
            else {
                panic!("expected a distinct Lab build");
            };
            registered.push(build.hash);
        }
        let mut libraries = LibraryServices::default();
        libraries.set_lab(lab);
        libraries
            .catalog
            .insert("installed:id".into(), "Installed".into());
        assert!(libraries.has_descriptor("installed:id"));
        assert!(!libraries.has_descriptor(uid));
        let first = libraries.plugin_list(0);
        assert_eq!(first["entries"][0]["kind"], "installed");
        assert_eq!(first["nextCursor"], PAGE);
        let second = libraries.plugin_list(PAGE);
        assert!(second["nextCursor"].is_null());
        let builds: Vec<_> = first["entries"]
            .as_array()
            .unwrap()
            .iter()
            .skip(1)
            .chain(second["entries"].as_array().unwrap())
            .collect();
        assert_eq!(builds.len(), registered.len());
        for hash in registered {
            assert!(builds.iter().any(|entry| entry["kind"] == "labBuild"
                && entry["hash"] == json!(hash)
                && entry["classUids"] == json!([uid])));
        }
    }
}
