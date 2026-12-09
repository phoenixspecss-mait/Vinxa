let presence;

const defaults = { name: '', mode: 'listening', direct: 'chime', urgent: 'pulse', volume: 0.5, repeat: false, desktop: false };

function savedSound(file) {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open('recap-alerts', 1);
    open.onupgradeneeded = () => open.result.createObjectStore('sounds');
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const database = open.result;
      const transaction = database.transaction('sounds', file ? 'readwrite' : 'readonly');
      const sounds = transaction.objectStore('sounds');
      const request = file ? sounds.put(file, 'custom') : sounds.get('custom');
      transaction.oncomplete = () => { database.close(); resolve(request.result); };
      transaction.onabort = () => { database.close(); reject(transaction.error); };
    };
  });
}

function tone(context, sound, volume) {
  if (!context || context.state !== 'running') return;
  const start = context.currentTime;
  const notes = sound === 'pulse' ? [880, 660, 880] : sound === 'soft' ? [480] : [660, 880];
  notes.forEach((note, index) => {
    const oscillator = context.createOscillator();
    const gain = context.createGain();
    const time = start + index * 0.18;
    oscillator.frequency.value = note;
    gain.gain.setValueAtTime(0.001, time);
    gain.gain.exponentialRampToValueAtTime(Math.max(0.001, volume * 0.18), time + 0.025);
    gain.gain.exponentialRampToValueAtTime(0.001, time + 0.16);
    oscillator.connect(gain).connect(context.destination);
    oscillator.start(time);
    oscillator.stop(time + 0.18);
  });
}

export function classifyAlert(text, name) {
  const normalized = name.trim().toLocaleLowerCase();
  if (!normalized) return null;
  const words = text.toLocaleLowerCase().replace(/[^\p{L}\p{M}\p{N}]+/gu, ' ').trim();
  const target = normalized.replace(/[^\p{L}\p{M}\p{N}]+/gu, ' ').trim();
  if (!target || !(' ' + words + ' ').includes(' ' + target + ' ')) return null;
  const tokens = (' ' + words + ' ').split(' ' + target + ' ');
  const addressed = words === target || words.startsWith(target + ' ') || words.endsWith(' ' + target)
    || /\b(?:can you|could you|would you|what do you|do you|please (?:reply|confirm|approve|decide)|your (?:input|approval|decision))\b/i.test(text)
    || /\b(?:can|could|would|please|ask) $/.test(tokens[0] + ' ');
  const asks = addressed && /[?？]|\b(?:can you|could you|would you|what do you|do you|please (?:reply|confirm|approve|decide)|your (?:input|approval|decision))\b/i.test(text);
  const urgent = /\b(?:urgent|asap|right now|before we (?:proceed|decide)|blocked|need (?:your|[^ ]+'s) (?:approval|decision|input))\b/i.test(text);
  return asks ? (urgent ? 'urgent' : 'direct') : 'mention';
}

export function mountPresence(root) {
  if (presence?.root === root) return;
  const settings = { ...defaults };
  try { Object.assign(settings, JSON.parse(localStorage.getItem('recap.presence.v1'))); } catch {}
  const form = root.querySelector('form');
  const status = root.querySelector('[role="status"]');
  const recent = root.querySelector('ol');
  let context;
  let soundUrl;
  let urgentTimer;
  let desktop = settings.desktop;
  let closed = false;
  let items = [];
  let session = '';
  let missed = [];
  const seen = new Set();
  void savedSound().then((file) => {
    if (file instanceof Blob && !closed && !soundUrl) soundUrl = URL.createObjectURL(file);
  }).catch(() => {});
  for (const key of ['name', 'mode', 'direct', 'urgent', 'volume']) form.elements[key].value = settings[key];
  form.elements.repeat.checked = settings.repeat;
  function render() {
    recent.replaceChildren();
    for (const item of items.slice(-12).reverse()) {
      const row = document.createElement('li');
      row.textContent = item;
      recent.append(row);
    }
  }
  function stopRepeating() {
    clearTimeout(urgentTimer);
    urgentTimer = undefined;
  }
  function save() {
    try { localStorage.setItem('recap.presence.v1', JSON.stringify(settings)); } catch {}
  }
  function play(level) {
    const sound = settings[level];
    if (sound === 'custom' && soundUrl) {
      const audio = new Audio(soundUrl);
      audio.volume = settings.volume;
      audio.play().catch(() => tone(context, 'chime', settings.volume));
    } else {
      tone(context, sound, settings.volume);
    }
  }
  async function enable() {
    try {
      context ||= new AudioContext();
      await context.resume();
      status.textContent = 'Alert sounds are ready.';
    } catch {
      status.textContent = 'This browser couldn’t enable alert sounds.';
    }
  }
  form.addEventListener('input', (event) => {
    const input = event.target;
    const key = input.name;
    if (!(key in defaults)) return;
    const returning = key === 'mode' && input.value === 'listening' && settings.mode !== 'listening';
    settings[key] = key === 'repeat' ? input.checked : key === 'volume' ? Number(input.value) : input.value;
    if (returning) {
      stopRepeating();
      if (missed.length) {
        items.push('While you were away · ' + missed.slice(-4).join(' · '));
        missed = [];
        render();
      }
    }
    if (key === 'repeat' && !settings.repeat) stopRepeating();
    save();
  });
  form.elements.sound.addEventListener('change', () => {
    const file = form.elements.sound.files[0];
    if (!file) return;
    if (!file.type.startsWith('audio/') || file.size > 8_000_000) {
      status.textContent = 'Choose an audio file under 8 MB.';
      return;
    }
    if (soundUrl) URL.revokeObjectURL(soundUrl);
    soundUrl = URL.createObjectURL(file);
    status.textContent = 'Sound loaded. Choose Uploaded sound for direct or urgent alerts.';
    void savedSound(file).catch(() => { status.textContent = 'Sound loaded for this visit. The browser could not save it.'; });
  });
  root.querySelector('[data-enable]').addEventListener('click', () => void enable());
  root.querySelector('[data-desktop]').addEventListener('click', async () => {
    if (!('Notification' in window)) {
      status.textContent = 'Desktop notifications are unavailable here. Alerts still appear below.';
      return;
    }
    try {
      desktop = await Notification.requestPermission() === 'granted';
      settings.desktop = desktop;
      save();
      status.textContent = desktop ? 'Desktop alerts are on.' : 'Allow notifications in browser settings to enable desktop alerts.';
    } catch {
      status.textContent = 'This browser couldn’t enable desktop alerts.';
    }
  });
  root.querySelectorAll('[data-preview]').forEach((button) => button.addEventListener('click', async () => {
    await enable();
    play(button.dataset.preview);
  }));
  root.querySelector('[data-silence]').addEventListener('click', () => {
    stopRepeating();
    status.textContent = 'Repeated alert stopped.';
  });
  presence = {
    root,
    line(recording, id, text, at) {
      if (recording !== session) {
        session = recording;
        seen.clear();
        stopRepeating();
        items = [];
        missed = [];
        render();
      }
      if (seen.has(id)) return;
      seen.add(id);
      if (settings.mode !== 'listening') {
        missed.push(text);
        if (missed.length > 24) missed.shift();
      }
      const level = classifyAlert(text, settings.name);
      if (!level) return;
      const label = { mention: 'Mention', direct: 'Direct question', urgent: 'Urgent request' }[level];
      const minutes = Math.floor(at / 60000);
      const seconds = String(Math.floor(at / 1000) % 60).padStart(2, '0');
      items.push(`${minutes}:${seconds} · ${label} · ${text}`);
      if (items.length > 24) items.shift();
      render();
      if (desktop && Notification.permission === 'granted') {
        try { new Notification('RECAP · ' + label, { silent: true, tag: 'recap-' + id }); } catch {}
      }
      if (level === 'mention') return;
      play(level);
      if (level === 'urgent' && settings.repeat) {
        stopRepeating();
        urgentTimer = setTimeout(() => {
          play('urgent');
          urgentTimer = setTimeout(() => play('urgent'), 7000);
        }, 7000);
      }
    },
    stop: stopRepeating,
    close() {
      closed = true;
      stopRepeating();
      if (soundUrl) URL.revokeObjectURL(soundUrl);
      if (context) void context.close().catch(() => {});
    },
  };
}

export function presenceLine(session, id, text, at) {
  presence?.line(session, id, text, at);
}

export function stopPresence() {
  presence?.stop();
}

export function closePresence() {
  presence?.close();
  presence = undefined;
}

export async function assembleDub(clips) {
  const sampleRate = 16000;
  const context = new OfflineAudioContext(1, 1, sampleRate);
  const decoded = [];
  for (const clip of clips) {
    const bytes = Uint8Array.from(atob(clip), (character) => character.charCodeAt(0));
    decoded.push(await context.decodeAudioData(bytes.buffer));
  }
  const frames = decoded.reduce((total, clip) => total + clip.length, 0);
  const wav = new ArrayBuffer(44 + frames * 2);
  const header = new DataView(wav);
  const identify = (offset, text) => [...text].forEach((character, index) => header.setUint8(offset + index, character.charCodeAt(0)));
  identify(0, 'RIFF');
  header.setUint32(4, wav.byteLength - 8, true);
  identify(8, 'WAVE');
  identify(12, 'fmt ');
  header.setUint32(16, 16, true);
  header.setUint16(20, 1, true);
  header.setUint16(22, 1, true);
  header.setUint32(24, sampleRate, true);
  header.setUint32(28, sampleRate * 2, true);
  header.setUint16(32, 2, true);
  header.setUint16(34, 16, true);
  identify(36, 'data');
  header.setUint32(40, frames * 2, true);
  let offset = 44;
  for (const clip of decoded) {
    const samples = clip.getChannelData(0);
    for (const sample of samples) {
      header.setInt16(offset, Math.max(-1, Math.min(1, sample)) * 32767, true);
      offset += 2;
    }
  }
  return URL.createObjectURL(new Blob([wav], { type: 'audio/wav' }));
}
