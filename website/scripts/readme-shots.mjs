// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

// Render the framed screenshots that the repository README shows.
//
//     node scripts/readme-shots.mjs --out DIR [--page URL] [--shot ID] [--theme NAME]
//       [--edge PIXELS]
//
// A capture holds what the app drew. The window or the device around it is CSS, drawn by the
// gallery page of the app's site (daysite's DeviceShell), and a README can carry no CSS. So the
// framed picture has to exist as a file. This opens that gallery page in a headless browser and
// photographs every frame of one shot, on a transparent background, into
// `DIR/<target>[-<device>].webp`. A gallery captured in more than one theme opens on the first
// of them, and `--theme light` or `--theme dark` picks one.
//
// The pictures are then uploaded by hand to the media bucket, into a folder named for the app
// release they show, and README.md links them at `https://media.daybrite.cloud/readme/...`:
//
//     rclone copy DIR r2:daybrite-media/readme/day-rise/<tag> \
//       --header-upload 'Content-Type: image/webp' \
//       --header-upload 'Cache-Control: public, max-age=31536000, immutable'
//
// A published folder is never written to again, because its pictures are cached for a year. A
// new set goes into a new folder, and README.md changes to name it.

import { mkdir, stat } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** The gallery of the newest Day-Rise release. The newest build of main: `/en/main/gallery/`. */
const DEFAULT_PAGE = 'https://daybrite.github.io/Day-Rise/en/gallery/';
const DEFAULT_SHOT = 'editor';
/** The longest side of a picture, in pixels. The README shows one at most 720 pixels wide. */
const DEFAULT_EDGE = 1600;

/**
 * Targets whose capture already holds the window's real title bar. The gallery draws a second
 * bar above it, so the frame here keeps the window's outline and leaves that bar out.
 */
const CAPTURES_TITLE_BAR = ['macos-appkit', 'windows-winui'];

/** A device's hardware buttons stand 3px outside its box (daysite's shells.css). */
const BUTTON_MARGIN = 4;

const VIEWPORT = { width: 1600, height: 1200 };
const FRAME = '.sh-win, .sh-dev';

/** The file a tile is written to: `ios-uikit/ipad` becomes `ios-uikit-ipad.webp`. */
export const fileName = (plat) => `${plat.replaceAll('/', '-')}.webp`;

/**
 * Device pixels per CSS pixel for one tile: every pixel of the capture, unless that would make
 * the picture's longest side exceed `edge`.
 */
export const scaleFor = ({ naturalWidth, imageWidth, width, height }, edge) =>
  Math.min(naturalWidth / imageWidth, edge / Math.max(width, height));

const tiles = (shot) => `figure[data-plat]:has(img[src$="/${shot}.png"])`;

/** Switch the page to the captures of `theme`, with the switch a themed gallery shows. */
async function chooseTheme(page, theme) {
  if (!theme) return;
  const choice = page.locator(`[data-seg="theme"] [data-value="${theme}"]`);
  if ((await choice.count()) === 0) throw new Error(`the gallery has no ${theme} captures`);
  // A click from the page, so the switch answers whether or not it is in view.
  await choice.first().evaluate((button) => button.click());
}

/** Each tile of `shot` on the page: its target, and the CSS size of its frame and its image. */
async function measure(browser, url, shot, theme) {
  const context = await browser.newContext({ viewport: VIEWPORT, colorScheme: 'light' });
  try {
    const page = await context.newPage();
    await page.goto(url, { waitUntil: 'load' });
    await chooseTheme(page, theme);
    return await page.locator(tiles(shot)).evaluateAll(async (figures, frame) => {
      const found = figures.map((figure) => {
        const plat = figure.dataset.plat;
        const shell = figure.querySelector(frame);
        const image = shell?.querySelector('img');
        if (!image) throw new Error(`the gallery draws no frame around ${plat}`);
        return { plat, shell, image };
      });
      // A frame takes its size from its capture, and the page loads captures as they scroll
      // into view.
      await Promise.all(
        found.map(({ image }) => {
          image.loading = 'eager';
          return image.decode();
        }),
      );
      return found.map(({ plat, shell, image }) => {
        const { width, height } = shell.getBoundingClientRect();
        const imageWidth = image.getBoundingClientRect().width;
        return { plat, naturalWidth: image.naturalWidth, imageWidth, width, height };
      });
    }, FRAME);
  } finally {
    await context.close();
  }
}

/** Photograph one tile's frame at `scale` device pixels per CSS pixel. Returns PNG bytes. */
async function photograph(browser, url, shot, theme, plat, scale) {
  const context = await browser.newContext({
    viewport: VIEWPORT,
    deviceScaleFactor: scale,
    colorScheme: 'light',
  });
  try {
    const page = await context.newPage();
    await page.goto(url, { waitUntil: 'load' });
    await chooseTheme(page, theme);
    // Only the frame paints: the page behind it, its caption and its neighbors are hidden, and
    // the corners outside a rounded window or device stay transparent. A window's border takes
    // its color from `--border`, which the app's site leaves unset, and without it a white
    // window has no edge on a white page. The gray here is translucent, so it also suits a
    // dark page.
    await page.addStyleTag({
      content: `
        html, body { background: transparent !important; }
        body { visibility: hidden !important; }
        [data-readme-shot], [data-readme-shot] * { visibility: visible !important; }
        [data-readme-shot] { --border: rgba(128, 128, 128, 0.45); }
        [data-readme-shot][data-captures-title-bar] .sh-chrome { display: none !important; }
      `,
    });
    const figure = page.locator(tiles(shot)).and(page.locator(`[data-plat="${plat}"]`));
    const clip = await figure.evaluate(
      async (el, { frame, capturesTitleBar, margin }) => {
        const shell = el.querySelector(frame);
        shell.setAttribute('data-readme-shot', '');
        if (capturesTitleBar) shell.setAttribute('data-captures-title-bar', '');
        // The shadow a frame casts would be cut off at the clip's edge, so it goes. A device's
        // inset rim, which is part of the same property, stays.
        const shadows = getComputedStyle(shell).boxShadow.split(/,(?![^(]*\))/);
        const inset = shadows.filter((shadow) => shadow.includes('inset'));
        shell.style.boxShadow = inset.join(',') || 'none';
        // The page offers a lossy WebP rendition first. Photograph the capture itself.
        const image = shell.querySelector('img');
        for (const source of shell.querySelectorAll('source')) source.remove();
        image.loading = 'eager';
        image.src = image.getAttribute('src');
        await image.decode();
        await document.fonts.ready;
        // `instant`, because the page scrolls smoothly and the box would be read mid-flight.
        shell.scrollIntoView({ behavior: 'instant', block: 'center', inline: 'center' });
        const { x, y, width, height } = shell.getBoundingClientRect();
        const m = shell.matches('.sh-dev') ? margin : 0;
        return { x: x - m, y: y - m, width: width + 2 * m, height: height + 2 * m };
      },
      {
        frame: FRAME,
        capturesTitleBar: CAPTURES_TITLE_BAR.includes(plat.split('/')[0]),
        margin: BUTTON_MARGIN,
      },
    );
    return await page.screenshot({ clip, omitBackground: true, type: 'png' });
  } finally {
    await context.close();
  }
}

/** Write one lossless WebP per tile of `shot` into `out`. Returns what was written. */
export async function renderReadmeShots({
  page = DEFAULT_PAGE,
  shot = DEFAULT_SHOT,
  theme,
  out,
  edge = DEFAULT_EDGE,
}) {
  const { chromium } = await import('playwright');
  const sharp = (await import('sharp')).default;
  const browser = await chromium.launch();
  try {
    const found = await measure(browser, page, shot, theme);
    if (found.length === 0) throw new Error(`${page} shows no "${shot}" capture`);
    await mkdir(out, { recursive: true });
    const written = [];
    for (const tile of found) {
      const scale = scaleFor(tile, edge);
      const png = await photograph(browser, page, shot, theme, tile.plat, scale);
      const file = join(out, fileName(tile.plat));
      const { width, height } = await sharp(png).webp({ lossless: true }).toFile(file);
      written.push({ file, width, height, bytes: (await stat(file)).size });
    }
    return written;
  } finally {
    await browser.close();
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const option = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
  const out = option('--out');
  if (!out) {
    console.error(
      'usage: node scripts/readme-shots.mjs --out DIR [--page URL] [--shot ID] [--theme NAME]' +
        ' [--edge PIXELS]',
    );
    process.exit(2);
  }
  const edge = option('--edge');
  const written = await renderReadmeShots({
    page: option('--page'),
    shot: option('--shot'),
    theme: option('--theme'),
    out: resolve(out),
    edge: edge ? Number(edge) : undefined,
  });
  for (const { file, width, height, bytes } of written) {
    console.log(`${file}  ${width}×${height}  ${Math.round(bytes / 1024)} KB`);
  }
}
