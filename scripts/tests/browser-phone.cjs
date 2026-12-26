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
const media = (url, items) => ({ source_url: url, title: 'A clip', unsupported: [], formats: items ? Array.from({ length: items }, (_, index) => (
  { id: `a${index + 1}`, url, extension: 'mp3', kind: 'audio', item: index + 1, label: `Song ${index + 1}`, choice: { mode: 'audio', audio: 'mp3', kbps: 192 } }
)) : [
  { id: 'v', url, extension: 'mp4', kind: 'video', width: 1920, height: 1080, choice: { mode: 'video', sound: true, everywhere: true } },
  { id: 'a', url, extension: 'mp3', kind: 'audio', choice: { mode: 'audio', audio: 'mp3', kbps: 192 } },
] });

/** A button may paste, as on an iPhone. Empty words are a No to its question. */
const letPaste = words => {
  window.clipboardWords = words;
  const [supported, run] = [document.queryCommandSupported.bind(document), document.execCommand.bind(document)];
  document.queryCommandSupported = name => name === 'paste' || supported(name);
  document.execCommand = name => {
    if (name !== 'paste') return run(name);
    if (!window.clipboardWords.trim() || !document.activeElement.matches('input')) return false;
    const data = new DataTransfer();
    data.setData('text/plain', window.clipboardWords);
    document.activeElement.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
    return true;
  };
};

/** The size a person chose for text on an iPhone, as only Safari tells it. */
const letGrow = size => {
  const look = window.getComputedStyle.bind(window);
  window.getComputedStyle = element => element.id === 'text-size' ? { getPropertyValue: () => `${size}px` } : look(element);
};

/** One page with an engine of its own. */
async function open(browser, base, { phone = false, hash = '', on = false, light = false, width, height = 844, agent, clipboard, textSize, language, always = { can: true, on: false } } = {}) {
  const context = await browser.newContext({ viewport: { width: width ?? (phone ? 390 : 1100), height }, colorScheme: light ? 'light' : 'dark', userAgent: agent, locale: language, isMobile: phone, hasTouch: phone });
  if (clipboard) await context.addInitScript(letPaste, clipboard);
  if (textSize) await context.addInitScript(letGrow, textSize);
  const page = await context.newPage();
  const engine = { errors: [], asked: [], posted: [], jobs: [], taken: [], key: phone ? key : token, down: false,
    phone: on ? { on, link: `http://192.168.1.20:3988/#k=${key}` } : { on }, problem: null, made: 0, always: { ...always }, stuck: null };
  page.setDefaultTimeout(10_000);
  page.on('pageerror', error => engine.errors.push(error.message));
  page.on('download', file => engine.taken.push(file.suggestedFilename()));
  await page.route(/\/((v1\/.*)|(health))$/, async route => {
    const request = route.request();
    const { pathname } = new URL(request.url());
    const reply = (body, status = 200) => route.fulfill({ status, json: body });
    if (engine.down) return route.abort();
    if (pathname.startsWith('/v1/files/')) return route.continue();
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
      if (action === 'off') {
        engine.phone = { on: false };
        engine.always.on = false;
      }
      return reply(engine.phone);
    }
    if (!phone && pathname.startsWith('/v1/always')) {
      const action = pathname.split('/')[3];
      if (action && engine.stuck) return reply({ error: { code: 'cannot_start', message: engine.stuck } }, 409);
      if (action) engine.always.on = action === 'on';
      return reply(engine.always);
    }
    if (phone && pathname === '/v1/phone') return reply({ on: true, link: `${base}/#k=${key}`, lasting: `http://my-mac.local:3988/#k=${key}` });
    if (pathname === '/v1/inspect') {
      if (engine.hold) return new Promise(() => {});
      if (engine.refuse) return reply({ error: { code: 'nothing', message: engine.refuse } }, 422);
      return reply(media(request.postDataJSON().url, engine.items));
    }
    if (pathname === '/v1/jobs' && request.method() === 'POST') {
      const body = request.postDataJSON();
      engine.posted.push(body);
      const id = `j${engine.posted.length}`;
      engine.jobs.unshift({ id, title: 'A clip', client: body.client, source_url: body.url, status: 'running',
        bytes_done: 5, bytes_total: 10, delivered: false, cancellable: true, retryable: false });
      return reply({ id, jobs: engine.jobs });
    }
    const change = pathname.match(/^\/v1\/jobs\/(\w+)\/(cancel|retry)$/);
    if (change) {
      const isRetry = change[2] === 'retry';
      Object.assign(engine.jobs.find(job => job.id === change[1]), { status: isRetry ? 'running' : 'cancelled', cancellable: isRetry, retryable: !isRetry, error: null });
      return reply({ jobs: engine.jobs });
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

  // Always ready: offered once a phone can use it, and off until asked for.
  const always = page.locator('#always-switch');
  await page.waitForSelector('#always');
  assert.equal(await always.isChecked(), false, 'off at first');
  await page.click('#always .pk-switch');
  await page.waitForFunction(() => !document.querySelector('#always-switch').disabled);
  assert.ok(await always.isChecked() && engine.always.on);
  engine.stuck = 'Move Pawket to your Applications folder first.';
  await always.press('Space');
  await page.waitForFunction(() => document.querySelector('#phone-status').textContent !== '');
  assert.equal(await text(page, '#phone-status'), engine.stuck);
  assert.ok(await always.isChecked(), 'still what the computer does');
  engine.stuck = null;

  await page.click('#phone-forget');
  await page.waitForFunction(before => document.querySelector('#phone-qr path').getAttribute('d') !== before, first);
  assert.equal(await text(page, '#phone-status'), 'New code. Phones need to scan it again.');

  await page.click('#phone-switch');
  await page.waitForSelector('#phone-code', { state: 'hidden' });
  assert.equal(await text(page, '#phone-switch'), 'Turn on');
  assert.equal(await page.locator('#phone-forget').isVisible(), false);
  await page.waitForSelector('#always', { state: 'hidden' });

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

  // A computer where Pawket can't open by itself doesn't mention it.
  const plain = await open(browser, base, { hash: '#phone', on: true, always: { can: false, on: false } });
  await plain.page.waitForSelector('#phone-qr svg path');
  for (let i = 0; i < 100 && !plain.engine.asked.includes('/v1/always'); i++) await plain.page.waitForTimeout(20);
  assert.ok(plain.engine.asked.includes('/v1/always'));
  await plain.page.waitForTimeout(100);
  assert.equal(await plain.page.locator('#always').isVisible(), false);
  await plain.close();
  return 'turn on, code, always ready, new code, turn off, no Wi-Fi, link to it';
}

const step = (page, name) => page.waitForFunction(name => document.documentElement.dataset.step === name, name);
const title = page => text(page, '#step-title');
/** The one bright button, which has to be on the screen without scrolling. */
async function mainButton(page) {
  const buttons = page.locator('.step-actions .easy-button:visible');
  const box = await buttons.last().boundingBox();
  assert.ok(box.height >= 44, 'easy to tap');
  assert.ok(box.y >= 0 && box.y + box.height <= page.viewportSize().height, 'on the screen');
  return buttons.last().innerText();
}
/** Paste, as holding the box and tapping Paste does. */
const paste = (page, words) => page.locator('#url-input').evaluate((box, words) => {
  const data = new DataTransfer();
  data.setData('text/plain', words);
  const event = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true });
  if (box.dispatchEvent(event)) box.value += words;
}, words);

async function onPhone(browser, base) {
  const { page, engine, close } = await open(browser, base, { phone: true, hash: `#k=${key}`, agent: iPhone, light: true });
  for (const id of ['paste-button', 'inspect-button', 'more', 'folders', 'history', 'into-folder', 'jobs', 'step-back']) {
    assert.equal(await page.locator(`#${id}`).isVisible(), false, `${id} is not for this step`);
  }
  assert.equal(await page.evaluate(() => getComputedStyle(document.body).backgroundColor), 'rgb(8, 9, 10)', 'dark on a light phone');
  assert.equal(new URL(page.url()).hash, `#k=${key}`, 'a bookmark keeps the key');
  assert.equal(await text(page, '#step-count'), 'Step 1 of 3');

  // Something that isn't a link doesn't stay in the way.
  await paste(page, 'see you at eight');
  await says(page, 'That’s not a link');
  assert.equal(await page.inputValue('#url-input'), '');
  assert.deepEqual(engine.asked.filter(path => path === '/v1/inspect'), []);

  // One question at a time.
  await paste(page, LINK);
  await step(page, 'choose');
  assert.equal(await title(page), 'Video or song?');
  assert.equal(await text(page, '#step-subject'), 'A clip');
  assert.equal(await page.locator('#url-input').isVisible(), false);
  assert.equal(await page.locator('#more-choices').isVisible(), false, 'the best version is picked already');
  assert.ok(await fits(page));
  await page.tap('#step-back');
  await step(page, 'paste');
  assert.equal(await page.inputValue('#url-input'), '', 'ready for another link');
  await paste(page, LINK);
  await step(page, 'choose');
  await page.tap('#save-video');
  await step(page, 'getting');
  assert.deepEqual(engine.posted, [{ url: LINK, format_id: 'v', client: 'phone', save_to_folder: false }]);
  await page.waitForFunction(() => document.querySelector('#step-progress').textContent === '50%');
  assert.equal(await page.locator('#repo-cat').evaluate(cat => cat.style.getPropertyValue('--level')), '50%', 'the cat fills up');

  // The phone locks half way, and the save finishes meanwhile.
  engine.down = true;
  await step(page, 'trouble');
  assert.equal(await title(page), 'Can’t reach your computer');
  finish(engine);
  engine.down = false;
  await step(page, 'ready');
  assert.equal(await mainButton(page), 'Save to this phone');
  assert.equal(await page.getAttribute('#take', 'download'), 'a-clip.mp4');
  assert.match(await text(page, '#step-note'), /tap Download/);
  assert.deepEqual(engine.taken, [], 'whoever was away is asked first');

  // The phone may drop the page; it comes back to the same step, even
  // without the key in the address.
  await page.goto(`${base}/phone`);
  await step(page, 'ready');
  await page.waitForTimeout(700);
  assert.deepEqual(engine.taken, [], 'nor does a page nobody touched take it');
  await page.tap('#take');
  await step(page, 'find');
  assert.deepEqual(engine.taken, ['a-clip.mp4']);
  assert.equal(await title(page), 'Put it in your Photos');
  assert.equal(await page.locator('#step-places li').count(), 3);
  assert.equal(await page.getAttribute('#take', 'download'), 'a-clip.mp4', 'it can be saved again');
  assert.equal(await mainButton(page), 'Save something else');
  await page.tap('#step-go');
  await step(page, 'paste');
  assert.ok(await page.locator('#earlier').isVisible(), 'still there for later');
  await page.tap('#earlier summary');
  assert.equal(await page.getAttribute('#earlier-files a', 'download'), 'a-clip.mp4');

  // Pawket in the Share menu: the code is the one that lasts.
  await page.waitForSelector('#one-tap:not([hidden])');
  await page.tap('#one-tap summary');
  assert.equal(await asked(page, '#get-shortcut'), `import-shortcut?name=Pawket&url=${base}/Pawket.shortcut`);
  assert.equal(await page.locator('#connect-shortcut').isVisible(), false, 'one thing at a time');
  await page.tap('#get-shortcut');
  assert.ok(await page.locator('#one-tap li').first().isVisible(), 'the steps stay while they are followed');
  await comeBack(page);
  assert.equal(await page.locator('#get-shortcut').isVisible(), false);
  assert.equal(await asked(page, '#connect-shortcut'), `run-shortcut?name=Pawket&input=text&text=http://my-mac.local:3988/#k=${key}`);
  await page.tap('#connect-shortcut');
  await page.waitForSelector('.shortcut-used', { state: 'visible' });
  await page.tap('#shortcut-again');
  await page.waitForSelector('#get-shortcut', { state: 'visible' });
  assert.ok(await fits(page));

  // A new code from the computer replaces the old one.
  engine.key = 'f'.repeat(32);
  await paste(page, LINK);
  await step(page, 'connect');
  await page.evaluate(key => { location.hash = `#k=${key}`; }, engine.key);
  await step(page, 'paste');
  assert.deepEqual(engine.errors, []);
  await close();
  return 'paste, choose, save, lock and come back, take the file, new code';
}

/** What a link asks of the Shortcuts app. */
const asked = async (page, link) => {
  const href = await page.getAttribute(link, 'href');
  assert.ok(href.startsWith('shortcuts://'), href);
  return decodeURIComponent(href.slice('shortcuts://'.length));
};

/** Another app was open, and now the page is again. */
const comeBack = page => page.evaluate(() => { document.dispatchEvent(new Event('visibilitychange')); });

/** One tap for the link, one for what to save, and the file comes by itself. */
async function quickly(browser, base) {
  const { page, engine, close } = await open(browser, base, { phone: true, width: 320, height: 500, hash: `#k=${key}`, agent: iPhone, clipboard: ' ' });
  assert.equal(await mainButton(page), 'Paste');
  await page.tap('#step-go');
  await says(page, 'Nothing was pasted');
  await page.evaluate(link => { window.clipboardWords = link; }, `Look at this ${LINK}`);
  await page.tap('#step-go');
  await step(page, 'choose');
  assert.equal(await page.evaluate(() => document.activeElement.matches('input')), false, 'no keyboard in the way');
  await page.tap('#save-video');
  await step(page, 'getting');
  assert.match(await text(page, '#step-note'), /tap Download/);
  await page.waitForFunction(() => document.querySelector('#step-spoken').textContent === '50%');
  assert.equal(await page.locator('#step-spoken').getAttribute('role'), 'status', 'said aloud');
  finish(engine);
  await step(page, 'find');
  assert.deepEqual(engine.taken, ['a-clip.mp4'], 'once');
  assert.ok(await page.locator('#take').isVisible(), 'and again when it didn’t come');
  // The shortcut would have saved these steps.
  assert.equal(await text(page, '#one-tap-title'), 'Skip these steps next time');
  assert.equal(await page.locator('#earlier').isVisible(), false);
  await page.tap('#one-tap summary');
  await page.tap('#get-shortcut');
  assert.equal(await title(page), 'Put it in your Photos', 'nothing moves before they are back');
  await comeBack(page);

  // The same video, now straight into Photos.
  await step(page, 'ready');
  assert.equal(await mainButton(page), 'Save to Photos');
  assert.match(await text(page, '#step-note'), /tap Open/);
  assert.equal(await page.getAttribute('#take', 'download'), null);
  const file = engine.jobs[0].url;
  assert.equal(await asked(page, '#take'), `run-shortcut?name=Pawket&input=text&text=http://my-mac.local:3988/#k=${key}\n${file}`);
  await page.tap('#take');
  await step(page, 'find');
  assert.equal(await title(page), 'Look in your Photos');
  assert.deepEqual(engine.taken, ['a-clip.mp4'], 'not to Files as well');

  // The phone may drop the page while Shortcuts is open.
  await page.reload();
  await step(page, 'find');
  assert.equal(await title(page), 'Look in your Photos');
  const saves = await page.evaluate(() => localStorage.getItem('pawket.saves.v1'));
  await page.evaluate(() => localStorage.setItem('pawket.saves.v1', localStorage.getItem('pawket.saves.v1').replace(/"sent_at":[0-9.]+/, '"sent_at":1')));
  await page.reload();
  await step(page, 'paste');
  await page.evaluate(saves => localStorage.setItem('pawket.saves.v1', saves), saves);
  await page.reload();
  await step(page, 'find');

  // It wasn't there: the file itself, and the shortcut is offered again.
  assert.equal(await page.getAttribute('#take', 'download'), 'a-clip.mp4');
  await page.tap('#take');
  await page.waitForFunction(() => document.querySelector('#step-title').textContent === 'Put it in your Photos');
  assert.deepEqual(engine.taken, ['a-clip.mp4', 'a-clip.mp4']);
  assert.equal(await text(page, '#one-tap-title'), 'Skip these steps next time');
  await page.tap('#step-go');
  await step(page, 'paste');
  assert.equal(await mainButton(page), 'Paste');
  assert.ok(await fits(page));
  assert.deepEqual(engine.errors, []);
  await close();
  return 'the Paste button, a file that comes by itself, the shortcut to Photos';
}

/** Text at twice its size, as some people have their phone. */
async function bigText(browser, base) {
  for (const [textSize, percent] of [[17, 100], [14, 100], [23, 135], [53, 200]]) {
    const { page, engine, close } = await open(browser, base, { phone: true, width: 320, height: 568, hash: `#k=${key}`, agent: iPhone, clipboard: LINK, textSize });
    assert.equal(await page.evaluate(() => document.documentElement.style.fontSize), `${percent}%`);
    const reachable = async () => {
      // The arrow sticks out a little while it turns.
      await page.evaluate(() => Promise.all([...document.querySelectorAll('.chevron')].flatMap(it => it.getAnimations()).map(it => it.finished)));
      assert.ok(await fits(page), `fits across at ${percent}%`);
      const cut = await page.evaluate(() => [...document.querySelectorAll('button, a, p, h1, li, summary, label')]
        .filter(it => it.checkVisibility() && !it.classList.contains('visually-hidden') && !it.classList.contains('skip-link') && it.scrollWidth > it.clientWidth + 1 && getComputedStyle(it).display !== 'inline')
        .map(it => it.id || it.className || it.textContent));
      assert.deepEqual(cut, [], `nothing is cut off at ${percent}%`);
      const outside = await page.evaluate(() => [...document.querySelectorAll('header *, main *')]
        .filter(it => it.checkVisibility() && !it.closest('.visually-hidden, svg') && it.getBoundingClientRect().right > innerWidth + 1)
        .map(it => it.id || it.className || it.tagName));
      assert.deepEqual(outside, [], `nothing runs off the screen at ${percent}%`);
      const skip = await page.locator('.skip-link').evaluate(it => it.getBoundingClientRect().bottom);
      assert.ok(skip <= 0, `the link for keyboards stays out of sight at ${percent}%`);
    };
    await reachable();
    // What Safari's own bars leave of a small phone.
    const seen = async button => {
      const box = await page.locator(button).boundingBox();
      assert.ok(box.y + box.height <= (percent > 160 ? 460 : 540), `${button} is on the screen at ${percent}%, not at ${box.y + box.height}`);
    };
    await seen('#step-go');
    await page.tap('#step-go');
    await step(page, 'choose');
    await reachable();
    await seen('#save-video');
    await page.tap('#save-video');
    await step(page, 'getting');
    await reachable();
    finish(engine);
    await step(page, 'find');
    await page.tap('#one-tap summary');
    await reachable();
    assert.deepEqual(engine.errors, []);
    await close();
  }
  return 'text up to twice its size';
}

/** What is on the screen and what a screen reader is told, a line each. */
const words = page => page.evaluate(() => {
  const lines = [];
  const seen = document.createTreeWalker(document.body, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT);
  while (seen.nextNode()) {
    const node = seen.currentNode;
    const element = node.nodeType === Node.TEXT_NODE ? node.parentElement : node;
    if (!element.checkVisibility() || element.closest('[translate="no"], #step-subject, script')) continue;
    if (node === element) lines.push(node.getAttribute('aria-label'), node.placeholder);
    else lines.push(node.data);
  }
  return lines.map(line => (line || '').trim()).filter(line => /[a-z]{2}/i.test(line));
});

/** Every step in the phone's language: nothing on it is still in English. */
async function languages(browser, base) {
  const walk = async language => {
    const steps = [];
    const { page, engine, close } = await open(browser, base, { phone: true, width: 320, height: 500, hash: `#k=${key}`, agent: iPhone, clipboard: ' ', language });
    const look = async () => { assert.ok(await fits(page), `fits across in ${language}`); steps.push(await words(page)); };
    await look();
    await page.tap('#step-go');
    await page.waitForFunction(() => document.querySelector('#status').textContent !== '');
    await look();
    engine.refuse = 'No files found at that link.';
    await paste(page, LINK);
    await step(page, 'trouble');
    await look();
    engine.refuse = null;
    await page.tap('#step-go');
    await step(page, 'choose');
    await look();
    await page.tap('#save-video');
    await step(page, 'getting');
    const showsPercent = is => page.waitForFunction(is => document.querySelector('#step-progress').textContent.includes('%') === is, is);
    await showsPercent(true);
    engine.jobs[0].bytes_total = null;
    await showsPercent(false);
    await look();
    finish(engine);
    await step(page, 'find');
    await page.tap('#one-tap summary');
    await look();
    await page.tap('#get-shortcut');
    await comeBack(page);
    await step(page, 'ready');
    await look();
    await page.tap('#take');
    await step(page, 'find');
    await look();
    await page.tap('#step-go');
    await step(page, 'paste');
    await page.tap('#earlier summary');
    await look();
    engine.items = 3;
    await paste(page, LINK);
    await step(page, 'choose');
    await page.tap('#more-choices summary');
    await look();
    await page.tap('#save-song');
    await step(page, 'many');
    await look();
    const lang = await page.getAttribute('html', 'lang');
    assert.deepEqual(engine.errors, []);
    await close();
    return { steps, lang };
  };
  const [english, ...others] = await Promise.all(['en-US', 'es-MX', 'es-ES', 'pt-BR', 'pt-PT'].map(walk));
  assert.equal(english.lang, 'en');
  assert.deepEqual(others.map(it => it.lang), ['es', 'es-ES', 'pt-BR', 'pt-PT']);
  // The same in any language: names, and what a file is.
  const same = /^(Pawket|repo\.ing|MP3.*|\d+ kbps|(Video|Audio)( \d+)?|Downloads|Cancelar?)$/;
  for (const { steps, lang } of others) {
    steps.forEach((lines, index) => assert.equal(lines.length, english.steps[index].length,
      `${lang}: all of it is there: ${JSON.stringify([lines, english.steps[index]])}`));
    const left = steps.flatMap((lines, index) => lines.filter((line, at) => line === english.steps[index][at] && !same.test(line)));
    assert.deepEqual(left, [], `${lang}: still in English`);
  }
  return 'Spanish and Portuguese, on both sides of the ocean';
}

async function mistakes(browser, base) {
  const { page, engine, close } = await open(browser, base, { phone: true, width: 320, height: 500, hash: `#k=${key}`, agent: iPhone });
  // A link with nothing in it.
  engine.refuse = 'This page has no video.';
  await paste(page, LINK);
  await step(page, 'trouble');
  assert.equal(await text(page, '#step-help'), engine.refuse);
  assert.equal(await mainButton(page), 'Try again');
  engine.refuse = null;
  await page.tap('#step-go');
  await step(page, 'choose');
  // A save that stops, and is tried again.
  await page.tap('#save-song');
  await step(page, 'getting');
  Object.assign(engine.jobs[0], { status: 'failed', cancellable: false, retryable: true, error: { code: 'x', message: 'The site hung up.' } });
  await step(page, 'trouble');
  assert.equal(await text(page, '#step-help'), 'The site hung up.');
  await page.tap('#step-go');
  await step(page, 'getting');
  // Changed their mind.
  await page.tap('#step-back');
  await step(page, 'paste');
  await page.waitForFunction(() => document.querySelector('#status').textContent === 'Download cancelled.');
  assert.equal(engine.jobs[0].status, 'cancelled');
  // A link that takes too long.
  engine.hold = true;
  await paste(page, LINK);
  await step(page, 'looking');
  await page.tap('#step-back');
  await step(page, 'paste');
  engine.hold = false;
  await paste(page, LINK);
  await step(page, 'choose');
  assert.ok(await fits(page));
  assert.deepEqual(engine.errors, []);
  await close();

  // A playlist: every file has a button of its own.
  const list = await open(browser, base, { phone: true, width: 320, hash: `#k=${key}`, agent: iPhone });
  list.engine.items = 3;
  await paste(list.page, LINK);
  await step(list.page, 'choose');
  assert.ok(await list.page.locator('#more-choices').isVisible(), 'pick from the list');
  assert.equal(await text(list.page, '#save-song'), 'Save 3 songs');
  await list.page.tap('#save-song');
  await step(list.page, 'many');
  await list.page.waitForFunction(() => document.querySelectorAll('#step-files li').length === 3);
  finish(list.engine, 'three.mp3');
  await list.page.waitForSelector('#step-files a');
  assert.equal(await title(list.page), '1 of 3 ready');
  assert.ok(await fits(list.page));
  assert.deepEqual(list.engine.errors, []);
  await list.close();
  return 'wrong links, a failed save, cancel, too slow, a playlist';
}

async function strangers(browser, base) {
  const { page, engine, close } = await open(browser, base, { phone: true, width: 320 });
  await step(page, 'connect');
  assert.equal(await page.locator('#url-input').isVisible(), false);
  assert.deepEqual(engine.asked, [], 'nothing is asked without a key');
  assert.ok(await fits(page));
  await close();

  const android = await open(browser, base, { phone: true, width: 320, hash: `#k=${key}`, agent: 'Mozilla/5.0 (Linux; Android 16) Chrome/150 Mobile' });
  await android.page.goto(`${base}/phone?text=${encodeURIComponent(`Look ${LINK}`)}#k=${key}`);
  await step(android.page, 'choose');
  await android.page.tap('#save-song');
  await step(android.page, 'getting');
  finish(android.engine, 'a-clip.mp3');
  await step(android.page, 'find');
  assert.deepEqual(android.engine.taken, ['a-clip.mp3']);
  assert.equal(await android.page.locator('#step-note').isVisible(), false);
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
      if (pathname.startsWith('/v1/files/') || pathname === '/Pawket.shortcut') {
        response.writeHead(200, { 'Content-Type': 'application/octet-stream', 'Content-Disposition': 'attachment' });
        return response.end('a file');
      }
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
    const results = await Promise.allSettled([computer, onPhone, quickly, bigText, languages, mistakes, strangers].map(async check => {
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
