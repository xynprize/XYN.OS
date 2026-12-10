// Helpers shared by the static previews. No framework, no network. Icons are original line drawings.
const TRACK = ["red","orange","amber","lime","green","teal","cyan","sky","blue","violet","magenta","pink"];
const v = (name) => `var(--xyn-${name})`;
const tc = (name, dim) => v(`color-track-${name}${dim ? "-dim" : ""}`);
// class="skin" on the body (or on one window) switches the Blender-rendered parts on; see preview.css.
// A page that mixes both sets SKIN itself before building each part.
let SKIN = document.body.classList.contains("skin");
const tok = (name) => parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--xyn-" + name));

const ICON = {
  draw: "M3 13l1-3 7-7 2 2-7 7-3 1z M10 4l2 2",
  paint: "M10 2l4 4-5 5-4-4z M5.5 8.5C3.5 8.5 2.5 10.5 2.5 13.5c3 0 5-1 5-3",
  erase: "M8 2a6 6 0 100 12A6 6 0 008 2z M4 12l8-8",
  mute: "M2 6h3l3-3v10l-3-3H2z M11 6l3 4 M14 6l-3 4",
  slip: "M2 8h12 M5 5L2 8l3 3 M11 5l3 3-3 3",
  slice: "M2 5h12v6H2z M5 8h6",
  select: "M3 3h2 M7 3h2 M11 3h2v2 M13 7v2 M13 11v2h-2 M9 13H7 M5 13H3v-2 M3 9V7 M3 5V3",
  zoom: "M7 2a5 5 0 100 10A5 5 0 007 2z M11 11l3 3",
  audition: "M2 6h3l3-3v10l-3-3H2z M11 5c1.5 1.5 1.5 4.5 0 6",
  playlist: "M2 4h7 M6 8h8 M3 12h6",
  pianoroll: "M2 3h12v10H2z M6 3v6 M10 3v6",
  rack: "M2 6h2.5v4H2z M5.5 6H8v4H5.5z M9 6h2.5v4H9z M12.5 6H15v4h-2.5z",
  mixer: "M4 2v12 M8 2v12 M12 2v12 M2.5 10h3 M6.5 5h3 M10.5 8h3",
  browser: "M2 4h4l1.5 2H14v7H2z",
  folder: "M2 4h4l1.5 2H14v7H2z",
  wave: "M2 8h.5 M4.5 6v4 M7 3.5v9 M9.5 6v4 M12 4.5v7 M14 8h.5",
  plug: "M6 2v4 M10 2v4 M4 6h8v3a4 4 0 01-8 0z M8 13v2",
  pattern: "M2 4h3v3H2z M6.5 4h3v3h-3z M11 4h3v3h-3z M2 9h3v3H2z M6.5 9h3v3h-3z M11 9h3v3h-3z",
  metro: "M5 14L7 2h2l2 12z M8 10l4-6",
  loop: "M5 5h6a3 3 0 010 6H5a3 3 0 010-6z M7 3L5 5l2 2",
  magnet: "M4 3v5a4 4 0 008 0V3h-3v5a1 1 0 01-2 0V3z",
  plus: "M8 3v10 M3 8h10",
  play: "M5 3l8 5-8 5z",
  stop: "M4 4h8v8H4z",
  rec: "M8 3a5 5 0 100 10A5 5 0 008 3z",
  clock: "M8 2a6 6 0 100 12A6 6 0 008 2z M8 5v3l2 2",
  graph: "M2 13V9 M5 13V5 M8 13V8 M11 13V3 M14 13V7",
  wait: "M4 2h8l-4 6 4 6H4l4-6z",
  overdub: "M8 3l6 3-6 3-6-3z M2 9.5l6 3 6-3",
  menu: "M6 4l5 4-5 4z",
  panel: "M2 3h12v10H2z M10 3v10",
  up: "M8 4l5 8H3z",
  phase: "M8 4a4 4 0 100 8a4 4 0 000-8z M3.5 13.5l9-11",
  swap: "M2.5 5.5h10 M10 3l2.5 2.5L10 8 M13.5 10.5h-10 M6 8l-2.5 2.5L6 13",
};
const FILLED = new Set(["play", "stop", "rec", "rack", "menu", "up"]);
function icon(name, size = 16) { return `<svg class="ico" viewBox="0 0 16 16" style="width:${size}px;height:${size}px${FILLED.has(name) ? ";fill:currentColor;stroke:none" : ""}"><path d="${ICON[name]}"/></svg>`; }

// The nine editing tools, shared by the playlist and the piano roll. Letter = proposed shortcut.
const TOOLS = [["draw", "Draw", "P"], ["paint", "Paint", "B"], ["erase", "Delete", "D"], ["mute", "Mute", "T"], ["slip", "Slip", "S"], ["slice", "Slice", "C"], ["select", "Select", "E"], ["zoom", "Zoom", "Z"], ["audition", "Audition", "Y"]];
function tools(active) { return `<span class="tools">${TOOLS.map(([id]) => `<span class="tool${id === active ? " on" : ""}">${icon(id)}</span>`).join("")}</span>`; }

function polar(cx, cy, r, deg) { const a = (deg - 90) * Math.PI / 180; return [cx + r * Math.cos(a), cy + r * Math.sin(a)]; }
function arc(cx, cy, r, a0, a1) { const [x0, y0] = polar(cx, cy, r, a0), [x1, y1] = polar(cx, cy, r, a1); return `M${x0} ${y0}A${r} ${r} 0 ${Math.abs(a1 - a0) > 180 ? 1 : 0} ${a1 > a0 ? 1 : 0} ${x1} ${y1}`; }
// Vector knob: 270 degree sweep. bipolar=true draws the arc from 12 o'clock (pan, detune).
function knob(size, value, label, opts = {}) {
  const c = size / 2, sw = Math.max(1.5, size / 12), r = c - sw / 2 - 0.5, body = r - sw - (size < 20 ? 0.5 : 1);
  const ang = -135 + 270 * value, from = opts.bipolar ? 0 : -135;
  const skin = SKIN && size >= 24; // below 24 px a rendered body is only a blur, so the tiny knobs stay vector
  const [px, py] = polar(c, c, skin ? size * 0.23 : body - 1.5, ang), [qx, qy] = polar(c, c, skin ? size * 0.07 : body * 0.3, ang);
  const col = opts.color || v("color-accent-base");
  const val = Math.abs(ang - from) < 0.5 ? "" : `<path d="${arc(c, c, r, Math.min(from, ang), Math.max(from, ang))}" stroke="${col}" stroke-width="${sw}" fill="none" stroke-linecap="round"/>`;
  return `<span class="knob${opts.cls ? " " + opts.cls : ""}"><svg width="${size}" height="${size}">
    <path d="${arc(c, c, r, -135, 135)}" stroke="${v("color-bg-well")}" stroke-width="${sw}" fill="none" stroke-linecap="round"/>${val}
    ${skin ? `<image href="../assets/skin/knob_body@3x.png" width="${size}" height="${size}"/>` : `<circle cx="${c}" cy="${c}" r="${body}" fill="${v("color-cap-base")}" stroke="${v("color-border-strong")}"/>`}
    <line x1="${qx}" y1="${qy}" x2="${px}" y2="${py}" stroke="${v("color-text-primary")}" stroke-width="${Math.max(1.3, size / 16)}" stroke-linecap="round"/>
  </svg>${label ? `<span class="micro" style="font-size:9px">${label}</span>` : ""}${opts.readout ? `<span class="mono" style="font-size:10px">${opts.readout}</span>` : ""}</span>`;
}
// pattern: "x" lit, "o" soft (low velocity), "." off. Groups of four alternate between the A and B tints.
function steps(pattern) {
  let h = '<span class="steps">';
  for (let g = 0; g < pattern.length / 4; g++) {
    h += '<span class="g">';
    for (let i = g * 4; i < g * 4 + 4; i++) h += `<i class="step${g % 2 ? " b" : ""}${pattern[i] === "x" ? " on" : pattern[i] === "o" ? " soft" : ""}"></i>`;
    h += "</span>";
  }
  return h + "</span>";
}
// The mute light. Lit = on, hollow = muted ("m"), yellow with a ring = solo ("s").
function led(flags = "") { return `<span class="led${flags.includes("s") ? " solo" : flags.includes("m") ? "" : " on"}"></span>`; }
const STEPS_WIDTH = 16 * tok("size-step-width") + 12 * tok("size-step-gap") + 3 * tok("size-step-group-gap");
function meter(level, peak, h) { return `<div class="meter" style="height:${h}px;--lo:${h * 0.8}px;--hi:${h * 0.95}px"><i style="height:${level * 100}%"></i><b style="bottom:${peak * 100}%"></b></div>`; }
function fader(pos) { return `<div class="fader"><u style="height:${pos * 100}%"></u><s style="top:${(1 - pos) * 100}%"></s></div>`; }
const db = (pos) => pos <= 0 ? "-∞" : (pos > 0.75 ? "+" : "") + ((pos - 0.75) * 24).toFixed(1);

// ---- One demo project, shared by the playlist, the channel rack and the mixer, so that the three agree. ----
// A track is one thing with three views: a playlist row, a rack row (if it has an instrument) and a mixer strip.
// num is its display number, the same everywhere: 1, 2, 3 for instrument and audio tracks, B for buses,
// R for returns, M for the master. up = the bus it feeds, which is also its folder in the playlist.
// fx: [name, bypassed]. sends: [return, dB]. flags: m muted, x selected, r record armed, i input monitor on,
// p phase inverted, w left and right swapped, b every effect switched off by the strip's effects key.
// sep: stereo separation, -1 (twice as wide) through 0 (as it is) to 1 (merged to mono).
const TRACKS = [
  { num: "B1", name: "Drums", color: "red", kind: "bus", fx: [["Compressor"]], pos: .7, lv: .72 },
  { num: "1", name: "Kick", color: "red", kind: "inst", up: "B1", src: "Sampler", fx: [["EQ"]], sep: 1, pos: .72, lv: .7 },
  { num: "2", name: "Clap", color: "orange", kind: "inst", up: "B1", src: "Sampler", fx: [], pos: .66, lv: .5 },
  { num: "3", name: "Hat", color: "amber", kind: "inst", up: "B1", src: "Sampler", fx: [["EQ", 1]], sep: -.3, pos: .58, lv: .42 },
  { num: "4", name: "Open hat", color: "amber", kind: "inst", up: "B1", src: "Sampler", fx: [], pos: .55, lv: .2 },
  { num: "5", name: "Snare", color: "orange", kind: "inst", up: "B1", src: "Sampler", fx: [], pos: .64, lv: .48 },
  { num: "6", name: "Perc", color: "lime", kind: "inst", up: "B1", src: "Sampler", fx: [], flags: "m", pos: .5, lv: 0 },
  { num: "7", name: "808", color: "teal", kind: "inst", src: "Sampler", fx: [["Saturator"], ["EQ"], ["Compressor"], ["Limiter"]], flags: "xp", sep: 1, pos: .78, lv: .82 },
  { num: "8", name: "Counter", color: "blue", kind: "inst", src: "Synth", fx: [["Chorus"]], sends: [["R1", -12], ["R2", -18]], sep: -.2, pos: .52, lv: .4 },
  { num: "9", name: "Melody", color: "violet", kind: "audio", src: "In 1-2", fx: [["EQ"], ["Tape"]], sends: [["R1", -9]], flags: "b", sep: -.4, pos: .6, lv: .55 },
  { num: "10", name: "Vox", color: "pink", kind: "audio", src: "In 1", fx: [["De-esser"], ["Compressor"], ["EQ"]], sends: [["R1", -10], ["R2", -14]], flags: "r", pos: .62, lv: .35 },
  { num: "11", name: "FX", color: "sky", kind: "audio", src: "In 1-2", fx: [], flags: "w", pos: .5, lv: .15 },
  { num: "R1", name: "Reverb", color: "violet", kind: "ret", fx: [["Plate reverb"]], sep: -.5, pos: .5, lv: .3 },
  { num: "R2", name: "Delay", color: "blue", kind: "ret", fx: [["Tape delay"]], pos: .45, lv: .22 },
  { num: "M", name: "Master", color: "amber", kind: "master", fx: [["Glue"], ["Limiter"]], pos: .75, lv: .8 },
];
const trk = (num) => TRACKS.find((t) => t.num === num);
// What a track's I/O column says: where its sound comes from, and where it goes.
const source = (t) => t.src || (t.kind === "bus" ? `${TRACKS.filter((c) => c.up === t.num).length} tracks` : t.kind === "ret" ? `${TRACKS.filter((c) => (c.sends || []).some(([r]) => r === t.num)).length} sends` : "Mix");
const output = (t) => t.kind === "master" ? "Out 1-2" : t.up ? `${t.up} ${trk(t.up).name}` : "Master";

// An insert slot: a raised key with a light (lit = active, dark = bypassed) and the plug-in's name.
// state: "" active, "byp" bypassed, "pend" sent but not yet confirmed by the engine, "err" failed, "sel" selected.
// held: the track's effects key is off. The slot keeps its own state under it, so "byp" and held go together.
function slot(name, state = "", dot = false, held = false) {
  const mark = state === "err" ? `<i class="bang">!</i>` : `<span class="led${state === "byp" || state === "pend" ? "" : " on"}"></span>`;
  return `<span class="slot${state ? " " + state : ""}${held ? " held" : ""}${dot ? " dot" : ""}">${mark}${dot ? "" : `<b>${name}</b>`}${state === "pend" && !dot ? `<i class="wait">…</i>` : ""}</span>`;
}
// The socket where the next plug-in goes, and the key that stands for the part of a chain that does not fit.
// A socket with words on it ("+ Send") is for places that have no column heading to say what it adds.
const socket = (cls = "add", text = "+") => `<span class="slot ${cls}${text.length > 3 ? " txt" : ""}">${text}</span>`;
// Slots for one track: `across` to a line (two in a playlist row, one on a wide strip), `rows` down.
// dots = lights only (the mini row). add = what the free socket says. A chain that exactly fills the room shows
// every plug-in and no socket; one that is longer ends in a "+n" key. held = the track's effects key is off.
function slots(fx, rows, { dots = false, states = {}, across = 2, add = "+", held = false } = {}) {
  const room = dots ? 8 : rows * across, shown = fx.length > room ? room - 1 : fx.length;
  const keys = fx.slice(0, shown).map(([name, byp], i) => slot(name, states[i] || (byp ? "byp" : ""), dots, held));
  if (fx.length > room) keys.push(socket("more", "+" + (fx.length - shown)));
  else if (fx.length < room) keys.push(socket("add", add));
  return keys.join("");
}
// A send: the return's colour, its name and the send level. Post-fader unless marked.
function send([ret, dbv, pre], dot = false) { const r = trk(ret); return `<span class="send${dot ? " dot" : ""}" style="--c:${tc(r.color)}"><i></i>${dot ? "" : `<b>${r.name}</b>${pre ? `<em>pre</em>` : ""}<u>${dbv}</u>`}</span>`; }
const SLOT_ROWS = { mini: 1, small: 2, medium: 3, large: 5 };
// One playlist track header. cols: which columns show ("i" inserts, "s" sends, "o" I/O). size: the row height.
function trackHead(t, { cols = "is", size = "small", states = {} } = {}) {
  const f = t.flags || "", rows = SLOT_ROWS[size], mini = size === "mini", up = t.up && trk(t.up);
  const kids = TRACKS.filter((c) => c.up === t.num), lastKid = up && TRACKS.filter((c) => c.up === t.up).pop() === t;
  const source_ = t.kind === "inst" || t.kind === "audio";
  // The meter fills the tag: the row less its bottom border and the gap above and below it (.trk .lvl).
  const scale = tok(`size-track-row-${size}`) - 1 - (mini ? 6 : 8);
  const tag = `<div class="tag">${up || kids.length ? `<span class="band"></span>` : ""}
    <div class="r1">${kids.length ? `<span class="fold">▾</span>` : ""}<span class="num">${t.num}</span><span class="lbl nm">${t.name}</span>${mini ? led(f) : ""}</div>
    ${mini ? "" : `<div class="r2">${led(f)}${source_ ? `<span class="btn compact rec${f.includes("r") ? " on" : ""}">●</span><span class="btn compact mon${f.includes("i") || f.includes("r") ? " on" : ""}">${icon("audition", 10)}</span>` : ""}</div>`}
    <div class="lvl">${meter(t.lv, Math.min(1, t.lv + 0.06), scale)}${meter(t.lv * 0.93, Math.min(1, t.lv + 0.03), scale)}</div></div>`;
  const sends = t.sends || [];
  const ins = cols.includes("i") ? `<div class="col ins">${slots(t.fx, rows, { dots: mini, states, held: f.includes("b") })}</div>` : "";
  const snd = cols.includes("s") ? `<div class="col snd">${t.kind === "ret" || t.kind === "master" ? "" : sends.slice(0, mini ? 4 : rows).map((x) => send(x, mini)).join("") + (!mini && sends.length < rows ? socket() : "")}</div>` : "";
  const io = cols.includes("o") ? `<div class="col io"><span class="iof">${source(t)}</span>${mini ? "" : `<span class="iof">${output(t)}</span>`}</div>` : "";
  return `<div class="trk ${size}${f.includes("x") ? " sel" : ""}${f.includes("m") ? " off" : ""}${up ? " child" : ""}${kids.length ? " bus" : ""}${lastKid ? " last" : ""}" style="--c:${tc(t.color, 1)};--g:${tc((up || t).color)}">${tag}${ins}${snd}${io}</div>`;
}

// ---- Mixer strips. A strip is a track object from TRACKS (or one shaped like it). ----
// The key at the foot of a strip that can take a send: a bus, a return or the master. It is lit when the selected
// track plays into that strip, and has a level knob beside it when it does so through a send.
function receive(t, sel) {
  if (!sel || t === sel || !/bus|ret|master/.test(t.kind) || sel.kind === "master") return `<span class="rcv"></span>`;
  const main = (sel.up || "M") === t.num, snd = (sel.sends || []).find(([ret]) => ret === t.num);
  return `<span class="rcv"><span class="key${main || snd ? " on" : ""}">${icon("up", 8)}</span>${snd ? knob(16, Math.max(0.06, 0.75 + snd[1] / 24), "") : ""}</span>`;
}
const pan = (t) => knob(24, 0.5 + ((t.name.length * 7) % 5 - 2) * 0.07, "", { bipolar: true, color: v("color-select-base"), cls: "pan" });
// The four strip extras. Separation is a small knob under pan: from the middle, right merges the two sides towards
// mono and left pulls them apart. Invert phase and swap left and right are keys that fill amber while they change the
// sound. The effects key is the light for the whole chain: off, every plug-in of the track is held without losing its
// own bypass state.
const has = (t, flag) => (t.flags || "").includes(flag);
const sep = (t) => knob(16, 0.5 + (t.sep || 0) / 2, "", { bipolar: true, color: v("color-state-info"), cls: "sep" });
const sepText = (t) => { const x = t.sep || 0; return x === 0 ? "0%" : x >= 1 ? "Mono" : `${Math.round(Math.abs(x) * 100)}% ${x > 0 ? "merged" : "wider"}`; };
const phaseKey = (t) => `<span class="btn compact tog ph${has(t, "p") ? " on" : ""}">${icon("phase", 10)}</span>`;
const swapKey = (t) => `<span class="btn compact tog sw${has(t, "w") ? " on" : ""}">${icon("swap", 10)}</span>`;
const fxKey = (t) => `<span class="btn compact fxk${has(t, "b") ? " off" : ""}">FX</span>`;
// The stereo line of the track panel: the two keys, then how far apart the two sides are in words, and the knob.
const stereoLine = (t) => `<div class="prow st"><span class="micro">Stereo</span>${phaseKey(t)}${swapKey(t)}<span class="grow"></span><span class="mono">${sepText(t)}</span>${sep(t)}</div>`;
const zone = (t) => `<div class="zone">${fader(t.pos)}${meter(t.lv, Math.min(1, t.lv + 0.06), 120)}${meter(t.lv * 0.93, Math.min(1, t.lv + 0.03), 120)}</div>`;
const arm = (t) => t.kind === "inst" || t.kind === "audio" ? `<span class="btn compact rec${(t.flags || "").includes("r") ? " on" : ""}">●</span>` : `<span class="nokey"></span>`;
const stripClass = (t) => `${(t.flags || "").includes("x") ? " sel" : ""}${(t.flags || "").includes("m") ? " off" : ""}`;
const stripTop = (t, group) => `<div class="grp"${group ? ` style="background:${tc(group)}"` : ""}></div><div class="hd">${t.num}</div>`;
// Slim strip, the default mixer view. Top to bottom: folder band, number, colour, name, light, pan, separation,
// phase and swap, fader and meters, level, arm and effects, receive. sel = the selected track; group = the colour of
// the folder this strip is in. Where a strip plays to is not written on it: the band, the lit receive key, the wide
// strip and the panel say it.
function strip(t, { sel = null, group = "" } = {}) {
  return `<div class="strip${stripClass(t)}">${stripTop(t, group)}<div class="cap" style="background:${t.color ? tc(t.color) : v("color-bg-hover")}"></div>
    <div class="plate">${t.name}</div>${led(t.flags)}${pan(t)}${sep(t)}<div class="keyrow">${phaseKey(t)}${swapKey(t)}</div>
    ${zone(t)}<span class="val">${db(t.pos)}</span><div class="keyrow">${arm(t)}${fxKey(t)}</div>${receive(t, sel)}</div>`;
}
// Wide strip, the console view: the track's inserts and sends are on the strip, as the same keys the playlist uses.
function wideStrip(t, { sel = null, group = "" } = {}) {
  const sends = t.sends || [], bus = t.kind === "ret" || t.kind === "master";
  return `<div class="strip wide${stripClass(t)}">${stripTop(t, group)}<div class="cap" style="background:${tc(t.color)}"></div>
    <div class="chain ins">${slots(t.fx, 4, { across: 1, add: "+ Plug-in", held: has(t, "b") })}</div>
    <div class="chain snd">${bus ? "" : sends.slice(0, 2).map((x) => send(x)).join("") + (sends.length < 2 ? socket("add", "+ Send") : "")}</div>
    <div class="knobrow"><span class="cell">${led(t.flags)}</span>${pan(t)}${sep(t)}</div>
    <div class="keyrow">${arm(t)}${fxKey(t)}<span class="grow"></span>${phaseKey(t)}${swapKey(t)}</div>${zone(t)}<span class="val">${db(t.pos)}</span>
    <span class="iof">${output(t)}</span>${receive(t, sel)}<div class="nm" style="background:${tc(t.color)}">${t.name}</div></div>`;
}
// The first column of the left dock: a large meter for the selected strip, beside the scale that every meter in the
// row shares (0 dBFS at the top, 60 dB down at the foot), its peak under it and the meter tap above it.
function selMeter(sel) {
  const peak = Math.min(1, sel.lv + 0.06), marks = [[0, 1], [6, .9], [12, .8], [24, .6], [36, .4], [48, .2]];
  return `<div class="strip scale"><div class="grp"></div><div class="hd">dB</div><div class="cap" style="background:${tc(sel.color)}"></div>
    <div class="plate">${sel.num} · ${sel.name}</div><div class="tap"><span class="micro">Tap</span><span class="out">POST</span></div>
    <div class="zone"><div class="ticks">${marks.map(([n, at]) => `<i style="top:${(1 - at) * 100}%">${n}</i>`).join("")}</div>${meter(sel.lv, peak, 120)}${meter(sel.lv * 0.93, Math.min(1, sel.lv + 0.03), 120)}</div>
    <span class="val">${sel.lv <= 0 ? "-∞" : ((peak - 1) * 60).toFixed(1)}</span><span class="micro">Peak</span></div>`;
}
// Deterministic fake waveform for previews.
function wave(seed, n, col, decay = 15) { let p = "", s = seed; for (let i = 0; i < n; i++) { s = (s * 9301 + 49297) % 233280; const a = (s / 233280) * Math.exp(-(i % decay) / (decay / 2.5)) * 46 + 2; p += `M${i * 2 + 1} ${50 - a}V${50 + a}`; } return `<svg viewBox="0 0 ${n * 2} 100" preserveAspectRatio="none" style="display:block;width:100%;height:100%"><path d="${p}" stroke="${col}" stroke-width="1.4"/></svg>`; }
// Tiny note preview: notes = [[start16th, length16th, row 0..7], ...] over `len` sixteenths.
function miniRoll(notes, len, col) { return `<svg viewBox="0 0 ${len * 4} 16" preserveAspectRatio="none" style="display:block;width:100%;height:100%">${notes.map(([s, l, r]) => `<rect x="${s * 4 + 0.3}" y="${13 - r * 1.6}" width="${l * 4 - 0.6}" height="1.8" fill="${col}"/>`).join("")}</svg>`; }
// One channel rack row. content is either a 16 character step pattern or {notes:[...]} for a note preview.
function channel(num, name, color, content, flags = "") {
  const body = typeof content === "string" ? steps(content) : `<span class="roll" style="width:${STEPS_WIDTH}px">${miniRoll(content.notes, 16, tc(color))}</span>`;
  return `<div class="ch${flags.includes("x") ? " sel" : ""}${flags.includes("m") ? " off" : ""}">${led(flags)}${knob(16, 0.5 + (num % 3 - 1) * 0.12, "", { bipolar: true, color: v("color-select-base") })}${knob(16, 0.78 - (num % 4) * 0.05, "")}<span class="num">${num}</span><span class="name lbl" style="--c:${color ? tc(color, 1) : v("color-bg-control")}">${name}</span><span class="pick"></span>${body}</div>`;
}
// What each instrument track of the demo plays in the current pattern: sixteen steps, or notes for a preview.
// The rows themselves (number, name, colour, light) come from TRACKS, so the rack cannot disagree with the playlist.
const RACK_CONTENT = {
  1: "x.....x...x.....", 2: "........x.......", 3: "x.x.x.xox.x.xxxo", 4: "..............x.", 5: "........x......o", 6: "...x......x..x..",
  7: { notes: [[0, 5, 2], [6, 2, 2], [8, 3, 5], [11, 1, 4], [12, 4, 0]] },
  8: { notes: [[0, 2, 5], [2, 2, 6], [4, 4, 4], [8, 2, 5], [10, 2, 7], [12, 4, 3]] },
};
const RACK_DEMO = Object.entries(RACK_CONTENT).map(([num, content]) => { const t = trk(num); return [+num, t.name, t.color, content, t.flags || ""]; });
// The channel rack window body: header, rows, footer. Put it inside <div class="win hw">.
function rack(rows = RACK_DEMO) {
  return `<div class="bar"><span style="display:flex;color:${v("color-text-secondary")}">${icon("menu", 14)}</span><span class="dd" style="width:92px">All</span><span style="width:4px"></span>${icon("audition", 14)}Channel rack<span class="grow"></span><span class="dim" style="font-size:12px">Swing</span><span class="slider"><u style="width:20%"></u><i style="left:20%"></i></span><span style="width:2px"></span><span class="tools"><span class="tool lit">${icon("rack")}</span><span class="tool">${icon("graph")}</span></span></div>
    <div style="padding:6px 0 4px">${rows.map((r) => channel(...r)).join("")}</div>
    <div style="height:26px;display:flex;align-items:center;gap:6px;padding:0 10px;background:${v("color-bg-raised")};border-top:1px solid ${v("color-border-strong")}"><span style="width:${tok("size-led") + 16 * 2 + 26 + 18}px"></span><span class="btn" style="height:18px;width:${tok("size-channel-button-width")}px">${icon("plus", 12)}</span><span class="grow"></span><span style="width:${STEPS_WIDTH}px;height:6px;border-radius:3px;background:${v("color-bg-well")};border:1px solid ${v("color-border-strong")}"><span style="display:block;width:38%;height:100%;border-radius:3px;background:${v("color-bg-hover")}"></span></span></div>`;
}
// The selected track's panel: the same chain the playlist row shows, as a list with room for a mix knob on each line.
// Top to bottom: input, inserts (numbered as the DSL numbers them, from 1) under the light of the strip's effects key,
// sends, the strip EQ, the stereo line (phase, swap, separation), output, latency.
function trackPanel(sel) {
  const sends = sel.kind === "ret" || sel.kind === "master" ? null : sel.sends || [], off = has(sel, "b");
  return `<div class="prow title"><span class="chip" style="background:${tc(sel.color)}"></span><b class="lbl">${sel.name}</b><span class="grow"></span><span class="micro">Track ${sel.num}</span></div>
    <div class="prow"><span class="micro k">In</span><span class="dd grow">${source(sel)}</span></div>
    <div class="phead micro fx"><span class="led${off ? "" : " on"}"></span>Inserts${off ? `<span class="grow"></span><span>All off</span>` : ""}</div>` +
    sel.fx.map(([name, byp], i) => `<div class="prow${byp ? " byp" : ""}${off ? " held" : ""}"><span class="led${byp ? "" : " on"}"></span><span class="ix">${i + 1}</span><span class="grow nm">${name}</span>${knob(16, [.8, 1, .65, 1][i % 4], "")}</div>`).join("") +
    `<div class="prow add">${socket()}<span>Plug-in or preset</span></div>` +
    (sends ? `<div class="phead micro">Sends</div>` + sends.map(([ret, dbv, pre]) => `<div class="prow"><span class="chip" style="background:${tc(trk(ret).color)}"></span><span class="ix">${ret}</span><span class="grow nm">${trk(ret).name}</span><span class="micro">${pre ? "pre" : "post"}</span><span class="mono">${dbv}</span>${knob(16, Math.max(0.06, 0.75 + dbv / 24), "")}</div>`).join("") +
      `<div class="prow add">${socket()}<span>Send</span></div>` : "") +
    `<div class="peq"><svg viewBox="0 0 180 48" preserveAspectRatio="none"><path d="M0 24H180" stroke="${v("color-grid-lane")}"/><path d="M0 27 C20 27 28 12 44 12 S70 27 96 25 S140 20 180 31" stroke="${v("color-accent-base")}" fill="none" stroke-width="1.5" vector-effect="non-scaling-stroke"/></svg><i class="accent" style="left:24.4%;top:25%"></i><i class="select" style="left:53.3%;top:52.1%"></i><i class="info" style="left:83.3%;top:51.2%"></i></div>
    ${stereoLine(sel)}
    <div class="prow"><span class="micro k">Out</span><span class="dd grow">${output(sel)}</span></div>
    <div class="prow last"><span class="micro grow">Latency</span><span class="mono">64 smp</span></div>`;
}
// The mixer window body. Left dock: the selected meter and the master. Middle: every track in playlist order, then
// the "+" that makes a new one (there are no spare strips). Right dock: the returns. Then the selected track's panel.
function mixer(tracks = TRACKS) {
  const sel = tracks.find((t) => (t.flags || "").includes("x")) || tracks[0];
  const group = (t) => t.up ? trk(t.up).color : tracks.some((c) => c.up === t.num) ? t.color : "";
  const dock = (...kinds) => tracks.filter((t) => kinds.includes(t.kind)).map((t) => strip(t, { sel, group: group(t) })).join("");
  const gap = `<div class="dockgap"></div>`;
  const strips = selMeter(sel) + dock("master") + gap + dock("bus", "inst", "audio") +
    `<div class="strip add"><div class="grp"></div><div class="hd"></div><span class="btn sq">${icon("plus", 12)}</span></div>` + gap + dock("ret");
  return `<div class="bar">${icon("mixer", 14)}Mixer<span class="dim">· ${sel.num} ${sel.name}</span><span class="dd">Slim</span><span class="tools"><span class="tool lit" style="height:18px">${icon("panel", 14)}</span></span><span class="grow"></span><span class="hint">Light on = unmuted · right-click the light = solo</span></div>
    <div class="mx"><div class="strips">${strips}</div><div class="panel">${trackPanel(sel)}</div></div>`;
}
