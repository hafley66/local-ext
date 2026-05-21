// Isolated-world bridge. inject_main.js runs in the MAIN world and can't touch
// chrome.* APIs; this content script (default isolated world) can. It forwards
// any usage capture from the page to the service worker, so usage is saved from
// whatever claude.ai tab fired it — no specific page or driven tab required.
window.addEventListener("message", (event) => {
  if (event.source !== window) return;
  const d = event.data;
  if (!d || d.source !== "le-usage" || d.data == null) return;
  chrome.runtime.sendMessage({ cmd: "usageCaptured", url: d.url, data: d.data }).catch(() => {});
});
