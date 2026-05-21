// Runs in the page's MAIN world at document_start, so it can wrap the real
// window.fetch / XMLHttpRequest before the app issues requests. Any response
// from a URL containing "usage" is parsed and stashed on a DOM attribute, which
// the (isolated-world) scraper reads back. DOM is the one channel both worlds
// share. This is the stable backup to text scraping — the API shape changes far
// less than the rendered DOM.

(function () {
  function stash(url, data) {
    const payload = { url: String(url), ts: Date.now(), data };
    try {
      document.documentElement.setAttribute("data-le-usage", JSON.stringify(payload));
    } catch (_) { /* circular / too big — ignore */ }
    // Push to the isolated-world relay so the service worker can save it even
    // when this isn't the tab the worker drives.
    try {
      window.postMessage({ source: "le-usage", ...payload }, "*");
    } catch (_) { /* not cloneable — ignore */ }
  }

  const isUsage = (url) => typeof url === "string" && /usage/i.test(url);

  const origFetch = window.fetch;
  if (typeof origFetch === "function") {
    window.fetch = function (...args) {
      const req = args[0];
      const url = typeof req === "string" ? req : (req && req.url) || "";
      const p = origFetch.apply(this, args);
      if (isUsage(url)) {
        p.then((resp) => {
          resp.clone().json().then((j) => stash(url, j)).catch(() => {});
        }).catch(() => {});
      }
      return p;
    };
  }

  const origOpen = XMLHttpRequest.prototype.open;
  const origSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function (method, url, ...rest) {
    this.__leUrl = url;
    return origOpen.call(this, method, url, ...rest);
  };
  XMLHttpRequest.prototype.send = function (...a) {
    if (isUsage(this.__leUrl)) {
      this.addEventListener("load", function () {
        try {
          const j = JSON.parse(this.responseText);
          stash(this.__leUrl, j);
        } catch (_) { /* not JSON */ }
      });
    }
    return origSend.apply(this, a);
  };
})();
