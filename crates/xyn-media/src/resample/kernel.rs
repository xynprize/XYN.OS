use std::io;

use rubato::{SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction};

pub(super) fn new_filter(
    channels: usize,
    ratio: f64,
    frames: usize,
) -> io::Result<SincFixedIn<f32>> {
    if !(0.0625..=16.0).contains(&ratio) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "resampling ratio outside 1/16–16",
        ));
    }
    SincFixedIn::new(
        ratio,
        1.0,
        SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        },
        frames,
        channels,
    )
    .map_err(io::Error::other)
}
