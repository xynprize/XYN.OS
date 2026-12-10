use serde_json::{Map, Value, json};

const DIFF_LIMIT: usize = 128;

#[derive(Default)]
struct Changes {
    added: Vec<Value>,
    removed: Vec<Value>,
    changed: Vec<Value>,
    total: usize,
}

impl Changes {
    fn record(
        &mut self,
        collection: &str,
        id: Option<&str>,
        old: Option<&Value>,
        new: Option<&Value>,
    ) {
        if old == new {
            return;
        }
        self.total += 1;
        if self.total > DIFF_LIMIT {
            return;
        }
        let mut entry = json!({"collection": collection});
        if let Some(id) = id {
            entry["id"] = id.into();
        }
        match (old, new) {
            (None, Some(_)) => self.added.push(entry),
            (Some(_), None) => self.removed.push(entry),
            (Some(old), Some(new)) => {
                entry["fields"] = if let (Some(old), Some(new)) = (old.as_object(), new.as_object())
                {
                    json!(
                        keys(old, new)
                            .filter(|field| old.get(*field) != new.get(*field))
                            .collect::<Vec<_>>()
                    )
                } else {
                    json!([collection])
                };
                self.changed.push(entry);
            }
            (None, None) => unreachable!("equal absent values"),
        }
    }

    fn result(self) -> Value {
        json!({
            "added": self.added, "removed": self.removed, "changed": self.changed,
            "total": self.total, "truncated": self.total > DIFF_LIMIT
        })
    }
}

fn keys<'a>(
    old: &'a Map<String, Value>,
    new: &'a Map<String, Value>,
) -> impl Iterator<Item = &'a String> {
    old.keys()
        .chain(new.keys().filter(|key| !old.contains_key(*key)))
}

/// O(model bytes + map lookups). Compare stable IDs, keeping only field names
/// and bounding the detail list independently of the size of changed objects.
pub(crate) fn diff(old: &Value, new: &Value) -> Value {
    let mut changes = Changes::default();
    if let (Some(old), Some(new)) = (old.as_object(), new.as_object()) {
        for collection in keys(old, new) {
            let (before, after) = (old.get(collection), new.get(collection));
            if matches!(
                collection.as_str(),
                "tracks"
                    | "patterns"
                    | "clips"
                    | "sends"
                    | "routes"
                    | "assets"
                    | "audioClips"
                    | "automationLanes"
                    | "scenes"
            ) && let (Some(before), Some(after)) = (
                before.and_then(Value::as_object),
                after.and_then(Value::as_object),
            ) {
                for id in keys(before, after) {
                    changes.record(collection, Some(id), before.get(id), after.get(id));
                }
            } else {
                changes.record(collection, None, before, after);
            }
        }
    }
    changes.result()
}
