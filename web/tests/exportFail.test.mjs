import assert from 'node:assert/strict';
import test from 'node:test';
import { readFile, mkdtemp } from 'node:fs/promises';
import { createServer } from 'node:http';
import { spawn } from 'node:child_process';
import { tmpdir } from 'node:os';
import { extname, join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';

const CHROME_PATH = 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const CONTENT_TYPES = {
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.png': 'image/png',
};

async function eventually(fn, description) {
  const expires = Date.now() + 12000;
  for (;;) {
    const value = await fn();
    if (value) return value;
    if (Date.now() >= expires) throw new Error(`Timeout: ${description}`);
    await wait(40);
  }
}

test('ReportsMlView aborts all 4 exports (Paper/ML CSV/XLSX) with role=alert when all=true fails', async () => {
  const distDir = join(process.cwd(), 'dist');
  const server = createServer(async (req, res) => {
    const path = new URL(req.url, 'http://localhost').pathname;
    const fileName = path === '/' ? 'index.html' : path.slice(1);
    try {
      const contents = await readFile(join(distDir, fileName));
      res.writeHead(200, { 'Content-Type': CONTENT_TYPES[extname(fileName)] || 'application/json' });
      res.end(contents);
    } catch {
      res.writeHead(404).end();
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const profile = await mkdtemp(join(tmpdir(), 'binance-web-export-fail-'));
  const chrome = spawn(
    CHROME_PATH,
    [
      '--headless=new',
      '--disable-gpu',
      '--no-first-run',
      '--disable-background-networking',
      '--remote-debugging-port=0',
      `--user-data-dir=${profile}`,
      'about:blank',
    ],
    { windowsHide: true, stdio: 'ignore' }
  );

  let ws;
  try {
    const debugPort = await eventually(async () => {
      try {
        return (await readFile(join(profile, 'DevToolsActivePort'), 'utf8')).split('\n')[0];
      } catch {
        return undefined;
      }
    }, 'Chrome debug port');
    const [page] = await (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).json();
    ws = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((resolve) => ws.addEventListener('open', resolve, { once: true }));

    let callId = 0;
    const requests = new Map();
    ws.addEventListener('message', ({ data }) => {
      const msg = JSON.parse(data);
      const pending = requests.get(msg.id);
      if (!pending) return;
      requests.delete(msg.id);
      if (msg.error) pending.reject(new Error(msg.error.message));
      else pending.resolve(msg.result);
    });
    const cdp = (method, params = {}) => {
      const id = ++callId;
      ws.send(JSON.stringify({ id, method, params }));
      return new Promise((resolve, reject) => requests.set(id, { resolve, reject }));
    };
    const evaluate = async (expression) => {
      const result = await cdp('Runtime.evaluate', {
        expression,
        returnByValue: true,
        awaitPromise: true,
      });
      if (result.exceptionDetails) {
        throw new Error(result.exceptionDetails.exception?.description || result.exceptionDetails.text);
      }
      return result.result.value;
    };

    await cdp('Page.enable');
    await cdp('Network.enable');
    await cdp('Network.setBypassServiceWorker', { bypass: true });
    await cdp('Network.setBlockedURLs', { urls: ['*://*binance*/*'] });
    await cdp('Page.addScriptToEvaluateOnNewDocument', {
      source: `(${function () {
        const rawFetch = window.fetch.bind(window);
        const mock = (window.mock = {
          mode: 'http503',
          allCalls: 0,
          blobCount: 0,
          downloads: [],
        });
        window.WebSocket = class {
          close() {}
        };
        const origCreateObjectURL = URL.createObjectURL.bind(URL);
        URL.createObjectURL = (blob) => {
          mock.blobCount += 1;
          return origCreateObjectURL(blob);
        };
        HTMLAnchorElement.prototype.click = function () {
          mock.downloads.push(this.download || 'unknown');
        };
        const failAll = () => {
          mock.allCalls += 1;
          if (mock.mode === 'network') {
            return Promise.reject(new TypeError('mock network failure'));
          }
          if (mock.mode === 'invalid-json') {
            return Promise.resolve(new Response('{bad-json', { status: 200, headers: { 'Content-Type': 'application/json' } }));
          }
          if (mock.mode === 'json-error') {
            return Promise.resolve(Response.json({ error: 'Backend failed' }, { status: 200 }));
          }
          return Promise.resolve(Response.json({ error: 'Unavailable' }, { status: 503 }));
        };
        window.fetch = async (path, options) => {
          if (!String(path).startsWith('/api/')) return rawFetch(path, options);
          const json = (body, status = 200) => Response.json(body, { status });
          if (path === '/api/auth/status') return json({ authenticated: true });
          if (path.startsWith('/api/reports/paper?')) {
            if (new URL(path, location.href).searchParams.get('all') === 'true') return failAll();
            const summary = { count: 1, wins: 1, losses: 0, net_pnl_try: 1, fees_try: 1, win_rate_pct: 100 };
            return json({
              items: [
                {
                  id: 1,
                  day: '2024-01-01',
                  symbol: 'TESTTRY',
                  qty_try: 100,
                  net_pnl_try: 1,
                  net_pnl_pct: 1,
                  fees_try: 1,
                  entry_wall: '12',
                  exit_wall: '13',
                  entry_reason: 'FLAG',
                  exit_reason: 'TEST',
                  exit_score: 0,
                  hold_sec: 10,
                },
              ],
              total_all: 1,
              total_filtered: 1,
              page: 1,
              page_size: 40,
              filtered_summary: summary,
              all_summary: summary,
              date_range: {},
            });
          }
          if (path.startsWith('/api/reports/ml?')) {
            if (new URL(path, location.href).searchParams.get('all') === 'true') return failAll();
            const summary = { total: 1, resolved: 1, pending: 0, hits: 1, misses: 0, hit_rate_pct: 100 };
            return json({
              items: [
                {
                  day: '2024-01-01',
                  created_at: '12:00:00',
                  symbol: 'TESTTRY',
                  entry_price: 10,
                  actual_price: 11,
                  pred_15m_pct: 1.5,
                  actual_pct: 10.0,
                  hit: true,
                },
              ],
              total_all: 1,
              total_filtered: 1,
              page: 1,
              page_size: 40,
              filtered_summary: summary,
              date_range: {},
            });
          }
          if (path === '/api/ml/status')
            return json({
              hit_rate_pct: 50,
              recent_forecasts: [],
              meta: {
                oos_auc_fast_riser: 0.7,
                oos_auc_exit_reversal: 0.7,
                oos_auc_15m_up: 0.7,
                oos_auc_15m_dn: 0.7,
                oos_rmse_15m_ret: 1.2,
              },
            });
          if (path === '/api/reports') return json({});
          if (path === '/api/symbols') return json({ symbols: ['TESTTRY'] });
          return json({}, 404);
        };
        window.clickButton = (text) => {
          const btn = Array.from(document.querySelectorAll('button')).find(
            (b) => b.getClientRects().length && b.textContent.trim() === text
          );
          if (!btn) throw new Error(`Button not found: ${text}`);
          btn.click();
        };
      }.toString()})()`,
    });

    await cdp('Emulation.setDeviceMetricsOverride', {
      width: 1280,
      height: 800,
      deviceScaleFactor: 1,
      mobile: false,
    });

    const cases = [
      { tab: 'reports', button: 'Paper CSV', mode: 'http503', expected: 'HTTP 503: Unavailable' },
      { tab: 'reports', button: 'Paper Excel', mode: 'network', expected: 'Bağlantı hatası' },
      { tab: 'ml', button: 'Tahmin CSV', mode: 'invalid-json', expected: 'Geçersiz sunucu yanıtı' },
      { tab: 'ml', button: 'Tahmin Excel', mode: 'json-error', expected: 'Backend failed' },
    ];

    for (const c of cases) {
      await cdp('Page.navigate', { url: `${origin}/?tab=${c.tab}` });
      await eventually(
        () => evaluate(`Boolean(document.body?.innerText?.includes('TESTTRY'))`),
        `TESTTRY loaded on tab=${c.tab}`
      );
      await evaluate(`mock.mode = ${JSON.stringify(c.mode)}; clickButton(${JSON.stringify(c.button)});`);
      const alertText = await eventually(
        () => evaluate(`document.querySelector('[role="alert"]')?.textContent?.trim() || ''`),
        `alert shown for ${c.button} (${c.mode})`
      );
      assert.match(alertText, /Tam dışa aktarım alınamadı/);
      assert.match(alertText, /Dosya oluşturulmadı\./);
      assert.ok(alertText.includes(c.expected), `expected "${c.expected}" in alert "${alertText}"`);
      const stats = await evaluate(`({ allCalls: mock.allCalls, blobCount: mock.blobCount, downloads: mock.downloads })`);
      assert.equal(stats.allCalls, 1, `${c.button} must call all=true`);
      assert.equal(stats.blobCount, 0, `${c.button} must create zero blobs`);
      assert.deepEqual(stats.downloads, [], `${c.button} must trigger zero downloads`);
    }
  } finally {
    ws?.close();
    chrome.kill();
    server.close();
  }
});
