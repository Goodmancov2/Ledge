// Stands in for the Mac side of Ledge: the shape, its springs, and made-up music, files,
// events and clipboard entries. The interface itself is the app's own (see demo.py).
const W = 1120, H = 880, OVER = 8, EAR = 10, TRAY = { w: 456, h: 104 }, BAR = 30, NOTCH = 190;
const VERSION = document.documentElement.dataset.version;
const $ = id => document.getElementById(id), stage = $('stage'), frame = $('app');
const clamp = (v, a, b) => Math.min(b, Math.max(a, v)), now = () => performance.now() / 1000;
const calm = matchMedia('(prefers-reduced-motion:reduce)').matches;
const PREFS = { shape: 'notch', pill_gap: 10, open_on: 'hover', show_music: true, show_timers: true, over_fullscreen: true, sound: 'Glass', record_clips: true, max_clips: 60, focus: 25, rest: 5, long_rest: 15, pomo_auto: false, ripple: true, x: 0, notch_w: 0, notch_h: 0, pill_w: 0, pill_h: 0, scale: 1, corners: false, corner_radius: 20, home_after: 5, main_screen: '', more_screens: [], updates: true, beta_plugins: false };
let P = { ...PREFS }, view = { w: 0, h: 0, z: 1 }, mouse = { x: -99, y: -99, down: false }, ready = false;
let open = false, adjust = false, pinned = false, inside = false, away = null, landing = false, carry = null, carried = -9, grab = null, unused = 0, left = 0, stay = 0;
let fit = [NOTCH, 60], size = [620, 204], area = { x: 0, y: 0, w: 0, h: 0 };
const emit = (k, v) => ready && frame.contentWindow.ledge.on(k, v);

// ---- springs and outline, as in src/shape.rs
const KEYS = ['w', 'h', 'gap', 'r', 'open', 'pill', 'off', 'x', 'y', 'tray', 'bump', 'at'];
let from = {}, speed = {}, to = {}, t0 = 0, omega = 20, zeta = .9, swells = [], running = false;
function at(t) {
  const d = zeta * omega, wd = omega * Math.sqrt(1 - zeta * zeta), s = Math.max(0, t - t0), e = Math.exp(-d * s), sn = Math.sin(wd * s), cs = Math.cos(wd * s), v = {}, dv = {};
  for (const k of KEYS) { const a = from[k] - to[k], b = (speed[k] + d * a) / wd; v[k] = to[k] + e * (a * cs + b * sn); dv[k] = e * ((b * wd - d * a) * cs - (a * wd + d * b) * sn); }
  return [v, dv];
}
function morph(next, animate, pace) {
  next = { bump: 0, at: 0, ...next };
  const t = now();
  if (!animate && KEYS.every(k => k === 'x' || k === 'y' || to[k] === next[k])) {
    // Only its place changed: let any other movement finish.
    const [v, d] = at(t); from = v; speed = d; t0 = t; to = next;
    for (const k of ['x', 'y']) { from[k] = next[k]; speed[k] = 0; }
  } else {
    [from, speed] = animate && 'w' in to ? at(t) : [next, Object.fromEntries(KEYS.map(k => [k, 0]))];
    [omega, zeta] = calm ? [70, .99] : pace ? pace : Math.abs(from.pill - next.pill) > .02 ? [14, .68] : next.open ? [19, .86] : [22, .92];
    to = next; t0 = t;
  }
  if (!running) { running = true; requestAnimationFrame(paint); }
}
function side(notch, v) {
  const h = Math.max(0, v.h), mid = W / 2 + v.off, top = OVER + v.gap, x0 = mid - v.w / 2, bottom = top + h, r = clamp(v.r, 0, Math.min(h, v.w) / 2), ear = Math.min(EAR, h / 2), c = 2 / (2 + .5 * clamp(v.open, 0, 1)), p = [], hold = y => clamp((y - top) / 60, 0, 1);
  p.push([notch ? x0 - ear : x0 + r, notch ? 0 : top, 0, 0]);
  for (let i = 0; i <= 8; i++) { const a = Math.PI / 2 * i / 8; p.push(notch ? [x0 - ear + ear * Math.sin(a), top + ear - ear * Math.cos(a), 0, 0] : [x0 + r - r * Math.sin(a), top + r - r * Math.cos(a), 0, 0]); }
  const s = top + (notch ? ear : r), e = Math.max(bottom - r, s);
  for (let i = 1; i < 16; i++) { const y = s + (e - s) * i / 16; p.push([x0, y, -hold(y), 0]); }
  for (let i = 0; i <= 16; i++) { const a = Math.PI / 2 * i / 16, y = e + r * Math.sin(a) ** c; p.push([x0 + r - r * Math.max(0, Math.cos(a)) ** c, y, -Math.cos(a) * hold(y), Math.sin(a) * hold(y)]); }
  for (let i = 1; i <= 40; i++) p.push([x0 + r + (mid - x0 - r) * i / 40, bottom, 0, hold(bottom)]);
  return p;
}
function contour(v) {
  const q = clamp(v.pill, 0, 1), mid = W / 2 + v.off;
  let p = side(q < .5, v);
  if (q > 0 && q < 1) {
    const a = side(true, v), b = side(false, v), pinch = .5 * Math.sin(q * Math.PI);
    p = a.map((a, i) => { const m = a.map((n, j) => n + (b[i][j] - n) * q), near = 1 - i / 9; if (near > 0) m[0] += (mid - m[0]) * pinch * near * near; return m; });
  }
  p = p.concat(p.slice(0, -1).reverse().map(([x, y, nx, ny]) => [2 * mid - x, y, -nx, ny]));
  if (v.bump > .01) for (const q of p) q[1] += v.bump * Math.max(0, 1 - ((q[0] - mid) / (v.w / 2)) ** 4) * Math.exp(-(((q[0] - W / 2 - v.at) / (v.w * .2)) ** 2));
  return p;
}
function lengths(p) { let d = 0; const o = p.map((q, i) => i ? d += Math.hypot(q[0] - p[i - 1][0], q[1] - p[i - 1][1]) : 0); return o.map(x => x - d / 2); }
function paint() {
  const t = now(), [v] = at(t), done = t - t0 > 8 / (zeta * omega);
  swells = swells.filter(s => t - s.t < .9);
  const u = done ? to : v, p = contour(u);
  if (swells.length) { const d = lengths(p); p.forEach((q, i) => { let n = 0; for (const s of swells) n += s.size * Math.sin(Math.PI * ((t - s.t) / .9) ** .55) ** 2 * Math.exp(-(((d[i] - s.at) / 90) ** 2)); q[0] += q[2] * n; q[1] += q[3] * n; }); }
  const d = 'M' + p.map(q => q[0].toFixed(2) + ' ' + q[1].toFixed(2)).join('L') + 'Z', k = clamp(u.tray, 0, 1.1);
  let tray = '';
  if (k > .01) { const w = TRAY.w * (.8 + .2 * k), h = TRAY.h * (.8 + .2 * k), x = W / 2 + trayAt.off - w / 2, y = trayAt.top + TRAY.h / 2 - h / 2, r = 28; tray = `M${x + r} ${y}h${w - 2 * r}a${r} ${r} 0 0 1 ${r} ${r}v${h - 2 * r}a${r} ${r} 0 0 1 ${-r} ${r}h${2 * r - w}a${r} ${r} 0 0 1 ${-r} ${-r}v${2 * r - h}a${r} ${r} 0 0 1 ${r} ${-r}Z`; }
  frame.style.clipPath = `path("${d}${tray}")`;
  $('shade').setAttribute('d', d); $('rim').setAttribute('d', d); $('rim').style.opacity = clamp(u.open, 0, 1) * .14;
  $('under').style.filter = u.open > .02 ? `drop-shadow(0 8px 20px rgba(0,0,0,${.5 * clamp(u.open, 0, 1)}))` : '';
  const tr = $('trayRim'); tr.style.opacity = clamp(k, 0, 1) * .14; tr.setAttribute('x', W / 2 + trayAt.off - TRAY.w / 2 + .5); tr.setAttribute('y', trayAt.top + .5);
  stage.style.transform = `translate(${u.x}px,${u.y}px)`;
  running = !done || swells.length > 0;
  if (running) requestAnimationFrame(paint);
}
function swell(size) {
  if (calm || !P.ripple) return;
  const p = contour(at(now())[0]), x = mouse.x - to.x, y = mouse.y - to.y, d = lengths(p);
  let i = 0, best = 1e9; p.forEach((q, j) => { const n = Math.hypot(q[0] - x, q[1] - y); if (n < best) { best = n; i = j; } });
  if (swells.length < 3) swells.push({ t: now(), at: d[i], size });
  if (!running) { running = true; requestAnimationFrame(paint); }
}
function pulse() { const [v, d] = at(now()); from = v; speed = d; speed.w += Math.min(to.w * 3, 700); speed.h += Math.min(to.h * 4, 300); t0 = now(); omega = 17; zeta = .55; if (!running) { running = true; requestAnimationFrame(paint); } }

// ---- where everything goes, as in layout() in src/main.rs
let trayAt = { off: 0, top: 60 };
const isPill = () => P.shape === 'pill';
const closedSize = () => { const [w, h] = isPill() ? [P.pill_w, P.pill_h] : [P.notch_w, P.notch_h]; return [w ? Math.max(w, fit[1]) : fit[0], h || BAR]; };
const onScreen = (c, w) => { const half = Math.min(w / 2 + 10, view.w / 2); return clamp(c, half, view.w - half); };
function layout(animate = true) {
  const notch = !isPill() && !away && !landing, [cw, ch] = closedSize(), mid = view.w / 2;
  const [x, down] = away || [P.x, notch ? 0 : isPill() ? P.pill_gap : 6];
  const cd = clamp(down, 0, view.h - ch - 10), od = away ? Math.max(0, Math.min(cd, view.h - size[1] - 10)) : cd, sunk = away ? od : 0, gap = (open ? od : cd) - sunk;
  const ca = onScreen(mid + x, cw), oa = onScreen(ca, size[0]), wa = view.w > W ? clamp(ca, W / 2, view.w - W / 2) : mid;
  const [w, h, c] = open ? [...size, oa] : [cw, ch, ca];
  trayAt = { off: onScreen(ca, TRAY.w) - wa, top: OVER + gap + ch + 12 };
  area = { x: c - w / 2, y: sunk + gap, w, h };
  if (adjust) { const l = Math.min(area.x, wa + trayAt.off - TRAY.w / 2), r = Math.max(area.x + w, wa + trayAt.off + TRAY.w / 2); area = { x: l, y: area.y, w: r - l, h: ch + 12 + TRAY.h }; }
  tuckAt = { off: c - wa, mid: ca, w: cw, x: wa - W / 2 };
  if (tuck && !open) showTuck([13, .95]); else morph({ w, h, gap, r: open ? 34 : notch ? clamp(ch / 3, 8, 18) : ch / 2, open: +open, pill: +!notch, off: c - wa, x: wa - W / 2, y: sunk - OVER, tray: +adjust }, animate, now() - back < .1 ? [15, .58] : null);
  emit('geom', { open, tucked: !!tuck && !open, shape: P.shape, bar: ch, head: notch ? BAR : 30, top: OVER + gap, closedW: cw, notch, mx: ca - wa, ox: oa - wa, x: ca - mid, gap, away: !!away, adjust, held: !!grab, tx: trayAt.off, ty: trayAt.top, hole: 0, base: isPill() ? 0 : NOTCH });
}
const hit = () => mouse.x >= area.x - 4 && mouse.x <= area.x + area.w + 4 && mouse.y <= area.y + area.h + 4 && (area.y < 16 || mouse.y >= area.y - 4);
// ---- hiding in the edge, as in tuck() and stir() in src/main.rs
let tuck = null, tuckAt = {}, back = -9;
function showTuck(pace) { morph({ w: tuckAt.w, h: tuck.strip, gap: 0, r: tuck.strip / 2, open: 0, pill: 0, off: tuckAt.off, x: tuckAt.x, y: -OVER, tray: 0, bump: tuck.bump, at: tuckAt.off + tuck.at }, true, pace); }
function hideAway() {
  if (adjust) return;
  const t = tuck = { armed: false, touched: 0, strip: 5, bump: 0, at: 0 }; away = carry = null; landing = pinned = inside = open = false; layout();
  const step = (ms, strip, bump, pace) => setTimeout(() => { if (tuck === t && !t.moved) { Object.assign(t, { strip, bump }); showTuck(pace); } }, ms);
  if (!calm) step(700, 4, 5, [9, .9]);
  step(1300, 0, 0, [7, .98]);
}
function stir() {
  const t = tuck, near = Math.abs(mouse.x - tuckAt.mid) < tuckAt.w / 2 + 20 && mouse.y >= -2 && mouse.y < 44;
  if (!near) { t.armed = true; t.touched = 0; if (t.moved && t.bump) { t.strip = t.bump = 0; showTuck([9, .95]); } return; }
  if (!t.armed) return;
  const edge = mouse.y <= (t.touched ? 12 : 4), begins = edge && !t.touched;
  t.touched = edge ? t.touched || now() : 0; t.moved = true;
  Object.assign(t, { strip: edge ? 3 : 0, bump: edge ? 14 : 1 + 5 * (1 - mouse.y / 44), at: clamp(mouse.x - tuckAt.mid, -tuckAt.w * .3, tuckAt.w * .3) });
  showTuck(edge ? [6, .95] : [16, .9]);
  const since = t.touched; if (begins) setTimeout(() => { if (tuck === t && t.touched === since) { tuck = null; back = now(); layout(); track(); } }, 520);
}
function track() {
  if (tuck && !open) return stir();
  const is = hit() || !!grab || !!carry?.lifted;
  if (is === inside) return;
  inside = is;
  if (is && !adjust) swell(open ? 6 : 7);
  if (is && !open && !adjust && P.open_on === 'hover' && !mouse.down) setTimeout(() => { if (hit() && !adjust && !mouse.down && !carry && !tuck) show(); }, now() - back < .5 ? 800 : 140);
}
function show(tab) { left = 0; if (tab) emit('tab', tab); if (adjust) endAdjust(); if (open) return; open = true; tuck = null; layout(); setTimeout(() => { emit('events', events()); emit('volume', { level: 60, muted: false }); }, 350); }
function hide() { stay = 0; if (open) { open = false; layout(); } }
function goHome() { if (!away) return; away = carry = null; if (!isPill() && !calm) { landing = true; setTimeout(() => { if (landing) { landing = false; layout(); } }, 300); } if (open) stay = now() + 2.5; layout(); }
function hold() {
  if (adjust || carry) return;
  const start = [area.x + area.w / 2 - view.w / 2, area.y];
  carry = { since: now(), from: { ...mouse }, start, at: [...start], lifted: false };
  const step = () => {
    const c = carry; if (!c) return;
    let dx = mouse.x - c.from.x, dy = mouse.y - c.from.y;
    if (!c.lifted) {
      const loose = away || isPill(), moved = Math.hypot(dx, dy);
      if (!mouse.down || (!loose && moved > 12)) { carry = null; return; }
      if ((loose && moved > 5) || now() - c.since > .5) { c.lifted = true; c.from = { ...mouse }; landing = false; away = [...c.start]; layout(!loose); pulse(); }
      return requestAnimationFrame(step);
    }
    const goal = [c.start[0] + dx, Math.max(0, c.start[1] + dy)]; let rest = true;
    goal.forEach((g, i) => { if (Math.abs(g - c.at[i]) < .5) c.at[i] = g; else { c.at[i] += (g - c.at[i]) * .5; rest = false; } });
    away = [...c.at]; layout(false);
    if (mouse.down || !rest) return requestAnimationFrame(step);
    carry = null; carried = unused = now();
    if (Math.abs(c.at[0] - P.x) < 40 && Math.abs(c.at[1] - (isPill() ? P.pill_gap : 0)) < 24) goHome();
  };
  step();
}
const place = () => { const [w, h] = closedSize(); return [onScreen(view.w / 2 + P.x, w) - view.w / 2, P.pill_gap, w, h]; };
function setPlace(part, v) {
  v = v.map(Math.round); const s = isPill() ? 'pill' : 'notch';
  if (part === 'body') { P.x = v[0]; if (isPill()) P.pill_gap = clamp(v[1], 0, 120); }
  else if (part === 'bottom') P[s + '_h'] = clamp(v[3], 22, 64); else P[s + '_w'] = clamp(v[2], fit[1], 600);
}
function take(part) {
  grab = { part, from: { ...mouse }, start: place(), at: place() };
  const step = () => {
    const g = grab; if (!g) return; const dx = mouse.x - g.from.x, dy = mouse.y - g.from.y, goal = [...g.start]; let rest = true;
    if (part === 'body') { goal[0] += dx; goal[1] += dy; if (Math.abs(goal[0]) < 12) goal[0] = 0; } else if (part === 'left') goal[2] -= 2 * dx; else if (part === 'right') goal[2] += 2 * dx; else goal[3] += dy;
    goal.forEach((v, i) => { if (Math.abs(v - g.at[i]) < .5) g.at[i] = v; else { g.at[i] += (v - g.at[i]) * .45; rest = false; } });
    setPlace(part, g.at);
    if (!mouse.down && rest) grab = null;
    layout(false); if (grab) requestAnimationFrame(step);
  };
  step();
}
function endAdjust() { adjust = false; grab = null; emit('prefs', P); layout(); }

// ---- made-up content
const svg = s => 'data:image/svg+xml,' + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">${s}</svg>`);
const SONGS = [
  ['Harbour Lights', 'The Slow Tides', 214, svg('<rect width="128" height="128" fill="#1d3a4a"/><circle cx="64" cy="58" r="26" fill="#f2b84b"/><path d="M0 84q16-10 32 0t32 0 32 0 32 0v44H0z" fill="#2f6f7e"/><path d="M0 100q16-10 32 0t32 0 32 0 32 0v28H0z" fill="#15303d"/>')],
  ['Paper Aeroplanes', 'Nell Ashdown', 187, svg('<rect width="128" height="128" fill="#e8dcc8"/><path d="M20 74 108 30 78 104 60 80z" fill="#c8553d"/><path d="M60 80 108 30 66 92z" fill="#8f3526"/>')],
  ['Second Winter', 'Moss & Iron', 241, svg('<rect width="128" height="128" fill="#2e4034"/><path d="M64 18 96 74H32zM64 46l40 60H24z" fill="#a9c2a4"/>')],
];
const PHOTO = svg('<rect width="128" height="128" fill="#9cc0d0"/><circle cx="92" cy="34" r="12" fill="#fff3c9"/><path d="M0 92 40 44l26 32 16-18 46 50v20H0z" fill="#4c6067"/>');
const DOC = c => svg(`<path d="M28 10h48l26 26v82H28z" fill="#fff"/><path d="M76 10v26h26z" fill="#cfd4d8"/><path d="M40 56h50v6H40zM40 72h50v6H40zM40 88h34v6H40z" fill="${c}"/>`);
let song = 0, playing = true, began = now() - 48, passed = 48, ids = 10, timers = [], ringing = false, gone = [], awake = false;
const spot = () => playing ? now() - began : passed;
const media = art => { const [title, artist, duration, a] = SONGS[song]; emit('media', { title, artist, duration, elapsed: Math.min(spot(), duration), playing, app: 'demo', ...(art ? { art: a } : {}) }); };
const jump = n => { song = (song + n + SONGS.length) % SONGS.length; began = now(); passed = 0; media(true); };
const T0 = Date.now(), min = n => T0 + n * 60000;
const EVENTS = [{ key: 'a', title: 'Catch-up with Priya', start: min(12), end: min(42) }, { key: 'b', title: 'Dentist', start: min(150), end: min(180) }];
const events = () => ({ access: 'ok', list: EVENTS.filter(e => !gone.includes(e.key)), hidden: gone.length });
let shelf = [{ path: '/1', name: 'Invoice March.pdf', size: 184000, icon: DOC('#c8553d') }, { path: '/2', name: 'Coast.jpg', size: 2400000, icon: PHOTO }, { path: '/3', name: 'Notes.txt', size: 3100, icon: DOC('#76898e') }];
let clips = [
  { kind: 'text', text: 'See you at the harbour at 7, I’ll book the table by the window.', app: 'Messages', ts: min(-2) },
  { kind: 'image', text: 'Image', app: 'Photos', ts: min(-9), thumb: PHOTO, info: '1600 × 1600' },
  { kind: 'text', text: '#2F6F7E', app: 'Colour picker', ts: min(-21) },
  { kind: 'text', text: 'cargo build --release', app: 'Terminal', ts: min(-48), pinned: true },
  { kind: 'files', text: 'Invoice March.pdf', app: 'Finder', ts: min(-75), thumb: DOC('#c8553d') },
  { kind: 'text', text: 'https://github.com/Goodmancov2/Ledge', app: 'Safari', ts: min(-130) },
].map(c => ({ id: ++ids, pinned: false, ...c }));
const pomo = s => (s % 8 === 7 ? P.long_rest : s % 2 ? P.rest : P.focus) * 60000;
const sendTimers = () => { timers.sort((a, b) => a.fire_at - b.fire_at); ringing = timers.some(t => t.ringing); emit('timers', timers); };
const addTimer = o => timers.push({ id: ++ids, alarm: false, label: '', paused: null, daily: false, ringing: false, pomo: null, ...o });
const timer = (id, f) => { const t = timers.find(t => t.id === id); if (t && f(t) === false) timers = timers.filter(o => o !== t); sendTimers(); };

// The demo lists plugins but can't install them.
const plug = { looked: false, others: false, repos: [] };
function plugs(error = '') {
  emit('plugins', { ...plug, error, have: [], busy: '', offers: plug.looked ? [{ key: 'weather', name: 'Weather', version: '1.2.0', min: '0.7.0', max: '0.9', readme: 'Shows the weather now, the next hours and the week ahead.\n\n- Add a town or city: swipe to the last page, or click the search icon by the dots\n- Move between towns: swipe, drag, click a dot or use the arrow keys\n- Remove a town, or change between °C and °F: use the search page\n\nA small version shows on Home when nothing else does.\n\nWeather data by Open-Meteo.com, CC BY 4.0. Icons from Lucide.', about: 'Now, the next hours and the week ahead', hosts: ['api.open-meteo.com', 'geocoding-api.open-meteo.com'], repo: '' }] : [] });
}
window.fromLedge = m => {
  const on = m.v === true, only = () => emit('toast', 'This works in the Mac app');
  switch (m.t) {
    case 'ready':
      setTimeout(() => {
        ready = true; const w = frame.contentWindow;
        for (const e of ['pointermove', 'pointerdown', 'pointerup']) w.addEventListener(e, v => point(v.clientX + to.x, v.clientY + to.y, e, v), true);
        emit('symbols', w.ICONS); emit('prefs', P); layout(false); emit('shelf', shelf); sendTimers(); emit('clips', clips); emit('events', events()); media(true); emit('login', false); emit('update', { state: 'idle', here: VERSION });
        emit('stats', { cpu: 9, mem: 54, battery: { pct: 82 }, awake });
      }); break;
    case 'closedWidth': { const n = [Math.round(m.v), Math.round(m.min)]; if (n + '' !== fit + '') { fit = n; if (!open) layout(!grab); } break; }
    case 'openSize': { const n = [Math.round(Math.min(m.w, view.w - 16)), Math.round(m.h)]; if (n + '' !== size + '') { size = n; if (open) layout(); } break; }
    case 'prefs': { const old = P; P = { ...m.v }; emit('prefs', P); corners(); if (['shape', 'x', 'pill_gap', 'scale'].some(k => old[k] !== P[k])) { if (open) stay = now() + 2.5; layout(); } break; }
    case 'cornerRadius': P.corner_radius = m.v; corners(); break;
    case 'open': if (!carry?.lifted && now() - carried > .4) show(); break;
    case 'close': pinned = false; hide(); break;
    case 'pin': pinned = on; break;
    case 'hold': hold(); break;
    case 'home': goHome(); break;
    case 'tuck': hideAway(); break;
    case 'adjust': if (on) { adjust = true; tuck = null; open = pinned = false; away = carry = null; emit('pin', false); layout(); frame.contentWindow.focus(); } else endAdjust(); break;
    case 'grab': if (adjust) take(m.v); break;
    case 'nudge': { const v = place(); ['x', 'y', 'w', 'h'].forEach((k, i) => v[i] += m[k] || 0); setPlace(m.w ? 'right' : m.h ? 'bottom' : 'body', v); layout(); break; }
    case 'resetPlace': for (const k of ['x', 'pill_gap', 'notch_w', 'notch_h', 'pill_w', 'pill_h', 'scale']) P[k] = PREFS[k]; P = { ...P }; emit('prefs', P); if (open) stay = now() + 2.5; layout(); break;
    case 'media': if (m.v === 2) { passed = spot(); playing = !playing; began = now() - passed; media(); } else jump(m.v === 4 ? 1 : -1); break;
    case 'seek': passed = m.v; began = now() - m.v; media(); break;
    case 'clipFull': { const c = clips.find(c => c.id === m.id); if (c) emit('clipFull', { id: c.id, ...(c.thumb ? { image: c.thumb } : { text: c.text }), info: c.info || (c.kind === 'files' ? '1 file' : c.text.length + ' characters') }); break; }
    case 'clipCopy': { const c = clips.find(c => c.id === m.id); c.ts = Date.now(); clips = [c, ...clips.filter(o => o !== c)]; emit('clips', clips); break; }
    case 'clipPin': clips.forEach(c => { if (c.id === m.id) c.pinned = !c.pinned; }); emit('clips', clips); break;
    case 'clipDel': clips = clips.filter(c => c.id !== m.id); emit('clips', clips); break;
    case 'clipClear': clips = clips.filter(c => c.pinned); emit('clips', clips); break;
    case 'timerAdd': { let at = Date.now() + (m.ms || 0); if (m.at) { const d = new Date(), [h, n] = m.at.split(':'); d.setHours(h, n, 0, 0); if (d <= Date.now()) d.setDate(d.getDate() + 1); at = +d; } addTimer({ alarm: !!m.at, label: m.label || '', fire_at: at, daily: !!m.daily }); sendTimers(); break; }
    case 'pomoStart': timers = timers.filter(t => t.pomo == null); addTimer({ pomo: 0, fire_at: Date.now() + pomo(0) }); sendTimers(); break;
    case 'pomoNext': timer(m.id, t => { t.pomo = (t.pomo + 1) % 8; t.fire_at = Date.now() + pomo(t.pomo); t.ringing = false; t.paused = null; }); break;
    case 'timerDel': timer(m.id, () => false); break;
    case 'timerPause': timer(m.id, t => { if (t.paused != null) { t.fire_at = Date.now() + t.paused; t.paused = null; } else t.paused = t.fire_at - Date.now(); }); break;
    case 'timerDone': timer(m.id, t => { if (!t.daily) return false; t.ringing = false; t.fire_at += 864e5; }); break;
    case 'timerSnooze': timer(m.id, t => { t.ringing = false; t.fire_at = Date.now() + 300000; }); break;
    case 'shelfDel': shelf = shelf.filter(f => f.path !== m.v); emit('shelf', shelf); break;
    case 'shelfClear': shelf = []; emit('shelf', shelf); break;
    case 'eventHide': gone.push(m.v); emit('events', events()); break;
    case 'eventsUnhide': gone = []; emit('events', events()); break;
    case 'awake': awake = on; break;
    case 'plugList': plug.looked = true; plugs(); break;
    case 'plugGet': plugs('Plugins work in the Mac app, not in this demo'); break;
    case 'reposAllow': plug.others = m.v; plugs(); break;
    case 'repoAdd': if (/^[\w-]+\/[\w.-]+$/.test(m.v)) { plug.repos = [...new Set([...plug.repos, m.v])]; plugs(); } else plugs('Use the form owner/name, or a GitHub address'); break;
    case 'repoDel': plug.repos = plug.repos.filter(r => r !== m.v); plugs(); break;
    case 'live': break;
    case 'heldShow': case 'clipDrag': case 'shelfDrag': only(); break;
    case 'login': only(); emit('login', false); break;
    case 'updateLook': emit('update', { state: 'looking', here: VERSION }); setTimeout(() => emit('update', { state: 'current', here: VERSION }), 700); break;
    case 'key': case 'volume': case 'mute': case 'plugHide': case 'plugShow': break;
    default: only();
  }
};

// ---- pointer, ticking, screen
function point(x, y, type, e) { mouse.x = x; mouse.y = y; if (type === 'pointerdown') mouse.down = true; if (type === 'pointerup') mouse.down = false; if (type === 'pointermove') mouse.down = !!(e.buttons & 1); track(); }
for (const e of ['pointermove', 'pointerdown', 'pointerup']) addEventListener(e, v => point(v.clientX / view.z, v.clientY / view.z, e, v));
document.documentElement.addEventListener('pointerleave', () => { if (!mouse.down) { mouse.x = mouse.y = -99; track(); } });
setInterval(() => {
  const t = now(); track();
  const rung = timers.filter(t => t.paused == null && !t.ringing && t.fire_at <= Date.now());
  if (rung.length) { rung.forEach(t => t.ringing = true); if (P.pomo_auto) rung.filter(t => t.pomo != null).forEach(t => { t.pomo = (t.pomo + 1) % 8; t.fire_at = Date.now() + pomo(t.pomo); t.ringing = false; }); sendTimers(); show('time'); stay = t + 3; }
  if (playing && spot() > SONGS[song][2]) jump(1);
  if (open || carry || hit()) unused = t; else if (away && P.home_after && t - unused > P.home_after) goHome();
  if (open && !hit() && !carry && !pinned && !ringing && t > stay && !frame.contentDocument.activeElement?.matches('.field')) { if (++left > 1) hide(); } else left = 0;
  if (open && Math.random() < .2) emit('stats', { cpu: 6 + Math.random() * 12, mem: 54, battery: { pct: 82 }, awake });
  $('clock').textContent = new Date().toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
}, 400);
function corners() {
  document.querySelectorAll('.corner').forEach(e => e.remove());
  if (!P.corners) return;
  const r = P.corner_radius;
  for (const [x, y] of [[0, 0], [1, 0], [0, 1], [1, 1]]) {
    const d = document.createElement('div'); d.className = 'corner';
    d.style.cssText = `display:block;width:${r}px;height:${r}px;${x ? 'right' : 'left'}:0;${y ? 'bottom' : 'top'}:0;background:radial-gradient(circle at ${x ? 0 : 100}% ${y ? 0 : 100}%,transparent ${r - .5}px,#000 ${r}px)`;
    $('desk').append(d);
  }
}
function resize() {
  const z = Math.min(1, innerWidth / 660); view = { w: innerWidth / z, h: innerHeight / z, z };
  Object.assign($('desk').style, { width: view.w + 'px', height: view.h + 'px', transform: `scale(${z})` });
  layout(false);
}
if (matchMedia('(hover:none)').matches) { P.open_on = 'click'; $('tip').textContent = 'Tap the notch to open it.'; }
addEventListener('resize', resize); resize();
