use std::{io, ops::Range, sync::Arc};

use crate::{Channels, SamplerZone, TriggerMode};

/// MIDI note 24 (C1 under the middle-C = C4 convention).
pub const DEFAULT_SLICE_KEY: u8 = 24;

/// Map consecutive source-frame slices to one gated zone per MIDI key.
/// Pass None to start at C1. Ranges must tile the whole sample. Costs
/// O(slices) time and zone storage. All zones share the original PCM.
pub fn slices_to_zones(
    samples: Arc<[f32]>,
    channels: Channels,
    rate: u32,
    slices: &[Range<usize>],
    start_key: Option<u8>,
) -> io::Result<Vec<SamplerZone>> {
    let channel_count = channels.count();
    let first = start_key.unwrap_or(DEFAULT_SLICE_KEY);
    let frames = samples.len() / channel_count;
    let mut end = 0;
    if rate == 0
        || !samples.len().is_multiple_of(channel_count)
        || usize::from(first).saturating_add(slices.len()) > 128
        || slices.iter().any(|range| {
            let prior = end;
            end = range.end;
            range.is_empty() || range.start != prior
        })
        || end != frames
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid sample, slice ranges or MIDI keys",
        ));
    }
    Ok(slices
        .iter()
        .enumerate()
        .map(|(offset, range)| {
            let key = first + offset as u8;
            let mut zone = SamplerZone::new(Arc::clone(&samples), channels, rate);
            zone.root_key = key;
            zone.keys = key..=key;
            zone.trim = range.clone();
            zone.mode = TriggerMode::Gated;
            zone
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliced_zones_tile_stereo_pcm_and_share_storage() {
        let pcm: Arc<[f32]> = (0..32).map(|i| (i as f32 * 0.17).sin()).collect();
        let slices = [0..2, 2..9, 9..16];
        let zones =
            slices_to_zones(Arc::clone(&pcm), Channels::Stereo, 48_000, &slices, None).unwrap();
        for (index, (zone, range)) in zones.iter().zip(&slices).enumerate() {
            let key = DEFAULT_SLICE_KEY + index as u8;
            assert_eq!(zone.keys, key..=key);
            assert_eq!(zone.root_key, key);
            assert_eq!(zone.mode, TriggerMode::Gated);
            assert_eq!(&zone.trim, range);
            assert!(Arc::ptr_eq(&zone.samples, &pcm));
        }
        assert!(
            slices_to_zones(
                Arc::clone(&pcm),
                Channels::Stereo,
                48_000,
                &slices,
                Some(126)
            )
            .is_err()
        );
        assert!(slices_to_zones(pcm, Channels::Stereo, 48_000, &[0..2, 3..16], None).is_err());
    }
}
