// Shoots the strips of the first mixer in design/preview/mixer.html: the picture the prototypes are measured against.
// Usage: node tools/mockup.js <out.png> [pixels per pixel of the mockup, 2 if not given]
const { chromium } = require("playwright");
const path = require("path");
const { pathToFileURL } = require("url");
(async () => {
  const [out, scale = "2"] = process.argv.slice(2);
  if (!out) {
    console.error("usage: node tools/mockup.js <out.png> [scale]");
    process.exit(2);
  }
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 880, height: 300 }, deviceScaleFactor: Number(scale) });
  // pathToFileURL escapes characters such as "#" that would otherwise cut the path short.
  await page.goto(pathToFileURL(path.join(__dirname, "../../../design/preview/mixer.html")).href);
  await page.evaluate(() => document.fonts.ready); // the label font is loaded from design/preview/fonts
  await page.locator("#m .strips").screenshot({ path: out });
  await browser.close();
})();
