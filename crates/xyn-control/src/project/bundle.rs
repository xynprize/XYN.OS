use super::{Project, error};
use crate::storage::BundleAsset;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use xyn_protocol::{Error, ErrorCode};

impl Project {
    /// O(assets + path bytes). The portable copy uses content-addressed bundle paths.
    pub(crate) fn portable_assets(&mut self, base: Option<&str>) -> Vec<BundleAsset> {
        self.assets
            .iter_mut()
            .map(|(hash, asset)| {
                let source = rooted_asset_path(base, &asset.path, asset.root_relative);
                let portable_path = format!("assets/{hash}");
                if asset.original_path.is_none() && asset.path != portable_path {
                    asset.original_path = Some(std::mem::replace(&mut asset.path, portable_path));
                } else {
                    asset.path = portable_path;
                }
                asset.root_relative = false;
                BundleAsset {
                    sha256: hash.clone(),
                    source,
                }
            })
            .collect()
    }

    pub(crate) fn asset_paths(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        self.assets
            .iter()
            .map(|(id, asset)| (id.as_str(), asset.path.as_str(), asset.root_relative))
    }

    pub(crate) fn descriptors(&self) -> BTreeSet<&str> {
        self.tracks
            .values()
            .flat_map(|track| {
                track.plugin_id.as_deref().into_iter().chain(
                    track
                        .effects
                        .values()
                        .map(|effect| effect.plugin_id.as_str()),
                )
            })
            .collect()
    }

    /// O(instances × descriptor lookup). The marker is runtime state only.
    pub(crate) fn mark_missing_plugins(&mut self, available: impl Fn(&str) -> bool) {
        for track in self.tracks.values_mut() {
            track.plugin_missing = track.plugin_id.as_deref().is_some_and(|id| !available(id));
            for effect in track.effects.values_mut() {
                effect.missing = !available(&effect.plugin_id);
            }
        }
    }

    /// O(tracks + effects), emitting stable identifiers.
    pub(crate) fn missing_plugins(&self) -> impl Iterator<Item = Value> + '_ {
        self.tracks.iter().flat_map(|(track, model)| {
            let instrument = model
                .plugin_id
                .as_ref()
                .filter(|_| model.plugin_missing)
                .map(|plugin| json!({"trackId":track,"pluginId":plugin}));
            instrument.into_iter().chain(
                model
                    .effects
                    .iter()
                    .filter(|(_, effect)| effect.missing)
                    .map(move |(instance, effect)| {
                        json!({"trackId":track,"instanceId":instance,"pluginId":effect.plugin_id})
                    }),
            )
        })
    }

    /// Keep checkpoint data byte-stable. Only adapter/view payloads add the marker.
    pub(crate) fn decorate_missing_plugins(&self, payload: &mut Value, engine: bool) {
        for (track_id, track) in &self.tracks {
            if track.plugin_missing {
                payload["tracks"][track_id]["pluginMissing"] = true.into();
            }
            for (instance, effect) in &track.effects {
                if effect.missing {
                    let view = &mut payload["tracks"][track_id]["effects"][instance];
                    view["missing"] = true.into();
                    if engine {
                        view["bypass"] = true.into();
                    }
                }
            }
        }
    }

    pub(crate) fn require_available_plugin(
        &self,
        track: &str,
        instance: &str,
    ) -> Result<(), Error> {
        if let Some(effect) = self
            .tracks
            .get(track)
            .and_then(|track| track.effects.get(instance))
            && effect.missing
        {
            return Err(error(
                ErrorCode::Unsupported,
                format!(
                    "plugin {} is missing; remove or replace the instance",
                    effect.plugin_id
                ),
            ));
        }
        Ok(())
    }
}

pub(crate) fn rooted_asset_path(base: Option<&str>, path: &str, root_relative: bool) -> String {
    match base {
        Some(bundle) if !root_relative => format!("{bundle}/{path}"),
        _ => path.into(),
    }
}
