{
const $ = id => document.getElementById(id), body = document.body, film = $('film'), canvas = $('canvas'), pen = canvas.getContext('2d');
const videos = new Map();          // id -> what the program last said about it
let on = null, shown = '', live = null, liveRun = '', polling = 0, wanted = new Map();

// ---------- the program ----------
const ask = async (path, send) => {
  let r;
  try { r = await fetch('/api/videos' + path, send ? { method: 'POST', headers: { 'X-Deflickerfy': '1' } } : {}); }
  catch { throw Error('Deflickerfy is no longer running. Start it again with: deflickerfy web'); }
  const j = await r.json();
  if (!r.ok) throw Object.assign(Error(j.problem), { gone: r.status === 404 });
  return j;
};
const remember = () => history.replaceState(null, '', videos.size ? '#' + [...videos.keys()].join(',') : location.pathname);
let hush;
const say = (t, fine) => { $('say').textContent = t; $('say').className = 'on' + (fine ? ' fine' : ''); clearTimeout(hush); hush = setTimeout(() => $('say').className = '', fine ? 60000 : 7000); };
const quiet = () => { $('say').className = ''; };

const bring = files => [...files].reduce((p, f) => p.then(() => new Promise(done => {
  const x = new XMLHttpRequest();
  x.open('POST', '/api/videos?name=' + encodeURIComponent(f.name));
  x.setRequestHeader('X-Deflickerfy', '1');
  x.upload.onprogress = e => say(e.loaded < e.total ? `Opening ${f.name}: ${Math.floor(100 * e.loaded / e.total)}%` : `Opening ${f.name}`, true);
  x.onload = () => {
    let j; try { j = JSON.parse(x.responseText); } catch { j = { problem: 'this file could not be opened' }; }
    if (x.status === 200) { videos.set(j.id, j); quiet(); remember(); choose(j.id); } else say(j.problem);
    done();
  };
  x.onerror = () => { say(`${f.name} could not be opened. Is Deflickerfy still running?`); done(); };
  say('Opening ' + f.name, true); x.send(f);
})), Promise.resolve());

// ---------- words ----------
const clock = s => { s = Math.max(0, s || 0); const m = Math.floor(s / 60); return `${m}:${String(Math.floor(s % 60)).padStart(2, '0')}`; };
const size = b => b > 1e9 ? (b / 1e9).toFixed(1) + ' GB' : b > 1e6 ? (b / 1e6).toFixed(b > 1e7 ? 0 : 1) + ' MB' : Math.max(1, Math.round(b / 1e3)) + ' kB';
const long = s => s < 8 ? 'a few seconds' : s < 90 ? `about ${Math.ceil(s / 5) * 5} seconds` : `about ${Math.round(s / 60)} minutes`;
const number = n => n.toLocaleString('en');

// ---------- the big picture ----------
let at = .5;
const put = (img, sx, w, h) => {
  const W = canvas.width, H = canvas.height;
  if (sx === undefined) return pen.drawImage(img, 0, 0, w, h, 0, 0, W, H);
  const c = Math.round(at * W);                                   // left half of the picture is before, right half after
  if (c) pen.drawImage(img, 0, 0, w * c / W, h, 0, 0, c, H);
  if (c < W) pen.drawImage(img, w + w * c / W, 0, w - w * c / W, h, c, 0, W - c, H);
};
let still = null;
const draw = () => {
  const v = videos.get(on); if (!v) return;
  if (shown.startsWith('live')) { if (live) put(live, 0, live.width / 2, live.height); return; }
  const first = !shown.startsWith('both') && still?.id === on && still.complete && still.naturalWidth;
  if (first && (film.readyState < 2 || film.currentTime < .1)) put(still, undefined, still.naturalWidth, still.naturalHeight);   // some browsers show no picture before they play
  if (film.readyState >= 2 && film.videoWidth) { const two = shown.startsWith('both'); put(film, two ? 0 : undefined, two ? film.videoWidth / 2 : film.videoWidth, film.videoHeight); }
};
const layout = () => {
  const v = videos.get(on), b = $('view').getBoundingClientRect(); if (!v || !b.width) return;
  const w = Math.floor(Math.min(b.width, b.height * v.shape)), h = Math.floor(w / v.shape), d = Math.min(2, devicePixelRatio || 1);
  canvas.style.width = w + 'px'; canvas.style.height = h + 'px';
  if (canvas.width !== Math.round(w * d) || canvas.height !== Math.round(h * d)) { canvas.width = Math.round(w * d); canvas.height = Math.round(h * d); }
  const s = $('view').style, gap = (b.width - w) / 2;
  s.setProperty('--gap', gap + 'px'); s.setProperty('--top', (b.height - h) / 2 + 'px'); s.setProperty('--x', gap + at * w + 'px');
  draw();
};
const seen = new ResizeObserver(layout); seen.observe($('view'));
const grip = (el, area, move) => {
  let last = +el.getAttribute('aria-valuenow') / 100;
  const go = v => { last = Math.min(1, Math.max(0, v)); el.setAttribute('aria-valuenow', Math.round(last * 100)); move(last); };
  const by = e => { const b = area().getBoundingClientRect(); go((e.clientX - b.left) / b.width); };
  el.addEventListener('pointerdown', e => { el.setPointerCapture(e.pointerId); by(e); e.preventDefault(); el.focus({ focusVisible: false }); });
  el.addEventListener('pointermove', e => el.hasPointerCapture(e.pointerId) && by(e));
  el.addEventListener('keydown', e => { const d = { ArrowLeft: -.02, ArrowRight: .02, Home: -1, End: 1 }[e.key]; if (d) { go(last + d); e.preventDefault(); e.stopPropagation(); } });
  return by;
};
const cutTo = grip($('cut'), () => canvas, v => { at = v; layout(); });
canvas.addEventListener('pointerdown', e => $('view').classList.contains('two') ? cutTo(e) : toggle());
grip($('split'), () => $('room'), v => $('room').style.setProperty('--at', v * 100 + '%'));

// what the viewer shows: the original, the picture being worked on, or both after it is done
const show = v => {
  const want = v.state === 'working' && v.live ? 'live' : v.state === 'done' && v.both ? 'both' : 'original', key = `${want} ${v.id} ${want === 'original' ? 0 : v.run}`;
  $('view').classList.toggle('two', want !== 'original');
  $('keys').classList.toggle('off', want === 'live');
  if (key === shown) return;
  shown = key; $('note').textContent = '';
  if (want === 'live') { film.pause(); live = null; return; }
  const begin = want === 'original' ? wanted.get(v.id) || 0 : 0;
  film.src = `/api/videos/${v.id}/${want}?${v.run}`; film.load();
  film.addEventListener('loadedmetadata', () => { if (begin) film.currentTime = begin; if (want === 'both') { film.play().catch(() => {}); } }, { once: true });
  if (want === 'original') { still = Object.assign(new Image(), { id: v.id, src: `/api/videos/${v.id}/poster`, onload: draw }); }
  layout(); keys();
};
film.addEventListener('error', () => { if (shown.startsWith('original')) { $('note').textContent = 'Your browser cannot play this kind of video, but Deflickerfy can still correct it.'; $('keys').classList.add('off'); } });
for (const e of ['loadeddata', 'seeked', 'timeupdate']) film.addEventListener(e, () => { draw(); keys(); });
for (const e of ['play', 'pause', 'volumechange', 'durationchange']) film.addEventListener(e, () => keys());
const turn = () => { if (!film.paused) { draw(); keys(); } requestAnimationFrame(turn); }; turn();

const fill = r => r.style.setProperty('--f', 100 * (r.value - r.min) / (r.max - r.min) + '%');
const icon = (b, n, l) => { const u = b.querySelector('use'); if (u.getAttribute('href') !== '#i-' + n) { u.setAttribute('href', '#i-' + n); b.setAttribute('aria-label', l); } };
let holding = false;
const keys = () => {
  const d = film.duration || 0;
  icon($('run'), film.paused ? 'play' : 'pause', film.paused ? 'Play' : 'Pause'); icon($('sound'), film.muted ? 'quiet' : 'loud', film.muted ? 'Sound on' : 'Sound off');
  if (!holding) $('seek').value = d ? 1000 * film.currentTime / d : 0;
  fill($('seek')); $('time').textContent = `${clock(film.currentTime)} / ${clock(d)}`;
  if (shown.startsWith('original') && on && film.readyState) wanted.set(on, film.currentTime);
};
const toggle = () => { if (shown.startsWith('live')) return; film.paused ? film.play().catch(() => {}) : film.pause(); };
$('run').onclick = toggle;
$('sound').onclick = () => { film.muted = !film.muted; };
$('seek').oninput = () => { holding = true; film.currentTime = $('seek').value / 1000 * (film.duration || 0); fill($('seek')); };
$('seek').onchange = () => { holding = false; };
$('big').onclick = () => document.fullscreenElement ? document.exitFullscreen() : $('stage').requestFullscreen?.();
addEventListener('keydown', e => {
  if (!on || /INPUT|BUTTON|A/.test(e.target.tagName) && e.key === ' ' || e.metaKey || e.ctrlKey) return;
  if (e.key === ' ') { toggle(); e.preventDefault(); }
  if (e.target.type !== 'range' && e.target.type !== 'radio' && /^Arrow(Left|Right)$/.test(e.key) && film.duration) film.currentTime = Math.min(film.duration, Math.max(0, film.currentTime + (e.key === 'ArrowLeft' ? -1 : 1)));
});

// ---------- the panel and the list ----------
const changing = new Set();        // done, but the choices are open again
const list = () => {
  const L = $('list');
  for (const el of [...L.children]) if (el.dataset.id && !videos.has(el.dataset.id)) el.remove();
  for (const v of videos.values()) {
    let el = [...L.children].find(e => e.dataset.id === v.id);
    if (!el) {
      el = document.createElement('div'); el.dataset.id = v.id;
      const b = Object.assign(document.createElement('button'), { className: 'film', title: v.name, onclick: () => choose(v.id) }); b.setAttribute('aria-label', v.name);
      b.append(Object.assign(new Image(), { src: `/api/videos/${v.id}/poster`, alt: '' }));
      const x = Object.assign(document.createElement('button'), { className: 'shut', onclick: () => drop(v.id) }); x.setAttribute('aria-label', 'Remove ' + v.name); x.innerHTML = '<svg><use href="#i-shut"/></svg>';
      el.append(b, document.createElement('em'), x); L.insertBefore(el, L.querySelector('.more'));
    }
    el.classList.toggle('on', v.id === on);
    el.querySelector('em').style.width = v.state === 'done' ? '100%' : v.state === 'working' && v.total ? 100 * v.done / v.total + '%' : 0;
  }
  if (!L.querySelector('.more')) { const m = Object.assign(document.createElement('button'), { className: 'more', textContent: '+', onclick: () => $('pick').click() }); m.setAttribute('aria-label', 'Add a video'); L.append(m); }
};
const panel = () => {
  const v = videos.get(on); if (!v) return;
  $('name').textContent = v.name;
  $('facts').textContent = [`${v.width} × ${v.height}`, `${+v.fps.toFixed(2)} fps`, v.seconds && clock(v.seconds), v.hdr && 'HDR, saved as ordinary video', size(v.bytes)].filter(Boolean).join(', ');
  const busy = v.state === 'working' || v.state === 'waiting';
  $('side').dataset.is = busy ? 'busy' : v.state === 'done' && !changing.has(v.id) ? 'done' : 'idle';
  $('sound').hidden = !v.sound;
  if (busy) {
    const p = v.total ? v.done / v.total : 0;
    $('pct').textContent = v.state === 'waiting' ? 'Next up' : v.done ? Math.floor(100 * p) + '%' : 'Looking';
    $('bar').firstElementChild.style.width = 100 * p + '%'; $('bar').firstElementChild.hidden = !v.done;
    $('stop').disabled = v.stopping; $('stop').textContent = v.stopping ? 'Stopping' : 'Stop';
    $('left').textContent = v.state === 'waiting' ? 'Starts when the video before it is done.' : !v.done ? 'Learning how the light behaves.' : `${number(v.done)}${v.total ? ' of ' + number(v.total) : ''} frames` + (p > .15 && p < 1 ? `, ${long(v.took * (1 - p) / p)} left` : '');
  } else if (v.state === 'done') {
    $('said').textContent = v.changed ? 'Flicker removed' : 'No flicker found';
    $('told').textContent = v.changed ? `${number(v.changed)} of ${number(v.done)} frames corrected in ${v.took < 90 ? Math.max(1, Math.round(v.took)) + ' s' : clock(v.took) + ' minutes'}. Drag the divider to compare.` : 'The picture was left as it is.';
    $('save').href = `/api/videos/${v.id}/result`; $('save').download = v.saved;
    $('save').lastElementChild.textContent = `Download${v.duration ? ' 5 seconds' : ''} (${size(v.size)})`;
    $('again').textContent = v.duration ? 'Do the whole video' : 'Change something';
  }
};
const refresh = v => { const was = videos.get(v.id); videos.set(v.id, v); list(); if (v.id === on) { panel(); show(v); } if (v.state === 'failed' && was?.state !== 'failed') say(v.problem); };
const choose = id => { on = id; body.classList.toggle('empty', !id); if (id) { list(); panel(); show(videos.get(id)); layout(); poll(); } else { shown = ''; film.removeAttribute('src'); film.load(); } };
const drop = async id => { try { await ask(`/${id}/remove`, 1); } catch (e) { if (!e.gone) return say(e.message); } gone(id); };
const gone = id => { videos.delete(id); remember(); list(); if (id === on) choose([...videos.keys()].pop() || null); };

const frame = async v => {
  const r = await fetch(`/api/videos/${v.id}/live`), b = new Uint8Array(await r.arrayBuffer()); if (!r.ok || b.length < 4) return;
  const w = b[0] | b[1] << 8, h = b[2] | b[3] << 8, two = new OffscreenCanvas(2 * w, h), p = two.getContext('2d');
  for (const k of [0, 1]) { const d = p.createImageData(w, h); for (let i = 4 + k * 3 * w * h, o = 0; o < d.data.length; i += 3, o += 4) { d.data[o] = b[i]; d.data[o + 1] = b[i + 1]; d.data[o + 2] = b[i + 2]; d.data[o + 3] = 255; } p.putImageData(d, k * w, 0); }
  if (shown === `live ${v.id} ${v.run}`) { live = two; draw(); }
};
const poll = async () => {
  if (polling) return; polling = 1;
  try {
    for (;;) {
      const busy = [...videos.values()].filter(v => v.state === 'working' || v.state === 'waiting'); if (!busy.length) break;
      for (const { id } of busy) {
        try { const v = await ask('/' + id); if (!videos.has(id)) continue; refresh(v); if (id === on && v.live && v.state === 'working') await frame(v); }
        catch (e) { if (e.gone) gone(id); else throw e; }
      }
      await new Promise(r => setTimeout(r, 120));
    }
  } catch (e) { say(e.message); }
  polling = 0;
};

const part = () => document.querySelector('[name=part]:checked'), codec = () => document.querySelector('[name=codec]:checked').value;
$('start').onclick = async () => {
  const q = new URLSearchParams({ codec: codec(), quality: $('quality').value, protect: $('protect').checked ? 1 : 0 }), v = videos.get(on);
  if (part().value === 'try') { q.set('start', Math.max(0, Math.min(wanted.get(on) || 0, (v.seconds || 1e9) - 5)).toFixed(3)); q.set('duration', 5); }
  try { changing.delete(on); refresh(await ask(`/${on}/clean?${q}`, 1)); poll(); } catch (e) { say(e.message); }
};
$('stop').onclick = () => ask(`/${on}/stop`, 1).then(refresh, e => say(e.message));
$('again').onclick = () => { changing.add(on); if (videos.get(on).duration) document.querySelector('[value=all]').checked = true; panel(); };
$('quality').oninput = () => { const v = +$('quality').value; $('q').textContent = v < 14 ? 'Best, large file' : v < 19 ? 'Very good' : v < 24 ? 'Good, smaller file' : 'Small file'; fill($('quality')); };
$('quality').oninput();
for (const r of document.querySelectorAll('[name=codec]')) r.onchange = () => { $('size').hidden = codec() === 'prores'; };

document.querySelector('[data-pick]').onclick = () => $('pick').click();
$('pick').onchange = () => { bring($('pick').files); setTimeout(() => $('pick').value = ''); };
let deep = 0;
const has = e => e.dataTransfer?.types.includes('Files');
addEventListener('dragenter', e => { if (has(e)) { deep++; body.classList.add('over'); e.preventDefault(); } });
addEventListener('dragleave', e => { if (has(e) && --deep <= 0) { deep = 0; body.classList.remove('over'); } });
addEventListener('dragover', e => has(e) && e.preventDefault());
addEventListener('drop', e => { if (has(e)) { e.preventDefault(); deep = 0; body.classList.remove('over'); bring(e.dataTransfer.files); } });

// after a reload, or when videos were named on the command line
(async () => {
  for (const id of location.hash.slice(1).split(',').filter(Boolean)) try { videos.set(id, await ask('/' + id)); } catch (e) { if (!e.gone) say(e.message); }
  remember(); if (videos.size) choose([...videos.keys()][0]);
})();
}
