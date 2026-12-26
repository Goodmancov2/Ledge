// Given to every plugin page before its own code. All of it is checked again in src/plugins.rs.
(() => {
  const post = m => window.webkit.messageHandlers.plugin.postMessage(JSON.stringify(m)), wait = new Map(), shows = [];
  let n = 0;
  const api = {
    // Fetches text from one of the hosts in plugin.json.
    get: url => new Promise((ok, no) => { wait.set(++n, [ok, no]); post({ t: 'get', n, url: String(url) }); }),
    // Anything JSON can hold, up to 1 MB. It is back in ledge.data next time.
    data: /*DATA*/null,
    save: v => { api.data = v; post({ t: 'save', v }); },
    open: url => post({ t: 'open', url: String(url) }),
    // Call before typing: the dock doesn't take the keyboard unless asked.
    focus: () => post({ t: 'focus' }),
  };
  window.ledge = api;
  Object.defineProperty(window, '__reply', { value: (k, ok, v) => { const w = wait.get(k); wait.delete(k); w?.[ok ? 0 : 1](ok ? v : new Error(v)); } });
  addEventListener('keydown', e => { if (e.key === 'Escape') post({ t: 'close' }); });
  addEventListener('contextmenu', e => e.preventDefault());
})();
