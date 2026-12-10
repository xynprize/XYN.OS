//! Stable Xyn IDs to engine-local names (ADR 008: the backend maps IDs; the model never sees
//! engine names). Both directions are hash maps, so lookups are O(1) average.

use std::collections::HashMap;
use uuid::Uuid;

/// Bidirectional map between Xyn UUIDs and the string keys Maolan uses for tracks.
#[derive(Debug, Default)]
pub struct IdMap {
    to_engine: HashMap<Uuid, String>,
    to_xyn: HashMap<String, Uuid>,
}

impl IdMap {
    /// Engine name for a new Xyn ID. Derived from the UUID, never from the display name, so
    /// renames and duplicate display names cannot collide inside the engine.
    pub fn bind(&mut self, id: Uuid) -> &str {
        let name = format!("xyn-{}", id.simple());
        self.to_xyn.insert(name.clone(), id);
        self.to_engine.entry(id).or_insert(name)
    }

    pub fn engine(&self, id: Uuid) -> Option<&str> {
        self.to_engine.get(&id).map(String::as_str)
    }

    pub fn xyn(&self, engine_name: &str) -> Option<Uuid> {
        self.to_xyn.get(engine_name).copied()
    }

    pub fn unbind(&mut self, id: Uuid) -> Option<String> {
        let name = self.to_engine.remove(&id)?;
        self.to_xyn.remove(&name);
        Some(name)
    }

    pub fn len(&self) -> usize {
        self.to_engine.len()
    }

    pub fn is_empty(&self) -> bool {
        self.to_engine.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_both_ways_and_unbinds() {
        let mut map = IdMap::default();
        let id = Uuid::new_v4();
        let name = map.bind(id).to_owned();
        assert_eq!(map.engine(id), Some(name.as_str()));
        assert_eq!(map.xyn(&name), Some(id));
        assert_eq!(map.unbind(id), Some(name.clone()));
        assert!(map.xyn(&name).is_none() && map.is_empty());
    }

    #[test]
    fn rebinding_is_stable() {
        let mut map = IdMap::default();
        let id = Uuid::new_v4();
        let a = map.bind(id).to_owned();
        let b = map.bind(id).to_owned();
        assert_eq!(a, b);
        assert_eq!(map.len(), 1);
    }
}
