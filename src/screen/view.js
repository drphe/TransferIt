const image = document.querySelector('#picture');
const status = document.querySelector('#status');
const sound = document.querySelector('#sound');
const full = document.querySelector('#full');
const AudioPlayer = window.AudioContext || window.webkitAudioContext;
const connection = new AbortController();
let audio;
let muted = true;
let nextSound = 0;
let nextFrame;
let imageUrl;
let decoding = false;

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

full.hidden = !document.fullscreenEnabled;
full.addEventListener('click', async () => {
  try {
    if (document.fullscreenElement) await document.exitFullscreen();
    else await document.documentElement.requestFullscreen();
  } catch { /* Fullscreen availability depends on the browser. */ }
});

async function showFrame() {
  if (decoding) return;
  decoding = true;
  while (nextFrame && !connection.signal.aborted) {
    const url = URL.createObjectURL(new Blob([nextFrame], {type: 'image/jpeg'}));
    nextFrame = undefined;
    const frame = new Image();
    frame.src = url;
    try {
      await frame.decode();
      if (imageUrl) URL.revokeObjectURL(imageUrl);
      imageUrl = url;
      image.src = url;
      image.hidden = false;
      status.hidden = true;
    } catch {
      URL.revokeObjectURL(url);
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

async function view() {
  while (!connection.signal.aborted) {
    try {
      const response = await fetch('stream', {cache: 'no-store', referrerPolicy: 'no-referrer', signal: connection.signal});
      if (response.status === 410) {
        image.hidden = true;
        status.hidden = false;
        status.textContent = 'Phiên đã dừng hoặc mã QR đã hết hạn. Quét mã mới để mở lại.';
        return;
      }
      if (response.status === 429) {
        status.textContent = 'Đã đủ số thiết bị đang xem.';
        return;
      }
      if (!response.ok || !response.body) throw new Error('stream unavailable');
      const reader = response.body.getReader();
      let remainder = new Uint8Array();
      try {
        while (true) {
          const {value, done} = await reader.read();
          if (done) break;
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
            const payload = bytes.subarray(offset + 5, end);
            if (bytes[offset] === 1) {
              nextFrame = payload;
              void showFrame();
            } else if (bytes[offset] === 2) {
              playSound(payload);
            } else if (bytes[offset] === 3) {
              image.hidden = true;
              status.hidden = false;
              status.textContent = 'Đang chờ hình ảnh. Nếu cửa sổ đang thu nhỏ, hãy mở lại.';
            }
            offset = end;
          }
          remainder = bytes.slice(offset);
        }
      } finally {
        await reader.cancel().catch(() => {});
      }
    } catch { /* Retry while the original link is still valid. */ }
    if (connection.signal.aborted) break;
    image.hidden = true;
    status.hidden = false;
    status.textContent = 'Mất kết nối. Đang thử lại…';
    await new Promise(resolve => setTimeout(resolve, 1400));
  }
}

window.addEventListener('pagehide', () => {
  connection.abort();
  if (imageUrl) URL.revokeObjectURL(imageUrl);
  audio?.close().catch(() => {});
});
window.addEventListener('pageshow', event => { if (event.persisted) location.reload(); });
void view();
