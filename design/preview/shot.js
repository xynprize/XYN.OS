// Render the previews to PNG. Usage: node design/preview/shot.js [name ...]
const { chromium } = require("playwright");
const path = require("path");
const { pathToFileURL } = require("url");
// [file, width, height, scale, fullPage]. layout is the 1080p reference frame, so it stays at 1x; rack, mixer and tracks are close-ups at 2x.
const PAGES = [["layout", 1920, 1080, 1, false], ["pianoroll", 1440, 810, 1, false], ["components", 1280, 900, 1, true], ["rack", 640, 300, 2, true], ["mixer", 880, 300, 2, true], ["skin", 1000, 300, 1, true], ["brand", 1280, 900, 1, true], ["tracks", 1180, 600, 2, true], ["hand", 1280, 900, 1, true]];
(async () => {
  const only = process.argv.slice(2);
  const unknown = only.filter((name) => !PAGES.some(([file]) => file === name));
  if (unknown.length) {
    console.error(`Unknown preview: ${unknown.join(", ")}. Choose from: ${PAGES.map(([file]) => file).join(", ")}.`);
    process.exit(1);
  }
  const browser = await chromium.launch();
  for (const [file, width, height, scale, fullPage] of PAGES) {
    if (only.length && !only.includes(file)) continue;
    if (!require("fs").existsSync(path.join(__dirname, file + ".html"))) continue;
    const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: scale });
    // pathToFileURL escapes characters such as "#" that would otherwise cut the path short.
    await page.goto(pathToFileURL(path.join(__dirname, file + ".html")).href);
    await page.evaluate(() => document.fonts.ready); // the label font is loaded from design/preview/fonts
    await page.screenshot({ path: path.join(__dirname, file + ".png"), fullPage });
    await page.close();
  }
  await browser.close();
})();
