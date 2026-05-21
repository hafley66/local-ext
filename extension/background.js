// MV3 service worker. chrome.alarms is the only periodic primitive that survives
// SW termination (setInterval does not). On each tick: reload the dedicated tab,
// scrape it, POST the result to the local server.

const DEFAULTS = {
  targetUrl: "https://claude.ai/new#settings/usage",
  serverUrl: "http://localhost:7777/usage",
  periodMinutes: 1,
  // How to read meters out of the intercepted usage API (lodash dot-paths into
  // the response body). Defaults match the current claude.ai usage response;
  // override in the extension Options if the shape changes.
  meterPaths: [
    { label: "Current session", key: "5h", kind: "percent",
      percent: "five_hour.utilization", resetsAt: "five_hour.resets_at" },
    { label: "Weekly limit", key: "7d", kind: "percent",
      percent: "seven_day.utilization", resetsAt: "seven_day.resets_at" },
    { label: "Extra usage", key: "$", kind: "money",
      curr: "extra_usage.used_credits", max: "extra_usage.monthly_limit",
      percent: "extra_usage.utilization", scale: 100, enabled: "extra_usage.is_enabled" },
  ],
};

// Inspect these via chrome://extensions -> this extension -> "service worker".
const LOG = (...a) => console.log("[local-ext]", ...a);

async function getConfig() {
  const stored = await chrome.storage.local.get(DEFAULTS);
  const cfg = { ...DEFAULTS, ...stored };
  // The server's config.conf is the source of truth for URL/interval, so
  // editing it (or the viewer's Config pane) updates the extension too — no
  // stale chrome.storage. serverUrl stays the bootstrap to reach the server.
  try {
    const base = cfg.serverUrl.replace(/\/[^/]*$/, "/");
    const resp = await fetch(base + "config", { cache: "no-store" });
    if (resp.ok) {
      const sc = await resp.json();
      if (sc.target_url) cfg.targetUrl = sc.target_url;
      if (sc.server_url) cfg.serverUrl = sc.server_url;
      if (sc.interval_minutes) {
        cfg.periodMinutes = Math.max(1, parseInt(sc.interval_minutes, 10) || cfg.periodMinutes);
      }
    }
  } catch (_) {
    /* server down -> stored/defaults */
  }
  return cfg;
}

async function setupAlarm() {
  const { periodMinutes } = await getConfig();
  // Chrome floors alarm periods at 1 minute in packed extensions.
  const period = Math.max(1, periodMinutes);
  chrome.alarms.create("scrape", { periodInMinutes: period });
  LOG("alarm set, every", period, "min");
}

chrome.runtime.onInstalled.addListener(() => {
  setupAlarm();
  // Don't make the user wait a full minute for the first data point.
  runOnce().catch((e) => LOG("initial run failed", e));
});
chrome.runtime.onStartup.addListener(setupAlarm);

chrome.alarms.onAlarm.addListener((a) => {
  LOG("alarm fired:", a.name);
  if (a.name === "scrape") runOnce().catch((e) => LOG("scrape failed", e));
});

// Popup -> "Scrape now" / re-arm alarm after config change.
chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg && msg.cmd === "scrapeNow") {
    runOnce().then(sendResponse).catch((e) => sendResponse({ ok: false, error: String(e) }));
    return true; // keep the message channel open for the async response
  }
  if (msg && msg.cmd === "rearm") {
    setupAlarm().then(() => sendResponse({ ok: true }));
    return true;
  }
  // Pushed by relay.js from any claude.ai tab the moment a usage response lands.
  if (msg && msg.cmd === "usageCaptured") {
    handleCapture(msg.data, msg.url).catch((e) => LOG("capture error", e));
    return false; // fire-and-forget
  }
});

// --- passive capture: save usage seen on ANY tab, no driven tab needed -------
// Background-side copy of the extractor (the injected scraper has its own copy;
// injected code can't reference module scope).
function apiGetByPath(obj, path) {
  if (obj == null || !path) return undefined;
  let cur = obj;
  for (const part of String(path).split(".")) {
    if (cur == null) return undefined;
    cur = cur[part];
  }
  return cur;
}

function apiMeters(data, paths) {
  if (data == null || !Array.isArray(paths) || !paths.length) return null;
  const meters = [];
  for (const p of paths) {
    if (p.enabled && !apiGetByPath(data, p.enabled)) continue;
    const scale = typeof p.scale === "number" && p.scale !== 0 ? p.scale : 1;
    const m = { key: p.key || null, label: p.label || "", kind: p.kind === "money" ? "money" : "percent" };
    const pv = p.percent ? apiGetByPath(data, p.percent) : undefined;
    const cv = p.curr ? apiGetByPath(data, p.curr) : undefined;
    const mv = p.max ? apiGetByPath(data, p.max) : undefined;
    const rv = p.resetsAt ? apiGetByPath(data, p.resetsAt) : undefined;
    if (typeof pv === "number") m.percent = Math.round(pv * 10) / 10;
    if (typeof cv === "number") m.curr = cv / scale;
    if (typeof mv === "number") m.max = mv / scale;
    if (rv) m.resetsAt = rv;
    if (m.percent == null && m.curr != null && m.max > 0) {
      m.percent = Math.round((m.curr / m.max) * 1000) / 10;
    }
    if (m.percent != null || m.curr != null) meters.push(m);
  }
  return meters.length ? meters : null;
}

let lastCaptureMs = 0;
async function handleCapture(data, url) {
  const now = Date.now();
  if (now - lastCaptureMs < 5000) return; // throttle bursts of identical fetches
  const cfg = await getConfig();
  const meters = apiMeters(data, cfg.meterPaths);
  if (!meters) return; // not a usage payload our paths understand
  lastCaptureMs = now;

  const money = meters.find((m) => m.kind === "money");
  let percent = meters[0] ? meters[0].percent : null;
  let curr = null, max = null;
  if (money) {
    curr = money.curr;
    max = money.max;
    if (percent == null) percent = money.percent;
  }
  const record = {
    ts: new Date().toISOString(),
    url: url || null,
    percent, curr, max,
    meters,
    source: "api-passive",
    api: { url: url || null, ts: now, data },
  };
  await chrome.storage.local.set({ lastResult: record });
  try {
    const resp = await fetch(cfg.serverUrl, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(record),
    });
    await chrome.storage.local.set({
      lastStatus: {
        ts: record.ts, step: "done", source: "api-passive", apiPresent: true,
        metersCount: meters.length, percent, curr, max,
        postOk: resp.ok, postCode: resp.status, ok: resp.ok,
      },
    });
    LOG("passive capture POST", resp.status, "meters", meters.length);
  } catch (e) {
    LOG("passive POST error", e);
  }
}

async function getTargetTab(targetUrl) {
  const origin = new URL(targetUrl).origin + "/*";
  const stored = await chrome.storage.local.get("tabId");
  if (stored.tabId != null) {
    try {
      const t = await chrome.tabs.get(stored.tabId);
      if (t) return t;
    } catch (_) { /* tab gone, fall through */ }
  }
  const existing = await chrome.tabs.query({ url: origin });
  if (existing.length) {
    await chrome.storage.local.set({ tabId: existing[0].id });
    return existing[0];
  }
  const created = await chrome.tabs.create({ url: targetUrl, active: false });
  await chrome.storage.local.set({ tabId: created.id });
  return created;
}

// Resolves on 'complete' or after a timeout, so an SPA hash-only change can't hang us.
function waitForLoad(tabId, timeoutMs = 20000) {
  return new Promise((resolve) => {
    const to = setTimeout(() => {
      chrome.tabs.onUpdated.removeListener(listener);
      resolve(false);
    }, timeoutMs);
    function listener(id, info) {
      if (id === tabId && info.status === "complete") {
        clearTimeout(to);
        chrome.tabs.onUpdated.removeListener(listener);
        resolve(true);
      }
    }
    chrome.tabs.onUpdated.addListener(listener);
  });
}

async function runOnce() {
  const cfg = await getConfig();
  const diag = { ts: new Date().toISOString(), step: "start", targetUrl: cfg.targetUrl };
  try {
    LOG("tick -> target", cfg.targetUrl, "server", cfg.serverUrl);
    const tab = await getTargetTab(cfg.targetUrl);
    diag.tabId = tab.id;

    const t = await chrome.tabs.get(tab.id);
    const sameBase = t.url && t.url.split("#")[0] === cfg.targetUrl.split("#")[0];
    if (t.url === cfg.targetUrl) {
      // already exactly on target -> just refresh for fresh data
      await chrome.tabs.reload(tab.id, { bypassCache: true });
    } else if (sameBase) {
      // only the hash/route changed: set the new URL, then force a real reload
      // (a hash-only update wouldn't reload the document, and a plain reload
      // would keep the tab's OLD hash)
      await chrome.tabs.update(tab.id, { url: cfg.targetUrl });
      await chrome.tabs.reload(tab.id, { bypassCache: true });
    } else {
      // different page entirely -> navigate there
      await chrome.tabs.update(tab.id, { url: cfg.targetUrl });
    }
    diag.loadComplete = await waitForLoad(tab.id);
    diag.tabUrl = (await chrome.tabs.get(tab.id)).url;
    diag.step = "scraping";
    LOG("tab", tab.id, "at", diag.tabUrl, "loadComplete", diag.loadComplete);

    const [{ result } = {}] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      args: [{ targetUrl: cfg.targetUrl, meterPaths: cfg.meterPaths }],
      func: scrapeUsage,
    });
    await chrome.storage.local.set({ lastResult: result || null });

    diag.source = result ? result.source : null;
    diag.apiPresent = !!(result && result.api);
    diag.metersCount = result && result.meters ? result.meters.length : 0;
    diag.percent = result ? result.percent : null;
    diag.curr = result ? result.curr : null;
    diag.max = result ? result.max : null;
    diag.sampleCount = result && result.samples ? result.samples.length : 0;
    LOG("scrape:", { source: diag.source, api: diag.apiPresent, meters: diag.metersCount, percent: diag.percent });

    if (!result) {
      diag.error = "executeScript returned nothing (no access to the tab?)";
    } else {
      diag.step = "posting";
      try {
        const resp = await fetch(cfg.serverUrl, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(result),
        });
        diag.postOk = resp.ok;
        diag.postCode = resp.status;
        LOG("POST", resp.status);
      } catch (e) {
        diag.postOk = false;
        diag.error = `POST failed: ${e} — is the server running at ${cfg.serverUrl}?`;
        LOG("POST error", e);
      }
    }
    diag.step = "done";
  } catch (e) {
    diag.error = String(e);
    LOG("error", e);
  }
  diag.ok = !!diag.postOk;
  await chrome.storage.local.set({ lastStatus: diag });
  return diag;
}

// Runs in the page. Returns a Promise; executeScript awaits the resolved value.
// Sources, by authority: configured API paths > ARIA progressbar > money-row
// (2 $ + a % in one parent) > "% used" text. Raw api + samples ship for tuning.
function scrapeUsage(opts) {
  const targetUrl = (opts && opts.targetUrl) || location.href;
  const meterPaths = opts && Array.isArray(opts.meterPaths) ? opts.meterPaths : [];
  return new Promise((resolve) => {
    try {
      const tHash = new URL(targetUrl, location.href).hash;
      if (tHash && location.hash !== tHash) location.hash = tHash;
    } catch (_) { /* targetUrl had no usable hash */ }

    const MONEY_RE = /\$\s?(\d[\d,]*(?:\.\d+)?)/g;
    const PCT_RE = /(\d+(?:\.\d+)?)\s?%/g;
    const deadline = Date.now() + 8000;

    // Most reliable signal: an ARIA progressbar exposes the real numeric value,
    // so we don't have to guess from scattered "%" text.
    function readBars() {
      const bars = [];
      document.querySelectorAll('[role="progressbar"]').forEach((el) => {
        const now = parseFloat(el.getAttribute("aria-valuenow"));
        const max = parseFloat(el.getAttribute("aria-valuemax"));
        let pct = null;
        if (!isNaN(now)) pct = !isNaN(max) && max > 0 ? (now / max) * 100 : now;
        const label = (el.getAttribute("aria-label") || el.getAttribute("aria-valuetext") || "").trim();
        bars.push({ pct, now: isNaN(now) ? null : now, max: isNaN(max) ? null : max, label });
      });
      return bars;
    }

    // The MAIN-world interceptor (inject_main.js) stashes the latest "usage"
    // API response on this attribute. DOM is the only channel both worlds share.
    function readApi() {
      try {
        const raw = document.documentElement.getAttribute("data-le-usage");
        return raw ? JSON.parse(raw) : null;
      } catch (_) {
        return null;
      }
    }

    // Read a value out of the API JSON by a lodash-style dot-path ("a.b.0.c").
    // No eval (MV3 and page CSP forbid it) — just walk the keys.
    function getByPath(obj, path) {
      if (obj == null || !path) return undefined;
      let cur = obj;
      for (const part of String(path).split(".")) {
        if (cur == null) return undefined;
        cur = cur[part];
      }
      return cur;
    }

    // Build meters from the captured API JSON using user-configured paths.
    // Each entry: { label, kind:"percent"|"money", key?, percent?, curr?, max?,
    // resetsAt?, scale?, enabled? } — the path fields are dot-paths into the
    // response body. Real paths live in extension storage, not in this repo.
    function metersFromConfig(api, paths) {
      if (!api || api.data == null || !Array.isArray(paths) || !paths.length) return null;
      const root = api.data;
      const meters = [];
      for (const p of paths) {
        if (p.enabled && !getByPath(root, p.enabled)) continue;
        const scale = typeof p.scale === "number" && p.scale !== 0 ? p.scale : 1;
        const m = { key: p.key || null, label: p.label || "", kind: p.kind === "money" ? "money" : "percent" };
        const pv = p.percent ? getByPath(root, p.percent) : undefined;
        const cv = p.curr ? getByPath(root, p.curr) : undefined;
        const mv = p.max ? getByPath(root, p.max) : undefined;
        const rv = p.resetsAt ? getByPath(root, p.resetsAt) : undefined;
        if (typeof pv === "number") m.percent = Math.round(pv * 10) / 10;
        if (typeof cv === "number") m.curr = cv / scale;
        if (typeof mv === "number") m.max = mv / scale;
        if (rv) m.resetsAt = rv;
        if (m.percent == null && m.curr != null && m.max > 0) {
          m.percent = Math.round((m.curr / m.max) * 1000) / 10;
        }
        if (m.percent != null || m.curr != null) meters.push(m);
      }
      return meters.length ? meters : null;
    }

    // Your work layout: the tightest element holding 2 money values + a percent
    // is the usage row; lower money = used, higher = limit.
    function findMoneyRow() {
      let best = null;
      const els = document.body ? document.body.querySelectorAll("*") : [];
      for (const el of els) {
        const t = el.textContent || "";
        if (t.indexOf("$") < 0 || t.indexOf("%") < 0) continue;
        const moneys = [...t.matchAll(MONEY_RE)].map((m) => parseFloat(m[1].replace(/,/g, "")));
        const pcts = [...t.matchAll(PCT_RE)].map((m) => parseFloat(m[1]));
        if (moneys.length >= 2 && pcts.length >= 1) {
          if (!best || t.length < best.len) best = { moneys, pcts, len: t.length };
        }
      }
      return best;
    }

    function scan() {
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      const money = [], pcts = [], samples = [];
      let plan = null, session = null, resetsIn = null, usedText = null;
      let node;
      while ((node = walker.nextNode())) {
        const text = (node.nodeValue || "").trim();
        if (!text) continue;

        // Labels seen on the usage page (e.g. a plan tier "<name> (5x)",
        // "Current session", "Resets in 20 min", "50% used"). First match wins.
        if (!plan) {
          const pm = text.match(/([A-Za-z]+)\s*\(\s*(\d+x)\s*\)/i);
          if (pm) plan = `${pm[1]} (${pm[2]})`;
        }
        if (!session && /current session/i.test(text)) session = text;
        if (!resetsIn && /resets?\b/i.test(text)) resetsIn = text;
        if (!usedText && /\d+(?:\.\d+)?\s*%\s*used/i.test(text)) usedText = text;

        const hitMoney = [], hitPct = [];
        let m;
        MONEY_RE.lastIndex = 0;
        while ((m = MONEY_RE.exec(text))) hitMoney.push(parseFloat(m[1].replace(/,/g, "")));
        PCT_RE.lastIndex = 0;
        while ((m = PCT_RE.exec(text))) hitPct.push(parseFloat(m[1]));
        if (hitMoney.length || hitPct.length) {
          samples.push({ text, money: hitMoney, pct: hitPct });
          money.push(...hitMoney);
          pcts.push(...hitPct);
        }
      }
      return { money, pcts, samples, plan, session, resetsIn, usedText };
    }

    const apiDeadline = Date.now() + 5000; // wait for the usage fetch before DOM fallback
    (function attempt() {
      const bars = readBars();
      const api = readApi();
      const meters = metersFromConfig(api, meterPaths);
      const row = findMoneyRow();
      const r = scan();
      const haveOther =
        bars.some((b) => b.pct != null) || row || r.usedText || r.money.length || r.pcts.length;
      const ready = meters || Date.now() > deadline || (haveOther && Date.now() > apiDeadline);
      if (ready) {
        // Summary fields (popup + single-bar fallback). API meters win.
        let percent = null, curr = null, max = null, source = "text";
        if (meters) {
          source = "api";
          const moneyMeter = meters.find((m) => m.kind === "money");
          if (meters[0]) percent = meters[0].percent;
          if (moneyMeter) {
            curr = moneyMeter.curr;
            max = moneyMeter.max;
            if (percent == null) percent = moneyMeter.percent;
          }
        } else {
          const bar = bars.find((b) => b.pct != null);
          if (bar) {
            percent = Math.round(bar.pct * 10) / 10;
            source = "progressbar";
          } else if (row && row.pcts.length) {
            percent = row.pcts[0];
            source = "money-row";
          } else if (r.usedText) {
            const pm = r.usedText.match(/(\d+(?:\.\d+)?)\s*%/);
            if (pm) percent = parseFloat(pm[1]);
          }
          const moneys = row && row.moneys.length >= 2 ? row.moneys : r.money;
          const s = [...new Set(moneys)].sort((a, b) => a - b);
          if (s.length >= 1) curr = s[0];
          if (s.length >= 2) max = s[s.length - 1];
          if (row) source = "money-row";
        }
        resolve({
          ts: new Date().toISOString(),
          url: location.href,
          percent, curr, max,
          meters: meters || null,
          plan: r.plan,
          session: r.session,
          resetsIn: r.resetsIn,
          usedText: r.usedText,
          source,
          bars,
          api,
          percents: r.pcts,
          money: r.money,
          samples: r.samples.slice(0, 40),
        });
      } else {
        setTimeout(attempt, 500);
      }
    })();
  });
}
