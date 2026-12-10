// Checks that the mockups agree with themselves. Usage: node design/preview/check.js
// It reads the rendered pages, not the data they were built from. A track has to carry the same number, name,
// colour, light, selection and arm state in the playlist, the channel rack and the mixer, in the same order;
// the selected track's plug-ins and sends have to be the same list wherever they are shown; and the floating
// windows must not hide a track row or run off the 1920 x 1080 frame. The tracks close-up and the component sheet
// are read too, because the wide strip is only drawn there. On all four pages a level meter has to turn yellow and
// amber where its scale says, however high its bar stands. A strip's four extras (invert phase, swap left and right,
// separation, the effects key) have to say the same thing on the strip, on the wide strip and in the panel, a track
// with its effects off has to show its plug-ins held wherever they are listed, and every strip has to have its parts
// in the same places, on whole pixels, on every page. A small key or an EQ handle that is drawn from a sprite sheet
// has to paint the cell of that sheet which its state and its size name. Exits 1 if anything fails.
const { chromium } = require("playwright");
const fs = require("fs");
const path = require("path");
const { pathToFileURL } = require("url");

// Runs in the page. `root` is the element that holds one mixer window (or the whole document).
function read(rootSelector) {
  const root = rootSelector ? document.querySelector(rootSelector) : document;
  const hue = (el) => el ? ((el.getAttribute("style") || "").match(/track-([a-z]+)/) || [])[1] || "" : "";
  const text = (el) => el ? el.textContent.trim() : "";
  const box = (el) => { const r = el.getBoundingClientRect(); return { left: r.left, top: r.top, right: r.right, bottom: r.bottom }; };
  // Where a knob points, read from the pointer the page draws: 0 at seven o'clock, 0.5 at noon, 1 at five o'clock.
  const turn = (el) => { const l = el && el.querySelector("line"); if (!l) return null; const a = (n) => +l.getAttribute(n);
    return (Math.atan2(a("x2") - a("x1"), a("y1") - a("y2")) * 180 / Math.PI + 135) / 270; };
  // The four extras as one part of the page shows them: phase, swap, effects off, and where the separation knob points.
  const extras = (el) => el ? { phase: !!el.querySelector(".ph.on"), swap: !!el.querySelector(".sw.on"), sep: turn(el.querySelector(".knob.sep")) } : null;
  const rows = [...document.querySelectorAll("#heads .trk")].map((el) => ({
    num: text(el.querySelector(".num")), name: text(el.querySelector(".nm")), hue: hue(el), on: !!el.querySelector(".tag .led.on"),
    sel: el.classList.contains("sel"), armed: !!el.querySelector(".tag .rec.on"), bottom: box(el).bottom,
    fx: [...el.querySelectorAll(".ins .slot b")].map(text), more: !!el.querySelector(".ins .slot.more"),
    plugs: el.querySelectorAll(".ins .slot:not(.add):not(.more)").length, held: el.querySelectorAll(".ins .slot.held").length,
    sends: [...el.querySelectorAll(".snd .send")].map((s) => `${text(s.querySelector("b"))} ${text(s.querySelector("u"))}`),
    cut: [...el.querySelectorAll(".slot b, .send b")].filter((b) => b.scrollWidth > b.clientWidth).map(text) }));
  // A slim strip has its name on an upright plate; a wide strip has it on the plate at its foot and its light beside pan.
  const strips = [...root.querySelectorAll(".strip:not(.scale):not(.add)")].map((el) => ({
    num: text(el.querySelector(".hd")), name: text(el.querySelector(".plate, .nm")), hue: hue(el.querySelector(".cap")),
    on: [...el.querySelectorAll(".led.on")].some((l) => !l.closest(".slot")), sel: el.classList.contains("sel"), armed: !!el.querySelector(".rec.on"),
    cut: !!el.querySelector(".plate") && el.querySelector(".plate").scrollHeight > el.querySelector(".plate").clientHeight + 1,
    lit: !!el.querySelector(".rcv .key.on"), knob: !!el.querySelector(".rcv .knob"),
    whole: ["ph", "sw", "fxk"].every((k) => el.querySelectorAll(".keyrow ." + k).length === 1) && el.querySelectorAll(".knob.sep").length === 1,
    fxOff: !!el.querySelector(".keyrow .fxk.off"), ...extras(el) }));
  const chans = [...document.querySelectorAll("#rack .ch")].map((el) => ({
    num: text(el.querySelector(".num")), name: text(el.querySelector(".name")), hue: hue(el.querySelector(".name")),
    on: !!el.querySelector(".led.on"), sel: el.classList.contains("sel") }));
  const lines = [...root.querySelectorAll(".panel .prow")], stereo = root.querySelector(".panel .prow.st"), light = root.querySelector(".panel .phead .led");
  const panel = {
    title: text(root.querySelector(".bar .dim")),
    // The stereo line and the light on the INSERTS heading; says = the separation readout; held = insert lines struck through.
    ...extras(stereo), says: stereo ? text(stereo.querySelector(".mono")) : "", fxOff: light ? !light.classList.contains("on") : null,
    held: lines.filter((l) => l.querySelector(".led") && l.classList.contains("held")).length,
    fx: lines.filter((l) => l.querySelector(".led")).map((l) => text(l.querySelector(".nm"))),
    sends: lines.filter((l) => l.querySelector(".chip") && l.querySelector(".ix")).map((l) => `${text(l.querySelector(".nm"))} ${text(l.querySelector(".mono"))}`) };
  const fits = (id) => { const el = document.getElementById(id); return !el || el.scrollWidth <= el.clientWidth; };
  const win = (id) => document.getElementById(id) ? box(document.getElementById(id)) : null;
  return { rows, strips, chans, panel, rack: win("rack"), mixer: win("mixer"), work: win("work"),
    bars: { transport: fits("transport"), menu: fits("menu"), playlistBar: !document.querySelector("#playlist .bar") || document.querySelector("#playlist .bar").scrollWidth <= document.querySelector("#playlist .bar").clientWidth } };
}

// Runs in the page. Every slot, send, panel line or strip name that does not fit its box.
function cutNames() {
  const text = (el) => el.textContent.trim();
  const wide = [...document.querySelectorAll(".slot b, .send b, .prow .nm, .strip.wide .nm")].filter((el) => el.scrollWidth > el.clientWidth);
  const tall = [...document.querySelectorAll(".strip .plate")].filter((el) => el.scrollHeight > el.clientHeight + 1);
  const lines = [...document.querySelectorAll(".prow")].filter((el) => el.scrollWidth > el.clientWidth);
  return [...wide, ...tall, ...lines].map(text);
}

// Runs in the page. The sizes a slim strip, a wide strip and the track panel are drawn at here.
function partSizes() {
  const sizes = (sel) => [...new Set([...document.querySelectorAll(sel)].map((el) => { const r = el.getBoundingClientRect(); return `${r.width}x${r.height}`; }))];
  return { slim: sizes(".strip:not(.wide):not(.add)"), wide: sizes(".strip.wide"), panel: sizes(".panel") };
}

// Runs in the page. The plug-ins of track 7 as the tracks close-up lists them: playlist row, wide strip, panel.
function oneTrack() {
  const names = (sel) => [...document.querySelectorAll(sel)].map((el) => el.textContent.trim());
  return { row: names("#v1 .ins .slot b"), wide: names("#v4 .chain.ins .slot b"),
    panel: [...document.querySelectorAll("#v5 .prow")].filter((l) => l.querySelector(".led")).map((l) => l.querySelector(".nm").textContent.trim()) };
}

// Runs in the page. Every wide strip: its number, whether its effects key is off, and how many of its plug-in slots
// are drawn held. The wide strip is the one place outside the playlist that shows a track's plug-ins as slots.
function wideStrips() {
  return [...document.querySelectorAll(".strip.wide")].map((el) => ({ num: el.querySelector(".hd").textContent.trim(), fxOff: !!el.querySelector(".fxk.off"),
    plugs: el.querySelectorAll(".chain.ins .slot:not(.add):not(.more)").length, held: el.querySelectorAll(".chain.ins .slot.held").length }));
}

// Runs in the page. Every stereo line (the track panel's, and the sample on the component sheet): what its separation
// readout says, and where its knob points, read from the pointer the page draws.
function stereoLines() {
  return [...document.querySelectorAll(".prow.st")].map((el) => { const l = el.querySelector(".knob.sep line"), a = (n) => +l.getAttribute(n);
    return { says: el.querySelector(".mono").textContent.trim(), at: (Math.atan2(a("x2") - a("x1"), a("y1") - a("y2")) * 180 / Math.PI + 135) / 270 }; });
}

// Runs in the page. For every slim and wide strip: where each of its fixed parts is, measured from the strip's own
// corner, as a list of "name x y width height". A strip that cannot be armed keeps the arm key's place, so every strip
// of a kind should give the same list. The receive row is left out sideways, because what it holds depends on routing.
// `loose` lists every box in a strip or in the track panel that does not start and end on a whole pixel, and `bars`
// every width a strip's meter bar is drawn at.
function stripParts() {
  const kinds = { slim: ".strip:not(.scale):not(.wide):not(.add)", wide: ".strip.wide" };
  const fixed = ".grp, .hd, .cap, .plate, .led, .knob.pan svg, .knob.sep svg, .knobrow, .keyrow, .keyrow > :not(.grow), .zone, .fader, .meter, .rcv";
  const drawn = ".led, .knob svg, .btn, .nokey, .key, .slot, .send, .iof, .dd, .chip, .zone, .fader, .meter, .peq, .prow, .phead";
  const round = (n) => Math.round(n * 100) / 100, state = ["on", "off", "solo", "compact", "tog", "btn"];
  const name = (el) => el.closest(".knob") ? el.closest(".knob").className.replace("knob", "").trim() : el.matches(".rec, .nokey") ? "arm"
    : String(el.className).split(" ").filter((c) => !state.includes(c)).join(".");
  const strips = [], loose = [], bars = new Set();
  const measure = (root, kind) => {
    const at = root.getBoundingClientRect();
    if (!Number.isInteger(round(at.left)) || !Number.isInteger(round(at.top))) loose.push(`${kind} at ${round(at.left)}, ${round(at.top)}`);
    for (const el of root.querySelectorAll(drawn)) {
      const r = el.getBoundingClientRect(), g = [r.left - at.left, r.top - at.top, r.width, r.height].map(round);
      if (g.some((n) => !Number.isInteger(n))) loose.push(`${kind} ${String(el.className.baseVal ?? el.className) || el.tagName} ${g.join(" ")}`);
    }
    return at;
  };
  for (const [kind, sel] of Object.entries(kinds)) for (const root of document.querySelectorAll(sel)) {
    const at = measure(root, kind + " strip");
    strips.push({ kind, parts: [...root.querySelectorAll(fixed)].filter((el) => !el.closest(".slot, .send")).map((el) => {
      const r = el.getBoundingClientRect(), g = [r.left - at.left, r.top - at.top, r.width, r.height].map(round);
      return el.matches(".rcv") ? `rcv ${g[1]} ${g[3]}` : `${name(el)} ${g.join(" ")}`; }) });
    for (const bar of root.querySelectorAll(".meter")) bars.add(round(bar.getBoundingClientRect().width));
  }
  for (const root of document.querySelectorAll(".panel")) measure(root, "panel");
  return { strips, loose, bars: [...bars] };
}

// Runs in the page. Every level meter: how tall it is, how tall the space in a playlist tag it should fill is, and
// where its bar turns yellow and then amber, in pixels above the foot. That is read from the colours the browser was
// given to paint the bar with, so it is what the page draws, not what the page was built from.
function meters() {
  return [...document.querySelectorAll(".meter")].map((el) => {
    const bar = el.querySelector("i"), style = getComputedStyle(bar), image = style.backgroundImage;
    const tall = el.getBoundingClientRect().height, over = bar.getBoundingClientRect().height, tag = el.closest(".trk .lvl");
    // The colours are painted over the bar from its foot. If a page paints them some other way this cannot read it.
    const read = image.startsWith("linear-gradient(to top,") && style.backgroundSize === "auto";
    const stops = [...image.matchAll(/(rgba?\([^)]*\)) ([\d.]+)(px|%)/g)].map(([, colour, at, unit]) => ({ colour, at: unit === "%" ? at / 100 * over : +at }));
    const turns = stops.filter((stop, i) => i > 0 && stop.colour !== stops[i - 1].colour).map((stop) => stop.at);
    return { tall, turns: read ? turns : [], room: tag ? tag.clientHeight : null };
  });
}

// Runs in the page. Every small key and EQ handle that is drawn from a sprite sheet: its size, the state its classes
// give it, and what the browser was told to paint there, read from the computed style of the layer that carries the
// sprite. `wide` and `tall` are the box the sheet's cell is painted into, and `at` is how far along the sheet it is.
function sprites() {
  const painted = (el) => {
    const s = getComputedStyle(el, "::before"), r = el.getBoundingClientRect(), out = [s.left, s.top, s.right, s.bottom].map(parseFloat);
    return { sheet: (s.backgroundImage.match(/([a-z_]+)@3x\.png/) || [])[1] || "", size: r.width, square: r.width === r.height,
      wide: r.width - out[0] - out[2], tall: r.height - out[1] - out[3], even: out.every((v) => v === out[0]),
      cells: parseFloat(s.backgroundSize) / 100, at: parseFloat((s.backgroundPositionX.match(/-?[\d.]+(?=%)/) || ["NaN"])[0]) };
  };
  const state = (el) => el.matches(".rcv .key") ? (el.classList.contains("on") ? "on" : "off") : el.classList.contains("pressed") ? "down"
    : el.matches(".fxk.off") ? "off" : el.matches(".rec.on") ? "armed" : el.matches(".tog.on, .mon.on") ? "on" : "up";
  const band = (el) => ["select", "info", "off"].find((name) => el.classList.contains(name)) || "accent";
  return { keys: [...document.querySelectorAll(".skin .btn.compact, .skin .rcv .key")].map((el) => ({ state: state(el), ...painted(el) })),
    handles: [...document.querySelectorAll(".skin .peq i")].map((el) => ({ state: band(el), ...painted(el) })) };
}

(async () => {
  const browser = await chromium.launch();
  const load = async (file, width, height) => {
    const page = await browser.newPage({ viewport: { width, height } });
    await page.goto(pathToFileURL(path.join(__dirname, file + ".html")).href);
    await page.evaluate(() => document.fonts.ready);
    return page;
  };
  let failed = 0;
  const check = (name, ok, detail = "") => { if (!ok) failed++; console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail ? ": " + detail : ""}`); };
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const key = (t) => [t.num, t.name, t.hue, t.on, t.sel];

  const frame = await load("layout", 1920, 1080);
  const layout = await frame.evaluate(read, "#mixer");
  const { rows, strips, chans, panel } = layout;
  check("playlist rows have distinct numbers", new Set(rows.map((r) => r.num)).size === rows.length, `${rows.length} rows`);
  check("exactly one track is selected", rows.filter((r) => r.sel).length === 1);
  // The mixer shows the master first, then every track in playlist order, then the returns in their dock.
  const expected = [...rows.filter((r) => r.num === "M"), ...rows.filter((r) => !/^[RM]/.test(r.num)), ...rows.filter((r) => /^R/.test(r.num))];
  check("mixer strips are the playlist rows, same order", same(strips.map((s) => [...key(s), s.armed]), expected.map((r) => [...key(r), r.armed])), `${strips.length} strips`);
  const byNum = Object.fromEntries(rows.map((r) => [r.num, r]));
  check("channel rack rows are playlist rows", chans.every((c) => byNum[c.num] && same(key(c), key(byNum[c.num]))), `${chans.length} channels`);
  check("channel rack rows are in playlist order", same(chans.map((c) => c.num), rows.map((r) => r.num).filter((n) => chans.some((c) => c.num === n))));
  const sel = rows.find((r) => r.sel) || {};
  check("mixer title names the selected track", panel.title === `· ${sel.num} ${sel.name}`, panel.title);
  check("selected track: playlist inserts match the mixer panel", sel.more ? same(sel.fx, panel.fx.slice(0, sel.fx.length)) : same(sel.fx, panel.fx), panel.fx.join(", "));
  check("selected track: playlist sends match the mixer panel", same(sel.sends, panel.sends), panel.sends.join(", ") || "none");
  const out = strips.filter((s) => s.lit).map((s) => s.num);
  check("selected track's output is the only lit receive key", same(out, ["M"]) && !strips.some((s) => s.knob), out.join(", "));
  check("no strip name is cut", !strips.some((s) => s.cut), strips.filter((s) => s.cut).map((s) => s.name).join(", "));
  const cut = rows.flatMap((r) => r.cut);
  check("no slot or send name is cut in the playlist", cut.length === 0, cut.join(", "));
  // The four strip extras. A knob's place is compared to a hundredth of its sweep.
  const extras = (part) => part ? [part.phase, part.swap, part.fxOff, part.sep === null ? null : Math.round(part.sep * 100)] : null;
  const told = (part) => part ? `phase ${part.phase ? "inverted" : "normal"}, ${part.swap ? "swapped" : "not swapped"}, effects ${part.fxOff ? "off" : "on"}, separation knob at ${Math.round(part.sep * 100)}%` : "nothing to read";
  // What the panel's readout should say for a knob position: the middle is 0%, full right is mono.
  const says = (at) => { const x = Math.round((at - 0.5) * 200); return x === 0 ? "0%" : x >= 100 ? "Mono" : `${Math.abs(x)}% ${x > 0 ? "merged" : "wider"}`; };
  const panelOk = (p) => p.sep !== null && p.says === says(p.sep) && p.held === (p.fxOff ? p.fx.length : 0);
  check("every strip has an effects key, a separation knob, invert phase and swap", strips.length > 0 && strips.every((s) => s.whole), strips.filter((s) => !s.whole).map((s) => s.num).join(", "));
  const offStrips = strips.filter((s) => s.fxOff).map((s) => s.num), heldRows = rows.filter((r) => r.held > 0).map((r) => r.num);
  check("the tracks with their effects off are the ones with held plug-ins in the playlist, and all of those are held",
    offStrips.some((n) => byNum[n] && byNum[n].plugs > 0) && same(offStrips.filter((n) => byNum[n] && byNum[n].plugs > 0), heldRows) && rows.every((r) => r.held === 0 || r.held === r.plugs),
    `effects off on ${offStrips.join(", ") || "no strip"}; held in the playlist on ${heldRows.join(", ") || "no row"}`);
  const selStrip = strips.find((s) => s.sel);
  check("selected track: its strip and the panel agree on phase, swap, effects and separation", !!selStrip && same(extras(selStrip), extras(panel)), told(panel));
  check("the panel's separation readout says where its knob points, and its inserts are held only with the effects off", panelOk(panel), `"${panel.says}", ${panel.held} of ${panel.fx.length} held`);
  const lastRow = Math.max(...rows.map((r) => r.bottom));
  const inside = (w) => w.left >= layout.work.left && w.right <= layout.work.right && w.bottom <= layout.work.bottom;
  check("rack and mixer are inside the work area", inside(layout.rack) && inside(layout.mixer));
  check("rack and mixer do not overlap", layout.rack.right <= layout.mixer.left || layout.mixer.right <= layout.rack.left, `${Math.round(layout.mixer.left - layout.rack.right)} px apart`);
  check("rack and mixer hide no track row", layout.rack.top >= lastRow && layout.mixer.top >= lastRow, `${Math.round(Math.min(layout.rack.top, layout.mixer.top) - lastRow)} px below the last row`);
  check("top bar and playlist title bar fit 1920", layout.bars.transport && layout.bars.menu && layout.bars.playlistBar);

  // The mixer close-up: its second window has Vox selected, which has two sends, and its third has Melody selected,
  // which has its effects off.
  const page = await load("mixer", 880, 300);
  const first = await page.evaluate(read, "#m"), second = await page.evaluate(read, "#m2"), third = await page.evaluate(read, "#m3");
  check("mixer close-up shows the same strips as the layout", same(first.strips, strips));
  const vox = byNum["10"] || {};
  check("Vox selected: lit receive keys are the master and its two returns", same(second.strips.filter((s) => s.lit).map((s) => s.num), ["M", "R1", "R2"]));
  check("Vox selected: only the sends have a level knob", same(second.strips.filter((s) => s.knob).map((s) => s.num), ["R1", "R2"]));
  check("Vox selected: the panel lists the sends of its playlist row", same(second.panel.sends, vox.sends), second.panel.sends.join(", "));
  check("Vox selected: the panel lists the inserts of its playlist row", same(second.panel.fx, vox.fx), second.panel.fx.join(", "));
  const voxStrip = second.strips.find((s) => s.sel);
  check("Vox selected: its strip and the panel agree on phase, swap, effects and separation", !!voxStrip && same(extras(voxStrip), extras(second.panel)) && panelOk(second.panel), told(second.panel));
  const offStrip = third.strips.find((s) => s.sel), melody = byNum[offStrip ? offStrip.num : ""] || {};
  check("a track with its effects off selected: its strip and the panel agree, and the panel holds every insert of its playlist row",
    !!offStrip && offStrip.fxOff && same(extras(offStrip), extras(third.panel)) && panelOk(third.panel) && third.panel.held > 0 && same(third.panel.fx, melody.fx) && third.panel.held === melody.held,
    `${third.panel.title.replace("· ", "")}: ${told(third.panel)}, ${third.panel.held} of ${third.panel.fx.length} inserts held`);

  // The tracks close-up and the component sheet: the only pages that draw the wide strip.
  const close = await load("tracks", 1180, 600), sheet = await load("components", 1280, 900);
  const one = await close.evaluate(oneTrack);
  check("track 7 close-up: playlist row, wide strip and panel list the same plug-ins", one.row.length > 0 && same(one.row, one.wide) && same(one.row, one.panel), one.row.join(", "));
  const views = [await close.evaluate(read, "#v3"), await close.evaluate(read, "#v4"), await close.evaluate(read, "#v5")];
  const [slim7, wide7] = [views[0].strips.find((s) => s.sel), views[1].strips[0]], panel7 = views[2].panel;
  check("track 7 close-up: slim strip, wide strip and panel agree on phase, swap, effects and separation",
    !!slim7 && !!wide7 && same(extras(slim7), extras(wide7)) && same(extras(slim7), extras(panel7)) && panelOk(panel7) && same(extras(slim7), extras(selStrip)), told(panel7));
  const wides = [...await close.evaluate(wideStrips), ...await sheet.evaluate(wideStrips)];
  check("a wide strip holds its plug-in slots exactly when its effects key is off", wides.some((w) => w.fxOff && w.plugs > 0) && wides.every((w) => w.held === (w.fxOff ? w.plugs : 0)),
    `${wides.length} wide strips, effects off on ${wides.filter((w) => w.fxOff).map((w) => w.num).join(", ") || "none"}`);
  // The readout has four forms. Each has to be drawn somewhere, or a wrong word in it would pass unseen.
  const stereo = (await Promise.all([frame, page, close, sheet].map((p) => p.evaluate(stereoLines)))).flat();
  const forms = [/^0%$/, /^\d+% merged$/, /^\d+% wider$/, /^Mono$/];
  check("every stereo line's readout says where its knob points, in each of its four forms", stereo.every((l) => l.says === says(l.at)) && forms.every((f) => stereo.some((l) => f.test(l.says))),
    `${stereo.length} lines: ${[...new Set(stereo.map((l) => l.says))].join(", ")}`);
  const cutElsewhere = [...await close.evaluate(cutNames), ...await sheet.evaluate(cutNames)];
  check("no name is cut on the tracks close-up or the component sheet", cutElsewhere.length === 0, cutElsewhere.join(", "));
  // A page's own styles must not reach into a part: the same part is the same size on every page that draws it.
  const drawn = await Promise.all([frame, page, close, sheet].map((p) => p.evaluate(partSizes)));
  const each = (part) => [...new Set(drawn.flatMap((d) => d[part]))];
  check("a strip, a wide strip and the track panel are one size on every page", ["slim", "wide", "panel"].every((part) => each(part).length === 1), ["slim", "wide", "panel"].map((part) => each(part).join(" and ")).join(", "));

  // A strip is the same stack of rows wherever it is drawn, so a row reads straight across the mixer and a page's own
  // styles cannot move a part. Its parts are centred on a face an even number of pixels wide, so they start and end on
  // whole pixels and nothing is left to the renderer's rounding: on a face 35 wide a meter's two bars were 3.5 px each,
  // and the browser drew them 4 and 3 wide.
  const built = await Promise.all([frame, page, close, sheet].map((p) => p.evaluate(stripParts)));
  const names = ["layout", "mixer", "tracks", "components"], kinds = ["slim", "wide"];
  const shapes = (kind) => [...new Set(built.flatMap((b) => b.strips.filter((st) => st.kind === kind).map((st) => st.parts.join("; "))))];
  const differ = (kind) => { const [a, b] = shapes(kind).map((sh) => sh.split("; ")); const i = a.findIndex((part, n) => part !== b[n]); return i < 0 ? `${a.length} and ${b.length} parts` : `"${a[i]}" and "${b[i]}"`; };
  check("every strip has its parts in the same places on every page", kinds.every((kind) => shapes(kind).length === 1),
    kinds.map((kind) => `${built.reduce((n, b) => n + b.strips.filter((st) => st.kind === kind).length, 0)} ${kind} strips` + (shapes(kind).length > 1 ? ` in ${shapes(kind).length} shapes, differing at ${differ(kind)}` : ` of ${shapes(kind)[0].split("; ").length} parts`)).join(", "));
  const offGrid = built.flatMap((b, i) => b.loose.map((l) => `${names[i]}: ${l}`)), barWidths = [...new Set(built.flatMap((b) => b.bars))];
  const barToken = await frame.evaluate(() => parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--xyn-size-meter-bar")));
  check("strip and panel parts sit on whole pixels, and a strip's meter bars are as wide as their token", offGrid.length === 0 && same(barWidths, [barToken]),
    offGrid.length ? `${offGrid.length} are off, the first of them ${offGrid[0]}` : `bars ${barWidths.join(" and ")} px wide`);

  // A meter's colours belong to its scale, 60 dB from foot to top: yellow starts 12 dB below the top and amber 3 dB
  // below, which is 80% and 95% of the meter's height however high its bar stands. Half a pixel of give for rounding.
  const bars = (await Promise.all([frame, page, close, sheet].map((p) => p.evaluate(meters)))).flat();
  const near = (a, b) => Math.abs(a - b) <= 0.5;
  const off = bars.filter((m) => m.turns.length !== 2 || !near(m.turns[0], 0.8 * m.tall) || !near(m.turns[1], 0.95 * m.tall));
  check("every meter turns yellow at 80% of its scale and amber at 95%", bars.length > 0 && off.length === 0,
    `${bars.length} meters, ${[...new Set(bars.map((m) => m.tall))].sort((a, b) => a - b).join(", ")} px tall`
    + (off.length ? `; ${off.length} are off, the first of them ${off[0].tall} px tall and turning at ${off[0].turns.map((at) => at.toFixed(1)).join(" and ") || "nowhere this can read"}` : ""));
  const loose = bars.filter((m) => m.room !== null && m.tall !== m.room);
  check("every playlist meter fills its tag", bars.some((m) => m.room !== null) && loose.length === 0,
    `${bars.filter((m) => m.room !== null).length} meters` + (loose.length ? `; ${loose.length} do not, the first of them ${loose[0].tall} px in ${loose[0].room}` : ""));

  // A small key and an EQ handle are sprites. What each sheet holds is in the file beside it: the states in the order
  // of its cells, the size of a cell, and for the keys the two sizes, one row of cells after the other. A key has to
  // paint the one cell that its state and its size name, at the cell's own size and centred on the key, or it shows
  // another state's cap or a cap stretched from the other size.
  const sheetOf = (name) => JSON.parse(fs.readFileSync(path.join(__dirname, "..", "assets", "skin", name + "@3x.json"), "utf8"));
  const keySheet = sheetOf("strip_keys"), handleSheet = sheetOf("eq_handles");
  const painted = await Promise.all([frame, page, close, sheet].map((p) => p.evaluate(sprites)));
  const cellOf = (s) => s.at / 100 * (s.cells - 1);
  const fits = (s, name, cell, count, index) => s.sheet === name && s.square && s.even && s.wide === cell && s.tall === cell && s.cells === count && index >= 0 && Math.abs(cellOf(s) - index) < 0.01;
  const keyIndex = (k) => keySheet.sizes.indexOf(k.size) < 0 || keySheet.states.indexOf(k.state) < 0 ? -1 : keySheet.sizes.indexOf(k.size) * keySheet.states.length + keySheet.states.indexOf(k.state);
  const keys = painted.flatMap((p, i) => p.keys.map((k) => ({ ...k, on: names[i] })));
  const badKeys = keys.filter((k) => !fits(k, "strip_keys", keySheet.cell, keySheet.sizes.length * keySheet.states.length, keyIndex(k)));
  const tally = keySheet.sizes.map((size) => `at ${size}: ` + keySheet.states.map((st) => `${keys.filter((k) => k.size === size && k.state === st).length} ${st}`).join(", ")).join("; ");
  const say = (s) => `on ${s.on} a ${s.state} one of ${s.size} px paints cell ${Number.isFinite(cellOf(s)) ? +cellOf(s).toFixed(2) : "?"} of ${s.cells} from "${s.sheet}" into ${s.wide} x ${s.tall}`;
  check("every small key paints the cell of its state and its size", keys.length > 0 && badKeys.length === 0,
    `${keys.length} keys, ${tally}` + (badKeys.length ? `; ${badKeys.length} do not, the first of them: ${say(badKeys[0])}` : ""));
  const handles = painted.flatMap((p, i) => p.handles.map((h) => ({ ...h, on: names[i] })));
  const badHandles = handles.filter((h) => !(h.size === handleSheet.diameter && fits(h, "eq_handles", handleSheet.cell, handleSheet.states.length, handleSheet.states.indexOf(h.state))));
  check("every EQ handle paints the cell of its band", handles.length > 0 && badHandles.length === 0,
    `${handles.length} handles: ` + handleSheet.states.map((st) => `${handles.filter((h) => h.state === st).length} ${st}`).join(", ") + (badHandles.length ? `; ${badHandles.length} do not, the first of them: ${say(badHandles[0])}` : ""));

  await browser.close();
  console.log(failed ? `${failed} check(s) failed` : "all checks passed");
  process.exit(failed ? 1 : 0);
})();
