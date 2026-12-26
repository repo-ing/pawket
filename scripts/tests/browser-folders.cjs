#!/usr/bin/env node
// Offline UI check for sentences, folders, playlists and keyboard use.
// Requires Node and Playwright with Chromium:
//   node scripts/tests/browser-folders.cjs
// Runs the real generated WASM on both HTML surfaces with a mocked API.
const assert = require('node:assert/strict');
const http = require('node:http');
const fs = require('node:fs/promises');
const path = require('node:path');
const { chromium } = require('playwright');

const root = path.resolve(__dirname, '../..');
const token = 'a'.repeat(64);
const mime = { '.html': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.wasm': 'application/wasm', '.svg': 'image/svg+xml', '.png': 'image/png' };
const SONGS = 48;
const LIST = 'https://www.example.com/mix';

/** A playlist whose items come as video or as MP3. */
function playlist(url, { music = true } = {}) {
  const formats = [];
  for (let item = 1; item <= SONGS; item += 1) {
    const base = { url: `${url}/${item}`, item, label: `${item}. Song ${item}` };
    formats.push({ ...base, id: `item-${item}-best`, extension: 'mp4', kind: 'video', choice: { mode: 'video', sound: true } });
    if (music) formats.push({ ...base, id: `item-${item}-mp3`, extension: 'mp3', kind: 'audio', choice: { mode: 'audio', audio: 'mp3', kbps: 192 } });
  }
  return { source_url: url, title: 'My mix', formats, unsupported: [{ kind: 'playlist', reason: 'Only the first 48 entries are listed.' }] };
}

/** One page with an engine that queues, runs three at a time and saves. */
async function open(browser, base, surface, options = {}) {
  const context = await browser.newContext({ viewport: { width: surface === 'web' ? 1100 : 420, height: 900 } });
  const page = await context.newPage();
  const engine = { errors: [], inspected: [], posted: [], cancelled: [], opened: [], jobs: [], media: null, played: [],
    folders: [{ name: 'gym', files: 1, bytes: 2_000_000 }], music: [], musicWait: null, ...options };
  page.setDefaultTimeout(10_000);
  page.on('pageerror', error => engine.errors.push(error.message));
  if (surface === 'extension') {
    await page.addInitScript(token => {
      localStorage.setItem('pawket.connection.v1', JSON.stringify({ base: 'http://127.0.0.1:3987', token }));
      window.chrome = { tabs: { query: async () => [{ url: '' }] }, downloads: { download: async () => 1 } };
    }, token);
  }
  await page.route(/\/((v1\/.*)|(health))$/, async route => {
    const request = route.request();
    const pathname = new URL(request.url()).pathname;
    const reply = (body, status = 200) => route.fulfill({ status, json: body,
      headers: { 'access-control-allow-origin': '*', 'access-control-allow-methods': 'GET, POST, OPTIONS',
        'access-control-allow-headers': 'content-type, x-pawket-token' } });
    if (request.method() === 'OPTIONS') return reply({});
    if (pathname === '/health') return reply({ status: 'ok' });
    if (request.headers()['x-pawket-token'] !== token) engine.errors.push(`no token for ${pathname}`);
    if (pathname === '/v1/history') return reply({ entries: [] });
    if (pathname === '/v1/folder/status') return reply({ path: '/Downloads/Pawket' });
    if (pathname === '/v1/folders') return reply({ path: '/Downloads/Pawket', folders: engine.folders, apple_music: true });
    if (pathname === '/v1/folders/open') { engine.opened.push(request.postDataJSON().name); return reply({ path: '/x' }); }
    if (pathname === '/v1/folders/music') {
      engine.music.push(request.postDataJSON().name);
      await engine.musicWait;
      return reply({ added: 12, already: 3, unplayable: 1, refused: 0 });
    }
    if (pathname === '/v1/inspect') {
      const { url } = request.postDataJSON();
      engine.inspected.push(url);
      if (url.includes('broken')) return reply({ error: { code: 'x', message: 'That site didn’t answer.' } }, 502);
      return reply(engine.media?.(url) ?? playlist(url, { music: !url.includes('silent') }));
    }
    if (pathname === '/v1/jobs' && request.method() === 'POST') {
      const body = request.postDataJSON();
      engine.posted.push(body);
      const id = `j${engine.posted.length}`;
      engine.jobs.unshift({ id, title: `Song ${engine.posted.length}`, client: body.client, folder: body.folder, source_url: body.url,
        status: 'queued', bytes_done: 0, bytes_total: null, delivered: true, filename: `song-${id}.mp3`, cancellable: true, retryable: false });
      return reply({ id, jobs: engine.jobs });
    }
    if (pathname === '/v1/jobs') return reply({ jobs: engine.jobs });
    const play = pathname.match(/^\/v1\/jobs\/(j\d+)\/(play|show)$/);
    if (play) { engine.played.push(play.slice(1).join(' ')); return reply({ opened: true }); }
    const cancel = pathname.match(/^\/v1\/jobs\/(j\d+)\/cancel$/);
    if (cancel) {
      engine.cancelled.push(cancel[1]);
      Object.assign(engine.jobs.find(job => job.id === cancel[1]), { status: 'cancelled', cancellable: false, retryable: true });
      return reply({ jobs: engine.jobs });
    }
    engine.errors.push(`unexpected ${pathname}`);
    return reply({}, 404);
  });
  await page.goto((surface === 'web' ? base : `${base}/extension/popup.html`) + (options.query ?? ''));
  await page.waitForSelector('body[data-pawket-ready="true"]');
  return { page, engine, close: () => context.close() };
}

const setStatus = (engine, ids, status) => {
  for (const job of engine.jobs) if (ids.includes(job.id)) Object.assign(job, { status, cancellable: status === 'running', bytes_done: 5 });
};
const active = page => page.evaluate(() => document.activeElement?.id || document.activeElement?.tagName);
const text = (page, selector) => page.locator(selector).innerText();
const found = page => page.waitForSelector('#results:not([hidden]) .easy-button:not([hidden]):not([disabled])');
const buttons = page => page.locator('.easy-button:visible').allInnerTexts();
/** Paste as a person does, with the keyboard in the link box. */
const paste = (page, words) => page.evaluate(words => {
  const box = document.querySelector('#url-input');
  box.focus();
  const data = new DataTransfer();
  data.setData('text/plain', words);
  const event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
  // What the browser does with a paste nobody took.
  if (box.dispatchEvent(event)) document.execCommand('insertText', false, words);
}, words);

async function sentence(browser, base) {
  const { page, engine, close } = await open(browser, base, 'web');
  // Everything a screen reader is told, in order.
  await page.evaluate(() => {
    window.heard = [];
    for (const id of ['status', 'jobs-news']) {
      const line = document.getElementById(id);
      new MutationObserver(() => window.heard.push(line.textContent)).observe(line, { childList: true, characterData: true, subtree: true });
    }
  });
  await page.fill('#url-input', 'save this playlist www.example.com/mix but to ipod music folder in pawket');
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => document.querySelector('#status').textContent.startsWith('Saving'));
  assert.deepEqual(engine.inspected, [LIST]);
  assert.equal(engine.posted.length, SONGS);
  assert.deepEqual(engine.posted[0], { url: LIST, format_id: 'item-1-mp3', client: 'web', save_to_folder: true, folder: 'ipod music' });
  assert.ok(engine.posted.every(body => body.folder === 'ipod music' && body.format_id.endsWith('-mp3')));
  assert.equal(await page.inputValue('#url-input'), LIST);
  assert.equal(await page.inputValue('#into-folder'), 'ipod music');
  assert.equal(await text(page, '#status'), 'Saving 48 MP3 files to “ipod music”. You can close this window. Only the first 48 entries are listed.');
  assert.equal(await active(page), 'media-title', 'the keyboard is at the results');

  // A long queue shows what is next, not 48 rows.
  await page.waitForSelector('.job-more');
  assert.equal(await text(page, '#jobs-count'), '0 of 48 saved');
  assert.equal(await text(page, '.job-more'), '43 more waiting');
  assert.match(await text(page, '#jobs-list .job >> nth=0'), /Song 1\n/);

  // Rows stay the same elements while only their numbers change.
  setStatus(engine, ['j1', 'j2', 'j3'], 'running');
  await page.waitForSelector('.job[data-status="running"]');
  await page.evaluate(() => { window.row = document.querySelector('.job[data-status="running"]'); });
  Object.assign(engine.jobs.find(job => job.id === 'j1'), { bytes_done: 500, bytes_total: 1000 });
  await page.waitForFunction(() => window.row.textContent.includes('50%'));
  assert.ok(await page.evaluate(() => window.row.isConnected && window.row.querySelector('progress').value === 500));

  // Songs finishing one by one aren't read out; a failure and the end are.
  setStatus(engine, ['j1', 'j2'], 'done');
  await page.waitForFunction(() => document.querySelector('#jobs-count').textContent === '2 of 48 saved');
  Object.assign(engine.jobs.find(job => job.id === 'j3'), { status: 'failed', cancellable: false, retryable: true, error: { message: 'It is private.' } });
  await page.waitForFunction(() => document.querySelector('#jobs-news').textContent.includes('private'));
  engine.folders = [...engine.folders, { name: 'ipod music', files: 47, bytes: 200_000_000 }];
  setStatus(engine, engine.jobs.filter(job => job.status !== 'failed').map(job => job.id), 'done');
  await page.waitForFunction(() => document.querySelector('#jobs-news').textContent.startsWith('Finished'));
  assert.deepEqual(await page.evaluate(() => window.heard), [
    'Looking for files…', 'Starting…',
    'Saving 48 MP3 files to “ipod music”. You can close this window. Only the first 48 entries are listed.',
    'Couldn’t save: Song 3: It is private.',
    // Both lines change in one step; the status line is heard first here.
    'Only the first 48 entries are listed.', 'Finished. 47 saved, 1 didn’t work.',
  ]);
  assert.match(await text(page, '#jobs-list'), /Saved to ipod music · song-/);
  assert.equal(await page.locator('#jobs-list').getAttribute('aria-live'), null);

  // The new folder is listed and offered in the box.
  await page.waitForFunction(() => document.querySelectorAll('#folders-list li').length === 2);
  assert.match(await text(page, '#folders-list'), /ipod music\s+47 files · 200\.0 MB/);
  assert.deepEqual(await page.locator('#folder-names option').evaluateAll(all => all.map(one => one.value)), ['gym', 'ipod music']);

  // A plain link afterwards waits for a press, and says where it will go.
  await page.fill('#url-input', 'https://www.example.com/other');
  await page.keyboard.press('Enter');
  await found(page);
  assert.equal(engine.posted.length, SONGS);
  assert.equal(await text(page, '#save-where'), 'Goes in your “ipod music” folder.');
  await page.click('#more-choices summary');
  await page.fill('#into-folder', '');
  assert.ok(await page.locator('#save-where').isHidden());
  await page.click('#save-button');
  await page.waitForFunction(() => document.querySelector('#status').textContent.startsWith('Saving'));
  assert.equal('folder' in engine.posted.at(-1), false);
  assert.equal(engine.posted.at(-1).save_to_folder, true);

  // One press stops all of them, last in line first.
  // Every row's button and bar say which song they belong to.
  await page.waitForFunction(() => document.querySelectorAll('#jobs-list [aria-label]').length > 1);
  const names = await page.locator('#jobs-list [aria-label]').evaluateAll(all => all.map(e => e.getAttribute('aria-label')));
  assert.ok(names.length > 1 && new Set(names).size === names.length, names.join(' | '));
  await page.click('#cancel-jobs');
  await page.waitForFunction(() => document.querySelector('#status').textContent === '48 downloads cancelled.');
  assert.deepEqual([engine.cancelled[0], engine.cancelled.at(-1)], ['j96', 'j49']);
  assert.ok(await page.locator('#cancel-jobs').isHidden());
  assert.deepEqual(engine.errors, []);
  await close();
  return 'a whole sentence, playlist progress, quiet news, Cancel all';
}

async function carefulness(browser, base) {
  const { page, engine, close } = await open(browser, base, 'web');
  const find = async words => {
    await page.fill('#url-input', words);
    await page.click('#inspect-button');
    await page.waitForFunction(() => !document.querySelector('#url-input').disabled && !/Looking/.test(document.querySelector('#status').textContent));
  };
  // Only a likely folder: it is filled in, and Save is still a press away.
  await find('save www.example.com/mix to gym');
  assert.equal(await page.inputValue('#into-folder'), 'gym');
  assert.equal(engine.posted.length, 0);
  // Music was asked for but there is none, so nothing is saved as video.
  await find('save www.example.com/silent to my ipod folder');
  assert.equal(engine.posted.length, 0);
  assert.deepEqual(await buttons(page), ['Save 48 videos']);
  // Mistakes put the keyboard back in the box.
  await find('save this to my gym folder');
  assert.match(await text(page, '#status'), /no link in that/);
  assert.equal(await active(page), 'url-input');
  await find('www.example.com/broken');
  assert.equal(await text(page, '#status'), 'That site didn’t answer.');
  assert.equal(await active(page), 'url-input');
  assert.deepEqual(engine.errors, []);
  await close();

  // Another page or app can hand over a link, but never start a save.
  const shared = await open(browser, base, 'web', { query: '/?text=' + encodeURIComponent('save https://www.example.com/mix to my gym folder') });
  await found(shared.page);
  assert.deepEqual([shared.engine.inspected.length, shared.engine.posted.length], [1, 0]);
  assert.equal(await shared.page.inputValue('#into-folder'), '');
  await shared.close();
  return 'unclear, impossible and shared sentences start nothing';
}

async function folders(browser, base) {
  let finish;
  const { page, engine, close } = await open(browser, base, 'web', { musicWait: new Promise(resolve => { finish = resolve; }) });
  await page.getByRole('button', { name: 'Open gym' }).click();
  await page.waitForFunction(() => document.querySelector('#folders-status').textContent === '');
  const add = page.getByRole('button', { name: 'Add to Apple Music: gym' });
  await add.focus();
  await page.keyboard.press('Enter');
  const adding = page.getByRole('button', { name: 'Adding…: gym' });
  await adding.waitFor();
  assert.equal(await adding.getAttribute('aria-disabled'), 'true');
  assert.ok(await adding.evaluate(button => button === document.activeElement), 'focus stays on the button');
  await page.keyboard.press('Enter');
  finish();
  await add.waitFor();
  assert.deepEqual([engine.opened, engine.music], [['gym'], ['gym']], 'a second press while adding does nothing');
  assert.match(await text(page, '#folders-status'), /^Added 12 songs to .*Apple Music\. 3 were already there\. Apple Music can’t play 1 other file\.$/);
  // Choosing another Pawket folder shows that one's folders.
  engine.folders = [];
  await page.evaluate(() => document.dispatchEvent(new Event('pawket-folder')));
  await page.waitForSelector('#folders', { state: 'hidden' });
  assert.deepEqual(engine.errors, []);
  await close();
  return 'open, Apple Music, one press at a time';
}

async function popup(browser, base) {
  const { page, engine, close } = await open(browser, base, 'extension');
  await page.fill('#url-input', 'save www.example.com/mix to my gym folder as mp3');
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => document.querySelector('#status').textContent.startsWith('Saving'));
  assert.equal(engine.posted.length, SONGS);
  assert.deepEqual(engine.posted[0], { url: LIST, format_id: 'item-1-mp3', client: 'extension', save_to_folder: true, folder: 'gym' });
  await page.waitForSelector('#cancel-jobs:not([hidden])');
  setStatus(engine, engine.jobs.map(job => job.id), 'done');
  await page.waitForSelector('#cancel-jobs', { state: 'hidden' });
  // The folder was for that sentence only: a plain link goes to the browser.
  await page.fill('#url-input', LIST);
  await page.keyboard.press('Enter');
  await found(page);
  assert.ok(await page.locator('#save-where').isHidden());
  await page.click('#save-song');
  await page.waitForFunction(() => document.querySelector('#status').textContent.startsWith('Saving 48 MP3 files.'));
  assert.deepEqual(engine.posted.at(-1), { url: LIST, format_id: 'item-48-mp3', client: 'extension', save_to_folder: false });
  assert.deepEqual(engine.errors, []);
  await close();
  return 'sentences in the Chrome popup';
}

/** A video as YouTube has it: 4K, but nothing above 1080p plays everywhere. */
function video(url) {
  const one = (id, choice, extra = {}) => ({ id, url, extension: 'mp4', kind: 'video', choice: { mode: 'video', sound: true, ...choice }, ...extra });
  const mp3 = kbps => ({ id: `mp3-${kbps}`, url, extension: 'mp3', kind: 'audio', choice: { mode: 'audio', audio: 'mp3', kbps } });
  return { source_url: url, title: 'Grandma’s garden', formats: [
    one('2160p', { height: 2160 }), one('2160p-h264', { height: 2160, compatible: true }, { conversion: 'mp4' }),
    one('1080p', { height: 1080, compatible: true }), one('1080p-mute', { height: 1080, sound: false, compatible: true }),
    mp3(320), mp3(192), mp3(128)] };
}

/** Paste, one big button, Play: the whole way through without a choice. */
async function easy(browser, base, surface) {
  const { page, engine, close } = await open(browser, base, surface, { media: video, folders: [] });
  if (surface === 'web') {
    const first = await page.locator('main a:visible, main button:visible, main input:visible, main summary:visible').evaluateAll(all => all.map(one => one.id || one.innerText.trim()));
    assert.deepEqual(first, ['url-input', 'paste-button', 'More'], 'nothing else to press at first');
  }
  // A pasted link looks itself up, and nothing is saved yet.
  await paste(page, 'https://www.example.com/garden');
  await found(page);
  assert.deepEqual([engine.inspected.length, engine.posted.length], [1, 0]);
  assert.deepEqual(await buttons(page), ['Save video', 'Save song']);
  assert.equal(await active(page), 'media-title');
  assert.ok(await page.locator('#formats').isHidden());
  // The video that plays everywhere, not the 4K one. On a short screen the
  // page moves just enough to show how it is going.
  await page.setViewportSize({ width: surface === 'web' ? 1100 : 420, height: 600 });
  await page.keyboard.press('Tab');
  assert.equal(await active(page), 'save-video');
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => document.querySelector('#status').textContent.startsWith('Saving'));
  assert.equal(engine.posted[0].format_id, '1080p');
  assert.equal(await active(page), 'save-video', 'the keyboard stays on the button');
  await page.waitForFunction(() => {
    const row = document.querySelector('#jobs-list .job')?.getBoundingClientRect();
    return row && row.top >= 0 && row.bottom <= innerHeight;
  });
  await page.click('#save-song');
  await page.waitForFunction(() => document.querySelectorAll('#jobs-list .job').length === 2);
  assert.equal(engine.posted[1].format_id, 'mp3-192');
  // Then it can be played and found from the same place.
  for (const job of engine.jobs) Object.assign(job, { status: 'done', cancellable: false, openable: true });
  await page.waitForFunction(() => document.querySelector('#status').textContent === '');
  await page.getByRole('button', { name: 'Play: Song 2' }).click();
  await page.getByRole('button', { name: 'Show me: Song 1' }).click();
  const deadline = Date.now() + 5_000;
  while (engine.played.length < 2 && Date.now() < deadline) await new Promise(resolve => setTimeout(resolve, 20));
  assert.deepEqual(engine.played, ['j2 play', 'j1 show']);

  // The next link replaces this one instead of being added to it.
  await paste(page, 'https://www.example.com/next');
  await found(page);
  assert.equal(await page.inputValue('#url-input'), 'https://www.example.com/next');
  assert.equal(engine.inspected.at(-1), 'https://www.example.com/next');
  // More choices starts from the same video, and 4K means the real 4K.
  await page.click('#more-choices summary');
  assert.equal(await page.locator('select[name="pk-height"]').inputValue(), '1080');
  await page.selectOption('select[name="pk-height"]', '2160');
  await page.click('#save-button');
  await page.waitForFunction(() => document.querySelectorAll('#jobs-list .job').length === 3);
  assert.equal(engine.posted[2].format_id, '2160p');
  // The big button is still the easy one.
  await page.click('#save-video');
  await page.waitForFunction(() => document.querySelectorAll('#jobs-list .job').length === 4);
  assert.equal(engine.posted[3].format_id, '1080p');

  // Words being typed keep a pasted link; they are sent with Enter.
  const looked = engine.inspected.length;
  await page.fill('#url-input', 'save this playlist ');
  await paste(page, 'https://www.example.com/mix');
  assert.equal(await page.inputValue('#url-input'), 'save this playlist https://www.example.com/mix');
  assert.equal(engine.inspected.length, looked);

  // Photos get their own button, and an unticked one is left out.
  engine.media = url => ({ source_url: url, title: 'Two photos', formats: [1, 2].map(item => ({ id: `photo-${item}`, url, item, extension: 'jpg', kind: 'image', choice: { mode: 'image' } })) });
  await paste(page, '');
  await page.fill('#url-input', 'https://www.example.com/photos');
  await page.keyboard.press('Enter');
  await found(page);
  assert.deepEqual(await buttons(page), ['Save 2 photos']);
  await page.locator('input[name="pk-item"]').first().uncheck();
  assert.deepEqual(await buttons(page), ['Save 1 photo']);
  await page.click('#save-photo');
  await page.waitForFunction(() => document.querySelectorAll('#jobs-list .job').length === 5);
  assert.equal(engine.posted[4].format_id, 'photo-2');

  // An engine that doesn't describe its files still shows its list.
  engine.media = url => ({ source_url: url, title: 'Old', formats: [{ id: 'old', url, extension: 'mp4', kind: 'video' }] });
  await page.click('#more-choices summary');
  await page.fill('#url-input', 'https://www.example.com/old');
  await page.keyboard.press('Enter');
  await page.waitForSelector('#save-button:visible');
  assert.deepEqual(await buttons(page), []);
  assert.deepEqual(engine.errors, []);
  await close();
  return `paste, one big button, Play (${surface})`;
}

const easyPage = (browser, base) => easy(browser, base, 'web');
const easyPopup = (browser, base) => easy(browser, base, 'extension');

async function layout(browser, base) {
  const { page, close } = await open(browser, base, 'web', { folders: [{ name: 'a rather long folder name for a small screen', files: 1200, bytes: 9_000_000_000 }] });
  await page.fill('#url-input', LIST);
  await page.keyboard.press('Enter');
  await found(page);
  // Everything folded away is unfolded, so all of it gets checked.
  await page.evaluate(() => document.querySelectorAll('details').forEach(one => { one.open = true; }));
  await page.click('#connection-toggle');
  for (const width of [320, 375, 768, 1100]) {
    await page.setViewportSize({ width, height: 800 });
    const wide = await page.evaluate(() => {
      const limit = document.documentElement.clientWidth;
      const over = [...document.body.querySelectorAll('*')].filter(one => {
        const box = one.getBoundingClientRect();
        return box.width > 0 && box.right > limit + 1 && !one.closest('.visually-hidden, .skip-link, pre, svg');
      });
      return { scroll: document.documentElement.scrollWidth - limit, over: over.slice(0, 5).map(one => `${one.tagName}#${one.id}.${one.className}`) };
    });
    assert.deepEqual(wide, { scroll: 0, over: [] }, `nothing sticks out at ${width}px`);
  }
  // Text follows the browser's own text size.
  const size = () => page.evaluate(() => parseFloat(getComputedStyle(document.querySelector('#supported-note')).fontSize));
  const before = await size();
  await page.evaluate(() => { document.documentElement.style.fontSize = '200%'; });
  assert.ok(Math.abs(await size() / before - 2) < 0.01, 'text doubles with the browser setting');
  // Light and dark follow the computer.
  const background = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  await page.emulateMedia({ colorScheme: 'dark' });
  const dark = await background();
  await page.emulateMedia({ colorScheme: 'light' });
  assert.notEqual(await background(), dark);
  await close();
  return 'small screens, large text, light mode';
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
    // Every check has a page and an engine of its own.
    const results = await Promise.allSettled([sentence, carefulness, folders, popup, layout, easyPage, easyPopup].map(async check => {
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
