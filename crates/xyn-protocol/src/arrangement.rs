use serde::{Deserialize, Serialize};

use crate::{Quantum, TICKS_PER_BEAT};

pub const MAX_TEMPO_POINTS: usize = 128;
pub const MIN_SAMPLE_RATE: u32 = 8_000;
pub const MAX_SAMPLE_RATE: u32 = 384_000;
pub const TICK_TIME_DENOMINATOR: u64 = TICKS_PER_BEAT as u64 * 1_000_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AssetRegister {
    pub sha256: String,
    pub path: String,
    pub sample_rate: u32,
    pub frames: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioClipPlace {
    pub clip_id: String,
    pub track_id: String,
    pub asset_sha256: String,
    pub start_sample: u64,
    pub offset_samples: u64,
    pub length_samples: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fades: Option<AudioFades>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioClipMove {
    pub clip_id: String,
    pub start_sample: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioClipRemove {
    pub clip_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioClipTrim {
    pub clip_id: String,
    pub offset_samples: u64,
    pub length_samples: u64,
    pub start_sample: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioClipSplit {
    pub clip_id: String,
    pub at_sample: u64,
    pub left_clip_id: String,
    pub right_clip_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FadeCurve {
    Linear,
    EqualPower,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fade {
    pub length_samples: u64,
    pub curve: FadeCurve,
}

/// Envelope anchored to absolute source sample indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioFades {
    pub start_sample: u64,
    pub end_sample: u64,
    pub fade_in: Option<Fade>,
    pub fade_out: Option<Fade>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioClipFade {
    pub clip_id: String,
    pub fade_in: Option<Fade>,
    pub fade_out: Option<Fade>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TempoPoint {
    pub tick: u32,
    pub micros_per_quarter: u32,
    pub numerator: u8,
    pub denominator: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<TempoPoint>", into = "Vec<TempoPoint>")]
pub struct TempoMap(Vec<TempoPoint>);

impl Default for TempoMap {
    fn default() -> Self {
        Self(vec![TempoPoint {
            tick: 0,
            micros_per_quarter: 500_000,
            numerator: 4,
            denominator: 4,
        }])
    }
}

impl TryFrom<Vec<TempoPoint>> for TempoMap {
    type Error = &'static str;

    fn try_from(points: Vec<TempoPoint>) -> Result<Self, Self::Error> {
        if points.is_empty()
            || points.len() > MAX_TEMPO_POINTS
            || points[0].tick != 0
            || points.windows(2).any(|pair| pair[0].tick >= pair[1].tick)
        {
            return Err("supply 1–128 strictly increasing tempo points starting at tick zero");
        }
        if points.iter().any(|point| {
            !(150_000..=3_000_000).contains(&point.micros_per_quarter)
                || !(1..=32).contains(&point.numerator)
                || !matches!(point.denominator, 1 | 2 | 4 | 8 | 16 | 32)
        }) {
            return Err("invalid tempo or meter");
        }
        Ok(Self(points))
    }
}

impl From<TempoMap> for Vec<TempoPoint> {
    fn from(map: TempoMap) -> Self {
        map.0
    }
}

impl TempoMap {
    /// O(tempo points). Exact elapsed seconds are this value / TICK_TIME_DENOMINATOR.
    pub fn time_numerator(&self, tick: u32) -> u64 {
        let mut total = 0;
        for (index, point) in self.0.iter().enumerate() {
            if point.tick >= tick {
                break;
            }
            let end = self
                .0
                .get(index + 1)
                .map_or(tick, |next| tick.min(next.tick));
            total += u64::from(end - point.tick) * u64::from(point.micros_per_quarter);
        }
        total
    }

    /// O(tempo points). Round elapsed time down once, after summing across segments.
    pub fn tick_to_sample(&self, tick: u32, sample_rate: u32) -> Option<u64> {
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
            return None;
        }
        Some(self.sample_at(tick, sample_rate))
    }

    /// O(tempo points × log(tick range)). Return the greatest tick at or before this sample.
    pub fn sample_to_tick(&self, sample: u64, sample_rate: u32) -> Option<u32> {
        if sample > self.tick_to_sample(u32::MAX, sample_rate)? {
            return None;
        }
        let mut lo = 0_u32;
        let mut hi = u32::MAX;
        while lo < hi {
            let mid = hi - (hi - lo) / 2;
            if self.sample_at(mid, sample_rate) <= sample {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        Some(lo)
    }

    fn sample_at(&self, tick: u32, rate: u32) -> u64 {
        (u128::from(self.time_numerator(tick)) * u128::from(rate)
            / u128::from(TICK_TIME_DENOMINATOR)) as u64
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TempoMapSet {
    pub points: TempoMap,
}

impl TempoMap {
    /// O(tempo points). A meter change starts a new beat and bar even when the
    /// prior meter would place the next boundary later.
    pub fn session_boundary(&self, tick: u32, quantum: Quantum) -> Option<u32> {
        if quantum == Quantum::None {
            return Some(tick);
        }
        let points = &self.0;
        let mut meter = points[0];
        let mut next_change = None;
        for point in points.iter().skip(1) {
            if (point.numerator, point.denominator) == (meter.numerator, meter.denominator) {
                continue;
            }
            if point.tick > tick {
                next_change = Some(point.tick);
                break;
            }
            meter = *point;
        }
        let beat = TICKS_PER_BEAT * 4 / u32::from(meter.denominator);
        let width = if quantum == Quantum::Bar {
            beat * u32::from(meter.numerator)
        } else {
            beat
        };
        let elapsed = u64::from(tick - meter.tick);
        let end = u64::from(meter.tick) + elapsed.div_ceil(u64::from(width)) * u64::from(width);
        u32::try_from(next_change.map_or(end, |next| end.min(u64::from(next)))).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_round_trip_across_tempo_changes_at_supported_audio_rates() {
        let map = TempoMap::try_from(vec![
            TempoPoint {
                tick: 0,
                micros_per_quarter: 500_000,
                numerator: 4,
                denominator: 4,
            },
            TempoPoint {
                tick: 960,
                micros_per_quarter: 750_000,
                numerator: 7,
                denominator: 8,
            },
            TempoPoint {
                tick: 1920,
                micros_per_quarter: 150_000,
                numerator: 3,
                denominator: 4,
            },
        ])
        .unwrap();
        for rate in [44_100, 48_000, 96_000] {
            assert_eq!(map.tick_to_sample(960, rate), Some(u64::from(rate / 2)));
            assert_eq!(
                map.tick_to_sample(1920, rate),
                Some(u64::from(rate * 5 / 4))
            );
            for tick in (0..4000).chain([u32::MAX - 1, u32::MAX]) {
                let sample = map.tick_to_sample(tick, rate).unwrap();
                assert_eq!(map.sample_to_tick(sample, rate), Some(tick));
            }
        }
    }
}

macro_rules! timeline_args {
    ($($name:ident { $($field:ident: $ty:ty),* }),+ $(,)?) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name { $(pub $field: $ty,)* }
    )+};
}

timeline_args! {
    LoopRegion { start_tick: u32, end_tick: u32, enabled: bool },
    Marker { marker_id: String, tick: u32, name: String },
    MarkerMove { marker_id: String, tick: u32 },
    MarkerRename { marker_id: String, name: String },
    MarkerRemove { marker_id: String },
    MeterEdit { tick: u32, numerator: u8, denominator: u8 },
}

pub const MAX_MARKERS: usize = 1024;

impl TempoMap {
    /// O(tempo points). Change the meter on one existing tempo point.
    pub fn with_meter(&self, edit: &MeterEdit) -> Result<Self, &'static str> {
        let mut points = self.0.clone();
        let index = points
            .binary_search_by_key(&edit.tick, |point| point.tick)
            .map_err(|_| "no tempo point at that tick")?;
        points[index].numerator = edit.numerator;
        points[index].denominator = edit.denominator;
        Self::try_from(points)
    }

    /// O(tempo points). A meter change starts a new bar, including after a partial bar.
    pub fn bar_tick(&self, mut bar: u32) -> Option<u32> {
        let mut meter = self.0[0];
        let width = |point: TempoPoint| {
            TICKS_PER_BEAT * 4 * u32::from(point.numerator) / u32::from(point.denominator)
        };
        for &point in &self.0[1..] {
            if (point.numerator, point.denominator) == (meter.numerator, meter.denominator) {
                continue;
            }
            let bars = (point.tick - meter.tick).div_ceil(width(meter));
            if bar < bars {
                break;
            }
            bar -= bars;
            meter = point;
        }
        meter.tick.checked_add(bar.checked_mul(width(meter))?)
    }
}
