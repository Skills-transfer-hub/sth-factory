// Optional browser regression for both reading modes. Work only on a fresh demo.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { chromium } from 'playwright';

const cli = process.argv[2] ? resolve(process.argv[2]) :
  fileURLToPath(new URL('../../target/release/sth-factory' + (process.platform === 'win32' ? '.exe' : ''), import.meta.url));
const root = mkdtempSync(join(tmpdir(), 'factory-web-'));
const demo = join(root, 'sample');
const run = join(demo, 'run');
const failures = [];
let server, browser;

async function testReport(url, metadata = false) {
  const page = await browser.newPage({locale: 'fr-FR', viewport: {width: 1440, height: 960}});
  page.setDefaultTimeout(10000);
  page.on('pageerror', e => failures.push(e.message));
  page.on('console', m => { if (m.type() === 'error') failures.push(m.text()); });
  const origin = new URL(url).origin;
  await page.route('**/*', route => {
    const current = new URL(route.request().url());
    if (current.origin === origin) return route.continue();
    failures.push('Unexpected request to ' + current.origin);
    return route.abort();
  });
  await page.goto(url);
  await page.locator('#stages .task').first().waitFor();
  assert.equal(await page.locator('#stages .task').count(), 5);
  assert.equal(new URL(page.url()).hash, '');
  const save = page.getByText('Enregistrer', {exact:true});
  if (metadata) {
    assert.equal(await save.count(), 0);
    const raw = await page.locator('#payload').textContent();
    assert.doesNotMatch(raw, /free_from_cents|5000 cents must qualify|The guide includes/);
    assert.ok(JSON.parse(raw).metadata_only);
  } else {
    const download = page.waitForEvent('download');
    await save.click();
    assert.deepEqual(readFileSync(await (await download).path()),
                     readFileSync(join(run, 'tasks/acceptance/changes.patch')));
    await page.getByText('boundaries', {exact: true}).first().click();
    await page.getByRole('button', {name: /#1/}).click();
    assert.equal(await save.count(), 0);
    await page.getByText('Journaux', {exact: true}).first().click();
    assert.match(await page.locator('#detail').innerText(), /5000 cents must qualify/);
    await page.getByText('Tentatives', {exact: true}).click();
  }
  await page.locator('#theme').click();
  await page.locator('#lang').click();
  assert.equal(await page.locator('html').getAttribute('lang'), 'en');
  await page.getByText('Read the review · review').click();
  assert.equal(await page.locator('#detail h2').innerText(), 'review');
  for (const width of [320, 375, 430, 700, 780, 930, 1024, 1440]) {
    await page.setViewportSize({width, height: 900});
    assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth), 'Overflow at ' + width);
  }
  await page.close();
}

try {
  execFileSync(cli, ['demo', '--output', demo], {cwd: root, timeout: 120000});
  execFileSync(cli, ['report', '--run-dir', run, '--metadata-only', '--output', 'meta.html'], {cwd: root});
  browser = await chromium.launch();
  await testReport(pathToFileURL(join(demo, 'review.html')).href);
  await testReport(pathToFileURL(join(root, 'meta.html')).href, true);
  server = spawn(cli, ['--json', 'serve', '--run-dir', run, '--include-logs'], {
    cwd: root, stdio: ['ignore', 'pipe', 'inherit'], timeout: 90000
  });
  const stream = createInterface({input: server.stdout});
  const first = await stream[Symbol.asyncIterator]().next();
  assert.ok(!first.done, 'Server did not start');
  await testReport(JSON.parse(first.value).url);
  assert.deepEqual(failures, []);
  console.log('Offline report, metadata export and private monitor passed.');
} finally {
  if (server?.pid && server.exitCode === null && server.signalCode === null) {
    const stopped = once(server, 'exit');
    server.kill();
    await stopped;
  }
  await browser?.close();
  rmSync(root, {force:true, recursive:true});
}
