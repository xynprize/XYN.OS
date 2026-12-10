# Maolan spike on real hardware: Scarlett Solo and Arturia MiniLab

Runs the D04 spike in the XynOS VirtualBox guest against a Focusrite Scarlett Solo (audio) and an
Arturia MiniLab (MIDI), with both passed through to the guest over USB.

What this answers, and what it does not:

| Gate | Scenario | Pass |
| --- | --- | --- |
| MIDI from a real controller | `midi-record` | the take holds exactly the notes you played |
| Capture alignment | `impulse-record` | the recorded impulse lands where it was played (|offset| <= 2 frames) |
| Record a take through a real interface | `play-record` | whole tone recorded, no dropouts (its level part is not meaningful here, see below) |
| In-engine round trip | `latency` | Maolan's MTDM measurement resolves |

These are **functional results only**. VirtualBox adds its own USB and scheduling delay, so no
figure from this run is a native latency number (AGENTS.md). Native timing needs XynOS on bare
metal.

Everything below runs on your PC and is yours to do. Nothing here installs anything on Windows.
The only Windows-side change is the VirtualBox USB setting in step 1.

## 0. Before you start

- Runbook steps 1 to 4 of `docs/runbooks/windows-wsl-virtualbox.md` are done and the XynOS VM
  boots to the desktop (user `developer`).
- Quit anything on Windows that holds the Solo or MiniLab open: Focusrite Control, a DAW,
  Arturia MIDI Control Center. While a device is passed to the VM, Windows can't use it.
- If the Solo is your Windows default sound device, Windows audio stops while it is in the VM.

## 1. Pass the Solo and MiniLab to the VM (VirtualBox, on Windows)

VirtualBox 7.1 and later has USB 2 and 3 controllers built in; no Extension Pack is needed.

1. Shut the VM down.
2. VM **Settings > USB**: tick **Enable USB Controller**, pick **USB 3.0 (xHCI) Controller**.
3. Click the **add filter** icon (USB plug with a green +) and pick the Focusrite Scarlett Solo,
   then again for the Arturia MiniLab. Click **OK**.
4. Start the VM. Both devices disappear from Windows and attach to the guest.

You can also attach them while the VM runs: **Devices > USB** in the VM window, tick each one.

## 2. Plug the Solo into itself

The audio checks play a test tone out of the Solo and record it straight back in. You need
**one** 1/4" (6.35 mm) jack cable, a guitar cable is fine. **Both ends plug into the Solo**;
nothing else is connected to it.

```
        BACK OF THE SOLO
   +---------------------------------+
   |  [USB]      (Out R)    (Out L) <-------+  cable end A
   +---------------------------------+     |
                                           |
        FRONT OF THE SOLO                  |
   +---------------------------------+     |
   |  (Input 1)      (Input 2) <-----------+  cable end B
   |   XLR, unused    1/4" jack      |
   +---------------------------------+
```

1. Turn speakers and headphones down. If your left speaker is plugged into **Line Output L**
   on the back, unplug it for the test.
2. Press **Direct Monitor** so it is **off** (light out). Left on, the loop squeals.
3. Plug cable end A into **Line Output L** on the back.
4. Plug cable end B into **Input 2** on the front. That is the small 1/4" jack, not the big
   XLR socket of Input 1.
5. Press **INST** so it is **off** (light out).
6. Turn the **Input 2 gain** knob all the way down (fully left).

During the test the ring around the Input 2 gain knob should stay green. If it goes red, turn
that knob down further.

The commands below record from Input 2 with `--input-port 1` (inputs are counted from 0).

No cable, or you'd rather skip the audio part? Do steps 3 to 5, then only the MIDI check at the
end of step 6. It needs no cable at all.

## 3. Check the guest sees both devices

Open **Konsole** in the VM and run:

```
cat /proc/asound/cards
amidi -l
```

Expect a line containing `Scarlett Solo` in the first list and a line containing `MiniLab` in
the second. If either is missing, check **Devices > USB** in the VM window.

## 4. Get the spike and its test signals

This builds the spike from the `claude/d04-maolan-spike` branch inside the VM. The first build
compiles Maolan from source, so it takes a while; later runs reuse it.

```
nix build github:ethanrxla/XYN.OS/claude/d04-maolan-spike#maolan-spike --out-link ~/spike
nix build github:ethanrxla/XYN.OS/claude/d04-maolan-spike#fixtures --out-link ~/fixtures
```

The test signals are generated tones and impulses from `tests/fixtures`; none of your own audio
is used.

## 5. Hand the Solo to Maolan

Maolan's ALSA backend opens the Solo directly, so stop PipeWire for this session. Desktop sound
in the VM stops until step 8.

```
systemctl --user stop pipewire.socket pipewire-pulse.socket pipewire.service pipewire-pulse.service wireplumber.service
```

## 6. Run the checks

Paste this block as is. It finds the Solo's card name and the MiniLab's MIDI node itself.

```
S=~/spike/bin/xyn-maolan-spike
F=~/fixtures/sine-1k-18dbfs-5s.wav
CARD=$(awk -F'[][]' '/Scarlett|Solo/ { gsub(/ /, "", $2); print $2; exit }' /proc/asound/cards)
MIDI=$(amidi -l | awk '/MiniLab/ { split($2, a, /[:,]/); print "/dev/snd/midiC" a[2] "D" a[3]; exit }')
echo "Solo: hw:$CARD  MiniLab: $MIDI"
D="--device hw:$CARD --input-device hw:$CARD --input-port 1"
mkdir -p ~/hw
for p in 1024 256; do
  $S impulse-record --out ~/hw/impulse-$p --fixture $F $D --period $p 2> ~/hw/impulse-$p.log
  $S play-record    --out ~/hw/record-$p  --fixture $F $D --period $p 2> ~/hw/record-$p.log
  $S latency        --out ~/hw/latency-$p --fixture $F $D --period $p 2> ~/hw/latency-$p.log
done
```

If the `echo` line shows an empty name, paste the output of step 3 back instead and stop here.

Then the MIDI check. It needs you at the MiniLab:

```
$S midi-record --out ~/hw/midi --fixture $F --device hw:$CARD --midi $MIDI --notes 8 --seconds 20
```

When `>>> RECORDING` appears, play **exactly 8 separate notes** on the keys within 20 seconds,
one at a time, then wait for `>>> stopped`. Pads, knobs and the mod strip are fine to leave
alone; extra or missed key presses fail the check, so just run it again.

## 7. Send back the results

```
for f in ~/hw/*/evidence.jsonl; do echo "== $f"; cat "$f"; done > ~/hw/results.txt
tar czf ~/hw-evidence.tgz -C ~/hw .
wc -c ~/hw/results.txt
```

Paste `~/hw/results.txt` into the chat (select all in Konsole and copy), or, if you set up the
SSH port forward in runbook step 3, copy the archive to Windows from PowerShell:

```
scp -P 2222 developer@127.0.0.1:hw-evidence.tgz .
```

## 8. Put things back

```
systemctl --user start pipewire.socket pipewire-pulse.socket wireplumber.service
```

In the VM window, **Devices > USB**, untick the Solo and MiniLab to give them back to Windows (or
just shut the VM down). The USB filters from step 1 attach them again on the next boot; remove
them in **Settings > USB** if you'd rather attach by hand.

## Reading the results

- `midi.record_from_controller` pass means Maolan opened the MiniLab, armed a MIDI track and
  wrote a take with 8 note-ons and 8 note-offs. For a live player it checks counts only;
  `summary.note_on_pitches` lists the notes it recorded (60 is middle C), so check they match
  what you played.
- `record.alignment_vm` reports `timeline_offset_frames`: how far the recorded impulse lands
  from where it was played. On the snd-aloop VM run this was minus half a period; on hardware it
  also includes the Solo's converter and USB delay plus VirtualBox's own. A pass needs Maolan to
  compensate for all of it, which stock 0.4.29 does not attempt.
- `record.loopback_take` (from `play-record`) also requires the recorded level to match the
  played one within 1 dB. With an analog loop and the gain knob in between that is not expected,
  so this check will likely say fail on level alone. Read `report.dropouts`, `missing_frames`,
  `report.tone_purity` and `xruns` in its `actual` field instead: empty, 0 or near it, above 0.95,
  and 0 mean the take itself is clean.
- `latency.round_trip_vm` resolving would be the first time Maolan's MTDM has worked here; in
  the snd-aloop VM runs it never did.
