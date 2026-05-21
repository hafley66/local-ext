const DEFAULTS = {
  targetUrl: "https://claude.ai/new#settings/usage",
  serverUrl: "http://localhost:7777/usage",
  periodMinutes: 1,
  meterPaths: [],
};

const $ = (id) => document.getElementById(id);

async function load() {
  const cfg = { ...DEFAULTS, ...(await chrome.storage.local.get(DEFAULTS)) };
  $("targetUrl").value = cfg.targetUrl;
  $("serverUrl").value = cfg.serverUrl;
  $("periodMinutes").value = cfg.periodMinutes;
  $("meterPaths").value = Array.isArray(cfg.meterPaths) && cfg.meterPaths.length
    ? JSON.stringify(cfg.meterPaths, null, 2)
    : "";
}

async function save() {
  $("err").textContent = "";
  let meterPaths = [];
  const raw = $("meterPaths").value.trim();
  if (raw) {
    try {
      meterPaths = JSON.parse(raw);
      if (!Array.isArray(meterPaths)) throw new Error("must be a JSON array");
    } catch (e) {
      $("err").textContent = "meter paths: " + e;
      return;
    }
  }
  const cfg = {
    targetUrl: $("targetUrl").value.trim() || DEFAULTS.targetUrl,
    serverUrl: $("serverUrl").value.trim() || DEFAULTS.serverUrl,
    periodMinutes: Math.max(1, parseInt($("periodMinutes").value, 10) || 1),
    meterPaths,
  };
  await chrome.storage.local.set(cfg);
  await chrome.runtime.sendMessage({ cmd: "rearm" });
  $("saved").textContent = "saved";
  setTimeout(() => ($("saved").textContent = ""), 1500);
}

$("save").addEventListener("click", save);
load();
