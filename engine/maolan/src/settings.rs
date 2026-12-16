//! The audio settings the XynOS Settings window chooses, and the status the daemon reports back.
//!
//! The window writes `$XDG_CONFIG_HOME/xyn/audio.json` ([`AudioSettings`]) and restarts the
//! `xynd` service; `xynd-maolan` reads the file when it starts, so the engine opens the chosen
//! device. Every field is optional: one left out keeps the service's own flag or default.
//!
//! Once the device is open, `xynd-maolan` writes `$XDG_RUNTIME_DIR/xyn/audio-status.json`
//! ([`AudioStatus`]): what the engine actually opened, the MIDI inputs it opened, underruns, and
//! the reason when the chosen device was refused and the service's own device was used instead.
//! The window reads it to show the Status line, so nothing there is the window's guess.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::backend::{DeviceConfig, DeviceInfo};
use crate::maolan::MidiInput;

/// The settings file's name, under `$XDG_CONFIG_HOME/xyn`.
pub const SETTINGS_FILE: &str = "audio.json";
/// The status file's name, under `$XDG_RUNTIME_DIR/xyn`.
pub const STATUS_FILE: &str = "audio-status.json";

/// What the Settings window chose. Fields left out keep the service's flag or default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AudioSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_hz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_frames: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub periods: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_inputs: Option<Vec<String>>,
}

/// Rates and lengths the engine is asked for are checked here, so a hand-edited file with
/// nonsense in it is refused with a reason instead of reaching ALSA.
const RATES: std::ops::RangeInclusive<u32> = 8_000..=384_000;
const PERIOD: std::ops::RangeInclusive<usize> = 16..=8192;
const PERIODS: std::ops::RangeInclusive<usize> = 2..=8;

impl AudioSettings {
    /// The settings at `path`, or `None` when there is no file.
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("{}: {err}", path.display())),
        };
        let settings: Self =
            serde_json::from_slice(&bytes).map_err(|err| format!("{}: {err}", path.display()))?;
        settings
            .check()
            .map_err(|why| format!("{}: {why}", path.display()))?;
        Ok(Some(settings))
    }

    fn check(&self) -> Result<(), String> {
        if let Some(rate) = self.rate_hz
            && !RATES.contains(&rate)
        {
            return Err(format!("rateHz {rate} is outside {RATES:?}"));
        }
        if let Some(period) = self.period_frames
            && !PERIOD.contains(&period)
        {
            return Err(format!("periodFrames {period} is outside {PERIOD:?}"));
        }
        if let Some(periods) = self.periods
            && !PERIODS.contains(&periods)
        {
            return Err(format!("periods {periods} is outside {PERIODS:?}"));
        }
        if self.device.as_deref().is_some_and(str::is_empty) {
            return Err("device is empty".into());
        }
        Ok(())
    }

    /// `base` with this file's choices in place of its own.
    pub fn over(&self, base: &DeviceConfig) -> DeviceConfig {
        let mut config = base.clone();
        if let Some(device) = &self.device {
            config.device.clone_from(device);
        }
        if let Some(input) = &self.input_device {
            config.input_device = Some(input.clone());
        }
        if let Some(rate) = self.rate_hz {
            config.sample_rate_hz = rate;
        }
        if let Some(period) = self.period_frames {
            config.period_frames = period;
        }
        if let Some(periods) = self.periods {
            config.nperiods = periods;
        }
        if let Some(inputs) = &self.midi_inputs {
            config.midi_inputs.clone_from(inputs);
        }
        config
    }
}

/// One MIDI input in the status file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MidiStatus {
    pub device: String,
    pub open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// What the engine opened, as the daemon writes it for the Settings window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatus {
    pub engine: String,
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_device: Option<String>,
    pub rate_hz: u32,
    /// The period the device granted, which can differ from the one asked for.
    pub period_frames: usize,
    pub periods: usize,
    pub input_channels: usize,
    pub output_channels: usize,
    /// Output latency of the device's buffer: periods times the period, in frames.
    pub output_latency_frames: usize,
    pub underruns: u64,
    pub midi_inputs: Vec<MidiStatus>,
    /// Where the settings came from: `"settings"` (the window's file) or `"service"` (flags and
    /// defaults, because there is no file, or it was refused).
    pub source: String,
    /// Why the window's settings were not used, when they were not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

impl AudioStatus {
    pub fn new(
        config: &DeviceConfig,
        info: DeviceInfo,
        midi: &[MidiInput],
        from_settings: bool,
        refused: Option<String>,
    ) -> Self {
        Self {
            engine: crate::MAOLAN_VERSION.to_owned(),
            device: config.device.clone(),
            input_device: config.input_device.clone(),
            rate_hz: info.sample_rate_hz,
            period_frames: info.period_frames,
            periods: config.nperiods,
            input_channels: info.input_channels,
            output_channels: info.output_channels,
            output_latency_frames: info.period_frames.saturating_mul(config.nperiods),
            underruns: 0,
            midi_inputs: midi
                .iter()
                .map(|input| MidiStatus {
                    device: input.device.clone(),
                    open: input.refused.is_none(),
                    refused: input.refused.clone(),
                })
                .collect(),
            source: if from_settings { "settings" } else { "service" }.to_owned(),
            refused,
        }
    }

    /// Write the status to `path` whole (a temporary file renamed over it), so a reader never
    /// sees half of it.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let partial = partial(path);
        std::fs::write(&partial, bytes)?;
        std::fs::rename(&partial, path)
    }
}

fn partial(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".partial");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        crate::tests::scratch()
    }

    #[test]
    fn no_file_is_no_settings_and_a_file_overrides_only_what_it_names() {
        let dir = scratch();
        let path = dir.join(SETTINGS_FILE);
        assert_eq!(AudioSettings::load(&path), Ok(None));
        std::fs::write(
            &path,
            r#"{"device":"hw:CARD=USB,DEV=0","periodFrames":256,"midiInputs":["/dev/snd/midiC1D0"]}"#,
        )
        .unwrap();
        let settings = AudioSettings::load(&path).unwrap().unwrap();
        let config = settings.over(&DeviceConfig::default());
        assert_eq!(config.device, "hw:CARD=USB,DEV=0");
        assert_eq!(config.period_frames, 256);
        assert_eq!(config.sample_rate_hz, 48_000, "left as the service had it");
        assert_eq!(config.nperiods, 2);
        assert_eq!(
            config.input_device, None,
            "the default input, opened only when a track asks"
        );
        assert_eq!(config.midi_inputs, ["/dev/snd/midiC1D0"]);
    }

    #[test]
    fn nonsense_in_the_file_is_refused_with_its_reason() {
        let dir = scratch();
        let path = dir.join(SETTINGS_FILE);
        for (text, reason) in [
            (r#"{"rateHz":5}"#, "rateHz"),
            (r#"{"periodFrames":1}"#, "periodFrames"),
            (r#"{"periods":40}"#, "periods"),
            (r#"{"device":""}"#, "device is empty"),
            (r#"{"loud":true}"#, "unknown field"),
            ("not json", "expected"),
        ] {
            std::fs::write(&path, text).unwrap();
            let err = AudioSettings::load(&path).unwrap_err();
            assert!(err.contains(reason), "{text}: {err}");
        }
    }

    #[test]
    fn the_status_says_what_was_opened_and_is_written_whole() {
        let dir = scratch();
        let path = dir.join(STATUS_FILE);
        let config = DeviceConfig {
            midi_inputs: vec!["/dev/snd/midiC1D0".into(), "/dev/snd/midiC2D0".into()],
            ..DeviceConfig::default()
        };
        let info = DeviceInfo {
            sample_rate_hz: 48_000,
            period_frames: 512,
            input_channels: 2,
            output_channels: 2,
            capture: true,
        };
        let midi = [
            MidiInput {
                device: "/dev/snd/midiC1D0".into(),
                refused: None,
            },
            MidiInput {
                device: "/dev/snd/midiC2D0".into(),
                refused: Some("no such device".into()),
            },
        ];
        let status = AudioStatus::new(&config, info, &midi, true, None);
        assert_eq!(status.output_latency_frames, 1024);
        assert_eq!(status.source, "settings");
        status.write(&path).unwrap();
        assert!(!partial(&path).exists());
        let read: AudioStatus = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(read, status);
        assert!(read.midi_inputs[0].open && !read.midi_inputs[1].open);
    }
}
