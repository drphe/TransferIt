const picture = document.querySelector('#picture');
const context = picture.getContext('2d', {alpha: false});
const stage = document.querySelector('main');
const surface = document.querySelector('#surface');
const pointer = document.querySelector('#pointer');
const status = document.querySelector('#status');
const sound = document.querySelector('#sound');
const full = document.querySelector('#full');
const fit = document.querySelector('#fit');
const actions = document.querySelector('.actions');
const viewOptions = document.querySelector('#view-options');
const fullControls = document.querySelector('#full-controls');
const fullSettings = document.querySelector('#full-settings');
const fullOptions = document.querySelector('#full-options');
const AudioPlayer = window.AudioContext || window.webkitAudioContext;
const connection = new AbortController();
let audio;
let muted = true;
let nextSound = 0;
let nextFrame;
let decoding = false;
let generation = 0;
let position;
let rotation = 0;
let nativeFullscreen = false;
let attempt;

const lost = qrSession(document.querySelector('#disconnect'), () => {
  connection.abort();
  clearPicture();
  status.hidden = true;
  actions.hidden = true;
  fullControls.hidden = true;
  audio?.close().catch(() => {});
});

function layout() {
  const sideways = rotation % 180 !== 0;
  let width = sideways ? stage.clientHeight : stage.clientWidth;
  let height = sideways ? stage.clientWidth : stage.clientHeight;
  if (fit.value !== 'stretch') {
    const scale = fit.value === 'cover'
      ? Math.max(width / picture.width, height / picture.height)
      : Math.min(width / picture.width, height / picture.height);
    width = picture.width * scale;
    height = picture.height * scale;
  }
  surface.style.width = `${width}px`;
  surface.style.height = `${height}px`;
  surface.style.transform = `translate(-50%, -50%) rotate(${rotation}deg)`;
}

function showFullOptions(open) {
  fullOptions.hidden = !open;
  fullSettings.setAttribute('aria-expanded', String(open));
}

function setImmersive(enabled) {
  if (enabled === document.body.classList.contains('immersive')) return;
  document.body.classList.toggle('immersive', enabled);
  fullControls.hidden = !enabled || connection.signal.aborted;
  showFullOptions(false);
  if (enabled) {
    fullOptions.prepend(viewOptions);
    fullSettings.focus({preventScroll: true});
  } else {
    full.before(viewOptions);
    if (!connection.signal.aborted) full.focus({preventScroll: true});
  }
  layout();
}

full.addEventListener('click', async () => {
  setImmersive(true);
  if (document.fullscreenEnabled) {
    try {
      await document.documentElement.requestFullscreen();
      nativeFullscreen = true;
    } catch { /* The in-page viewer still fills the available viewport. */ }
  }
});

async function exitFullscreen() {
  if (document.fullscreenElement) {
    try { await document.exitFullscreen(); }
    catch { return; }
  }
  setImmersive(false);
}

document.querySelector('#exit-full').addEventListener('click', exitFullscreen);
fullSettings.addEventListener('click', () => showFullOptions(fullOptions.hidden));
document.addEventListener('pointerdown', event => {
  if (!fullOptions.hidden && !fullControls.contains(event.target)) showFullOptions(false);
});
document.addEventListener('keydown', event => {
  if (event.key !== 'Escape' || !document.body.classList.contains('immersive')) return;
  if (!fullOptions.hidden) {
    event.preventDefault();
    showFullOptions(false);
    fullSettings.focus({preventScroll: true});
  } else if (!document.fullscreenElement) {
    void exitFullscreen();
  }
});

document.addEventListener('fullscreenchange', () => {
  if (document.fullscreenElement) {
    nativeFullscreen = true;
    setImmersive(true);
  } else if (nativeFullscreen) {
    nativeFullscreen = false;
    setImmersive(false);
  }
});
document.querySelector('#rotate').addEventListener('click', () => {
  rotation = (rotation + 90) % 360;
  layout();
});
fit.addEventListener('change', layout);
window.addEventListener('resize', layout);
if (window.ResizeObserver) new ResizeObserver(layout).observe(stage);
layout();

sound.hidden = document.body.dataset.audio !== 'yes' || !AudioPlayer;
sound.addEventListener('click', async () => {
  if (muted) {
    try {
      audio ||= new AudioPlayer();
      await audio.resume();
      nextSound = 0;
    } catch {
      return;
    }
  } else {
    await audio.suspend();
  }
  muted = !muted;
  sound.setAttribute('aria-pressed', String(!muted));
  sound.textContent = muted ? 'Bật âm thanh' : 'Tắt âm thanh';
});

function showPointer() {
  pointer.toggleAttribute('hidden', picture.hidden || !position);
  if (position) {
    pointer.style.left = `${100 * position[0] / 65535}%`;
    pointer.style.top = `${100 * position[1] / 65535}%`;
  }
}

function clearPicture() {
  generation++;
  position = undefined;
  nextFrame = undefined;
  picture.hidden = true;
  showPointer();
}

async function showFrame() {
  if (decoding) return;
  decoding = true;
  while (nextFrame && !connection.signal.aborted) {
    const blob = new Blob([nextFrame], {type: 'image/jpeg'});
    const frameGeneration = generation;
    nextFrame = undefined;
    let frame;
    let url;
    try {
      if (window.createImageBitmap) {
        frame = await createImageBitmap(blob);
      } else {
        url = URL.createObjectURL(blob);
        frame = new Image();
        frame.src = url;
        await frame.decode();
      }
      if (frameGeneration !== generation || connection.signal.aborted) continue;
      if (picture.width !== frame.width || picture.height !== frame.height) {
        picture.width = frame.width;
        picture.height = frame.height;
        layout();
      }
      context.drawImage(frame, 0, 0);
      picture.hidden = false;
      status.hidden = true;
      showPointer();
    } catch { /* Keep the last complete image when a frame cannot be decoded. */ }
    finally {
      if (url) URL.revokeObjectURL(url);
      frame?.close?.();
    }
  }
  decoding = false;
}

function playSound(bytes) {
  if (muted || !audio || bytes.length < 8 || (bytes.length - 4) % 4 !== 0) return;
  const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const rate = data.getUint32(0, true);
  if (rate < 8000 || rate > 192000) return;
  const samples = (bytes.length - 4) / 4;
  const time = audio.currentTime;
  if (nextSound > time + 0.22) return;
  const buffer = audio.createBuffer(2, samples, rate);
  const left = buffer.getChannelData(0);
  const right = buffer.getChannelData(1);
  for (let i = 0; i < samples; i++) {
    left[i] = data.getInt16(4 + i * 4, true) / 32768;
    right[i] = data.getInt16(6 + i * 4, true) / 32768;
  }
  const player = audio.createBufferSource();
  player.buffer = buffer;
  player.connect(audio.destination);
  if (nextSound < time) nextSound = time + 0.055;
  player.start(nextSound);
  nextSound += buffer.duration;
}

function receive(kind, payload) {
  if (kind === 1) {
    nextFrame = payload;
    void showFrame();
  } else if (kind === 2) {
    playSound(payload);
  } else if (kind === 3) {
    clearPicture();
    status.hidden = false;
    status.textContent = 'Đang chờ hình ảnh. Nếu cửa sổ đang thu nhỏ, hãy mở lại.';
  } else if (kind === 4) {
    const data = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    position = payload.length === 4 ? [data.getUint16(0), data.getUint16(2)] : undefined;
    showPointer();
  }
}

function disconnected(reason = 'Mất kết nối với máy tính.') {
  clearPicture();
  status.hidden = true;
  lost.start(reason);
}

async function view() {
  while (!connection.signal.aborted) {
    const current = new AbortController();
    attempt = current;
    const abort = () => current.abort();
    connection.signal.addEventListener('abort', abort, {once: true});
    let heartbeat;
    let reader;
    function expectData() {
      clearTimeout(heartbeat);
      heartbeat = setTimeout(abort, 7000);
    }
    try {
      expectData();
      const response = await fetch('stream', {cache: 'no-store', referrerPolicy: 'no-referrer', signal: current.signal});
      if (response.status === 410) {
        disconnected('Phiên chia sẻ đã kết thúc hoặc mã QR đã hết hạn.');
        return;
      }
      if (response.status === 429) {
        status.hidden = false;
        status.textContent = 'Đã đủ số thiết bị đang xem.';
        return;
      }
      if (!response.ok || !response.body || !response.headers.get('Content-Type')?.startsWith('application/octet-stream')) {
        throw new Error('stream unavailable');
      }
      reader = response.body.getReader();
      let remainder = new Uint8Array();
      while (!connection.signal.aborted) {
        const {value, done} = await reader.read();
        if (done) break;
        expectData();
        lost.recover();
        const bytes = new Uint8Array(remainder.length + value.length);
        bytes.set(remainder);
        bytes.set(value, remainder.length);
        const header = new DataView(bytes.buffer);
        let offset = 0;
        while (offset + 5 <= bytes.length) {
          const length = header.getUint32(offset + 1);
          if (length > 8 * 1024 * 1024) throw new Error('invalid frame');
          const end = offset + 5 + length;
          if (end > bytes.length) break;
          receive(bytes[offset], bytes.subarray(offset + 5, end));
          offset = end;
        }
        remainder = bytes.slice(offset);
      }
    } catch { /* Brief interruptions may recover before the countdown ends. */ }
    finally {
      clearTimeout(heartbeat);
      abort();
      reader?.releaseLock();
      connection.signal.removeEventListener('abort', abort);
      attempt = undefined;
    }
    if (connection.signal.aborted) break;
    disconnected();
    await new Promise(resolve => setTimeout(resolve, 1100));
  }
}

window.addEventListener('offline', () => {
  if (connection.signal.aborted) return;
  disconnected();
  attempt?.abort();
});
window.addEventListener('pagehide', () => {
  connection.abort();
  audio?.close().catch(() => {});
});
window.addEventListener('pageshow', event => { if (event.persisted) location.reload(); });
void view();
