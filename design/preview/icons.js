// Renders the previews' icons (ICON in preview.js) into a sprite sheet for the shell:
// ../assets/skin/icons@3x.png and icons@3x.json. One 48 px cell (16 px at 3x) per icon, one row per colour, so the
// shell draws the same drawings in the colours the mockups give them. Usage: node design/preview/icons.js
const { chromium } = require("playwright");
const fs = require("fs");
const path = require("path");
const { pathToFileURL } = require("url");
// Colour rows: a name the shell uses, and the token the mockups paint the icon with.
const COLOURS = [
  ["secondary", "color-text-secondary"], ["muted", "color-text-muted"], ["primary", "color-text-primary"],
  ["accent", "color-accent-base"], ["onAccent", "color-text-on-accent"], ["play", "color-state-play"],
  ["record", "color-state-record"], ["amber", "color-track-amber"], ["green", "color-track-green"],
  ["sky", "color-track-sky"], ["violet", "color-track-violet"], ["orange", "color-track-orange"],
  ["pink", "color-track-pink"], ["magenta", "color-track-magenta"], ["teal", "color-track-teal"],
];
(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1200, height: 900 }, deviceScaleFactor: 3 });
  await page.goto(pathToFileURL(path.join(__dirname, "layout.html")).href);
  const names = await page.evaluate((colours) => {
    const names = Object.keys(ICON);
    document.body.innerHTML = "";
    document.body.className = "";
    document.body.style.cssText = "width:auto;height:auto;display:block;background:transparent;margin:0";
    const sheet = document.createElement("div");
    sheet.id = "sheet";
    sheet.style.cssText = `position:absolute;left:0;top:0;width:${names.length * 16}px;height:${colours.length * 16}px;background:transparent`;
    colours.forEach(([, token], row) => names.forEach((name, column) => {
      const cell = document.createElement("span");
      cell.style.cssText = `position:absolute;left:${column * 16}px;top:${row * 16}px;width:16px;height:16px;display:flex;color:var(--xyn-${token})`;
      cell.innerHTML = icon(name, 16);
      sheet.appendChild(cell);
    }));
    document.body.appendChild(sheet);
    document.documentElement.style.background = "transparent";
    return names;
  }, COLOURS);
  const out = path.join(__dirname, "../assets/skin");
  await page.locator("#sheet").screenshot({ path: path.join(out, "icons@3x.png"), omitBackground: true });
  fs.writeFileSync(path.join(out, "icons@3x.json"), JSON.stringify({ image: "icons@3x.png", scale: 3, cell: 16, icons: names, colours: COLOURS.map(([n]) => n) }, null, 2) + "\n");
  await browser.close();
})();
