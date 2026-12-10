use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use xyn_protocol::{
    AssetRegister, AudioClipFade, AudioClipMove, AudioClipPlace, AudioClipSplit, AudioClipTrim,
    AudioFades, Error, ErrorCode, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE,
};

use super::{Project, TrackKind, error, invalid, require_space, validate_id};
use crate::storage::validate_path;

const MAX_ASSETS: usize = 1024;
const MAX_AUDIO_CLIPS: usize = 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Asset {
    pub(super) path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) root_relative: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) original_path: Option<String>,
    pub(super) sample_rate: u32,
    frames: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct AudioClip {
    pub(super) track_id: String,
    pub(super) asset_sha256: String,
    pub(super) start_sample: u64,
    pub(super) offset_samples: u64,
    pub(super) length_samples: u64,
    pub(super) fades: Option<AudioFades>,
}

impl Project {
    /// O(assets) to protect registered source paths from checkpoint replacement.
    pub(crate) fn has_asset_path(&self, path: &str) -> bool {
        self.assets.values().any(|asset| asset.path == path)
    }

    /// O(path bytes + log assets). The session verifies the content outside model replay.
    pub(super) fn register_asset(&mut self, args: &AssetRegister) -> Result<(), Error> {
        self.insert_asset(
            args.sha256.clone(),
            Asset {
                path: args.path.clone(),
                root_relative: true,
                original_path: None,
                sample_rate: args.sample_rate,
                frames: args.frames,
            },
        )
    }

    /// Restore pre-scope journal entries using the active project's original namespace.
    pub(crate) fn restore_legacy_asset_scope(&mut self, sha256: &str) {
        self.assets
            .get_mut(sha256)
            .expect("replayed asset")
            .root_relative = false;
    }

    fn insert_asset(&mut self, sha256: String, asset: Asset) -> Result<(), Error> {
        if !crate::storage::valid_hash(&sha256) {
            return Err(invalid("expected a 64-digit lowercase SHA-256"));
        }
        for path in std::iter::once(asset.path.as_str()).chain(asset.original_path.as_deref()) {
            validate_path(path)
                .map_err(|err| error(ErrorCode::PermissionDenied, err.to_string()))?;
        }
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&asset.sample_rate) || asset.frames == 0 {
            return Err(invalid("invalid asset sample rate or frame count"));
        }
        if self.assets.contains_key(&sha256) {
            return Err(invalid("asset hash already registered"));
        }
        require_space(self.assets.len(), MAX_ASSETS)?;
        self.assets.insert(sha256, asset);
        Ok(())
    }

    /// O((clips × tempo points) + clips log clips) arrangement validation.
    pub(super) fn place_audio(&mut self, args: &AudioClipPlace) -> Result<(), Error> {
        self.check_fresh_clip(&args.clip_id)?;
        require_space(self.audio_clips.len(), MAX_AUDIO_CLIPS)?;
        self.insert_audio(
            &args.clip_id,
            AudioClip {
                track_id: args.track_id.clone(),
                asset_sha256: args.asset_sha256.clone(),
                start_sample: args.start_sample,
                offset_samples: args.offset_samples,
                length_samples: args.length_samples,
                fades: args.fades,
            },
        )?;
        self.validate_clip_ranges(None)
    }

    /// O((clips × tempo points) + clips log clips) arrangement validation.
    pub(super) fn trim_audio(&mut self, args: &AudioClipTrim) -> Result<(), Error> {
        let mut clip = self.audio_clip(&args.clip_id)?.clone();
        clip.offset_samples = args.offset_samples;
        clip.length_samples = args.length_samples;
        if let Some(start_sample) = args.start_sample {
            clip.start_sample = start_sample;
        }
        self.insert_audio(&args.clip_id, clip)?;
        self.validate_clip_ranges(None)
    }

    /// O(log clips). The two halves exactly partition both source and timeline ranges.
    pub(super) fn split_audio(&mut self, args: &AudioClipSplit) -> Result<(), Error> {
        self.require_unused_session_clip(&args.clip_id)?;
        self.check_fresh_clip(&args.left_clip_id)?;
        self.check_fresh_clip(&args.right_clip_id)?;
        require_space(self.audio_clips.len(), MAX_AUDIO_CLIPS)?;
        let clip = self.audio_clip(&args.clip_id)?;
        if args.left_clip_id == args.right_clip_id
            || args.at_sample == 0
            || args.at_sample >= clip.length_samples
        {
            return Err(invalid(
                "split requires two different IDs and an interior sample",
            ));
        }
        let left = AudioClip {
            length_samples: args.at_sample,
            ..clip.clone()
        };
        let right = AudioClip {
            start_sample: clip.start_sample + args.at_sample,
            offset_samples: clip.offset_samples + args.at_sample,
            length_samples: clip.length_samples - args.at_sample,
            ..clip.clone()
        };
        self.audio_clips.remove(&args.clip_id);
        self.audio_clips.insert(args.left_clip_id.clone(), left);
        self.audio_clips.insert(args.right_clip_id.clone(), right);
        Ok(())
    }

    /// O(log clips + log assets). Anchor the envelope to the current source bounds.
    pub(super) fn fade_audio(&mut self, args: &AudioClipFade) -> Result<(), Error> {
        let mut clip = self.audio_clip(&args.clip_id)?.clone();
        clip.fades = if args.fade_in.is_none() && args.fade_out.is_none() {
            None
        } else {
            Some(AudioFades {
                start_sample: clip.offset_samples,
                end_sample: clip.offset_samples + clip.length_samples,
                fade_in: args.fade_in,
                fade_out: args.fade_out,
            })
        };
        self.insert_audio(&args.clip_id, clip)
    }

    pub(super) fn move_audio_clip(&mut self, args: &AudioClipMove) -> Result<(), Error> {
        let previous = self.audio_clip(&args.clip_id)?.clone();
        let mut clip = previous.clone();
        clip.start_sample = args.start_sample;
        if let Some(track_id) = &args.track_id {
            clip.track_id.clone_from(track_id);
        }
        self.insert_audio(&args.clip_id, clip)?;
        if let Err(err) = self.validate_clip_ranges(None) {
            self.audio_clips.insert(args.clip_id.clone(), previous);
            return Err(err);
        }
        Ok(())
    }

    pub(super) fn remove_audio(&mut self, id: &str) -> Result<(), Error> {
        self.audio_clip(id)?;
        self.require_unused_session_clip(id)?;
        self.audio_clips.remove(id);
        Ok(())
    }

    fn audio_clip(&self, id: &str) -> Result<&AudioClip, Error> {
        self.audio_clips
            .get(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "audio clip not found"))
    }

    fn check_fresh_clip(&self, id: &str) -> Result<(), Error> {
        validate_id(id)?;
        if self.clips.contains_key(id) || self.audio_clips.contains_key(id) {
            return Err(invalid("clip ID already exists"));
        }
        Ok(())
    }

    fn insert_audio(&mut self, id: &str, clip: AudioClip) -> Result<(), Error> {
        let track = self
            .tracks
            .get(&clip.track_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "track not found"))?;
        if track.kind != TrackKind::Audio {
            return Err(invalid("audio clips require an audio track"));
        }
        let asset = self
            .assets
            .get(&clip.asset_sha256)
            .ok_or_else(|| error(ErrorCode::NotFound, "asset not registered"))?;
        if clip.length_samples == 0
            || clip
                .offset_samples
                .checked_add(clip.length_samples)
                .is_none_or(|end| end > asset.frames)
            || clip.start_sample.checked_add(clip.length_samples).is_none()
        {
            return Err(invalid("audio clip exceeds source or timeline bounds"));
        }
        if let Some(fades) = clip.fades {
            let sum = fades
                .fade_in
                .map_or(0, |fade| fade.length_samples)
                .checked_add(fades.fade_out.map_or(0, |fade| fade.length_samples));
            if fades.end_sample > asset.frames
                || fades.end_sample <= fades.start_sample
                || sum.is_none_or(|sum| sum == 0 || sum > fades.end_sample - fades.start_sample)
                || [fades.fade_in, fades.fade_out]
                    .into_iter()
                    .flatten()
                    .any(|fade| fade.length_samples == 0)
            {
                return Err(invalid(
                    "fade lengths must be positive and fit the anchored source range",
                ));
            }
        }
        self.audio_clips.insert(id.into(), clip);
        Ok(())
    }

    /// O(path bytes + asset and clip map lookups + one arrangement validation).
    pub(super) fn restore_audio(
        &mut self,
        assets: BTreeMap<String, Asset>,
        clips: BTreeMap<String, AudioClip>,
    ) -> Result<(), Error> {
        for (sha256, asset) in assets {
            self.insert_asset(sha256, asset)?;
        }
        for (id, clip) in clips {
            self.check_fresh_clip(&id)?;
            require_space(self.audio_clips.len(), MAX_AUDIO_CLIPS)?;
            self.insert_audio(&id, clip)?;
        }
        self.validate_clip_ranges(None)
    }
}
