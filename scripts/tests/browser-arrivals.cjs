#!/usr/bin/env node
// Offline UI check for links that arrive without typing, and for completion
// notices. Requires Node and Playwright with Chromium:
//   node scripts/tests/browser-arrivals.cjs
// Exercises the real generated WASM on the web page with a mocked API.
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs/promises');
const path = require('node:path');
const { chromium } = require('playwright');

const root = path.resolve(__dirname, '../..');
const token = 'b'.repeat(64);
const mime = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.wasm': 'application/wasm', '.png': 'image/png', '.webmanifest': 'application/manifest+json' };
const HORSE = 'https://www.w3schools.com/html/horse.mp3';
const POST = 'https://x.com/someone/status/1';

function serveWeb() {
  return http.createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, 'http://localhost').pathname;
      const file = path.resolve(root, 'web', pathname === '/' ? 'index.html' : pathname.slice(1));
      if (!file.startsWith(path.join(root, 'web') + path.sep)) throw Error('Invalid asset path');
      let body = await fs.readFile(file);
      if (file.endsWith('.html')) body = Buffer.from(body.toString().replaceAll('__SESSION_TOKEN__', token));
      response.writeHead(200, { 'Content-Type': mime[path.extname(file)] || 'application/octet-stream' });
      response.end(body);
    } catch {
      response.writeHead(404);
      response.end();
    }
  });
}

function job(id, status, extra = {}) {
  return { id, title: 'Horse', source_url: HORSE, client: 'web', status, bytes_done: 0, bytes_total: null,
    delivered: true, cancellable: status === 'running', retryable: false, ...extra };
}

async function main() {
  const server = serveWeb();
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  let browser;
  try {
    browser = await chromium.launch({ headless: true, executablePath: process.env.PLAYWRIGHT_EXECUTABLE_PATH || undefined });
    const context = await browser.newContext({ viewport: { width: 1100, height: 900 } });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    // Record notifications instead of showing them, and let the test decide
    // whether the page is out of sight.
    await page.addInitScript(() => {
      window.__shown = [];
      window.__hidden = false;
      // Permission survives reloads, as it does in a real browser.
      class FakeNotification {
        static get permission() { return sessionStorage.getItem('fake-permission') || 'default'; }
        static async requestPermission() { sessionStorage.setItem('fake-permission', 'granted'); return 'granted'; }
        constructor(title, options) { window.__shown.push({ title, body: options?.body, tag: options?.tag }); }
      }
      window.Notification = FakeNotification;
      Object.defineProperty(Document.prototype, 'hidden', { get: () => window.__hidden });
    });
    const inspected = [];
    const wrongTokens = [];
    let jobs = [];
    // While set, lookups wait for it, so the page stays busy.
    let held = null;
    await page.route(/\/((v1\/.*)|(health))$/, async route => {
      const request = route.request();
      const pathname = new URL(request.url()).pathname;
      const reply = (body, status = 200) => route.fulfill({ status, json: body });
      if (pathname === '/health') return reply({ status: 'ok' });
      if (request.headers()['x-pawket-token'] !== token) wrongTokens.push(pathname);
      if (pathname === '/v1/history') return reply({ entries: [] });
      if (pathname === '/v1/folders') return reply({ path: '/Downloads/Pawket', folders: [], apple_music: false });
      if (pathname === '/v1/folder/status') return reply({ path: '/Downloads/Pawket' });
      if (pathname === '/v1/jobs') return reply({ jobs });
      if (pathname === '/v1/inspect') {
        inspected.push(request.postDataJSON().url);
        if (held) await held.promise;
        return reply({ error: { code: 'unsupported', message: 'Not in this test.' } }, 422);
      }
      throw Error(`Unexpected API request: ${pathname}`);
    });

    // A share sheet sends the link inside a message; the page finds it,
    // looks it up, and cleans its own address.
    await page.goto(`${base}/?title=Horse&text=${encodeURIComponent(`Listen: ${HORSE}, neat`)}`);
    await page.waitForFunction(() => document.body.dataset.pawketReady === 'true');
    await waitFor(() => inspected.length === 1, 'shared link looked up');
    await idle(page);
    assert.equal(inspected[0], HORSE);
    assert.equal(await page.inputValue('#url-input'), HORSE);
    assert.equal(new URL(page.url()).search, '', 'shared query removed from the address');
    assert.ok(await page.evaluate(() => !!document.querySelector('link[rel="manifest"]')));

    // Dropping a link from another tab's address bar.
    const highlighted = await page.evaluate(post => {
      const data = new DataTransfer();
      data.setData('text/uri-list', `# dragged\r\n${post}`);
      const over = new DragEvent('dragover', { dataTransfer: data, bubbles: true, cancelable: true });
      document.body.dispatchEvent(over);
      const shown = over.defaultPrevented && document.body.classList.contains('is-dropping');
      document.body.dispatchEvent(new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true }));
      return shown && !document.body.classList.contains('is-dropping');
    }, POST);
    assert.ok(highlighted, 'drop target highlighted while held, cleared after');
    await waitFor(() => inspected.length === 2, 'dropped link looked up');
    await idle(page);
    assert.equal(inspected[1], POST);

    // Pasting anywhere outside a typing field takes a link; words are ignored;
    // the link box takes a link on its own and leaves sentences to the person.
    const pastes = await page.evaluate(horse => {
      const paste = (target, text) => {
        const data = new DataTransfer();
        data.setData('text/plain', text);
        const event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
        target.dispatchEvent(event);
        return event.defaultPrevented;
      };
      document.activeElement?.blur();
      return {
        link: paste(document.body, `see ${horse}`),
        words: paste(document.body, 'just words'),
        sentence: paste(document.querySelector('#url-input'), `save ${horse} to my gym folder`),
      };
    }, HORSE);
    assert.deepEqual(pastes, { link: true, words: false, sentence: false });
    await waitFor(() => inspected.length === 3, 'pasted link looked up');
    await idle(page);
    await page.waitForTimeout(300);
    assert.equal(inspected.length, 3, 'words and a sentence did not trigger lookups');

    // Drops that aren't links, and drops on other fields, behave as usual.
    const drops = await page.evaluate(horse => {
      const drop = (target, kind, text) => {
        const data = new DataTransfer();
        data.setData(kind, text);
        const event = new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true });
        target.dispatchEvent(event);
        return event.defaultPrevented;
      };
      return {
        words: drop(document.body, 'text/plain', 'just words'),
        pairing: drop(document.querySelector('#api-token'), 'text/plain', horse),
        // A uri-list without a web link doesn't hide the link in the text.
        mixed: (() => {
          const data = new DataTransfer();
          data.setData('text/uri-list', 'mailto:someone@example.com');
          data.setData('text/plain', `look ${horse}`);
          const event = new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true });
          document.body.dispatchEvent(event);
          return event.defaultPrevented;
        })(),
      };
    }, HORSE);
    assert.deepEqual(drops, { words: false, pairing: false, mixed: true });
    await waitFor(() => inspected.length === 4, 'link from the plain text looked up');
    await idle(page);
    assert.equal(inspected[3], HORSE);

    // While a lookup is under way, a new link waits rather than disturbing it.
    held = Promise.withResolvers();
    await page.fill('#url-input', POST);
    await page.click('#inspect-button');
    await waitFor(() => inspected.length === 5, 'slow lookup started');
    await page.evaluate(horse => {
      const data = new DataTransfer();
      data.setData('text/plain', horse);
      document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
    }, HORSE);
    assert.match(await page.textContent('#status'), /busy/);
    assert.equal(await page.inputValue('#url-input'), POST, 'the link under way stays in the box');
    held.resolve();
    held = null;
    await idle(page);
    assert.equal(inspected.length, 5, 'no lookup started while busy');

    // Notifications: the switch asks once; a save finishing while the page is
    // out of sight is announced; one finishing in view is not.
    // The switch sits above the Downloads list, which shows once there are
    // downloads.
    jobs = [job('n1', 'running'), job('n2', 'running')];
    await page.reload();
    await page.waitForSelector('[data-job-id="n1"]');
    await page.click('#notify-button');
    await page.waitForFunction(() => document.querySelector('#notify-button').getAttribute('aria-pressed') === 'true');
    await page.evaluate(() => { window.__hidden = true; });
    jobs = [job('n1', 'done', { filename: 'horse.mp3' }), job('n2', 'running')];
    await page.waitForFunction(() => window.__shown.length === 1, undefined, { timeout: 10_000 });
    await page.evaluate(() => { window.__hidden = false; });
    jobs = [job('n1', 'done', { filename: 'horse.mp3' }), job('n2', 'failed', { error: { message: 'Gone.' } })];
    await page.waitForSelector('.job[data-status="failed"]');
    const shown = await page.evaluate(() => window.__shown);
    assert.deepEqual(shown, [{ title: 'Saved', body: 'horse.mp3', tag: 'pawket-n1' }]);

    assert.deepEqual(errors, [], 'no browser exceptions');
    assert.deepEqual(wrongTokens, [], 'every API call carried the token');
    await context.close();
    console.log('web: shared link, drop, paste and completion notification checks passed');
  } finally {
    if (browser) await browser.close();
    await new Promise(resolve => server.close(resolve));
  }
}

// A lookup has finished when the link box is usable again.
const idle = page => page.waitForFunction(() => !document.querySelector('#url-input').disabled);

async function waitFor(check, what, timeout = 10_000) {
  const deadline = Date.now() + timeout;
  while (!check()) {
    if (Date.now() > deadline) throw Error(`Timed out waiting: ${what}`);
    await new Promise(resolve => setTimeout(resolve, 20));
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
