#!/usr/bin/env node
// Offline UI check for the phone link, from both ends: the computer's page
// that shows the code, and the same page opened on a phone.
// Requires Node and Playwright with Chromium:
//   node scripts/tests/browser-phone.cjs
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs/promises');
const path = require('node:path');
const { chromium } = require('playwright');

const root = path.resolve(__dirname, '../..');
const token = 'a'.repeat(64);
const key = '0123456789abcdef0123456789abcdef';
const mime = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.wasm': 'application/wasm', '.svg': 'image/svg+xml', '.png': 'image/png' };
const iPhone = 'Mozilla/5.0 (iPhone; CPU iPhone OS 27_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.2 Mobile/15E148 Safari/604.1';
const LINK = 'https://www.example.com/clip';
const media = url => ({ source_url: url, title: 'A clip', unsupported: [], formats: [
  { id: 'v', url, extension: 'mp4', kind: 'video', width: 1920, height: 1080, choice: { mode: 'video', sound: true, everywhere: true } },
  { id: 'a', url, extension: 'mp3', kind: 'audio', choice: { mode: 'audio', audio: 'mp3', kbps: 192 } },
] });

/** One page with an engine of its own. */
async function open(browser, base, { phone = false, hash = '', on = false, width, agent } = {}) {
  const context = await browser.newContext({ viewport: { width: width ?? (phone ? 390 : 1100), height: 844 }, userAgent: agent, isMobile: phone, hasTouch: phone });
  const page = await context.newPage();
  const engine = { errors: [], asked: [], posted: [], jobs: [], key: phone ? key : token, down: false,
    phone: on ? { on, link: `http://192.168.1.20:3988/#k=${key}` } : { on }, problem: null, made: 0 };
  page.setDefaultTimeout(10_000);
  page.on('pageerror', error => engine.errors.push(error.message));
  await page.route(/\/((v1\/.*)|(health))$/, async route => {
    const request = route.request();
    const { pathname } = new URL(request.url());
    const reply = (body, status = 200) => route.fulfill({ status, json: body });
    if (engine.down) return route.abort();
    if (pathname === '/health') return reply({ status: 'ok' });
    engine.asked.push(pathname);
    if (request.headers()['x-pawket-token'] !== engine.key) {
      return reply({ error: { code: 'pairing_required', message: 'Pair first.' } }, 401);
    }
    if (!phone && pathname.startsWith('/v1/phone')) {
      const action = pathname.split('/')[3];
      if (action === 'on' || action === 'forget') {
        engine.made += 1;
        engine.phone = engine.problem ? { on: true, problem: engine.problem }
          : { on: true, link: `http://192.168.1.20:3988/#k=${String(engine.made).padStart(32, '0')}` };
      }
      if (action === 'off') engine.phone = { on: false };
      return reply(engine.phone);
    }
    if (phone && pathname === '/v1/phone') return reply({ on: true, link: `${base}/#k=${key}`, lasting: `http://my-mac.local:3988/#k=${key}` });
    if (pathname === '/v1/inspect') return reply(media(request.postDataJSON().url));
    if (pathname === '/v1/jobs' && request.method() === 'POST') {
      const body = request.postDataJSON();
      engine.posted.push(body);
      engine.jobs.unshift({ id: 'j1', title: 'A clip', client: body.client, source_url: body.url, status: 'running',
        bytes_done: 5, bytes_total: 10, delivered: false, cancellable: true, retryable: false });
      return reply({ id: 'j1', jobs: engine.jobs });
    }
    if (pathname === '/v1/jobs') return reply({ jobs: engine.jobs });
    if (!phone && pathname === '/v1/history') return reply({ entries: [] });
    if (!phone && pathname === '/v1/folders') return reply({ path: '/Downloads/Pawket', folders: [], apple_music: true });
    if (!phone && pathname === '/v1/folder/status') return reply({ path: '/Downloads/Pawket' });
    engine.errors.push(`unexpected ${pathname}`);
    return reply({}, 404);
  });
  await page.goto(`${base}${phone ? '/phone' : '/'}${hash}`);
  await page.waitForSelector('body[data-pawket-ready="true"]');
  return { page, engine, close: () => context.close() };
}

const finish = (engine, name = 'a-clip.mp4') => Object.assign(engine.jobs[0], { status: 'done', bytes_done: 10, cancellable: false,
  filename: name, url: '/v1/files/j1?ticket=t' });
const text = (page, selector) => page.locator(selector).innerText();
const says = (page, words) => page.waitForFunction(words => document.querySelector('#status').textContent.includes(words), words);
const fits = page => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth);

async function computer(browser, base) {
  const { page, engine, close } = await open(browser, base);
  assert.equal(await page.locator('#phone').isVisible(), false, 'folded away at first');
  assert.ok(!engine.asked.some(path => path.startsWith('/v1/phone')), 'not asked about before More is open');
  await page.click('#more > summary');
  await page.waitForSelector('#phone-switch');
  assert.equal(await page.locator('#phone-code').isVisible(), false);
  assert.equal(await page.locator('#phone-copy').isVisible(), false);

  await page.click('#phone-switch');
  await page.waitForSelector('#phone-qr svg path');
  assert.equal(await text(page, '#phone-switch'), 'Turn off');
  const first = await page.getAttribute('#phone-qr path', 'd');
  const box = await page.locator('#phone-qr').boundingBox();
  assert.ok(box.width >= 180 && Math.abs(box.width - box.height) < 2, 'big enough to scan, and square');
  const look = await page.locator('#phone-qr path').evaluate(path => [getComputedStyle(path).fill, getComputedStyle(path).stroke]);
  assert.deepEqual(look, ['rgb(0, 0, 0)', 'none'], 'sharp black squares, or no camera can read it');

  await page.click('#phone-forget');
  await page.waitForFunction(before => document.querySelector('#phone-qr path').getAttribute('d') !== before, first);
  assert.equal(await text(page, '#phone-status'), 'New code. Phones need to scan it again.');

  await page.click('#phone-switch');
  await page.waitForSelector('#phone-code', { state: 'hidden' });
  assert.equal(await text(page, '#phone-switch'), 'Turn on');
  assert.equal(await page.locator('#phone-forget').isVisible(), false);

  engine.problem = 'This computer isn’t on Wi-Fi.';
  await page.click('#phone-switch');
  await page.waitForFunction(() => document.querySelector('#phone-status').textContent !== '');
  assert.equal(await text(page, '#phone-status'), engine.problem);
  assert.equal(await page.locator('#phone-code').isVisible(), false);
  assert.equal(await text(page, '#phone-switch'), 'Turn off');
  assert.deepEqual(engine.errors, []);
  await close();

  // A link straight to this part opens it before the page is ready.
  const linked = await open(browser, base, { hash: '#phone', on: true });
  await linked.page.waitForSelector('#phone-qr svg path');
  assert.equal(await text(linked.page, '#phone-switch'), 'Turn off');
  await linked.close();
  return 'turn on, code, new code, turn off, no Wi-Fi, link to it';
}

async function onPhone(browser, base) {
  const { page, engine, close } = await open(browser, base, { phone: true, hash: `#k=${key}`, agent: iPhone });
  for (const id of ['paste-button', 'more', 'folders', 'history', 'into-folder']) {
    assert.equal(await page.locator(`#${id}`).isVisible(), false, `${id} is not for phones`);
  }
  assert.equal(new URL(page.url()).hash, `#k=${key}`, 'a bookmark keeps the key');
  await page.fill('#url-input', LINK);
  await page.keyboard.press('Enter');
  await page.waitForSelector('#save-video:not([hidden]):not([disabled])');
  assert.ok(await fits(page));
  await page.tap('#save-video');
  await says(page, 'Keep this page open');
  assert.deepEqual(engine.posted, [{ url: LINK, format_id: 'v', client: 'phone', save_to_folder: false }]);

  // The phone locks half way, and the save finishes meanwhile.
  engine.down = true;
  await says(page, 'Can’t reach your computer');
  finish(engine);
  engine.down = false;
  await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await page.waitForSelector('.take-file');
  assert.equal(await text(page, '#status'), '');
  assert.equal(await text(page, '.take-file'), 'Save to this phone');
  assert.equal(await page.getAttribute('.take-file', 'download'), 'a-clip.mp4');
  assert.ok((await page.locator('.take-file').boundingBox()).height >= 44, 'easy to tap');
  assert.ok(await page.locator('#phone-hint').isVisible(), 'iPhones are told where it goes');
  assert.ok(!engine.asked.some(path => path.endsWith('/delivered')), 'nothing is taken without a tap');
  assert.ok(await fits(page));

  // Pawket in the Share menu: the code is the one that lasts.
  await page.waitForSelector('#one-tap:not([hidden])');
  assert.equal(await page.inputValue('#phone-key'), `http://my-mac.local:3988/#k=${key}`);
  await page.tap('#copy-phone-key');
  await page.waitForFunction(() => document.querySelector('#one-tap-status').textContent !== '');
  assert.equal(await text(page, '#one-tap-status'), 'Copied.');
  assert.ok(await fits(page));

  // Without the key in the address, the phone still knows it.
  await page.goto(`${base}/phone`);
  await page.waitForSelector('.take-file');
  // A new code from the computer replaces the old one.
  engine.key = 'f'.repeat(32);
  await page.fill('#url-input', LINK);
  await page.keyboard.press('Enter');
  await says(page, 'Scan the code');
  await page.evaluate(key => { location.hash = `#k=${key}`; }, engine.key);
  await page.waitForSelector('.take-file');
  assert.deepEqual(engine.errors, []);
  await close();
  return 'scan, save, lock and come back, take the file, new code';
}

async function strangers(browser, base) {
  const { page, engine, close } = await open(browser, base, { phone: true, width: 320 });
  assert.match(await text(page, '#status'), /^Scan the code/);
  await page.fill('#url-input', LINK);
  await page.keyboard.press('Enter');
  await says(page, 'Scan the code');
  assert.deepEqual(engine.asked, [], 'nothing is asked without a key');
  assert.equal(await page.locator('#one-tap').isVisible(), false);
  assert.ok(await fits(page));
  await close();

  const android = await open(browser, base, { phone: true, width: 320, hash: `#k=${key}`, agent: 'Mozilla/5.0 (Linux; Android 16) Chrome/150 Mobile' });
  await android.page.goto(`${base}/phone?text=${encodeURIComponent(`Look ${LINK}`)}#k=${key}`);
  await android.page.waitForSelector('#save-song:not([hidden]):not([disabled])');
  await android.page.tap('#save-song');
  await android.page.waitForSelector('.job progress');
  finish(android.engine, 'a-clip.mp3');
  await android.page.waitForSelector('.take-file');
  assert.equal(await android.page.locator('#phone-hint').isVisible(), false);
  assert.equal(await android.page.locator('#one-tap').isVisible(), false, 'only iPhones have Shortcuts');
  assert.ok(await fits(android.page));
  assert.deepEqual([...engine.errors, ...android.engine.errors], []);
  await android.close();
  return 'no code, a shared link, small phones';
}

async function main() {
  const server = http.createServer(async (request, response) => {
    try {
      const { pathname } = new URL(request.url, 'http://localhost');
      const isPhone = pathname === '/phone';
      const file = path.resolve(root, `web${pathname === '/' || isPhone ? '/index.html' : pathname}`);
      if (!file.startsWith(root + path.sep)) throw Error('Invalid asset path');
      let body = await fs.readFile(file);
      if (file.endsWith('.html')) {
        const page = body.toString().replaceAll('__SESSION_TOKEN__', isPhone ? '' : token);
        assert.ok(page.includes(' data-surface="web"'));
        body = Buffer.from(isPhone ? page.replace(' data-surface="web"', ' data-surface="phone"') : page);
      }
      response.writeHead(200, { 'Content-Type': mime[path.extname(file)] || 'application/octet-stream' });
      response.end(body);
    } catch {
      response.writeHead(404);
      response.end();
    }
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  let browser;
  try {
    browser = await chromium.launch({ headless: true,
      executablePath: process.env.PLAYWRIGHT_EXECUTABLE_PATH || undefined });
    const results = await Promise.allSettled([computer, onPhone, strangers].map(async check => {
      try { return await check(browser, base); } catch (error) { error.message = `${check.name}: ${error.message}`; throw error; }
    }));
    for (const result of results) {
      if (result.status === 'fulfilled') console.log(`passed: ${result.value}`);
      else { console.error(result.reason); process.exitCode = 1; }
    }
  } finally {
    if (browser) await browser.close();
    await new Promise(resolve => server.close(resolve));
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
