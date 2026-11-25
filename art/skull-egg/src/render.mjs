// Frame capture for the flaming-skull loop.
//   node render.mjs --frames 240 --size 512 --out ../frames
//   node render.mjs --still 0.0,0.25,0.5 --size 512 --out ../preview
import { chromium } from 'playwright-core';
import { mkdirSync, existsSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const argv = process.argv.slice(2);
const arg = (name, fallback) => {
  const i = argv.indexOf('--' + name);
  return i === -1 ? fallback : argv[i + 1];
};

const size = Number(arg('size', 512));
const out = resolve(here, arg('out', '../frames'));
const stills = arg('still', null);
const frames = Number(arg('frames', 240));
const skull = arg('skull', 'skull.png');
const rect = arg('rect', '');
const CHROME = process.env.CHROME_PATH
  || 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';

mkdirSync(out, { recursive: true });
if (!existsSync(resolve(here, skull))) throw new Error(`no skull sprite: ${skull}`);

const url = pathToFileURL(resolve(here, 'scene.html')).href
  + `?still=1&size=${size}&skull=${encodeURIComponent(skull)}`
  + (rect ? `&rect=${rect}` : '');

const browser = await chromium.launch({
  executablePath: CHROME,
  args: ['--allow-file-access-from-files', '--hide-scrollbars',
         '--force-color-profile=srgb', '--disable-lcd-text'],
});
const page = await browser.newPage({ viewport: { width: size, height: size }, deviceScaleFactor: 1 });
page.on('console', (m) => { if (m.type() === 'error') console.error('[page]', m.text()); });
await page.goto(url);
await page.waitForFunction(() => window.isReady && window.isReady(), null, { timeout: 30000 });

const canvas = page.locator('#c');
const shot = async (t, file) => {
  await page.evaluate((v) => window.renderFrame(v), t);
  await page.screenshot({ path: file, omitBackground: true, clip: { x: 0, y: 0, width: size, height: size } });
};

if (stills) {
  for (const s of stills.split(',')) {
    const t = Number(s);
    const file = resolve(out, `still_${String(Math.round(t * 1000)).padStart(4, '0')}.png`);
    await shot(t, file);
    console.log(file);
  }
} else {
  for (let i = 0; i < frames; i++) {
    const file = resolve(out, `f_${String(i).padStart(4, '0')}.png`);
    await shot(i / frames, file);
    if (i % 30 === 0) process.stdout.write(`\r[render] ${i}/${frames}`);
  }
  process.stdout.write(`\r[render] ${frames}/${frames}\n`);
}

await browser.close();
