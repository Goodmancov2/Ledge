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
    // Makes the tab taller or shorter, from 120 to 400, for something that folds out. The page gets 68 less.
    height: v => post({ t: 'height', v }),
    // True when this is the small version on Home, 272 by 84. more() opens the whole page.
    glance: /*GLANCE*/false,
    more: () => post({ t: 'more' }),
    // Only with "lights" in plugin.json. Colours are "#rrggbb", brightness goes from 0 to 100.
    lights: {
      // `move` is optional: { way: 'drift', 'wave', 'breathe' or 'flicker', speed: 0 to 100 }. With `keep` it goes on when the page is closed.
      show: (colours, level, move, keep) => ask({ t: 'lights', do: 'show', v: colours, level, move, keep }),
      monitor: () => ask({ t: 'lights', do: 'monitor' }),
      // Colours from the playing song's artwork. The page gets the colours, not the song. `fade` is the seconds between songs, up to 10.
      album: (level, fade, keep, move) => ask({ t: 'lights', do: 'album', level, fade, keep, move }).then(JSON.parse),
      onalbum: null,
    },
  };
  // Only with "home" in plugin.json. Ledge keeps the address and the token, and pages never see them.
  api.home = {
    // [[id, name, [[thing, name, class], …]], …]. The room without an id holds what isn't in one.
    rooms: () => ask({ t: 'home', do: 'rooms' }).then(JSON.parse),
    // { thing: { s: state, a: details } }
    look: v => ask({ t: 'home', do: 'look', v }).then(JSON.parse),
    // what: on, off, run, level (0 to 100), warmth, play, next or stop
    act: (id, what, v) => ask({ t: 'home', do: 'act', id, what, v }),
    // Opens Ledge's settings, where the address and token go.
    connect: () => ask({ t: 'home', do: 'connect' }),
  };
  // Only with "app" in plugin.json. What each app can be asked for is listed in src/apps.rs.
  api.app = (what, v) => ask({ t: 'app', do: what, v }).then(JSON.parse);
  window.ledge = api;
  Object.defineProperty(window, '__reply', { value: (k, ok, v) => { const w = wait.get(k); wait.delete(k); w?.[ok ? 0 : 1](ok ? v : new Error(v)); } });
  Object.defineProperty(window, '__album', { value: c => api.lights.onalbum?.(c) });
  Object.defineProperty(window, '__data', { value: v => { api.data = v; api.ondata?.(v); } });
  addEventListener('keydown', e => { if (e.key === 'Escape') post({ t: 'close' }); });
  addEventListener('contextmenu', e => e.preventDefault());
})();
