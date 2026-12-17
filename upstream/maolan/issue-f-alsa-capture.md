# ALSA backend always opens a capture device, even for playback-only use

## What happens

`HwDriver::new_with_options` (`src/hw/alsa.rs`) opens a capture PCM every time. When `input_device` is `None` it opens
the output device for capture (`input_device.unwrap_or(output_device)`), and any failure to open or configure capture
fails the whole driver.

That causes problems with:

- playback-only devices (HDMI outputs, many USB DACs), where the engine can't open at all;
- PipeWire's or PulseAudio's ALSA PCM (`pipewire`, `default`), where opening capture opens a stream on the default
  microphone even when nothing records.

## Workaround

Pass `null` as the input device. Capture then reads silence, and the real input is never touched.

## Suggestion

A playback-only mode: when no input device is given, or one is given as "none", skip the capture PCM and run the
cycle from playback alone. Recording would then report that no input is open.

Found by reading the 0.4.29 code. We run the engine with `--input-device null` because of this.

---
Prepared with the help of an AI coding assistant (Claude Code).
