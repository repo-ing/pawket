#!/usr/bin/env node
// Offline UI regression check. Requires Node and Playwright with Chromium:
//   node scripts/tests/browser-jobs.cjs
// Exercises the real generated WASM on both HTML surfaces with a mocked API.
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs/promises');
const path = require('node:path');
const { chromium } = require('playwright');

const root = path.resolve(__dirname, '../..');
const token = 'a'.repeat(64);
const mime = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.wasm': 'application/wasm', '.svg': 'image/svg+xml', '.png': 'image/png' };

function job(id, status, client, extra = {}) {
  return { id, title: id, source_url: 'https://example.org/video.mp4', client, status,
    bytes_done: 0, bytes_total: null, delivered: false,
    cancellable: ['queued', 'running'].includes(status),
    retryable: ['failed', 'cancelled', 'interrupted'].includes(status), ...extra };
}

async function main() {
  const server = http.createServer(async (request, response) => {
    try {
      const pathname = new URL(request.url, 'http://localhost').pathname;
      const relative = pathname.startsWith('/extension/') ? pathname.slice(1) : `web${pathname === '/' ? '/index.html' : pathname}`;
      const file = path.resolve(root, relative);
      if (!file.startsWith(root + path.sep)) throw Error('Invalid asset path');
      let body = await fs.readFile(file);
      if (file.endsWith('.html')) body = Buffer.from(body.toString().replaceAll('__SESSION_TOKEN__', token));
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
    for (const surface of ['web', 'extension']) {
      const context = await browser.newContext({ viewport: { width: surface === 'web' ? 1100 : 420, height: 900 } });
      const page = await context.newPage();
      const errors = [];
      page.on('pageerror', error => errors.push(error.message));
      let jobs = [job('running1', 'running', surface, { bytes_total: 0 }), job('recover1', 'interrupted', surface),
        ...Array.from({ length: 8 }, (_, index) => job(`done${index}`, 'done', surface, { delivered: true, openable: index < 2, filename: index === 1 ? 'saved1.JPG' : `saved${index}.mp4` })),
        job('hidden1', 'interrupted', surface === 'web' ? 'extension' : 'web')];
      let polls = 0;
      let expiredToken = false;
      const actions = [];
      await page.addInitScript(({ token, surface }) => {
        if (surface === 'extension') {
          localStorage.setItem('pawket.connection.v1', JSON.stringify({ base: 'http://127.0.0.1:3987', token }));
          window.chrome = { tabs: { query: async () => [{ url: '' }] }, downloads: { download: async () => 1 } };
        }
      }, { token, surface });
      await page.route(/\/((v1\/.*)|(health))$/, async route => {
        const request = route.request();
        const pathname = new URL(request.url()).pathname;
        const reply = async (body, status = 200) => route.fulfill({ status, json: body,
          headers: { 'access-control-allow-origin': '*', 'access-control-allow-methods': 'GET, POST, OPTIONS',
            'access-control-allow-headers': 'content-type, x-pawket-token' } });
        if (request.method() === 'OPTIONS') return reply({});
        if (pathname === '/health') return reply({ status: 'ok' });
        assert.equal(request.headers()['x-pawket-token'], token, `${surface}: authenticated API request`);
        if (pathname === '/v1/history') return reply({ entries: [] });
        if (pathname === '/v1/folders') return reply({ path: '/Downloads/Pawket', folders: [], apple_music: false });
        if (pathname === '/v1/folder/status') return reply({ path: '/Downloads/Pawket' });
        if (pathname === '/v1/jobs') {
          polls += 1;
          if (expiredToken) return reply({ error: { code: 'pairing_required', message: 'Pair again.' } }, 401);
          return reply({ jobs });
        }
        const action = pathname.match(/^\/v1\/jobs\/([a-zA-Z0-9_-]+)\/(cancel|retry|play|show)$/);
        if (action) {
          assert.equal(request.method(), 'POST');
          assert.deepEqual(request.postDataJSON(), {});
          actions.push(action.slice(1));
          const entry = jobs.find(job => job.id === action[1]);
          assert.ok(entry);
          if (action[2] === 'show') return reply({ error: { code: 'file_moved', message: 'That file was moved.' } }, 404);
          if (action[2] === 'play') return reply({ opened: true });
          // Leave a window for repeated clicks and polling during the action.
          await new Promise(resolve => setTimeout(resolve, 120));
          Object.assign(entry, action[2] === 'cancel'
            ? { status: 'cancelled', cancellable: false, retryable: true }
            : { status: 'running', cancellable: true, retryable: false });
          return reply({ id: entry.id, jobs });
        }
        throw Error(`Unexpected API request: ${pathname}`);
      });
      const url = surface === 'web' ? base : `${base}/extension/popup.html`;
      await page.goto(url);
      await page.waitForFunction(() => document.querySelectorAll('#jobs-list .job').length === 10);
      assert.equal(await page.locator('#jobs-list [data-job-id="hidden1"]').count(), 0);
      assert.equal(await page.locator('.job[data-status="running"] progress[value]').count(), 0, 'unknown/zero total remains indeterminate');
      const cancel = page.locator('button[data-job-id="running1"][data-job-action="cancel"]');
      await cancel.focus();
      const before = polls;
      await page.waitForFunction(() => document.activeElement?.getAttribute('data-job-id') === 'running1');
      const deadline = Date.now() + 5_000;
      while (polls <= before + 1 && Date.now() < deadline) {
        await new Promise(resolve => setTimeout(resolve, 20));
      }
      assert.ok(polls > before + 1, 'active queue continues polling');
      assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('data-job-id')), 'running1', 'polling preserves keyboard focus');
      const list = page.locator('#jobs-list');
      const scrollTop = await list.evaluate(element => {
        element.scrollTop = element.scrollHeight;
        return element.scrollTop;
      });
      assert.ok(scrollTop > 0, 'long queues can scroll');
      const scrollPoll = polls;
      const scrollDeadline = Date.now() + 5_000;
      while (polls <= scrollPoll + 1 && Date.now() < scrollDeadline) {
        await new Promise(resolve => setTimeout(resolve, 20));
      }
      assert.ok(polls > scrollPoll + 1, 'long queues continue polling');
      assert.equal(await list.evaluate(element => element.scrollTop), scrollTop, 'polling preserves queue scroll position');
      await cancel.evaluate(button => { button.click(); button.click(); });
      await page.waitForSelector('button[data-job-id="running1"][data-job-action="retry"]');
      assert.equal(actions.filter(([id, action]) => id === 'running1' && action === 'cancel').length, 1, 'duplicate cancellation is suppressed');
      assert.match(await page.locator('.job[data-status="cancelled"]').innerText(), /Cancelled/);
      await page.locator('button[data-job-id="recover1"][data-job-action="retry"]').click();
      await page.waitForSelector('button[data-job-id="recover1"][data-job-action="cancel"]');
      assert.equal(actions.filter(([id, action]) => id === 'recover1' && action === 'retry').length, 1);

      // Reopening the app shows recovered rows as interrupted, never as complete.
      Object.assign(jobs.find(job => job.id === 'recover1'), {
        status: 'interrupted', cancellable: false, retryable: true,
        error: { message: 'Pawket stopped before this download finished. Retry to start again.' }
      });
      await page.reload();
      await page.waitForSelector('button[data-job-id="recover1"][data-job-action="retry"]');
      assert.match(await page.locator('.job[data-status="interrupted"]').innerText(), /Retry to start again/);
      assert.equal(await page.locator('.job[data-status="done"] [data-job-action="retry"]').count(), 0, 'completed jobs cannot be retried accidentally');

      // Only files in a folder on this computer can be played and shown.
      const opens = await page.locator('.job[data-status="done"] button').evaluateAll(all => all.map(one => `${one.dataset.jobId} ${one.textContent}`));
      assert.deepEqual(opens, ['done0 Play', 'done0 Show me', 'done1 Open', 'done1 Show me']);
      await page.getByRole('button', { name: 'Play: done0' }).click();
      await page.getByRole('button', { name: 'Show me: done1' }).click();
      await page.waitForFunction(() => document.querySelector('#status').textContent === 'That file was moved.');
      assert.deepEqual(actions.slice(-2), [['done0', 'play'], ['done1', 'show']]);
      assert.equal(await page.locator('.job[data-status="done"] button').count(), 4, 'opening a file changes nothing in the list');

      // Old engines omit action flags; loading them must not invent endpoints.
      jobs = [job('legacy1', 'failed', surface, { error: { message: 'A source error.' } })];
      delete jobs[0].cancellable;
      delete jobs[0].retryable;
      await page.reload();
      await page.waitForSelector('.job[data-status="failed"]');
      assert.equal(await page.locator('#jobs-list button').count(), 0);

      // A reopened popup can see cancellation before its cleanup finishes.
      // Keep polling until the engine makes Retry available, even with no
      // queued/running rows and no action request owned by this window.
      jobs = [job('stopping1', 'cancelled', surface, { retryable: false })];
      await page.reload();
      await page.waitForSelector('.job[data-status="cancelled"]');
      assert.equal(await page.locator('#jobs-list button').count(), 0);
      await new Promise(resolve => setTimeout(resolve, 150));
      jobs[0].retryable = true;
      await page.waitForSelector('button[data-job-id="stopping1"][data-job-action="retry"]', { timeout: 5_000 });

      if (surface === 'web') {
        jobs = [job('reconnect1', 'running', surface)];
        await page.reload();
        await page.waitForSelector('button[data-job-id="reconnect1"]');
        expiredToken = true;
        await page.waitForFunction(() => document.querySelector('#status').textContent.includes('Reload this page'));
      }
      assert.deepEqual(errors, [], `${surface}: no browser exceptions`);
      await context.close();
      console.log(`${surface}: cancel, retry, restart display, authentication, focus, scroll, 10-row list and legacy API checks passed`);
    }
  } finally {
    if (browser) await browser.close();
    await new Promise(resolve => server.close(resolve));
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
