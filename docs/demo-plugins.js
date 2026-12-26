// Runs the published plugins in the demo: their own pages, sealed off as in the app, with made-up answers.
// Nothing here contacts a website, a home or another app.
const Plug = (() => {
  const { js, css, offers, packs } = window.PLUGINS;
  const wait = ms => new Promise(r => setTimeout(r, ms)), no = s => { throw new Error(s); };
  const only = () => { emit('toast', 'This works in the Mac app'); return null; };

  // ---- weather
  const TOWNS = [['Lisbon', 'Portugal', 38.72, -9.14, 21, 1], ['Bergen', 'Norway', 60.39, 5.32, 9, 63], ['Kyoto', 'Japan', 35.01, 135.77, 17, 2], ['Edinburgh', 'United Kingdom', 55.95, -3.19, 11, 3], ['Montreal', 'Canada', 45.5, -73.57, 4, 73], ['Nairobi', 'Kenya', -1.29, 36.82, 24, 0], ['Paris', 'France', 48.85, 2.35, 14, 2], ['Sydney', 'Australia', -33.87, 151.21, 23, 0], ['New York', 'United States', 40.71, -74.01, 12, 1], ['Reykjavik', 'Iceland', 64.15, -21.94, 3, 71], ['Cape Town', 'South Africa', -33.93, 18.42, 22, 0], ['Lima', 'Peru', -12.05, -77.04, 19, 45]];
  const CODES = [0, 1, 2, 3, 61, 63, 2, 1];
  function forecast(lat, lon) {
    const t = TOWNS.find(t => Math.abs(t[2] - lat) < .02 && Math.abs(t[3] - lon) < .02) || TOWNS[0], d = new Date(), two = n => String(n).padStart(2, '0');
    const day = n => { const x = new Date(d); x.setDate(d.getDate() + n); return `${x.getFullYear()}-${two(x.getMonth() + 1)}-${two(x.getDate())}`; };
    const at = CODES.indexOf(t[5]), code = i => i < 4 || at < 0 ? t[5] : CODES[(at + Math.floor(i / 4)) % 8], light = h => +(h > 6 && h < 20), warm = h => Math.round(t[4] - 3 + 4 * Math.sin((h - 9) / 24 * Math.PI * 2));
    const time = [], temp = [], codes = [], wet = [], isDay = [], here = d.getHours();
    for (let i = 0; i < 48; i++) { const c = code(Math.max(0, i - here)); time.push(`${day(Math.floor(i / 24))}T${two(i % 24)}:00`); temp.push(warm(i % 24)); codes.push(c); wet.push(c > 50 ? 60 + i * 7 % 35 : c === 3 ? 20 : 0); isDay.push(light(i % 24)); }
    return {
      current: { time: `${day(0)}T${two(here)}:${two(d.getMinutes())}`, temperature_2m: warm(here), apparent_temperature: warm(here) - 2, weather_code: t[5], is_day: light(here) },
      hourly: { time, temperature_2m: temp, weather_code: codes, precipitation_probability: wet, is_day: isDay },
      daily: { time: [0, 1, 2, 3, 4, 5, 6].map(day), weather_code: [0, 1, 2, 3, 4, 5, 6].map(i => i ? code(i * 4) : t[5]), temperature_2m_max: [1, 2, 0, 1, 3, 2, 1].map(n => t[4] + n), temperature_2m_min: [6, 5, 7, 6, 4, 6, 7].map(n => t[4] - n) },
    };
  }
  function get(url) {
    const u = new URL(url), q = u.searchParams;
    if (u.pathname === '/v1/forecast') return JSON.stringify(forecast(+q.get('latitude'), +q.get('longitude')));
    const name = q.get('name').toLowerCase();
    return JSON.stringify({ results: TOWNS.filter(t => t[0].toLowerCase().startsWith(name)).slice(0, 4).map(([name, country, latitude, longitude]) => ({ name, country, latitude, longitude })) });
  }
  const town = i => { const [name, , lat, lon] = TOWNS[i]; return { name, lat, lon, wx: forecast(lat, lon), at: Date.now() }; };

  // ---- a home
  const lamp = (name, s, level, rgb) => ({ s, a: { friendly_name: name, supported_color_modes: ['hs'], brightness: level * 2.55, ...(rgb ? { rgb_color: rgb } : {}) } });
  const THINGS = {
    'light.living_room_ceiling': lamp('Living room ceiling', 'on', 70), 'light.living_room_lamp': lamp('Living room lamp', 'on', 45, [255, 140, 70]), 'light.living_room_shelf': lamp('Living room shelf', 'off', 60),
    'climate.living_room': { s: 'heat', a: { friendly_name: 'Living room heating', current_temperature: 20.5, temperature: 21, hvac_action: 'heating', target_temp_step: .5, min_temp: 5, max_temp: 30 } },
    'media_player.living_room': { s: 'playing', a: { friendly_name: 'Living room speaker', media_title: 'Harbour Lights', volume_level: .35 } },
    'cover.living_room_blinds': { s: 'open', a: { friendly_name: 'Living room blinds', current_position: 80, device_class: 'blind' } },
    'switch.living_room_fan': { s: 'off', a: { friendly_name: 'Living room fan' } },
    'sensor.living_room_temperature': { s: '20.5', a: { friendly_name: 'Living room temperature', device_class: 'temperature', unit_of_measurement: '°C' } },
    'sensor.living_room_humidity': { s: '48', a: { friendly_name: 'Living room humidity', device_class: 'humidity', unit_of_measurement: '%' } },
    'light.kitchen_counter': lamp('Kitchen counter', 'on', 100), 'light.kitchen_table': lamp('Kitchen table', 'off', 50),
    'switch.kitchen_kettle': { s: 'off', a: { friendly_name: 'Kitchen kettle', device_class: 'outlet' } }, 'scene.kitchen_dinner': { s: 'scening', a: { friendly_name: 'Kitchen dinner' } },
    'binary_sensor.kitchen_window': { s: 'off', a: { friendly_name: 'Kitchen window', device_class: 'window' } },
    'light.bedroom_lamp': lamp('Bedroom lamp', 'off', 30), 'cover.bedroom_curtains': { s: 'closed', a: { friendly_name: 'Bedroom curtains', current_position: 0, device_class: 'curtain' } }, 'climate.bedroom': { s: 'off', a: { friendly_name: 'Bedroom heating', current_temperature: 18, temperature: null } },
  };
  const ROOMS = [['living', 'Living room', /living/], ['kitchen', 'Kitchen', /kitchen/], ['bedroom', 'Bedroom', /bedroom/]], inRoom = re => Object.keys(THINGS).filter(k => re.test(k));
  const AT = 'A made-up home', FORM = { error: 'This demo has no real home to connect to, so don’t type a real token here.' };
  let home = { at: AT };
  function house(m) {
    if (m.do === 'connect') { emit('connect', true); return null; }
    if (!home.at) no('not connected');
    if (m.do === 'rooms') return ROOMS.map(([id, name, re]) => [id, name, inRoom(re).map(k => [k, THINGS[k].a.friendly_name, THINGS[k].a.device_class || ''])]);
    if (m.do === 'look') return Object.fromEntries(m.v.filter(k => THINGS[k]).map(k => [k, THINGS[k]]));
    const t = THINGS[m.id], k = m.id.split('.')[0], a = t.a, v = m.v;
    if (m.what === 'on' || m.what === 'off') {
      const on = m.what === 'on'; t.s = k === 'cover' ? on ? 'open' : 'closed' : k === 'climate' ? on ? 'heat' : 'off' : k === 'media_player' ? on ? 'playing' : 'off' : m.what;
      if (k === 'cover') a.current_position = on ? 100 : 0;
      if (k === 'climate') { if (on) a.temperature ??= 19; a.hvac_action = on && a.temperature > a.current_temperature ? 'heating' : 'idle'; }
    } else if (m.what === 'level') {
      if (k === 'light') { t.s = 'on'; a.brightness = v * 2.55; } else if (k === 'media_player') a.volume_level = v / 100; else { a.current_position = v; t.s = v ? 'open' : 'closed'; }
    } else if (m.what === 'warmth') { a.temperature = v; a.hvac_action = v > a.current_temperature ? 'heating' : 'idle'; }
    else if (m.what === 'play') t.s = t.s === 'playing' ? 'paused' : 'playing';
    else if (m.what === 'run') { Object.assign(THINGS['light.kitchen_counter'], { s: 'off' }); Object.assign(THINGS['light.kitchen_table'], { s: 'on' }); }
    return null;
  }

  // ---- other apps
  const ago = m => Date.now() - m * 60000;
  let notes = [['Daily/Today.md', ago(3)], ['Projects/Boat shed roof.md', ago(26)], ['Recipes/Tomato soup.md', ago(95)], ['Reading list.md', ago(300)], ['Projects/Garden plan.md', ago(1500)], ['Travel/Lisbon in spring.md', ago(4300)], ['Ideas.md', ago(8200)], ['Recipes/Rye bread.md', ago(20000)]];
  function find(q) {
    const words = q.toLowerCase().split(/\s+/).filter(Boolean), title = p => p.split('/').pop().slice(0, -3).toLowerCase();
    return notes.map(n => [words.every(w => title(n[0]).includes(w)) ? +!title(n[0]).startsWith(words[0] || '') : words.every(w => n[0].toLowerCase().includes(w)) ? 2 : 3, n]).filter(r => r[0] < 3).sort((a, b) => a[0] - b[0] || b[1][1] - a[1][1]).map(r => r[1]);
  }
  const started = Date.now(), SESSIONS = [['Tide table widget', 'busy', 1], ['Fix the photo import', 'waiting for input', 4], ['Release notes', 'idle', 38]];
  const L = { playing: false, record: false, loop: true, metronome: false, undo: true, redo: false, tempo: 118, beats: 32, t: performance.now() };
  function live(what, v) {
    const t = performance.now(); if (L.playing) L.beats += (t - L.t) / 60000 * L.tempo; L.t = t;
    if (what === 'play') L.playing = !L.playing; else if (what === 'start') L.beats = 0; else if (what === 'record') { L.record = !L.record; if (L.record) L.playing = true; } else if (what === 'tempo') L.tempo = v;
    else if (what === 'undo' || what === 'redo') { L.undo = what === 'redo'; L.redo = what === 'undo'; } else if (what in L && typeof L[what] === 'boolean') L[what] = !L[what];
    const b = Math.floor(L.beats); return { playing: L.playing, record: L.record, loop: L.loop, metronome: L.metronome, undo: L.undo, redo: L.redo, tempo: L.tempo, at: `${Math.floor(b / 4) + 1}.${b % 4 + 1}.${Math.floor(L.beats % 1 * 4) + 1}` };
  }
  const LIVE = { found: true, script: true, running: true, answers: true };
  // Swatches for the LUTs: a sky over a field, 32 by 14, tinted.
  const swatch = f => { let s = ''; for (let y = 0; y < 14; y++) for (let x = 0; x < 32; x++) { const u = x / 31, c = y < 8 ? [.45 + .3 * u, .62 + .15 * u, .85 - .05 * y / 8] : [.3 + .25 * u, .42 + .12 * u, .22]; s += f(c).map(v => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, '0')).join(''); } return s; };
  let luts = [['Cold morning.cube', swatch(([r, g, b]) => [r * .85, g * .97, b * 1.12])], ['Dusk.cube', swatch(([r, g, b]) => [r * 1.15, g * .82, b * .8])], ['Faded print.cube', swatch(c => c.map(v => .14 + v * .74))], ['Silver.cube', swatch(([r, g, b]) => { const v = .3 * r + .59 * g + .11 * b; return [v, v, v]; })]];
  function app(id, what, m) {
    if (id === 'obsidian') {
      if (what === 'state') return { found: true, vaults: [['demo', 'Notebook']] };
      if (what === 'notes') return find(m.v?.q || '');
      if (what === 'jot') { notes = notes.map(n => n[0] === 'Daily/Today.md' ? [n[0], Date.now()] : n); return null; }
    }
    if (id === 'claude' && what === 'state') return { found: true, sessions: SESSIONS.map(([name, status, m]) => ({ name, status, ago: Date.now() - started + m * 60000 })) };
    if (id === 'ableton') { if (what === 'state') return LIVE; if (what === 'now' || what in L || what === 'start') return live(what, m.v); }
    if (id === 'resolve') return what === 'state' ? { found: true, running: true, allowed: true } : null;
    if (id === 'affinity-luts') {
      if (what === 'state') return { found: true, running: true, allowed: true };
      if (what === 'luts') return luts;
      if (what === 'remove') { luts = luts.filter(l => l[0] !== m.v); return null; }
      if (what === 'shelf') no('There are no .cube files on the shelf');
      if (what === 'apply') return null;
    }
    return only();
  }
  const COLOURS = [['#f2b84b', '#2f6f7e', '#1d6a8a'], ['#c8553d', '#e8b088', '#8f3526'], ['#a9c2a4', '#4f8a62', '#2e6040']];
  const album = () => COLOURS[song];

  // ---- the list, and adding and removing
  let have = ['claude', 'home-assistant', 'obsidian', 'weather'], looked = false, busy = '', others = false, repos = [];
  const data = { weather: { unit: 'C', towns: [0, 1, 2].map(town), page: 0 }, 'home-assistant': { pages: ROOMS.slice(0, 2).map(([id, name, re]) => ({ name, own: false, rooms: [id], things: inRoom(re) })), page: 0 } };
  const about = o => { const p = packs[o.id]; return { key: o.id, name: o.name, version: o.version, height: p.height, about: o.about, hosts: o.hosts, lights: !!o.lights, home: !!o.home, app: o.app || '', glance: !!p.glance, repo: '', net: true, min: o.min_ledge, max: o.max_ledge, readme: o.readme || '', beta: !!o.beta, misfit: null, icon: 'data:image/svg+xml;base64,' + btoa(unescape(encodeURIComponent(p.icon))) }; };
  function tell(error = '') { emit('plugins', { have: offers.filter(o => have.includes(o.id)).map(about), offers: looked ? offers.filter(o => !have.includes(o.id)).map(about) : [], looked, busy, error, others, repos, home }); emit('live', have.includes('ableton') ? LIVE : { found: false }); desk(); }

  // ---- the app in front, chosen on the desk
  const NAMES = { ableton: 'Ableton Live', obsidian: 'Obsidian', resolve: 'DaVinci Resolve', affinity: 'Affinity', claude: 'Claude' };
  let front = 'obsidian';
  function desk() {
    const all = ['', ...offers.filter(o => o.app && have.includes(o.id)).map(o => o.app)]; if (!all.includes(front)) front = '';
    const k = all.join(); if ($('apps').dataset.is !== k) {
      $('apps').dataset.is = k;
      $('apps').replaceChildren(...all.map(a => { const l = document.createElement('label'), i = document.createElement('input'); Object.assign(i, { type: 'radio', name: 'app', value: a, onchange: () => { front = a; desk(); } }); l.append(i, NAMES[a] || 'Finder'); return l; }));
    }
    $('apps').querySelectorAll('input').forEach(i => i.checked = i.value === front);
    $('front').textContent = NAMES[front] || 'Finder'; sayFront();
  }
  const sayFront = () => emit('front', front || null);

  // ---- the page of one plugin
  const SHIM = `window.webkit={messageHandlers:{plugin:{postMessage:s=>parent.postMessage({say:JSON.parse(s)},'*')}}};
addEventListener('message',e=>{if(e.source===parent&&['__reply','__album','__data'].includes(e.data[0]))window[e.data[0]](...e.data.slice(1))});
for(const t of ['pointermove','pointerdown','pointerup'])addEventListener(t,e=>parent.postMessage({at:[e.clientX,e.clientY,t,e.buttons]},'*'),true);`;
  let page = null;
  const tellPage = (p, ...a) => p.f.contentWindow?.postMessage(a, '*');
  function close() { page?.f.remove(); page = null; }
  function show(m) {
    if (!open) return;
    if (page?.id !== m.v || page.glance !== !!m.glance) {
      close(); const p = packs[m.v]; if (!p || !have.includes(m.v)) return;
      const f = document.createElement('iframe'), kept = JSON.stringify(data[m.v] ?? null).replace(/</g, '\\u003c');
      f.setAttribute('sandbox', 'allow-scripts'); f.title = p.name; f.className = 'plug';
      f.srcdoc = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; form-action 'none'; base-uri 'none'"><style>${css}</style><script>${SHIM}</script><script>${js.replace('/*GLANCE*/false', () => String(!!m.glance)).replace('/*DATA*/null', () => kept)}</script>${p.html}`;
      page = { id: m.v, glance: !!m.glance, f, typing: false }; $('clip').append(f);
    }
    Object.assign(page, { x: m.x, y: m.y, k: m.k });
    Object.assign(page.f.style, { left: m.x + 'px', top: m.y + 'px', width: m.w / m.k + 'px', height: m.h / m.k + 'px', transform: `scale(${m.k})` });
  }
  async function answer(id, m) {
    if (m.t === 'get') { await wait(200); return get(m.url); }
    if (m.t === 'lights') return m.do === 'album' ? JSON.stringify(album()) : null;
    if (m.t === 'home') { await wait(60); return JSON.stringify(house(m)); }
    return JSON.stringify(app(id, m.do, m));
  }
  addEventListener('message', e => {
    const p = page; if (!p || e.source !== p.f.contentWindow) return;
    if (e.data.at) { const [x, y, type, buttons] = e.data.at; return point(p.x + x * p.k + to.x, p.y + y * p.k + to.y, type, { buttons }); }
    const m = e.data.say;
    if (m.n) return void answer(p.id, m).then(r => tellPage(p, '__reply', m.n, true, r), x => tellPage(p, '__reply', m.n, false, x.message));
    if (m.t === 'save') data[p.id] = m.v;
    else if (m.t === 'height' && !p.glance) emit('plugHeight', { key: p.id, v: clamp(m.v, 120, 400) });
    else if (m.t === 'more' && p.glance) emit('tab', 'p-' + p.id);
    else if (m.t === 'focus' && !p.glance) { p.typing = true; p.f.contentWindow.focus(); }
    else if (m.t === 'open' && m.url === 'https://open-meteo.com/') window.open(m.url, '_blank', 'noopener');
    else if (m.t === 'close') { pinned = false; emit('pin', false); hide(); }
  });

  return {
    tell, show, close, sayFront,
    typing: () => !!page?.typing && document.activeElement === page.f,
    song: () => page?.id === 'evnia-lights' && tellPage(page, '__album', album()),
    look() { looked = true; tell(); },
    async add(id) { if (busy || !packs[id] || have.includes(id)) return; busy = id; tell(); await wait(500); busy = ''; have.push(id); tell(); },
    remove(id) { have = have.filter(h => h !== id); delete data[id]; if (page?.id === id) close(); tell(); },
    others(on) { others = on; tell(); },
    repo(name, on) { if (on && !/^[\w-]+\/[\w.-]+$/.test(name)) return tell('Use the form owner/name, or a GitHub address'); repos = repos.filter(r => r !== name).concat(on ? name : []); tell(); },
    home(on) { home = on ? { at: AT } : FORM; tell(); },
    live: () => emit('live', have.includes('ableton') ? LIVE : { found: false }),
    liveDo: v => emit('liveNow', live(v)),
  };
})();
