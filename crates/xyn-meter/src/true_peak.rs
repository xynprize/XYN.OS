// ITU-R BS.1770-4 Annex 2, Table 1. The four 12-tap polyphase FIR coefficient
// sets are exact multiples of 1/8192. Applying every phase gives 4x oversampling.
const PHASES: [[i16; 12]; 4] = [
    [
        14, 90, -161, 272, -487, 1125, 7964, -838, 390, -218, 122, -68,
    ],
    [
        -239, 240, -424, 730, -1364, 3810, 6388, -1641, 832, -477, 271, -155,
    ],
    [
        -155, 271, -477, 832, -1641, 6388, 3810, -1364, 730, -424, 240, -239,
    ],
    [
        -68, 122, -218, 390, -838, 7964, 1125, -487, 272, -161, 90, 14,
    ],
];

#[derive(Debug, Default)]
pub(super) struct TruePeak {
    delay: [f64; 12],
    peak: f64,
}

impl TruePeak {
    /// Keep the interpolation history and start a new peak measurement.
    pub(super) fn begin_block(&mut self) {
        self.peak = 0.0;
    }

    /// O(1) four-phase FIR work per sample using a fixed delay line.
    pub(super) fn push(&mut self, sample: f64) {
        self.delay.copy_within(..11, 1);
        self.delay[0] = sample;
        self.peak = self.peak.max(sample.abs());
        for phase in PHASES {
            let filtered = phase
                .into_iter()
                .zip(self.delay)
                .map(|(tap, sample)| f64::from(tap) * sample)
                .sum::<f64>();
            self.peak = self.peak.max(filtered.abs() / 8192.0);
        }
    }

    pub(super) fn peak(&self) -> f64 {
        self.peak
    }

    /// Flush the remaining FIR tail for an offline measurement.
    pub(super) fn finish(&mut self) {
        for _ in 1..self.delay.len() {
            self.push(0.0);
        }
    }
}
