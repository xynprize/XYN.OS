use crate::{Error, PPQ};

const DENOMINATOR: u128 = PPQ as u128 * 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meter {
    pub numerator: u8,
    pub denominator: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TempoPoint {
    pub tick: u64,
    pub micros_per_quarter: u32,
    pub meter: Meter,
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    point: TempoPoint,
    numerator: u128,
}

#[derive(Debug)]
pub struct TempoMap {
    sample_rate: u32,
    segments: Vec<Segment>,
}

impl TempoMap {
    /// Prepare ordered segments in O(points). Exact accumulated fractions
    /// are retained across tempo and meter changes.
    pub fn new(sample_rate: u32, points: Vec<TempoPoint>) -> Result<Self, Error> {
        if sample_rate == 0 || points.first().is_none_or(|point| point.tick != 0) {
            return Err(Error::InvalidTempoMap);
        }
        let mut segments = Vec::with_capacity(points.len());
        let mut numerator = 0;
        let mut prior: Option<TempoPoint> = None;
        for point in points {
            if point.micros_per_quarter == 0
                || point.meter.numerator == 0
                || !point.meter.denominator.is_power_of_two()
            {
                return Err(Error::InvalidTempoMap);
            }
            if let Some(last) = prior {
                let ticks = point
                    .tick
                    .checked_sub(last.tick)
                    .filter(|&ticks| ticks != 0)
                    .ok_or(Error::InvalidTempoMap)?;
                numerator += units(ticks, last, sample_rate);
            }
            segments.push(Segment { point, numerator });
            prior = Some(point);
        }
        Ok(Self {
            sample_rate,
            segments,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Convert from 960 PPQ in O(log points). Round once to the nearest
    /// sample, with exact half samples rounded up.
    pub fn frame_at(&self, tick: u64) -> Result<u64, Error> {
        let segment = self.segment(tick);
        let total =
            segment.numerator + units(tick - segment.point.tick, segment.point, self.sample_rate);
        let frames = total / DENOMINATOR + u128::from(total % DENOMINATOR >= DENOMINATOR / 2);
        frames.try_into().map_err(|_| Error::FrameOverflow)
    }

    pub fn meter_at(&self, tick: u64) -> Meter {
        self.segment(tick).point.meter
    }

    fn segment(&self, tick: u64) -> Segment {
        self.segments[self
            .segments
            .partition_point(|segment| segment.point.tick <= tick)
            - 1]
    }
}

fn units(ticks: u64, point: TempoPoint, rate: u32) -> u128 {
    // Each interval occupies distinct ticks, so the cumulative numerator is
    // bounded by u64::MAX * u32::MAX * u32::MAX, which fits in u128.
    u128::from(ticks) * u128::from(point.micros_per_quarter) * u128::from(rate)
}
