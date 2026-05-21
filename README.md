# local-ext

A Chrome (MV3) extension + two tiny Rust programs that snapshot Claude usage off
`claude.ai/...#settings/usage` on an interval, because the page never persists
the numbers itself.

```
local-ext/
  extension/   load-unpacked Chrome extension (MV3)
  server/      zero-dependency std-only HTTP sink (lib + bin)
  viewer/      egui desktop app: mimics the usage bar, embeds the server
```

## Flow

`inject_main.js` (MAIN world, `document_start`) wraps `fetch` / `XMLHttpRequest`
on **every** claude.ai tab, so any response from a URL containing `usage` is
captured wherever it fires. There are two ways a record reaches the server:

**Passive (any tab, no specific page):** the capture is `postMessage`'d to
`relay.js` (isolated world), which forwards it to the service worker; the worker
parses it via `meterPaths` and POSTs a record. So just having claude.ai open and
the app fetching usage is enough.

**Driven (guaranteed freshness):** a `chrome.alarms` tick (default 1 min) reloads
a dedicated background tab at the target URL to force a fresh usage fetch, then an
injected scraper reads the captured JSON (plus the DOM as fallback) and POSTs.

Either way the server appends the record to a JSON array and the egui viewer
polls that file and draws the bars.

## Where the numbers come from (priority order)

1. **API** — the intercepted `usage` response, read via your configured
   `meterPaths` (see below). The most stable source; produces a `meters` array
   (a stacked bar per meter).
2. **ARIA progressbar** — `[role=progressbar]` `aria-valuenow` / `aria-valuemax`.
3. **Money row** — the tightest element holding 2 money values + a percent;
   lower money = used, higher = limit.
4. **Text** — the `"X% used"` label.

When the API is present its `meters` drive the viewer. Otherwise the viewer
falls back to a single bar from the summary fields. The record includes
`source` (which path won) and the raw `api`, `bars`, and text `samples`, so you
can see what fired and refine if a layout shifts.

## meterPaths (configurable, with sane defaults)

The extension reads meters out of the intercepted usage response via
`meterPaths` — lodash-style dot-paths into the response body. It **ships with
defaults** for the current claude.ai usage API, so it works out of the box;
override them in the extension Options if the shape changes:

```json
[
  { "label": "Current session", "key": "5h", "kind": "percent",
    "percent": "five_hour.utilization", "resetsAt": "five_hour.resets_at" },
  { "label": "Weekly limit", "key": "7d", "kind": "percent",
    "percent": "seven_day.utilization", "resetsAt": "seven_day.resets_at" },
  { "label": "Extra usage", "key": "$", "kind": "money",
    "curr": "extra_usage.used_credits", "max": "extra_usage.monthly_limit",
    "percent": "extra_usage.utilization", "scale": 100,
    "enabled": "extra_usage.is_enabled" }
]
```

- `kind`: `"percent"` or `"money"` (money meters show `$used / $limit` and are
  gated by the viewer's extra-usage toggles).
- `scale`: divides numeric values (e.g. `100` for cent-scaled credits).
- `percent` is used directly; if absent it's derived from `curr/max`.
- `enabled`: if set and falsy, the meter is skipped.

Inspect the raw `api` blob saved in your data file (or devtools) to adjust the
paths. Extraction uses a plain key-walk, **not** `eval` (MV3 / page CSP forbid it).

## Where config and data live

| thing                | location                                       |
|----------------------|------------------------------------------------|
| **config** (shared)  | `~/.local/local-ext/config.conf` (`key=value`) |
| **data**             | `~/.local/local-ext/claude_usage.json`         |
| extension's own copy | `chrome.storage.local` (extension Options)     |

`<home>` is `$HOME`, else `%USERPROFILE%` on Windows, else `.`. The server and
viewer both read `config.conf` (server writes defaults on first run; env vars
`LOCAL_EXT_PORT` / `LOCAL_EXT_OUT` override the server).

The Chrome extension can't read files, but it **pulls `config.conf` from the
server** (`GET /config`) each tick and treats `target_url` / `interval` as the
source of truth — so editing `config.conf` (or the viewer's Config pane → Save)
propagates to the extension; no keeping things in sync by hand. `serverUrl` (and
`meterPaths`) live in the extension's Options as the bootstrap. **Reset to
defaults** is available in both the extension Options and the viewer Config pane.

## Run

The viewer **embeds the server on a background thread**, so one command does both:

```sh
cd viewer && cargo run     # GUI + server together
```

Or run the server headless on its own:

```sh
cd server && cargo run                 # 127.0.0.1:7777
LOCAL_EXT_PORT=8080 cargo run          # env overrides config.conf
cargo run -- ~/somewhere/usage.json    # path as argv[1]
```

If both run, whichever binds the port first wins; the other logs and bows out.
`GET http://localhost:7777/` returns the file; `POST` appends. The file stays a
valid JSON array, one element per scrape.

The viewer is a native, resizable window with the OS's own min/maximize/close
controls. It shows `$used / $limit` when money is present, otherwise `% used`,
and has a **Config / details** pane (Edit → Save writes `config.conf`; restart
to apply `port`/`out`).

**Mini mode** — a borderless, always-on-top strip sized for a terminal status
line: one div per meter (bar + value, with a `resets …` secondary line),
vertical separators between them, and a `checked … ago` info div. Drag the strip
to move it, double-click or `×` to exit. Background/bar/text colors are pickable
in the Config pane and persist (`mini_bg` / `mini_bar` / `mini_text` in
`config.conf`). The viewer's `updated …` line is relative for the first hour,
then local clock time.

## Load the extension

1. `chrome://extensions` → enable Developer mode → **Load unpacked** →
   select `extension/`.
2. Open **Options** to set target URL, local server URL, interval.
3. The popup shows the last scrape and POST status, with a **Scrape now** button.

A background tab to claude.ai is created on the first tick. Minimize the window;
leave that tab alone (the SW reloads it each interval).

## Record shape

```json
{
  "ts": "2026-01-01T12:00:00.000Z",
  "url": "https://claude.ai/new#settings/usage",
  "percent": 35,
  "curr": 15,
  "max": 50,
  "meters": [
    { "key": "5h", "label": "Current session", "kind": "percent",
      "percent": 35, "resetsAt": "2026-01-01T16:00:00+00:00" },
    { "key": "7d", "label": "Weekly limit", "kind": "percent",
      "percent": 60, "resetsAt": "2026-01-02T00:00:00+00:00" },
    { "key": "$", "label": "Extra usage", "kind": "money",
      "percent": 30, "curr": 15, "max": 50, "currency": "USD" }
  ],
  "plan": "Pro",
  "source": "api",
  "api": { "url": ".../usage", "ts": 0, "data": { "...": "raw response" } },
  "samples": []
}
```

`percent`/`curr`/`max` are a flat summary (for the popup and the no-API
fallback); `meters` is the full per-bar breakdown the viewer renders.
