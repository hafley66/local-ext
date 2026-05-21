const DEFAULTS = {
  targetUrl: "https://claude.ai/new#settings/usage",
  serverUrl: "http://localhost:7777/usage",
  periodMinutes: 1,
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

async function reset() {
  $("err").textContent = "";
  await chrome.storage.local.set(DEFAULTS); // overwrite stored overrides with defaults
  await chrome.runtime.sendMessage({ cmd: "rearm" });
  await load();
  $("saved").textContent = "reset to defaults";
  setTimeout(() => ($("saved").textContent = ""), 1500);
}

$("save").addEventListener("click", save);
$("reset").addEventListener("click", reset);
load();
