// The front page's desktop: drag a selection and it becomes a screenshot, as
// in the app. "Show me" does it for touch and keyboard visitors.
(() => {
  const desk = document.querySelector('.desk');
  if (!desk) return;
  const scene = desk.querySelector('.scene');
  const pick = desk.querySelector('.pick');
  const label = pick.querySelector('span');
  const say = document.querySelector('#demo-status');
  const calm = matchMedia('(prefers-reduced-motion: reduce)');
  const el = (tag, name) => Object.assign(document.createElement(tag), { className: name || '' });
  let start = null, rect = null, playing = false;

  const at = (e) => {
    const r = desk.getBoundingClientRect();
    return [Math.max(0, Math.min(r.width, e.clientX - r.left)), Math.max(0, Math.min(r.height, e.clientY - r.top))];
  };
  const show = ([ax, ay], [bx, by]) => {
    rect = { x: Math.min(ax, bx), y: Math.min(ay, by), w: Math.abs(bx - ax), h: Math.abs(by - ay) };
    Object.assign(pick.style, { left: rect.x + 'px', top: rect.y + 'px', width: rect.w + 'px', height: rect.h + 'px' });
    label.textContent = `${Math.round(rect.w)} × ${Math.round(rect.h)}`;
    pick.classList.toggle('low', rect.y + rect.h > desk.clientHeight - 40);
    pick.classList.add('on');
  };
  const clear = () => {
    pick.classList.remove('on');
    desk.querySelectorAll('.quick, .marked').forEach((n) => n.remove());
  };
  const idle = () => { if (!desk.querySelector('.quick, .marked')) desk.classList.remove('busy'); };

  // A picture of part of the scene: a second copy, cropped and scaled.
  const shot = (r, scale) => {
    const box = el('div', 'shot');
    Object.assign(box.style, { width: r.w * scale + 'px', height: r.h * scale + 'px' });
    const copy = scene.cloneNode(true);
    copy.setAttribute('aria-hidden', 'true');
    Object.assign(copy.style, {
      inset: 'auto', left: 0, top: 0, width: scene.clientWidth + 'px', height: scene.clientHeight + 'px',
      transformOrigin: '0 0', transform: `scale(${scale}) translate(${-r.x}px, ${-r.y}px)`,
    });
    box.append(copy);
    return box;
  };

  const button = (text, run, name) => {
    const b = el('button', name);
    b.type = 'button';
    b.textContent = text;
    b.addEventListener('click', run);
    return b;
  };

  const take = (r) => {
    clear();
    desk.classList.add('busy');
    const panel = el('div', 'quick in');
    const thumb = el('div', 'thumb');
    thumb.append(shot(r, Math.min(232 / r.w, 132 / r.h, 1)));
    const row = el('div', 'row');
    const close = button('×', () => { panel.remove(); idle(); }, 'x');
    close.setAttribute('aria-label', 'Close');
    row.append(button('Annotate', () => annotate(r)), button('Pin', () => { panel.remove(); pin(r); idle(); }), close);
    panel.append(thumb, row);
    desk.append(panel);
    say.textContent = `Captured ${Math.round(r.w)} by ${Math.round(r.h)}. Annotate or pin it.`;
  };

  const annotate = (r) => {
    clear();
    const scale = Math.min((desk.clientWidth - 110) / r.w, (desk.clientHeight - 150) / r.h, 1.5);
    const w = r.w * scale, h = r.h * scale;
    const back = el('div', 'marked'), paper = el('div', 'paper');
    paper.append(shot(r, scale));
    const u = Math.max(3.5, Math.min(w, h) / 48);
    const x = w * .5, y = h * .46;
    paper.insertAdjacentHTML('beforeend', `
      <svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" fill="none" stroke="#ff3b30" stroke-width="${u}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <ellipse class="draw" pathLength="1" cx="${x}" cy="${y}" rx="${w * .3}" ry="${h * .2}"/>
        <path class="draw late" pathLength="1" d="M${w * .93} ${h * .95} L${x + w * .24} ${y + h * .2} m${u * 5} ${u * .4} l${-u * 5} ${-u * .4} l${u * .8} ${u * 5}"/>
        <g class="drop" stroke="none"><circle cx="${w * .07 + u}" cy="${h * .1 + u}" r="${u * 3.6}" fill="#ff3b30"/>
        <text x="${w * .07 + u}" y="${h * .1 + u * 2.6}" text-anchor="middle" fill="#fff" font-family="system-ui" font-weight="700" font-size="${u * 4.6}">1</text></g>
      </svg>`);
    back.append(paper);
    back.addEventListener('click', (e) => { if (e.target === back) { clear(); idle(); } });
    desk.append(back);
    const again = button('Capture again', () => { clear(); idle(); });
    const bar = el('div', 'quick');
    bar.style.width = 'auto';
    const row = el('div', 'row');
    row.style.marginTop = 0;
    again.style.padding = '0 14px';
    row.append(again);
    bar.append(row);
    desk.append(bar);
    again.focus({ preventScroll: true });
    say.textContent = 'Annotated with a circle, an arrow and a numbered step.';
  };

  const pin = (r) => {
    const box = el('div', 'pin');
    const place = (x, y) => Object.assign(box.style, { left: x + 'px', top: y + 'px' });
    let x = Math.min(r.x + 28, desk.clientWidth - 60), y = Math.min(r.y + 28, desk.clientHeight - 60);
    place(x, y);
    box.title = 'Drag to move, double-click to close';
    box.append(shot(r, Math.min(1, 320 / r.w)));
    box.addEventListener('pointerdown', (e) => {
      e.stopPropagation();
      box.setPointerCapture(e.pointerId);
      const from = [e.clientX - x, e.clientY - y];
      const move = (m) => { x = m.clientX - from[0]; y = m.clientY - from[1]; place(x, y); };
      box.addEventListener('pointermove', move);
      box.addEventListener('pointerup', () => box.removeEventListener('pointermove', move), { once: true });
    });
    box.addEventListener('dblclick', () => box.remove());
    desk.append(box);
    say.textContent = 'Pinned on top. Drag to move it, double-click to close it.';
  };

  desk.addEventListener('pointerdown', (e) => {
    if (playing || e.button || e.pointerType === 'touch' || e.target.closest('.quick, .hint, .marked')) return;
    e.preventDefault();
    clear();
    desk.classList.add('busy');
    start = at(e);
    desk.setPointerCapture(e.pointerId);
  });
  desk.addEventListener('pointermove', (e) => { if (start) show(start, at(e)); });
  const finish = (keep) => {
    if (!start) return;
    start = null;
    pick.classList.remove('on');
    if (keep && rect && rect.w > 24 && rect.h > 24) take(rect);
    else idle();
    rect = null;
  };
  desk.addEventListener('pointerup', () => finish(true));
  desk.addEventListener('pointercancel', () => finish(false));
  addEventListener('keydown', (e) => { if (e.key === 'Escape') { finish(false); clear(); idle(); } });

  // "Show me" frames the poster.
  desk.querySelector('.hint button').addEventListener('click', () => {
    if (playing) return;
    clear();
    desk.classList.add('busy');
    const d = desk.getBoundingClientRect(), p = scene.querySelector('.poster').getBoundingClientRect();
    const a = [p.left - d.left - 12, p.top - d.top - 12], b = [p.right - d.left + 12, Math.min(p.bottom - d.top + 12, d.height - 8)];
    const done = () => {
      playing = false;
      const r = rect;
      pick.classList.remove('on');
      take(r);
      desk.querySelector('.quick button').focus({ preventScroll: true });
    };
    if (calm.matches) { show(a, b); done(); return; }
    playing = true;
    let t0;
    const step = (t) => {
      t0 ??= t;
      const k = Math.min(1, (t - t0) / 900), f = 1 - (1 - k) ** 4;
      show(a, [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]);
      if (k < 1) requestAnimationFrame(step); else setTimeout(done, 260);
    };
    requestAnimationFrame(step);
  });
})();
