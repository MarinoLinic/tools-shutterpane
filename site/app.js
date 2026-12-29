(() => {
  // Mobile nav toggle
  const menuToggle = document.querySelector('.menu-toggle');
  const nav = document.getElementById('menu');
  if (menuToggle && nav) {
    menuToggle.addEventListener('click', () => {
      const open = nav.classList.toggle('is-open');
      menuToggle.setAttribute('aria-expanded', String(open));
    });
    nav.querySelectorAll('a').forEach((link) => {
      link.addEventListener('click', () => {
        nav.classList.remove('is-open');
        menuToggle.setAttribute('aria-expanded', 'false');
      });
    });
  }

  // Hero stage switcher
  const stageTabs = Array.from(document.querySelectorAll('.stage-tab'));
  const stagePanels = Array.from(document.querySelectorAll('.stage-panel'));
  function activateStage(name) {
    stageTabs.forEach((t) => {
      const active = t.dataset.stage === name;
      t.classList.toggle('is-active', active);
      t.setAttribute('aria-selected', String(active));
    });
    stagePanels.forEach((p) => {
      p.classList.toggle('is-active', p.dataset.panel === name);
    });
    if (name === 'playground') drawPlayground();
  }
  stageTabs.forEach((tab) => {
    tab.addEventListener('click', () => activateStage(tab.dataset.stage));
  });

  // Features vertical tablist with keyboard navigation
  const featureTabs = Array.from(document.querySelectorAll('.feature-tab'));
  const showcaseCards = Array.from(document.querySelectorAll('.showcase-card'));
  function activateFeature(name) {
    featureTabs.forEach((t) => {
      const active = t.dataset.feature === name;
      t.classList.toggle('is-active', active);
      t.setAttribute('aria-selected', String(active));
      t.tabIndex = active ? 0 : -1;
    });
    showcaseCards.forEach((c) => {
      c.classList.toggle('is-active', c.dataset.showcase === name);
    });
  }
  featureTabs.forEach((tab, idx) => {
    tab.addEventListener('click', () => activateFeature(tab.dataset.feature));
    tab.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        const nextIdx = (idx + (e.key === 'ArrowDown' ? 1 : -1) + featureTabs.length) % featureTabs.length;
        const next = featureTabs[nextIdx];
        activateFeature(next.dataset.feature);
        next.focus();
      }
    });
  });

  // Copy buttons
  document.querySelectorAll('.copy-btn').forEach((btn) => {
    btn.addEventListener('click', async () => {
      const el = document.getElementById(btn.dataset.copy);
      if (!el) return;
      try {
        await navigator.clipboard.writeText(el.textContent.trim());
        const prev = btn.textContent;
        btn.textContent = 'Copied';
        setTimeout(() => { btn.textContent = prev; }, 1400);
      } catch {
        btn.textContent = 'Select';
      }
    });
  });

  // Interactive markup playground (mirrors Shutterpane's live side rail)
  const canvas = document.getElementById('pg-canvas');
  if (!canvas) return;
  const ctx = canvas.getContext('2d');
  const statusEl = document.getElementById('pg-status');
  const tools = Array.from(document.querySelectorAll('.pg-tool'));
  const swatches = Array.from(document.querySelectorAll('.pg-swatch'));
  let tool = 'arrow';
  let color = '#61e2c6';
  let drawing = false;
  let draft = null;
  let marks = [
    { type: 'highlight', x1: 86, y1: 152, x2: 430, y2: 152, color: '#ffde3a' },
    { type: 'rect', x1: 520, y1: 185, x2: 860, y2: 345, color: '#61e2c6' },
    { type: 'arrow', x1: 425, y1: 280, x2: 515, y2: 265, color: '#ff3b30' },
    { type: 'step', x: 520, y: 185, number: 1, color: '#ff3b30' },
  ];

  function updateStatus() {
    if (!statusEl) return;
    const label = tool === 'step' ? 'Step tool · Click to place numbered marker' :
      tool[0].toUpperCase() + tool.slice(1) + ' tool · Drag on the canvas to draw';
    statusEl.textContent = label;
  }

  function nextStep() {
    return marks.filter((m) => m.type === 'step').reduce((max, m) => Math.max(max, m.number), 0) + 1;
  }

  function drawSceneBackdrop() {
    ctx.fillStyle = '#151a22';
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    // Subtle pixel grid
    ctx.fillStyle = '#19202a';
    for (let y = 0; y < canvas.height; y += 48) {
      for (let x = ((y / 48) % 2) * 48; x < canvas.width; x += 96) {
        ctx.fillRect(x, y, 48, 48);
      }
    }
    // Simulated app card being recorded
    ctx.fillStyle = '#1d2430';
    ctx.strokeStyle = '#334052';
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.roundRect(56, 72, 848, 412, 12);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = '#252f3e';
    ctx.beginPath();
    ctx.roundRect(56, 72, 848, 42, [12, 12, 0, 0]);
    ctx.fill();
    // Window controls
    ['#e05d56', '#e0b84f', '#52b87a'].forEach((c, i) => {
      ctx.fillStyle = c;
      ctx.beginPath();
      ctx.arc(82 + i * 20, 93, 5.5, 0, Math.PI * 2);
      ctx.fill();
    });
    // Placeholder text lines
    ctx.fillStyle = '#4c5b70';
    ctx.fillRect(88, 145, 320, 14);
    ctx.fillStyle = '#344153';
    ctx.fillRect(88, 180, 260, 10);
    ctx.fillRect(88, 204, 290, 10);
    ctx.fillRect(88, 266, 300, 32);
    // Target panel
    ctx.fillStyle = '#162026';
    ctx.strokeStyle = '#2e4c49';
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.roundRect(520, 185, 340, 160, 8);
    ctx.fill();
    ctx.stroke();
  }

  function drawMark(m) {
    ctx.save();
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    if (m.type === 'arrow') {
      const dx = m.x2 - m.x1;
      const dy = m.y2 - m.y1;
      const len = Math.hypot(dx, dy);
      if (len < 3) { ctx.restore(); return; }
      const ux = dx / len, uy = dy / len;
      const headLen = Math.min(22, Math.max(12, len * 0.45));
      ctx.strokeStyle = m.color;
      ctx.fillStyle = m.color;
      ctx.lineWidth = 4.5;
      ctx.beginPath();
      ctx.moveTo(m.x1, m.y1);
      ctx.lineTo(m.x2 - ux * headLen * 0.65, m.y2 - uy * headLen * 0.65);
      ctx.stroke();
      const bx = m.x2 - ux * headLen, by = m.y2 - uy * headLen;
      const px = -uy * headLen * 0.44, py = ux * headLen * 0.44;
      ctx.beginPath();
      ctx.moveTo(m.x2, m.y2);
      ctx.lineTo(bx + px, by + py);
      ctx.lineTo(bx - px, by - py);
      ctx.closePath();
      ctx.fill();
    } else if (m.type === 'rect') {
      const x = Math.min(m.x1, m.x2), y = Math.min(m.y1, m.y2);
      const w = Math.abs(m.x2 - m.x1), h = Math.abs(m.y2 - m.y1);
      ctx.fillStyle = m.color + '24';
      ctx.strokeStyle = m.color;
      ctx.lineWidth = 3.5;
      ctx.fillRect(x, y, w, h);
      ctx.strokeRect(x, y, w, h);
    } else if (m.type === 'pen' && m.points.length) {
      ctx.strokeStyle = m.color;
      ctx.lineWidth = 4;
      ctx.beginPath();
      ctx.moveTo(m.points[0][0], m.points[0][1]);
      for (let i = 1; i < m.points.length; i++) ctx.lineTo(m.points[i][0], m.points[i][1]);
      ctx.stroke();
    } else if (m.type === 'highlight') {
      ctx.fillStyle = m.color + '66';
      const x = Math.min(m.x1, m.x2), w = Math.abs(m.x2 - m.x1);
      ctx.fillRect(x, m.y1 - 12, w, 24);
    } else if (m.type === 'step') {
      ctx.fillStyle = '#ffffff';
      ctx.beginPath();
      ctx.arc(m.x, m.y, 17, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = m.color;
      ctx.beginPath();
      ctx.arc(m.x, m.y, 15, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = m.color === '#ffde3a' ? '#14181f' : '#ffffff';
      ctx.font = '700 16px system-ui, sans-serif';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(String(m.number), m.x, m.y + 0.5);
    }
    ctx.restore();
  }

  function drawPlayground() {
    drawSceneBackdrop();
    marks.forEach(drawMark);
    if (draft) drawMark(draft);
  }

  function canvasCoords(e) {
    const rect = canvas.getBoundingClientRect();
    return [
      ((e.clientX - rect.left) / rect.width) * canvas.width,
      ((e.clientY - rect.top) / rect.height) * canvas.height,
    ];
  }

  canvas.addEventListener('pointerdown', (e) => {
    const [x, y] = canvasCoords(e);
    if (tool === 'step') {
      marks.push({ type: 'step', x, y, number: nextStep(), color });
      drawPlayground();
      return;
    }
    drawing = true;
    canvas.setPointerCapture(e.pointerId);
    if (tool === 'pen') {
      draft = { type: 'pen', points: [[x, y]], color };
    } else {
      draft = { type: tool, x1: x, y1: y, x2: x, y2: y, color };
    }
    drawPlayground();
  });

  canvas.addEventListener('pointermove', (e) => {
    if (!drawing || !draft) return;
    const [x, y] = canvasCoords(e);
    if (draft.type === 'pen') {
      draft.points.push([x, y]);
    } else {
      draft.x2 = x;
      draft.y2 = y;
    }
    drawPlayground();
  });

  function finishStroke() {
    if (!drawing || !draft) return;
    drawing = false;
    marks.push(draft);
    draft = null;
    drawPlayground();
  }
  canvas.addEventListener('pointerup', finishStroke);
  canvas.addEventListener('pointercancel', finishStroke);

  tools.forEach((btn) => {
    btn.addEventListener('click', () => {
      tool = btn.dataset.tool;
      tools.forEach((t) => t.classList.toggle('is-active', t === btn));
      updateStatus();
    });
  });

  swatches.forEach((sw) => {
    sw.addEventListener('click', () => {
      color = sw.dataset.color;
      swatches.forEach((s) => s.classList.toggle('is-active', s === sw));
    });
  });

  document.getElementById('pg-undo')?.addEventListener('click', () => {
    marks.pop();
    drawPlayground();
  });
  document.getElementById('pg-clear')?.addEventListener('click', () => {
    marks = [];
    drawPlayground();
  });

  drawPlayground();
})();
