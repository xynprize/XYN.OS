//! Shared metadata for wire routes and local UI actions.

use crate::{
    Capability, MAX_PATTERN_NOTES, MAX_PATTERN_STEPS, MAX_TEMPO_BPM, MAX_TRACKS,
    MAX_TRANSACTION_COMMANDS, MIN_TEMPO_BPM, SUBSCRIBABLE_EVENT_KINDS, required_capability,
};
use serde_json::{Value, json};

pub const MAX_LABEL_CHARS: usize = 128;

#[derive(Debug)]
pub struct Action<'a> {
    pub id: &'a str,
    pub label: String,
    pub help: &'static str,
    pub arguments: Value,
    pub scope: Capability,
}

/// O(route name + schema size). The same schema is published by MCP.
pub fn action(route: &str) -> Option<Action<'_>> {
    let scope = required_capability(route)?;
    let id = json!({"type": "string", "format": "uuid"});
    let label = json!({"type": "string", "minLength": 1, "maxLength": MAX_LABEL_CHARS});
    let tick = json!({"type":"integer","minimum":0,"maximum":u32::MAX});
    let slot = json!({"type": "integer", "minimum": 0, "maximum": 65535});
    let colour = json!({"type":["string","null"],"pattern":"^#[0-9a-fA-F]{6}$"});
    let display_order = json!({"type":"integer","minimum":i32::MIN,"maximum":i32::MAX});
    let (description, properties, required) = match route {
        "session.restrict" => (
            "Narrow the current connection scope",
            json!({"capabilities":{"type":"array","uniqueItems":true,"items":{"enum":["read","edit","transport","project"]}}}),
            json!(["capabilities"]),
        ),
        "loop.set" => (
            "Set the project loop region",
            json!({"startTick":tick,"endTick":tick,"enabled":{"type":"boolean"}}),
            json!(["startTick", "endTick", "enabled"]),
        ),
        "loop.clear" => ("Clear the project loop region", json!({}), json!([])),
        "marker.add" => (
            "Add a timeline marker",
            json!({"markerId":id,"tick":tick,"name":label}),
            json!(["markerId", "tick", "name"]),
        ),
        "marker.move" => (
            "Move a timeline marker",
            json!({"markerId":id,"tick":tick}),
            json!(["markerId", "tick"]),
        ),
        "marker.rename" => (
            "Rename a timeline marker",
            json!({"markerId":id,"name":label}),
            json!(["markerId", "name"]),
        ),
        "marker.remove" => (
            "Remove a timeline marker",
            json!({"markerId":id}),
            json!(["markerId"]),
        ),
        "tempoMap.setMeter" => (
            "Change the meter at an existing tempo point",
            json!({"tick":tick,"numerator":{"type":"integer","minimum":1,"maximum":32},"denominator":{"enum":[1,2,4,8,16,32]}}),
            json!(["tick", "numerator", "denominator"]),
        ),
        "recall.status" => ("Read Recall capture indicators", json!({}), json!([])),
        "recall.timeline" => (
            "Read Recall metadata in a sample-frame range",
            json!({"sourceIds":{"type":"array","maxItems":32,"items":{"type":"integer","minimum":0}},
                "startFrame":{"type":"integer","minimum":0},"endFrame":{"type":"integer","minimum":1}}),
            json!(["sourceIds", "startFrame", "endFrame"]),
        ),
        "recall.export" | "recall.send_to_sampler" => (
            "Export frames from authorized Recall audio",
            json!({"sourceId":{"type":"integer","minimum":0},"startFrame":{"type":"integer","minimum":0},
                "endFrame":{"type":"integer","minimum":1},"path":{"type":"string","minLength":1}}),
            json!(["sourceId", "startFrame", "endFrame", "path"]),
        ),
        "trace.graph" => (
            "Read the stable PipeWire graph",
            json!({"cursor":{"type":"integer","minimum":0}}),
            json!([]),
        ),
        "patch.destinations" => (
            "Classify destinations for an output port",
            json!({"nodeName":{"type":"string"},"objectPath":{"type":"string"},"applicationName":{"type":"string"},
                "portName":{"type":"string"},"allowDownmix":{"type":"boolean"},
                "delayFrames":{"type":"integer","minimum":1,"maximum":u32::MAX},"cursor":{"type":"integer","minimum":0}}),
            json!(["portName"]),
        ),
        "plugin.list" => (
            "List installed plug-ins, Lab builds and scan candidates",
            json!({"cursor":{"type":"integer","minimum":0}}),
            json!([]),
        ),
        "plugin.scan" => (
            "Queue a host-approved scan candidate",
            json!({"candidateId":label}),
            json!(["candidateId"]),
        ),
        "engine.status" => ("Read engine health", json!({}), json!([])),
        "service.paths" => (
            "Read project and sample import directories",
            json!({}),
            json!([]),
        ),
        "engine.restart" => (
            "Restart the engine and restore the project",
            json!({}),
            json!([]),
        ),
        "render.export" | "render.stems" => (
            "Start an offline render of the current revision",
            json!({"path":{"type":"string","minLength":1},"sampleRate":{"enum":[44100,48000,96000]},
                "range":{"enum":["song","loop"]},"tailUntilSilent":{"type":"boolean"},
                "bypassPlugins":{"type":"boolean"},"allowClip":{"type":"boolean"},
                "trackIds":{"type":"array","uniqueItems":true,"maxItems":16,"items":id},
                "samplerAssets":{"type":"object","additionalProperties":{"type":"string","pattern":"^[0-9a-f]{64}$"}}}),
            if route == "render.stems" {
                json!(["path", "trackIds"])
            } else {
                json!(["path"])
            },
        ),
        "render.cancel" => (
            "Cancel an offline render before publication",
            json!({"jobId":{"type":"integer","minimum":1}}),
            json!(["jobId"]),
        ),
        "events.subscribe" => (
            "Subscribe to acknowledged session changes",
            json!({
                "fromSequence":{"type":"integer","minimum":0},
                "kinds":{"type":"array","uniqueItems":true,"maxItems":SUBSCRIBABLE_EVENT_KINDS.len(),
                         "items":{"enum":SUBSCRIBABLE_EVENT_KINDS}},
                "metersHz":{"type":"integer","minimum":1,"maximum":60}
            }),
            json!([]),
        ),
        "project.get" => (
            "Read the active project or a continuation page",
            json!({"cursor":{"type":"integer","minimum":0}}),
            json!([]),
        ),
        "mixer.latency" => (
            "Read current mixer latency and compensation",
            json!({}),
            json!([]),
        ),
        "project.transaction" | "project.preview" => (
            if route == "project.preview" {
                "Preview and diff a group of reversible edits"
            } else {
                "Apply a group of reversible commands atomically"
            },
            json!({"transactionId": label, "commands": {"type": "array", "minItems": 1, "maxItems": MAX_TRANSACTION_COMMANDS,
                "items": {"type": "object", "properties": {"command": label, "args": {"type": "object"}},
                          "required": ["command"], "additionalProperties": false}}}),
            json!(["transactionId", "commands"]),
        ),
        "project.save" | "project.saveAs" => (
            "Save to a relative path inside the configured project root",
            json!({"path": {"type": "string", "minLength": 1}}),
            json!(["path"]),
        ),
        "pattern.create" => (
            "Create an empty sixteenth-note pattern",
            json!({"patternId": id, "name": label, "lengthSteps": {"type": "integer", "minimum": 1, "maximum": MAX_PATTERN_STEPS}}),
            json!(["patternId", "name"]),
        ),
        "pattern.setSteps" => (
            "Replace the pattern's step velocities",
            json!({"patternId": id, "steps": {"type": "array", "minItems": 1, "maxItems": MAX_PATTERN_STEPS,
                "items": {"type": "integer", "minimum": 0, "maximum": 127}}}),
            json!(["patternId", "steps"]),
        ),
        "note.add" => (
            "Insert caller-identified piano-roll notes",
            json!({"patternId":id,"notes":{"type":"array","minItems":1,"maxItems":512,
                "items":{"type":"object","required":["noteId","startTick","lengthTicks","pitch","velocity"],
                    "properties":{"noteId":id,"startTick":{"type":"integer","minimum":0},
                    "lengthTicks":{"type":"integer","minimum":1},"pitch":{"type":"integer","minimum":0,"maximum":127},
                    "velocity":{"type":"integer","minimum":1,"maximum":127}},"additionalProperties":false}}}),
            json!(["patternId", "notes"]),
        ),
        "note.remove" | "note.move" | "note.resize" | "note.setVelocity" | "note.quantize"
        | "note.transpose" | "note.duplicate" => {
            let (description, fields, extra) = match route {
                "note.remove" => ("Remove selected notes", json!({}), vec![]),
                "note.move" => (
                    "Shift selected notes in time and pitch",
                    json!({
                        "tickDelta":{"type":"integer"},"pitchDelta":{"type":"integer"}
                    }),
                    vec!["tickDelta", "pitchDelta"],
                ),
                "note.resize" => (
                    "Resize selected notes",
                    json!({"lengthTicks":{"type":"integer","minimum":1},
                    "anchor":{"enum":["start","end"]}}),
                    vec!["lengthTicks"],
                ),
                "note.setVelocity" => (
                    "Set velocity on selected notes",
                    json!({"velocity":{"type":"integer","minimum":1,"maximum":127}}),
                    vec!["velocity"],
                ),
                "note.quantize" => (
                    "Quantize selected note boundaries",
                    json!({"gridTicks":{"type":"integer","minimum":1},
                    "strength":{"type":"integer","minimum":0,"maximum":100},"mode":{"enum":["start","startAndEnd"]}}),
                    vec!["gridTicks", "strength"],
                ),
                "note.transpose" => (
                    "Transpose selected notes in semitones",
                    json!({"semitones":{"type":"integer"}}),
                    vec!["semitones"],
                ),
                _ => (
                    "Duplicate selected notes with fresh IDs",
                    json!({"tickDelta":{"type":"integer"},
                    "newNoteIds":{"type":"array","minItems":1,"maxItems":512,"items":id}}),
                    vec!["tickDelta", "newNoteIds"],
                ),
            };
            let mut properties = json!({"patternId":id,"noteIds":{"type":"array","minItems":1,"maxItems":512,"items":id}});
            properties
                .as_object_mut()
                .expect("properties")
                .extend(fields.as_object().expect("fields").clone());
            let mut required = vec!["patternId", "noteIds"];
            required.extend(extra);
            (description, properties, json!(required))
        }
        "pattern.notesInRange" => (
            "Read a page of piano-roll notes by their starting tick and pitch",
            json!({"patternId":id,"startTick":{"type":"integer","minimum":0},"endTick":{"type":"integer","minimum":1},
                "minPitch":{"type":"integer","minimum":0,"maximum":127},"maxPitch":{"type":"integer","minimum":0,"maximum":127},
                "cursor":{"type":"integer","minimum":0}}),
            json!(["patternId", "startTick", "endTick"]),
        ),
        "pattern.duplicate" => (
            "Duplicate a pattern clip as a linked instance or independent copy",
            json!({"clipId":id,"newClipId":id,"newPatternId":id,"trackId":id,
                "startTick":{"type":"integer","minimum":0},"mode":{"enum":["linked","independent"]}}),
            json!(["clipId", "newClipId", "startTick", "mode"]),
        ),
        "pattern.setNotes" => (
            "Replace the pattern's notes in integer ticks",
            json!({"patternId": id, "notes": {"type": "array", "maxItems": MAX_PATTERN_NOTES, "items": {
                "type": "object", "additionalProperties": false,
                "required": ["startTick", "lengthTicks", "pitch", "velocity"],
                "properties": {"startTick": {"type": "integer", "minimum": 0, "maximum": u32::MAX},
                    "lengthTicks": {"type": "integer", "minimum": 1, "maximum": u32::MAX},
                    "pitch": {"type": "integer", "minimum": 0, "maximum": 127},
                    "velocity": {"type": "integer", "minimum": 1, "maximum": 127}}
            }}}),
            json!(["patternId", "notes"]),
        ),
        "scene.create" | "scene.rename" => (
            "Name a session scene",
            json!({"sceneId":id,"name":label}),
            json!(["sceneId", "name"]),
        ),
        "scene.remove" => (
            "Remove a scene and its slots",
            json!({"sceneId":id}),
            json!(["sceneId"]),
        ),
        "scene.reorder" => (
            "Move a scene to a zero-based row index",
            json!({"sceneId":id,"index":{"type":"integer","minimum":0}}),
            json!(["sceneId", "index"]),
        ),
        "slot.set" => (
            "Assign a pattern, audio clip, stop or no-change cell",
            json!({"sceneId":id,"trackId":id,"content":{"type":"object","required":["kind"],"properties":{
                "kind":{"enum":["pattern","audioClip","stop","noChange"]},"patternId":id,"clipId":id
            },"additionalProperties":false}}),
            json!(["sceneId", "trackId", "content"]),
        ),
        "slot.clear" => (
            "Clear a scene cell",
            json!({"sceneId":id,"trackId":id}),
            json!(["sceneId", "trackId"]),
        ),
        "session.launchSlot" | "session.launchScene" | "session.stopTrack" | "session.stopAll" => {
            let mut props = json!({"quantum":{"enum":["none","beat","bar"]},"atTick":{"type":"integer","minimum":0}});
            let mut required = vec!["quantum"];
            if matches!(route, "session.launchSlot" | "session.launchScene") {
                props["sceneId"] = id.clone();
                required.push("sceneId");
            }
            if matches!(route, "session.launchSlot" | "session.stopTrack") {
                props["trackId"] = id;
                required.push("trackId");
            }
            (
                "Schedule a quantized session change",
                props,
                json!(required),
            )
        }
        "session.backToArrangement" => (
            "Return one or all tracks to arrangement",
            json!({"trackId":id,"atTick":{"type":"integer","minimum":0}}),
            json!([]),
        ),
        "session.get" => (
            "Read acknowledged session overrides at a tick",
            json!({"atTick":{"type":"integer","minimum":0}}),
            json!([]),
        ),
        "session.capture" => (
            "Capture acknowledged session playback into arrangement clips",
            json!({"sinceTick":{"type":"integer","minimum":0},"untilTick":{"type":"integer","minimum":1},
                "clipIds":{"type":"array","minItems":1,"maxItems":32,"items":id}}),
            json!(["sinceTick", "clipIds"]),
        ),
        "asset.register" => (
            "Verify and register a project-relative audio asset",
            json!({"sha256":{"type":"string","pattern":"^[a-f0-9]{64}$"}, "path":{"type":"string"},
                "sampleRate":{"type":"integer","minimum":8000,"maximum":384000},"frames":{"type":"integer","minimum":1}}),
            json!(["sha256", "path", "sampleRate", "frames"]),
        ),
        "audioClip.place" => (
            "Place an audio asset slice on a track",
            json!({"clipId":id,"trackId":id,"assetSha256":{"type":"string","pattern":"^[a-f0-9]{64}$"},
                "startSample":{"type":"integer","minimum":0},"offsetSamples":{"type":"integer","minimum":0},
                "lengthSamples":{"type":"integer","minimum":1},
                "fades":{"type":"object","additionalProperties":false,"required":["startSample","endSample"],
                    "properties":{"startSample":{"type":"integer","minimum":0},
                        "endSample":{"type":"integer","minimum":1},
                        "fadeIn":{"anyOf":[fade_schema(),{"type":"null"}]},
                        "fadeOut":{"anyOf":[fade_schema(),{"type":"null"}]}}}
            }),
            json!([
                "clipId",
                "trackId",
                "assetSha256",
                "startSample",
                "offsetSamples",
                "lengthSamples"
            ]),
        ),
        "audioClip.move" => (
            "Move an audio clip in time or to another audio track",
            json!({"clipId":id,"startSample":{"type":"integer","minimum":0},"trackId":id}),
            json!(["clipId", "startSample"]),
        ),
        "audioClip.remove" => (
            "Remove an audio clip without deleting its source asset",
            json!({"clipId":id}),
            json!(["clipId"]),
        ),
        "audioClip.trim" => (
            "Set an audio clip's source bounds and optional new start",
            json!({"clipId":id,"offsetSamples":{"type":"integer","minimum":0},
                "lengthSamples":{"type":"integer","minimum":1},"startSample":{"type":"integer","minimum":0}}),
            json!(["clipId", "offsetSamples", "lengthSamples"]),
        ),
        "audioClip.split" => (
            "Split a clip at an interior source-frame offset",
            json!({"clipId":id,"leftClipId":id,"rightClipId":id,"atSample":{"type":"integer","minimum":1}}),
            json!(["clipId", "leftClipId", "rightClipId", "atSample"]),
        ),
        "audioClip.fade" => (
            "Replace the audio clip's edge fades",
            json!({"clipId":id,"fadeIn":fade_schema(),"fadeOut":fade_schema()}),
            json!(["clipId"]),
        ),
        "automation.setPoints" | "automation.clear" => {
            let target = json!({"oneOf":[
                {"type":"object","additionalProperties":false,"required":["kind","trackId"],
                    "properties":{"kind":{"const":"trackGain"},"trackId":id}},
                {"type":"object","additionalProperties":false,"required":["kind","trackId","instanceId","parameterId"],
                    "properties":{"kind":{"const":"pluginParameter"},"trackId":id,"instanceId":id,"parameterId":label}}
            ]});
            if route == "automation.clear" {
                (
                    "Remove an automation lane",
                    json!({"target":target}),
                    json!(["target"]),
                )
            } else {
                (
                    "Replace an automation lane",
                    json!({"target":target,"curve":{"enum":["step","linear"]},"points":{
                        "type":"array","minItems":1,"maxItems":256,"items":{
                            "type":"object","additionalProperties":false,"required":["tick","value"],
                            "properties":{"tick":{"type":"integer","minimum":0,"maximum":u32::MAX},
                                "value":{"anyOf":[{"type":"number","minimum":0,"maximum":1},label]}}
                        }
                    }}),
                    json!(["target", "curve", "points"]),
                )
            }
        }
        "tempoMap.set" => (
            "Replace the project tempo and meter map",
            json!({"points":{"type":"array","minItems":1,"maxItems":128,"items":{"type":"object",
                "additionalProperties":false,"required":["tick","microsPerQuarter","numerator","denominator"],
                "properties":{"tick":{"type":"integer","minimum":0,"maximum":u32::MAX},
                    "microsPerQuarter":{"type":"integer","minimum":150000,"maximum":3000000},
                    "numerator":{"type":"integer","minimum":1,"maximum":32},
                    "denominator":{"enum":[1,2,4,8,16,32]}}}}}),
            json!(["points"]),
        ),
        "clip.move" => (
            "Move a pattern clip in time or to another instrument track",
            json!({"clipId":id,"startTick":tick,"trackId":id}),
            json!(["clipId", "startTick"]),
        ),
        "clip.resize" => (
            "Trim a pattern clip or restore its implicit length",
            json!({"clipId":id,"offsetTicks":tick,"lengthTicks":{"anyOf":[
                {"type":"integer","minimum":1,"maximum":u32::MAX},{"type":"null"}
            ]}}),
            json!(["clipId"]),
        ),
        "clip.remove" => (
            "Remove a pattern clip and retain its pattern",
            json!({"clipId":id}),
            json!(["clipId"]),
        ),
        "clip.place" => (
            "Place a pattern clip at a tick or zero-based 4/4 bar",
            json!({"clipId": id, "patternId": id, "trackId": id,
                "startTick": {"type": "integer", "minimum": 0, "maximum": u32::MAX},
                "offsetTicks":{"type":"integer","minimum":0},"lengthTicks":{"type":"integer","minimum":1},
                "barInMeter": tick,
                "bar": {"type": "integer", "minimum": 0, "maximum": u32::MAX / (4 * crate::TICKS_PER_BEAT)}}),
            json!(["clipId", "patternId", "trackId"]),
        ),
        "instrument.set" => (
            "Set or clear an instrument track's sampler (null clears)",
            json!({"trackId": id, "sampler": {"oneOf": [{"type": "null"}, {
                "type": "object", "additionalProperties": false, "required": ["zones"],
                "properties": {"zones": {"type": "array", "minItems": 1,
                    "maxItems": crate::MAX_INSTRUMENT_ZONES, "items": instrument_zone()}}}]}}),
            json!(["trackId", "sampler"]),
        ),
        "instrument.setSample" => (
            "Play one registered sample on every key of an instrument track",
            json!({"trackId": id, "asset": {"type": "string", "pattern": "^[0-9a-f]{64}$"}}),
            json!(["trackId", "asset"]),
        ),
        "transport.play" => ("Start playback", json!({}), json!([])),
        "transport.stop" => ("Stop playback or recording", json!({}), json!([])),
        "transport.record" => ("Start recording on armed tracks", json!({}), json!([])),
        "transport.seek" => (
            "Seek to a project tick or marker",
            json!({"tick":tick,"markerId":id}),
            json!([]),
        ),
        "transport.setTempo" => (
            "Set transport tempo in BPM",
            json!({"bpm":{"type":"number","minimum":MIN_TEMPO_BPM,"maximum":MAX_TEMPO_BPM}}),
            json!(["bpm"]),
        ),
        "transport.setPlayMode" => (
            "Play the song (playlist) or loop one pattern on one instrument track, as FL Studio's pattern/song switch",
            json!({"mode": {"enum": ["song", "pattern"]}, "patternId": id, "trackId": id}),
            json!(["mode"]),
        ),
        "project.open" => (
            "Open and recover a project from the configured root",
            json!({"path": {"type": "string", "minLength": 1}, "readOnly":{"type":"boolean"},
                "takeOverStaleLock":{"type":"boolean"}}),
            json!(["path"]),
        ),
        "project.new" => ("Start an empty unsaved project", json!({}), json!([])),
        "project.snapshot.create" | "project.snapshot.restore" => (
            "Create a named bundle snapshot or restore it as an unsaved copy",
            json!({"name":label}),
            json!(["name"]),
        ),
        "project.snapshot.list" => ("List named bundle snapshots", json!({}), json!([])),
        "project.audit" => (
            "Audit registered sources without modifying the project",
            json!({"cursor":{"type":"integer","minimum":0}}),
            json!([]),
        ),
        "project.undo" => ("Undo the last reversible edit", json!({}), json!([])),
        "project.redo" => ("Redo the last undone edit", json!({}), json!([])),
        "track.remove" => (
            "Remove a track after disconnecting its routes",
            json!({"trackId": id}),
            json!(["trackId"]),
        ),
        "track.clone" => (
            "Copy a track, optionally excluding effects, with independent instance and route IDs",
            json!({"sourceTrackId": id, "newTrackId": id, "name": label,
                "instanceIds": {"type": "object", "additionalProperties": id},
                "routeIds": {"type": "object", "additionalProperties": id},
                "exceptInstanceIds": {"type": "array", "items": id}}),
            json!(["sourceTrackId", "newTrackId"]),
        ),
        "bus.create" => (
            "Create a mixer bus or return",
            json!({"trackId": id, "name": label,"kind":{"enum":["bus","return"]},
                "soloSafe":{"type":"boolean"}}),
            json!(["trackId", "name"]),
        ),
        "send.add" => (
            "Send a track to a bus before or after its fader",
            json!({"sendId": id, "sourceTrackId": id, "targetBusId": id,
                "tap": {"enum":["preFader","postFader"]}, "gainDb": {"type":"number"}}),
            json!(["sendId", "sourceTrackId", "targetBusId", "tap", "gainDb"]),
        ),
        "send.set" => (
            "Update a send's bus, tap or gain",
            json!({"sendId": id, "targetBusId": id, "tap": {"enum":["preFader","postFader"]},
                "gainDb": {"type":"number"}}),
            json!(["sendId"]),
        ),
        "send.remove" => (
            "Remove a mixer send",
            json!({"sendId": id}),
            json!(["sendId"]),
        ),
        "track.create" => (
            "Create an audio or instrument track",
            json!({"trackId":id,"name":label,"kind":{"enum":["audio","instrument"]},
                "pluginId":label,"colour":colour,"displayOrder":display_order}),
            json!(["trackId", "name"]),
        ),
        "track.set" => (
            "Update track mixer controls and display settings",
            json!({"trackId":id,"arm":{"type":"boolean"},"muted":{"type":"boolean"},
                "gainDb":{"type":"number","minimum":-144,"maximum":24},"gestureId":label,
                "solo":{"type":"boolean"},"soloSafe":{"type":"boolean"},
                "pan":{"type":"number","minimum":-1,"maximum":1},"inputMonitor":{"enum":["off","auto","on"]},
                "colour":colour,"displayOrder":display_order,
                "rowHeight":{"type":"integer","minimum":20,"maximum":512},"folded":{"type":"boolean"},
                "busKind":{"enum":["bus","return"]},"mainOutput":{"anyOf":[id,{"const":"master"}]},
                "phaseInvert":{"type":"boolean"},"swapLR":{"type":"boolean"},
                "stereoSeparation":{"type":"number","minimum":-1,"maximum":1},"fxOff":{"type":"boolean"},
                "meterTap":{"enum":["preFader","postFader"]}}),
            json!(["trackId"]),
        ),
        "track.reorder" => (
            "Reorder every non-master track in one edit",
            json!({"trackIds":{"type":"array","items":id,"uniqueItems":true,"maxItems":MAX_TRACKS}}),
            json!(["trackIds"]),
        ),
        "track.setInput" => (
            "Store or clear an audio track's hardware input assignment",
            json!({"trackId":id,"input":{"oneOf":[{"type":"null"},{
                "type":"object","additionalProperties":false,"required":["kind","channels"],
                "properties":{"kind":{"const":"hardware"},"channels":{"type":"array",
                    "minItems":2,"maxItems":2,"items":slot}}
            }]}}),
            json!(["trackId", "input"]),
        ),
        "fx.add" => (
            "Create a track-owned plugin instance",
            json!({"trackId": id, "instanceId": id, "pluginId": label, "slot": slot,"mix":{"type":"number","minimum":0,"maximum":1}}),
            json!(["trackId", "instanceId", "pluginId"]),
        ),
        "fx.move" => (
            "Move an effect to a zero-based slot in its track's chain",
            json!({"trackId": id, "instanceId": id, "slot": slot}),
            json!(["trackId", "instanceId", "slot"]),
        ),
        "fx.setMix" => (
            "Set an insert's wet mix",
            json!({"trackId":id,"instanceId":id,"mix":{"type":"number","minimum":0,"maximum":1}}),
            json!(["trackId", "instanceId", "mix"]),
        ),
        "fx.bypass" => (
            "Set whether one effect is bypassed",
            json!({"trackId": id, "instanceId": id, "bypass": {"type": "boolean"}}),
            json!(["trackId", "instanceId", "bypass"]),
        ),
        "fx.remove" => (
            "Remove an effect after disconnecting its input routes",
            json!({"trackId": id, "instanceId": id}),
            json!(["trackId", "instanceId"]),
        ),
        "fx.parameters" => (
            "Discover parameter IDs for one instance",
            json!({"trackId": id, "instanceId": id}),
            json!(["trackId", "instanceId"]),
        ),
        "fx.setParamValue" => (
            "Set a manifested parameter from its display value and unit",
            json!({"trackId":id,"instanceId":id,"parameterId":label,"value":label,"gestureId":label}),
            json!(["trackId", "instanceId", "parameterId", "value"]),
        ),
        "fx.setParam" => (
            "Set a normalized parameter on one plugin instance",
            json!({"trackId": id, "instanceId": id, "parameterId": label, "value": {"type": "number", "minimum": 0, "maximum": 1}, "gestureId": label}),
            json!(["trackId", "instanceId", "parameterId", "value"]),
        ),
        "route.connect" => (
            "Patch a device or track output into a track, plugin input or sidechain",
            json!({"routeId": id, "source": port_schema(true), "destination": port_schema(false)}),
            json!(["routeId", "source", "destination"]),
        ),
        "route.disconnect" => (
            "Remove a patch by its ID",
            json!({"routeId": id}),
            json!(["routeId"]),
        ),
        _ => return None,
    };
    let mut properties = properties.as_object().expect("properties object").clone();
    properties.insert(
        "requestId".into(),
        json!({"type": "string", "minLength": 1, "maxLength": 128}),
    );
    properties.insert(
        "expectedRevision".into(),
        json!({"type": "integer", "minimum": 0}),
    );
    let mut schema = json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false});
    if route == "clip.place" {
        schema["oneOf"] = json!([{"required": ["startTick"]}, {"required": ["bar"]}, {"required":["barInMeter"]}]);
    }
    if route == "clip.resize" {
        schema["anyOf"] = json!([{"required":["offsetTicks"]},{"required":["lengthTicks"]}]);
    }
    if route == "transport.seek" {
        schema["oneOf"] = json!([{"required":["tick"]}, {"required":["markerId"]}]);
    }
    if route == "track.set" {
        let editable: Vec<_> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .filter(|name| {
                !matches!(
                    name.as_str(),
                    "trackId" | "requestId" | "expectedRevision" | "gestureId"
                )
            })
            .map(|name| json!({"required":[name]}))
            .collect();
        schema["if"] = json!({"required": ["gestureId"]});
        schema["then"] = json!({"required":["gainDb"],"not":{"anyOf":
            editable.iter().filter(|field| field["required"][0] != "gainDb").collect::<Vec<_>>() }});
        schema["anyOf"] = json!(editable);
    }
    if route == "transport.setPlayMode" {
        schema["if"] = json!({"properties":{"mode":{"const":"pattern"}}});
        schema["then"] = json!({"required":["patternId","trackId"]});
        schema["else"] =
            json!({"not":{"anyOf":[{"required":["patternId"]},{"required":["trackId"]}]}});
    }
    if route == "pattern.notesInRange" {
        schema["dependentRequired"] = json!({"cursor":["expectedRevision"]});
    }
    if route == "pattern.duplicate" {
        schema["if"] = json!({"properties":{"mode":{"const":"independent"}}});
        schema["then"] = json!({"required":["newPatternId"]});
        schema["else"] = json!({"not":{"required":["newPatternId"]}});
    }
    let label = route
        .split('.')
        .map(|word| {
            let mut text = String::new();
            for (index, ch) in word.chars().enumerate() {
                if index == 0 {
                    text.push(ch.to_ascii_uppercase());
                } else {
                    if ch.is_ascii_uppercase() {
                        text.push(' ');
                    }
                    text.push(ch);
                }
            }
            text
        })
        .collect::<Vec<_>>()
        .join(" ");
    Some(Action {
        id: route,
        label,
        help: description,
        arguments: schema,
        scope,
    })
}

/// The Xyn Sampler plug-in's zone state (`xyn-plugin-wrap`), naming its sound by a registered
/// hash. Advanced objects (effects, modulation, filter) are checked by the plug-in at load.
fn instrument_zone() -> Value {
    let key = json!({"type": "integer", "minimum": 0, "maximum": 127});
    let range = json!({"type": "array", "items": key, "minItems": 2, "maxItems": 2});
    let frames = json!({"type": "array", "items": {"type": "integer", "minimum": 0}, "minItems": 2, "maxItems": 2});
    let ms = json!({"type": "integer", "minimum": 0});
    let tension = json!({"type": "number"});
    json!({"type": "object", "additionalProperties": false, "required": ["sha256"], "properties": {
        "sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
        "root_key": key, "keys": range, "velocities": range,
        "gain": {"type": "number", "minimum": 0}, "pan": {"type": "number", "minimum": -1, "maximum": 1},
        "coarse_semitones": {"type": "integer", "minimum": -48, "maximum": 48},
        "fine_cents": {"type": "number", "minimum": -100, "maximum": 100},
        "trim": frames, "loop_points": frames, "reverse": {"type": "boolean"},
        "gated": {"type": "boolean"},
        "choke_group": {"type": "integer", "minimum": 0, "maximum": 255},
        "envelope": {"type": "object", "additionalProperties": false,
            "required": ["attack_ms", "hold_ms", "decay_ms", "sustain", "release_ms"], "properties": {
            "delay_ms": ms, "attack_ms": ms, "hold_ms": ms, "decay_ms": ms, "release_ms": ms,
            "sustain": {"type": "number", "minimum": 0, "maximum": 1},
            "attack_tension": tension, "decay_tension": tension, "release_tension": tension}},
        "start_offset": {"type": "number", "minimum": 0, "maximum": 1},
        "ping_pong": {"type": "boolean"},
        "declick": {"enum": ["generic", "transient", "smooth", "off"]},
        "effects": {"type": "object"}, "modulation": {"type": "object"}, "filter": {"type": "object"}}})
}

fn fade_schema() -> Value {
    json!({"type":"object","additionalProperties":false,
        "required":["lengthSamples","curve"],"properties":{
            "lengthSamples":{"type":"integer","minimum":1},"curve":{"enum":["linear","equalPower"]}
    }})
}

fn port_schema(source: bool) -> Value {
    let index = json!({"type": "integer", "minimum": 0, "maximum": 65535});
    let id = json!({"type": "string", "format": "uuid"});
    let port = |kind: &str, extra: Value, required: &[&str]| {
        let mut properties = extra.as_object().expect("properties object").clone();
        properties.insert("kind".into(), json!({"const": kind}));
        properties.insert("channel".into(), index.clone());
        let mut fields = vec!["kind", "channel"];
        fields.extend_from_slice(required);
        json!({"type": "object", "properties": properties, "required": fields, "additionalProperties": false})
    };
    let track = port("track", json!({"trackId": id}), &["trackId"]);
    if source {
        return json!({"oneOf": [track, port("device", json!({"deviceId": {"type": "string", "minLength": 1, "maxLength": MAX_LABEL_CHARS}}), &["deviceId"])]});
    }
    let plugin = |kind| {
        port(
            kind,
            json!({"trackId": id, "instanceId": id, "bus": index}),
            &["trackId", "instanceId", "bus"],
        )
    };
    json!({"oneOf": [track, plugin("plugin"), plugin("sidechain")]})
}

#[derive(Debug)]
pub struct KeyAction {
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub keys: &'static [&'static str],
}

/// Local terminal actions have simple, terminal-focused default keys.
pub const TERMINAL_ACTIONS: &[KeyAction] = &[
    KeyAction {
        id: "route.call",
        label: "Call route",
        help: "Call a native route with optional JSON arguments and show its result",
        keys: &[":"],
    },
    KeyAction {
        id: "select.up",
        label: "Up",
        help: "Select the previous track or note",
        keys: &["Up", "k"],
    },
    KeyAction {
        id: "select.down",
        label: "Down",
        help: "Select the next track or note",
        keys: &["Down", "j"],
    },
    KeyAction {
        id: "inserts.previous",
        label: "Previous inserts",
        help: "Show the previous insert page",
        keys: &["PageUp"],
    },
    KeyAction {
        id: "inserts.next",
        label: "Next inserts",
        help: "Show the next insert page",
        keys: &["PageDown"],
    },
    KeyAction {
        id: "mixer.solo",
        label: "Solo",
        help: "Toggle solo on the selected track",
        keys: &["o"],
    },
    KeyAction {
        id: "mixer.pan.left",
        label: "Pan left",
        help: "Pan the selected track left",
        keys: &["h"],
    },
    KeyAction {
        id: "mixer.pan.right",
        label: "Pan right",
        help: "Pan the selected track right",
        keys: &["l"],
    },
    KeyAction {
        id: "mixer.phase",
        label: "Phase",
        help: "Invert both channels of the selected track",
        keys: &["p"],
    },
    KeyAction {
        id: "mixer.swap",
        label: "Swap",
        help: "Swap left and right on the selected track",
        keys: &["v"],
    },
    KeyAction {
        id: "mixer.separation.down",
        label: "Widen",
        help: "Widen the selected track stereo image",
        keys: &["b"],
    },
    KeyAction {
        id: "mixer.separation.up",
        label: "Merge",
        help: "Narrow the selected track stereo image",
        keys: &["n"],
    },
    KeyAction {
        id: "mixer.fx",
        label: "FX",
        help: "Hold or resume the selected track inserts",
        keys: &["f"],
    },
    KeyAction {
        id: "gain.up",
        label: "Gain up",
        help: "Raise the selected track gain by 1 dB",
        keys: &["+", "="],
    },
    KeyAction {
        id: "gain.down",
        label: "Gain down",
        help: "Lower the selected track gain by 1 dB",
        keys: &["-"],
    },
    KeyAction {
        id: "mute",
        label: "Mute",
        help: "Toggle the selected track mute",
        keys: &["m"],
    },
    KeyAction {
        id: "arm",
        label: "Arm",
        help: "Toggle the selected track recording arm",
        keys: &["a"],
    },
    KeyAction {
        id: "insert",
        label: "Insert",
        help: "Insert an effect on the selected track",
        keys: &["i"],
    },
    KeyAction {
        id: "remove",
        label: "Remove",
        help: "Remove an effect from the selected track",
        keys: &["x"],
    },
    KeyAction {
        id: "track.create",
        label: "New track",
        help: "Create an audio or instrument track with optional colour and order",
        keys: &["N"],
    },
    KeyAction {
        id: "track.setInput",
        label: "Track input",
        help: "Store or clear hardware channels for the selected audio track",
        keys: &["I"],
    },
    KeyAction {
        id: "track.reorder.up",
        label: "Track earlier",
        help: "Move the selected non-master track earlier",
        keys: &["K"],
    },
    KeyAction {
        id: "track.reorder.down",
        label: "Track later",
        help: "Move the selected non-master track later",
        keys: &["J"],
    },
    KeyAction {
        id: "project.undo",
        label: "Undo",
        help: "Undo the previous project edit",
        keys: &["u"],
    },
    KeyAction {
        id: "project.redo",
        label: "Redo",
        help: "Redo the previous project edit",
        keys: &["r"],
    },
    KeyAction {
        id: "refresh",
        label: "Refresh",
        help: "Reload the project snapshot",
        keys: &["F5"],
    },
    KeyAction {
        id: "panel",
        label: "Panels",
        help: "Cycle mixer, step grid and note list",
        keys: &["Tab"],
    },
    KeyAction {
        id: "pattern.previous",
        label: "Previous pattern",
        help: "Select the previous pattern",
        keys: &[","],
    },
    KeyAction {
        id: "pattern.next",
        label: "Next pattern",
        help: "Select the next pattern",
        keys: &["."],
    },
    KeyAction {
        id: "editor.left",
        label: "Left",
        help: "Move the step cursor or move a note earlier",
        keys: &["Left"],
    },
    KeyAction {
        id: "editor.right",
        label: "Right",
        help: "Move the step cursor or move a note later",
        keys: &["Right"],
    },
    KeyAction {
        id: "step.toggle",
        label: "Toggle",
        help: "Toggle the selected step",
        keys: &["Space"],
    },
    KeyAction {
        id: "step.velocity.down",
        label: "Velocity −",
        help: "Lower the selected step velocity",
        keys: &["["],
    },
    KeyAction {
        id: "step.velocity.up",
        label: "Velocity +",
        help: "Raise the selected step velocity",
        keys: &["]"],
    },
    KeyAction {
        id: "step.length.down",
        label: "Steps −",
        help: "Make the pattern one step shorter",
        keys: &["{"],
    },
    KeyAction {
        id: "step.length.up",
        label: "Steps +",
        help: "Make the pattern one step longer",
        keys: &["}"],
    },
    KeyAction {
        id: "note.shorten",
        label: "Shorten",
        help: "Shorten the selected note",
        keys: &["<"],
    },
    KeyAction {
        id: "note.lengthen",
        label: "Lengthen",
        help: "Lengthen the selected note",
        keys: &[">"],
    },
    KeyAction {
        id: "note.lower",
        label: "Transpose −",
        help: "Lower the selected note by one semitone",
        keys: &["s"],
    },
    KeyAction {
        id: "note.raise",
        label: "Transpose +",
        help: "Raise the selected note by one semitone",
        keys: &["w"],
    },
    KeyAction {
        id: "note.quantize",
        label: "Quantize",
        help: "Snap the selected note to a sixteenth-note grid",
        keys: &["z"],
    },
    KeyAction {
        id: "help",
        label: "Help",
        help: "Toggle keyboard help",
        keys: &["?"],
    },
    KeyAction {
        id: "quit",
        label: "Quit",
        help: "Close the terminal view",
        keys: &["q"],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_native_routes_have_complete_action_metadata() {
        for &route in crate::ROUTES {
            let entry = action(route).unwrap_or_else(|| panic!("missing route {route}"));
            assert_eq!(entry.id, route);
            assert!(!entry.label.is_empty());
            assert!(!entry.help.is_empty());
            assert_eq!(entry.scope, required_capability(route).unwrap());
            assert_eq!(entry.arguments["type"], "object");
        }
    }
}

#[cfg(test)]
mod mixer_schema_tests {
    use super::*;

    #[test]
    fn mcp_accepts_all_mixer_only_fields_and_keeps_gestures_gain_only() {
        let schema = action("track.set").unwrap().arguments;
        for field in [
            "pan",
            "meterTap",
            "soloSafe",
            "phaseInvert",
            "colour",
            "mainOutput",
        ] {
            let required = json!({"required":[field]});
            assert!(schema["anyOf"].as_array().unwrap().contains(&required));
            assert!(
                schema["then"]["not"]["anyOf"]
                    .as_array()
                    .unwrap()
                    .contains(&required)
            );
        }
        assert_eq!(schema["then"]["required"], json!(["gainDb"]));
    }
}

#[test]
fn audio_clip_remove_schema_and_wire_require_only_the_clip_id() {
    use crate::{Command, tool_request};
    let action = action("audioClip.remove").unwrap();
    assert_eq!(action.scope, Capability::Edit);
    assert_eq!(action.arguments["required"], json!(["clipId"]));
    assert_eq!(action.arguments["additionalProperties"], false);
    assert_eq!(action.arguments["properties"]["clipId"]["format"], "uuid");
    let decode = |args| {
        Command::decode(&tool_request(
            "remove".into(),
            "audioClip.remove".into(),
            args,
            None,
        ))
    };
    let id = "00000000-0000-4000-8000-000000000001";
    assert!(
        matches!(decode(json!({"clipId":id})), Ok(Command::AudioClipRemove(args)) if args.clip_id == id)
    );
    assert!(decode(json!({})).is_err());
    assert!(decode(json!({"clipId":id,"trackId":id})).is_err());
}

#[test]
fn set_play_mode_schema_ties_the_ids_to_pattern_mode() {
    let schema = action("transport.setPlayMode").unwrap().arguments;
    assert_eq!(
        schema["if"],
        json!({"properties":{"mode":{"const":"pattern"}}})
    );
    assert_eq!(schema["then"]["required"], json!(["patternId", "trackId"]));
    assert_eq!(
        schema["else"],
        json!({"not":{"anyOf":[{"required":["patternId"]},{"required":["trackId"]}]}})
    );
}

#[test]
fn clip_edit_schemas_and_wire_distinguish_omitted_and_null_length() {
    use crate::{Command, tool_request};
    let id = "00000000-0000-4000-8000-000000000001";
    let cases = [
        (
            "clip.move",
            json!({"clipId":id,"startTick":0}),
            json!({"clipId":id,"startTick":-1}),
        ),
        (
            "audioClip.move",
            json!({"clipId":id,"startSample":0}),
            json!({"clipId":id,"startSample":-1}),
        ),
        (
            "clip.remove",
            json!({"clipId":id}),
            json!({"clipId":id,"trackId":id}),
        ),
        (
            "clip.resize",
            json!({"clipId":id,"lengthTicks":null}),
            json!({"clipId":id,"lengthTicks":-1}),
        ),
    ];
    for (route, valid, invalid) in cases {
        let action = action(route).unwrap();
        assert_eq!(action.scope, Capability::Edit);
        assert_eq!(action.arguments["additionalProperties"], false);
        let decode =
            |args| Command::decode(&tool_request("fixture".into(), route.into(), args, None));
        assert!(decode(valid).unwrap().is_reversible());
        assert!(decode(invalid).is_err());
    }
    let schema = action("clip.resize").unwrap().arguments;
    assert_eq!(
        schema["properties"]["lengthTicks"]["anyOf"][0]["minimum"],
        1
    );
    assert_eq!(
        schema["anyOf"],
        json!([{"required":["offsetTicks"]},{"required":["lengthTicks"]}])
    );
    for (params, expected) in [
        (json!({"clipId":id,"offsetTicks":4}), None),
        (json!({"clipId":id,"lengthTicks":null}), Some(None)),
    ] {
        let command = Command::decode(&tool_request(
            "fixture".into(),
            "clip.resize".into(),
            params.clone(),
            None,
        ))
        .unwrap();
        assert!(matches!(&command, Command::ClipResize(args) if args.length_ticks==expected));
        assert_eq!(command.to_route().unwrap().args, params);
    }
}
