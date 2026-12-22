const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);
const rows = new Map();

// Quiet sounds would barely move a linear meter.
const meterWidth = (level) => `${Math.round(Math.sqrt(Math.min(level, 1)) * 100)}%`;

function paint(input) {
  input.style.setProperty('--value', `${(input.value / input.max) * 100}%`);
}

/** Don't overwrite a control the user is holding or typing in. */
function assign(input, value) {
  if (input === document.activeElement) return;
  input.value = value;
  if (input.type === 'range') paint(input);
}

function createRow(id) {
  const li = $('row').content.firstElementChild.cloneNode(true);
  const q = (selector) => li.querySelector(selector);
  const row = {
    li, name: q('.name'), enabled: q('.enabled'), status: q('.status'), controls: q('.controls'),
    volume: q('.volume'), percent: q('.percent'), delay: q('.delay'), ms: q('.delay-ms'),
  };

  const send = () => {
    const delayMs = Math.min(500, Math.max(0, Math.round(Number(row.ms.value) || 0)));
    invoke('set_device', {
      id,
      name: row.name.textContent,
      enabled: row.enabled.checked,
      volume: row.volume.value / 100,
      delayMs,
    });
  };

  row.enabled.addEventListener('change', () => {
    row.controls.hidden = !row.enabled.checked;
    send();
  });
  row.volume.addEventListener('input', () => {
    paint(row.volume);
    row.percent.value = `${row.volume.value}%`;
    send();
  });
  row.delay.addEventListener('input', () => {
    paint(row.delay);
    row.ms.value = row.delay.value;
  });
  // Applied on release: every step splices the audio, which crackles while dragging.
  row.delay.addEventListener('change', send);
  row.ms.addEventListener('change', () => {
    row.ms.value = Math.min(500, Math.max(0, Math.round(Number(row.ms.value) || 0)));
    row.delay.value = row.ms.value;
    paint(row.delay);
    send();
  });
  // Release focus so the next state refresh can update the control again.
  for (const slider of [row.volume, row.delay]) {
    slider.addEventListener('pointerup', () => slider.blur());
  }
  return row;
}

function render({ source_level: sourceLevel, devices }) {
  const source = devices.find((d) => d.is_default);
  $('source').textContent = source ? source.name : 'No output device';
  $('source-level').style.width = meterWidth(sourceLevel);

  const others = devices.filter((d) => !d.is_default);
  $('empty').hidden = others.length > 0;
  $('hint').hidden = !source || !others.some((d) => d.enabled);
  if (source) {
    $('hint').textContent = `If a device plays ahead of ${source.name}, add delay until they match.`;
  }

  for (const [id, row] of rows) {
    if (!others.some((d) => d.id === id)) {
      row.li.remove();
      rows.delete(id);
    }
  }

  for (const d of others) {
    let row = rows.get(d.id);
    if (!row) {
      row = createRow(d.id);
      rows.set(d.id, row);
      $('devices').append(row.li);
    }
    row.name.textContent = d.name;
    row.enabled.setAttribute('aria-label', `Play on ${d.name}`);
    row.enabled.checked = d.enabled;
    row.controls.hidden = !d.enabled;
    row.volume.setAttribute('aria-label', `Volume of ${d.name}`);
    row.delay.setAttribute('aria-label', `Delay of ${d.name}`);
    row.ms.setAttribute('aria-label', `Delay of ${d.name} in milliseconds`);
    const status = !d.connected ? 'Not connected. It will resume when it returns.'
      : d.enabled && !d.playing ? 'Starting. If this stays, Windows can\u2019t open the device.'
      : '';
    row.status.textContent = status;
    row.status.hidden = !status;
    const percent = Math.round(d.volume * 100);
    assign(row.volume, percent);
    row.percent.value = `${row.volume.value}%`;
    assign(row.delay, d.delay_ms);
    assign(row.ms, d.delay_ms);
    // Kept within the filled part, so it never reads past the volume setting.
    row.volume.style.setProperty('--level', `${Math.min(Math.sqrt(d.level) * 100, percent)}%`);
  }
}

async function refresh() {
  if (!document.hidden) {
    try {
      render(await invoke('get_state'));
    } catch (error) {
      console.error(error);
    }
  }
  setTimeout(refresh, 80);
}

const autostart = $('autostart');
invoke('get_autostart').then((on) => { autostart.checked = on; }, () => { autostart.disabled = true; });
autostart.addEventListener('change', () => {
  invoke('set_autostart', { enabled: autostart.checked })
    .catch(() => { autostart.checked = !autostart.checked; });
});

const notice = $('notice');
window.__TAURI__.event.listen('close-notice', () => (notice.open ? notice.close() : notice.showModal()));
// Fires for the button and for Escape.
notice.addEventListener('close', () => invoke('dismiss_close_notice').catch(console.error));

refresh();
