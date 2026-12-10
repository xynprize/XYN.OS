use serde_json::{Value, json};
use xyn_control::{EngineControl, Session, storage::RootedProjectStore};
use xyn_protocol::{Command, Error, ErrorCode, Response, Status, tool_request};

const PATTERN: &str = "00000000-0000-4000-8000-000000000001";
const A: &str = "00000000-0000-4000-8000-000000000002";
const B: &str = "00000000-0000-4000-8000-000000000003";
const C: &str = "00000000-0000-4000-8000-000000000004";
const TRACK: &str = "00000000-0000-4000-8000-000000000005";

struct Engine;
impl EngineControl for Engine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }
    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }
    fn apply_transaction(&mut self, _: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }
}

fn call(session: &mut Session<Engine>, route: &str, id: &str, args: Value) -> Response {
    session.dispatch(tool_request(id.into(), route.into(), args, None))
}
fn edit(session: &mut Session<Engine>, route: &str, id: &str, args: Value) -> Response {
    let reply = call(session, route, id, args);
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    reply
}
fn model(session: &mut Session<Engine>) -> Value {
    edit(session, "project.get", "get", json!({}))
        .result
        .unwrap()
}
fn note(id: &str, tick: u32, duration: u32, pitch: u8) -> Value {
    json!({"noteId":id,"startTick":tick,"lengthTicks":duration,"pitch":pitch,"velocity":96})
}
fn setup() -> Session<Engine> {
    let mut session = Session::new(Engine);
    edit(
        &mut session,
        "pattern.create",
        "pattern",
        json!({"patternId":PATTERN,"name":"Verse","lengthSteps":32}),
    );
    session
}

#[test]
fn note_edits_validate_atomically_and_round_trip_history() {
    let mut session = setup();
    edit(
        &mut session,
        "note.add",
        "add",
        json!({"patternId":PATTERN,"notes":[note(B,300,50,60),note(A,101,120,60)]}),
    );
    let initial = model(&mut session);
    assert_eq!(initial["patterns"][PATTERN]["notes"][0]["noteId"], A);
    for (route, id, args) in [
        (
            "note.move",
            "move",
            json!({"patternId":PATTERN,"noteIds":[A],"tickDelta":10,"pitchDelta":1}),
        ),
        (
            "note.resize",
            "resize",
            json!({"patternId":PATTERN,"noteIds":[A],"lengthTicks":100,"anchor":"end"}),
        ),
        (
            "note.setVelocity",
            "velocity",
            json!({"patternId":PATTERN,"noteIds":[A],"velocity":110}),
        ),
        (
            "note.quantize",
            "quantize",
            json!({"patternId":PATTERN,"noteIds":[A],"gridTicks":120,"strength":100,"mode":"startAndEnd"}),
        ),
        (
            "note.transpose",
            "transpose",
            json!({"patternId":PATTERN,"noteIds":[A],"semitones":2}),
        ),
        (
            "note.duplicate",
            "duplicate",
            json!({"patternId":PATTERN,"noteIds":[A],"newNoteIds":[C],"tickDelta":480}),
        ),
        (
            "note.remove",
            "remove",
            json!({"patternId":PATTERN,"noteIds":[B]}),
        ),
    ] {
        edit(&mut session, route, id, args);
    }
    let stored = model(&mut session)["patterns"][PATTERN]["notes"].clone();
    assert_eq!(
        stored,
        json!([
            {"noteId":A,"startTick":120,"lengthTicks":120,"pitch":63,"velocity":110},
            {"noteId":C,"startTick":600,"lengthTicks":120,"pitch":63,"velocity":110}
        ])
    );
    for (route, id, args, code) in [
        (
            "note.move",
            "edge",
            json!({"patternId":PATTERN,"noteIds":[A],"tickDelta":-121,"pitchDelta":0}),
            ErrorCode::InvalidArgument,
        ),
        (
            "note.move",
            "overlap",
            json!({"patternId":PATTERN,"noteIds":[C],"tickDelta":-480,"pitchDelta":0}),
            ErrorCode::InvalidArgument,
        ),
        (
            "note.resize",
            "past-end",
            json!({"patternId":PATTERN,"noteIds":[A],"lengthTicks":8000}),
            ErrorCode::InvalidArgument,
        ),
        (
            "note.transpose",
            "pitch",
            json!({"patternId":PATTERN,"noteIds":[A],"semitones":100}),
            ErrorCode::InvalidArgument,
        ),
        (
            "note.setVelocity",
            "zero",
            json!({"patternId":PATTERN,"noteIds":[A],"velocity":0}),
            ErrorCode::InvalidArgument,
        ),
        (
            "note.quantize",
            "grid",
            json!({"patternId":PATTERN,"noteIds":[A],"gridTicks":0,"strength":100}),
            ErrorCode::InvalidArgument,
        ),
        (
            "note.remove",
            "missing",
            json!({"patternId":PATTERN,"noteIds":[B]}),
            ErrorCode::NotFound,
        ),
        (
            "note.duplicate",
            "reused",
            json!({"patternId":PATTERN,"noteIds":[A],"newNoteIds":[C],"tickDelta":960}),
            ErrorCode::InvalidArgument,
        ),
    ] {
        let reply = call(&mut session, route, id, args);
        assert_eq!(reply.error.unwrap().code, code);
        assert_eq!(model(&mut session)["patterns"][PATTERN]["notes"], stored);
    }
    edit(&mut session, "project.undo", "undo", json!({}));
    assert_eq!(
        model(&mut session)["patterns"][PATTERN]["notes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    edit(&mut session, "project.redo", "redo", json!({}));
    assert_eq!(model(&mut session)["patterns"][PATTERN]["notes"], stored);
}

#[test]
fn linked_and_independent_pattern_clips_use_the_expected_note_identity() {
    let mut session = setup();
    edit(
        &mut session,
        "track.create",
        "track",
        json!({"trackId":TRACK,"name":"Drums"}),
    );
    edit(
        &mut session,
        "note.add",
        "note",
        json!({"patternId":PATTERN,"notes":[note(A,0,120,60)]}),
    );
    let ids = |n| format!("00000000-0000-4000-8000-{n:012}");
    edit(
        &mut session,
        "clip.place",
        "clip",
        json!({"clipId":ids(10),"patternId":PATTERN,"trackId":TRACK,"startTick":0}),
    );
    edit(
        &mut session,
        "pattern.duplicate",
        "linked",
        json!({"clipId":ids(10),"newClipId":ids(11),"startTick":7680,"mode":"linked"}),
    );
    edit(
        &mut session,
        "pattern.duplicate",
        "independent",
        json!({
            "clipId":ids(10),"newClipId":ids(12),"newPatternId":ids(13),"startTick":15360,"mode":"independent"
        }),
    );
    edit(
        &mut session,
        "note.setVelocity",
        "linked-edit",
        json!({"patternId":PATTERN,"noteIds":[A],"velocity":32}),
    );
    let state = model(&mut session);
    assert_eq!(
        state["clips"][ids(10)]["patternId"],
        state["clips"][ids(11)]["patternId"]
    );
    assert_eq!(state["clips"][ids(12)]["patternId"], ids(13));
    assert_eq!(state["patterns"][PATTERN]["name"], "Verse");
    assert_eq!(state["patterns"][ids(13)]["name"], "Verse Copy");
    edit(
        &mut session,
        "pattern.create",
        "existing",
        json!({"patternId":ids(14),"name":"VERSE COPY 2"}),
    );
    edit(
        &mut session,
        "pattern.duplicate",
        "second-copy",
        json!({
            "clipId":ids(10),"newClipId":ids(15),"newPatternId":ids(16),"startTick":23040,"mode":"independent"
        }),
    );
    assert_eq!(
        model(&mut session)["patterns"][ids(16)]["name"],
        "Verse Copy 3"
    );

    assert_ne!(state["patterns"][ids(13)]["notes"][0]["noteId"], A);
    assert_eq!(state["patterns"][ids(13)]["notes"][0]["velocity"], 96);
    assert_eq!(state["patterns"][PATTERN]["notes"][0]["velocity"], 32);
}

#[test]
fn large_pattern_pages_match_brute_force_and_enforce_the_cap() {
    let mut session = setup();
    let input: Vec<_> = (0..4096u32)
        .rev()
        .map(|tick| json!({"startTick":tick,"lengthTicks":1,"pitch":tick%128,"velocity":96}))
        .collect();
    let reply = edit(
        &mut session,
        "pattern.setNotes",
        "fill",
        json!({"patternId":PATTERN,"notes":input}),
    );
    let added = call(
        &mut session,
        "note.add",
        "over",
        json!({"patternId":PATTERN,"notes":[note(A,5000,1,42)]}),
    );
    assert_eq!(added.error.unwrap().code, ErrorCode::ResourceLimit);
    let snapshot = model(&mut session);
    let notes = snapshot["patterns"][PATTERN]["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 4096);
    for n in 0..20u64 {
        let start = n * 113;
        let end = start + 1200;
        let lo = n * 2;
        let hi = lo + 62;
        let expected: Vec<_> = notes
            .iter()
            .filter(|note| {
                (start..end).contains(&note["startTick"].as_u64().unwrap())
                    && (lo..=hi).contains(&note["pitch"].as_u64().unwrap())
            })
            .cloned()
            .collect();
        let mut cursor = None;
        let mut result = Vec::new();
        loop {
            let request = tool_request(
                "range".into(),
                "pattern.notesInRange".into(),
                json!({"patternId":PATTERN,"startTick":start,"endTick":end,"minPitch":lo,"maxPitch":hi,"cursor":cursor}),
                Some(reply.revision),
            );
            let page = session.dispatch(request).result.unwrap();
            result.extend(page["notes"].as_array().unwrap().iter().cloned());
            cursor = page["nextCursor"].as_u64();
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(result, expected);
    }
}

#[test]
fn schema_seven_migration_generates_stable_note_ids() {
    let dir = std::env::temp_dir().join(format!("xyn-note-migration-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut session = setup().with_project_store(RootedProjectStore::new(&dir).unwrap());
    edit(
        &mut session,
        "note.add",
        "fixture-note",
        json!({"patternId":PATTERN,"notes":[note(A,0,120,60)]}),
    );
    edit(
        &mut session,
        "project.save",
        "fixture-save",
        json!({"path":"fixture.json"}),
    );
    let file = dir.join("fixture.json");
    let mut legacy: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    legacy["schemaVersion"] = 7.into();
    let project = legacy["project"].as_object_mut().unwrap();
    project.remove("scenes");
    project.remove("sceneOrder");
    legacy["project"]["patterns"][PATTERN]["notes"][0]
        .as_object_mut()
        .unwrap()
        .remove("noteId");
    std::fs::write(
        dir.join("legacy.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    let mut previous = None;
    for id in ["open-one", "open-two"] {
        edit(
            &mut session,
            "project.open",
            id,
            json!({"path":"legacy.json"}),
        );
        let state = model(&mut session);
        let note = &state["patterns"][PATTERN]["notes"][0];
        assert_ne!(note["noteId"], A);
        assert_eq!(note["noteId"].as_str().unwrap().len(), 36);
        let expected = note["noteId"].clone();
        if let Some(previous) = previous.replace(expected.clone()) {
            assert_eq!(expected, previous);
        }
        edit(
            &mut session,
            "project.save",
            &format!("{id}-save"),
            json!({"path":"migrated.json"}),
        );
        let data: Value =
            serde_json::from_slice(&std::fs::read(dir.join("migrated.json")).unwrap()).unwrap();
        assert_eq!(data["schemaVersion"], 16);
        assert_eq!(
            data["project"]["patterns"][PATTERN]["notes"][0]["noteId"],
            expected
        );
    }
    drop(session);
    std::fs::remove_dir_all(dir).unwrap();
}
