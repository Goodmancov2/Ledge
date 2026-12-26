// Given to every plugin page before its own code. All of it is checked again in src/plugins.rs.
(() => {
  const post = m => window.webkit.messageHandlers.plugin.postMessage(JSON.stringify(m)), wait = new Map();
  let n = 0;
  const ask = m => new Promise((ok, no) => { wait.set(++n, [ok, no]); post({ ...m, n }); });
  const api = {
    // Fetches text from one of the hosts in plugin.json.
    get: url => ask({ t: 'get', url: String(url) }),
    // Anything JSON can hold, up to 1 MB. It is back in ledge.data next time.
    data: /*DATA*/null,
    // Called when a companion app changed the data while the page is open.
    ondata: null,
    save: v => { api.data = v; post({ t: 'save', v }); },
    open: url => post({ t: 'open', url: String(url) }),
    // Call before typing: the dock doesn't take the keyboard unless asked.
    focus: () => post({ t: 'focus' }),
    // Only with "lights" in plugin.json. Colours are "#rrggbb", brightness goes from 0 to 100.
    // True when this is the small version on Home, 272 by 84. more() opens the whole page.
    glance: /*GLANCE*/false,
    more: () => post({ t: 'more' }),
    lights: {
      show: (colours, level) => ask({ t: 'lights', do: 'show', v: colours, level }),
      monitor: () => ask({ t: 'lights', do: 'monitor' }),
      // Colours from the playing song's artwork. The page gets the colours, not the song. `fade` is the seconds between songs, up to 10.
      album: (level, fade, keep) => ask({ t: 'lights', do: 'album', level, fade, keep }).then(JSON.parse),
      onalbum: null,
    },
  };
  window.ledge = api;
  Object.defineProperty(window, '__reply', { value: (k, ok, v) => { const w = wait.get(k); wait.delete(k); w?.[ok ? 0 : 1](ok ? v : new Error(v)); } });
  Object.defineProperty(window, '__album', { value: c => api.lights.onalbum?.(c) });
  Object.defineProperty(window, '__data', { value: v => { api.data = v; api.ondata?.(v); } });
  addEventListener('keydown', e => { if (e.key === 'Escape') post({ t: 'close' }); });
  addEventListener('contextmenu', e => e.preventDefault());
})();
