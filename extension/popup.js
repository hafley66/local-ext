const $ = (id) => document.getElementById(id);
function set(id, text, cls) {
  const el = $(id);
  el.textContent = text;
  el.className = "v" + (cls ? " " + cls : "");
}

async function refresh() {
  const alarm = await chrome.alarms.get("scrape");
  set(
    "alarm",
    alarm ? `every ${alarm.periodInMinutes}m · next ${new Date(alarm.scheduledTime).toLocaleTimeString()}` : "NOT SET",
    alarm ? "ok" : "err"
  );

  const cfg = await chrome.storage.local.get({ serverUrl: "http://localhost:7777/usage" });
  set("server", cfg.serverUrl);

  const { lastStatus: s } = await chrome.storage.local.get("lastStatus");
  if (!s) {
    set("tick", "never run — press Scrape now", "warn");
    return;
  }
  set("tick", `${new Date(s.ts).toLocaleTimeString()} (${s.step || "?"})`);
  set("target", s.targetUrl || "—");
  set("taburl", s.tabUrl || "—");
  set("source", s.source || "—", s.source === "api" ? "ok" : "warn");
  set("api", s.apiPresent ? "yes" : "no", s.apiPresent ? "ok" : "warn");
  set("meters", String(s.metersCount ?? 0), s.metersCount ? "ok" : "warn");

  const sum = [];
  if (s.percent != null) sum.push(s.percent + "%");
  if (s.curr != null && s.max != null) sum.push(`$${s.curr}/$${s.max}`);
  set("summary", sum.length ? sum.join("   ") : "—", sum.length ? "" : "warn");

  if (s.error) set("post", s.error, "err");
  else set("post", s.postOk ? `ok ${s.postCode}` : `fail ${s.postCode || ""}`, s.postOk ? "ok" : "err");
}

$("now").addEventListener("click", async () => {
  $("msg").textContent = "scraping…";
  $("msg").className = "";
  await chrome.runtime.sendMessage({ cmd: "scrapeNow" });
  await refresh();
  $("msg").textContent = "";
});

$("ping").addEventListener("click", async () => {
  const cfg = await chrome.storage.local.get({ serverUrl: "http://localhost:7777/usage" });
  const base = cfg.serverUrl.replace(/\/[^/]*$/, "/"); // strip path -> GET the file
  try {
    const r = await fetch(base, { method: "GET" });
    const body = await r.text();
    const n = (() => {
      try {
        return JSON.parse(body).length;
      } catch (_) {
        return "?";
      }
    })();
    $("msg").textContent = `server reachable: GET ${r.status}, ${n} records on disk`;
    $("msg").className = "ok";
  } catch (e) {
    $("msg").textContent = `server NOT reachable: ${e} — run: cd viewer && cargo run`;
    $("msg").className = "err";
  }
});

$("opts").addEventListener("click", (e) => {
  e.preventDefault();
  chrome.runtime.openOptionsPage();
});

refresh();
