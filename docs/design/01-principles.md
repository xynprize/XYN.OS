# 01 — Principles

## Who this is for

A trap and hip-hop producer who thinks in patterns: 808s, hi-hat rolls, a melody loop, a vocal. The screen should feel like a studio at night: dark, dense, quiet, with a few bright things that matter. And it should be fun to touch. The founder's words for the channel rack are "a video game like feel": every control looks like something you press, and tells you it has been pressed.

## What we take from each reference

Workflow and working habits only. See the imitation rule in the [README](README.md#rules-that-come-from-agentsmd).

| Reference | Weight | What XynOS borrows | What it leaves behind |
|---|---|---|---|
| FL Studio 12 | **Lead** | The channel rack and its step grid; patterns painted onto a playlist from a picker; the piano roll as the main composing tool; one tool palette (draw, paint, delete, mute, slip, slice, select, zoom, audition) shared by playlist and piano roll; a light for mute on every row; an always-open browser; a hint line; floating, dockable windows; slim mixer strips with the insert rack for the selected strip beside them. From its look: grey tool windows over a darker blue-grey arrangement, grid lines darker than the lanes, narrow bold labels, track tags filled with the track colour, matte bevelled buttons | Separate channel, playlist-track and mixer-track identities ([03 DAW](../03-daw.md) keeps one track); its artwork, icons, typeface and exact colours |
| Pro Tools | Second | Meters you can trust, with numeric peaks and a latched clip light; visible routing; a console view with inserts on every strip for mixing and tracking; record arm that is impossible to miss | Two rigid windows; modal tools as the only way to work |
| REAPER | Supporting | One universal track type; everything dockable and remappable; themes driven by plain files | The unstyled default look |
| Ableton Live | Supporting | Clip colour as the main organising tool; Session grid; vector text, meters and icons that scale to any DPI | Tiny low-contrast text; a fully flat look |

## Rules

1. **Sound first, chrome last.** The brightest things on screen are audio facts: lit steps, notes, clips, meters, the playhead. Panels, borders and labels stay quiet.
2. **One project, many views.** Rack, playlist, piano roll and mixer show the same tracks with the same number, colour and name, in the same order ([08](08-tracks.md)). Muting Perc dims it in all of them at once.
3. **Controls are things you press.** A step button is a rounded cap sitting in a dark socket. A channel button has a light top edge and a dark lip. A fader cap has ridges for a finger. A value sits in a sunk display. Pressing moves the cap down one pixel and darkens it; releasing brings it back. This is the "video game feel", and it is the reason those parts are rendered as objects.
4. **Matte, not glossy.** Soft bevels and soft shadows, as in FL Studio 12. Nothing glows except the small lights, and nothing is chrome.
5. **Hardware sits on the arrangement.** The top bar, channel rack and mixer have a lighter grey body. The playlist and piano roll are the darker blue-grey underneath. You can tell a tool window from the arrangement without reading a title.
6. **Amber is "active", violet is "selected".** Amber marks the thing in use: the current tool, the playhead, a knob's value, a fader's fill, the open tab. Violet marks what you picked: a channel, a strip, clips, notes, the loop range, keyboard focus.
7. **A light means on.** Every channel, playlist track and mixer strip has one small light. Lit green is on, unlit is muted, yellow with a ring is solo. Click toggles, right-click solos. There is no separate mute button anywhere.
8. **Steps are pale, not neon.** Lit steps are silver and gold on slate and bronze groups of four. The rack should read as a list of instruments with a rhythm beside each, not as a light show.
9. **Never colour alone.** Lit against unlit, a ring for solo, a glyph for record, a lit slot on a lit step, numeric peaks beside meters, note names on notes.
10. **Tools are the same everywhere.** The nine tools, their order, their icons and their letters are identical in the playlist and the piano roll. Right-click deletes in both.
11. **Everything on the grid.** 4 px spacing grid, fixed row heights, fixed step and strip widths.
12. **Names are narrow and bold; numbers are monospaced and stay put.** Names on buttons, tags and strips use the label face so "Counter melody" fits a 140 px button. Time, tempo, dB and percentages use tabular figures so they do not jitter.
13. **Dense but legible.** 13 px body text, 12 px names, 11 px hints, 10 px only for scale marks. Primary text contrast is 7:1 or better on every surface, the grey tool windows included; the generator enforces it.
14. **Every pointer action has a keyboard path** and a visible 2 px violet focus ring.
15. **Honest state.** Transport, record and meters reflect engine events, not button presses. A pending action shows as pending, an error as red with text.
16. **Motion only where it informs.** A press moves the cap at once. Meters, playhead and steps update instantly. Panels may ease for 160 ms. Nothing pulses for decoration.
17. **Rendered where it shows, vector where it must stay sharp.** Objects are rendered in Blender: step buttons, fader caps, knob bodies, lights, piano keys, transport buttons. Text, icons, meters, value arcs, knob pointers, grids, clips and notes are vector. Every rendered part also has a vector drawing built from the same tokens, used when a sprite is missing and in the terminal view.

## Vocabulary

| Word | Meaning |
|---|---|
| Seed | Anything you drag out of the browser: a sample, a loop, a preset, a pattern, a Recall capture |
| Channel rack | The list of instruments with a step grid or note preview per row |
| Playlist | The arrangement: patterns, audio and automation placed on tracks over time |
| Picker | The list at the left of the playlist that holds what you can paint: patterns, audio, automation |
| Strip | One mixer channel. The same object as the track, per [03 DAW](../03-daw.md) |
| Light | The small round on/off indicator on a channel, track or strip |
| Tool window | The channel rack, the mixer and the top bar: the grey "hardware" surfaces |
| Well, display | A sunken, darker area that holds a value: meter trough, fader slot, number field, the tempo and position readouts |
| Bay | A sunk group of buttons in the top bar |
| Socket | The dark seat under a step button that gives it its outline |
| Sprite | One Blender-rendered picture of a control or of all its states, in `design/assets/skin` |
