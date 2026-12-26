// The made-up Mac around the dock: a few apps that open from the bottom of the screen as empty, loading windows.
const Desk = (() => {
  const NAMES = { '': 'Finder', obsidian: 'Obsidian', claude: 'Claude', ableton: 'Ableton Live', resolve: 'DaVinci Resolve', affinity: 'Affinity' };
  const TILE = { '': '#7cc7ff', obsidian: '#a78bfa', claude: '#e58a6a', ableton: '#ffd60a', resolve: '#ff9f6b', affinity: '#a3e635' };
  const FOLDER = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>';
  const wins = new Map(); let front = '', top = 1, apps = [], icons = {};
  const div = (c, ...k) => { const e = document.createElement('div'); if (c) e.className = c; e.append(...k); return e; };
  // Grey bars, `w` wide in per cent, where the words and pictures would be.
  const bar = (w, c = '') => { const e = div('sk ' + c); e.style.width = w + '%'; return e; }, bars = (...w) => w.map(n => bar(n));
  const side = (...w) => div('side', ...bars(...w));
  const BODY = {
    '': () => [side(60, 72, 50, 66, 58), div('tiles', ...[70, 50, 62, 80, 55, 68, 48, 60].map(w => div('', div('sk pic'), bar(w))))],
    obsidian: () => [side(46, 74, 62, 80, 54, 68, 58, 76, 50), div('page', bar(48, 'big'), ...bars(94, 88, 97, 62), div('gap'), bar(32, 'mid'), ...bars(90, 96, 84, 40), div('gap'), ...bars(72, 66, 58))],
    claude: () => [side(56, 70, 62, 78, 50, 66), div('chat', div('ask', ...bars(86, 54)), ...bars(92, 97, 88, 94, 46), div('ask', bar(70)), ...bars(90, 72), div('box', bar(34), div('sk go')))],
    ableton: () => [div('lanes', ...[[8, 40], [22, 30], [0, 62], [40, 34], [12, 26], [30, 52]].map(([x, w]) => { const b = bar(w, 'clip'); b.style.marginLeft = x + '%'; return div('', div('sk head'), div('', b)); }))],
    resolve: () => [div('page', div('sk view'), ...bars(82, 64, 90))], affinity: () => [side(40, 40, 40, 40, 40), div('page', div('sk view tall'))],
  };
  function say() {
    $('front').textContent = NAMES[front];
    $('taskbar').querySelectorAll('button').forEach(b => { b.toggleAttribute('data-open', wins.has(b.value)); b.setAttribute('aria-pressed', b.value === front); });
    wins.forEach((w, a) => w.classList.toggle('back', a !== front));
    emit('front', front || null);
  }
  function raise(a) { front = a; const w = wins.get(a); if (w) w.style.zIndex = ++top; say(); }
  function shut(a) {
    const w = wins.get(a); if (!w) return; wins.delete(a);
    const gone = () => w.remove(); if (calm) gone(); else { w.inert = true; w.animate([{ opacity: 1 }, { opacity: 0, transform: 'scale(.96)' }], { duration: 160, easing: 'ease-out', fill: 'forwards' }).onfinish = gone; }
    if (front === a) raise([...wins].sort((x, y) => y[1].style.zIndex - x[1].style.zIndex)[0]?.[0] ?? ''); else say();
  }
  function launch(a) {
    if (!apps.includes(a)) return;
    if (!wins.has(a)) {
      const x = document.createElement('button'), bar = div('bar', x, NAMES[a]), w = div('win ' + (a || 'finder'), bar, div('in', ...BODY[a]()));
      x.title = x.ariaLabel = 'Close ' + NAMES[a]; x.onclick = () => shut(a); w.setAttribute('role', 'group'); w.ariaLabel = NAMES[a] + ', a placeholder window';
      const W = Math.min(760, view.w - 32), H = Math.min(480, view.h - 150), n = apps.indexOf(a) - (apps.length - 1) / 2;
      w.at = [clamp((view.w - W) / 2 + n * 56, 16, view.w - W - 16), clamp((view.h - H) / 2 + n * 20, 40, view.h - H - 90)];
      Object.assign(w.style, { width: W + 'px', height: H + 'px', left: w.at[0] + 'px', top: w.at[1] + 'px' });
      w.onpointerdown = () => raise(a);
      bar.onpointerdown = e => { if (e.target === x || e.button) return; const s = [e.clientX / view.z - w.at[0], e.clientY / view.z - w.at[1]]; bar.setPointerCapture(e.pointerId); bar.onpointermove = e => { w.at = [clamp(e.clientX / view.z - s[0], 80 - W, view.w - 80), clamp(e.clientY / view.z - s[1], 30, view.h - 100)]; w.style.left = w.at[0] + 'px'; w.style.top = w.at[1] + 'px'; }; bar.onpointerup = bar.onpointercancel = () => bar.onpointermove = null; };
      wins.set(a, w); $('wins').append(w);
      if (!calm) {
        // It grows out of its icon, which hops once.
        const b = [...$('taskbar').querySelectorAll('button')].find(b => b.value === a), r = b.getBoundingClientRect(), dx = (r.x + r.width / 2) / view.z - w.at[0] - W / 2, dy = r.y / view.z - w.at[1] - H / 2;
        w.animate([{ opacity: 0, transform: `translate(${dx}px,${dy}px) scale(.1)` }, { opacity: 1, transform: 'none' }], { duration: 340, easing: 'cubic-bezier(.22,1,.36,1)' });
        b.firstChild.animate([{ transform: 'none' }, { transform: 'translateY(-14px)' }, { transform: 'none' }], { duration: 420, easing: 'ease-in-out' });
      }
    }
    raise(a);
  }
  // Obsidian and Claude are always there. The others come with their plugin.
  function set(more, pics) {
    const all = ['', 'obsidian', 'claude', ...more.filter(a => a !== 'obsidian' && a !== 'claude')]; icons = pics;
    if (all.join() !== apps.join()) {
      for (const a of apps) if (!all.includes(a)) shut(a);
      apps = all;
      $('taskbar').replaceChildren(...all.map(a => {
        const b = document.createElement('button'), i = document.createElement('i'), s = document.createElement('span'); b.value = a; i.style.background = TILE[a]; i.innerHTML = a ? icons[a] : FOLDER; s.textContent = NAMES[a]; b.append(i, s); b.onclick = () => launch(a); return b;
      }));
    }
    say();
  }
  $('desk').addEventListener('pointerdown', e => { if (!e.target.closest('.win,#taskbar,a')) raise(''); });
  function fit() { $('taskbar').style.setProperty('--z', Math.min(1.5, 1 / view.z)); wins.forEach(w => { w.at = [clamp(w.at[0], 80 - w.offsetWidth, view.w - 80), clamp(w.at[1], 30, Math.max(30, view.h - 100))]; w.style.left = w.at[0] + 'px'; w.style.top = w.at[1] + 'px'; }); }
  addEventListener('resize', fit); fit();
  return { set, launch, front: () => front };
})();
frame.src = 'app.html';   // last, so everything here is ready for it
