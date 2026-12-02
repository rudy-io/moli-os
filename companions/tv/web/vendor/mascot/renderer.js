import { drawChristmasScene, drawChristmasHat } from './christmas.js';

const accents = { amber: '#f5ae4c', blue: '#91b5ff', mint: '#83d6bb', rose: '#ed9caf' };

export function drawMascot(
  ctx,
  {
    width,
    height,
    phase = 'idle',
    level = 0,
    time = 0,
    outfit = 'classic',
    accent = 'amber',
    action = null,
    progress = 0,
    reducedMotion: still = false,
    scene = false,
  },
) {
  ctx.clearRect(0, 0, width, height);
  if (!width || !height) return;
  const christmas = outfit === 'christmas';
  const landscape = scene && christmas;
  const w = landscape ? 1000 : 560,
    h = landscape ? 620 : christmas ? 580 : 520;
  const scale = Math.min(width / w, height / h);
  const t = still ? 0 : time;
  const ink = accents[accent] ?? accents.amber;
  const pulse = Math.sin(Math.PI * progress);
  ctx.save();
  ctx.translate((width - w * scale) / 2, (height - h * scale) / 2);
  ctx.scale(scale, scale);
  if (landscape) drawChristmasScene(ctx, t, still);
  const pivotY = christmas ? 210 : 250;
  ctx.translate(landscape ? 452 : w / 2, landscape ? 306 : h / 2);
  // Fit the rotated bounds, including the hat, around the character's centre.
  const angle = action === 'flip' ? (still ? Math.PI : Math.PI * (1 - Math.cos(progress * Math.PI))) : 0;
  const c = Math.abs(Math.cos(angle)),
    s = Math.abs(Math.sin(angle));
  const halfHeight = christmas ? 278 : 240;
  const fit = Math.min(1, (h / 2 - 6) / (halfHeight * c + 228 * s), (w / 2 - 6) / (228 * c + halfHeight * s));
  ctx.scale(fit, fit);
  if (action === 'dance') {
    const beat = still ? 0.75 : Math.sin(progress * Math.PI * 6) * pulse;
    ctx.translate(beat * 12, -Math.abs(beat) * 6);
    ctx.rotate(beat * 0.08);
  } else ctx.rotate(angle);
  if (!still && phase !== 'idle' && !action) ctx.translate(0, Math.round(Math.sin(t * 1.7) * 2) * 2);
  ctx.translate(-272, -pivotY);
  function pixels(x, y, w, h, fill) {
    ctx.fillStyle = fill;
    ctx.fillRect(x, y, w, h);
  }
  function stepped(x, y, w, h, s, fill) {
    ctx.fillStyle = fill;
    ctx.beginPath();
    ctx.moveTo(x + s, y);
    ctx.lineTo(x + w - s, y);
    ctx.lineTo(x + w - s, y + s);
    ctx.lineTo(x + w, y + s);
    ctx.lineTo(x + w, y + h - s);
    ctx.lineTo(x + w - s, y + h - s);
    ctx.lineTo(x + w - s, y + h);
    ctx.lineTo(x + s, y + h);
    ctx.lineTo(x + s, y + h - s);
    ctx.lineTo(x, y + h - s);
    ctx.lineTo(x, y + s);
    ctx.lineTo(x + s, y + s);
    ctx.closePath();
    ctx.fill();
  }
  // Large stepped silhouette, subtle depth and a lit core.
  if (!christmas) {
    pixels(260, 22, 16, 38, '#aeb5bd');
    stepped(248, 10, 40, 24, 8, ink);
  }
  stepped(96, 64, 368, 268, 24, '#414954');
  stepped(88, 52, 368, 268, 24, '#d5d6ce');
  pixels(112, 52, 320, 8, '#eeeade');
  pixels(96, 76, 8, 212, '#eeeade');
  stepped(112, 80, 320, 208, 16, '#626a6c');
  stepped(120, 88, 304, 192, 16, '#101b23');
  pixels(128, 104, 8, 144, '#273744');
  pixels(144, 96, 256, 8, '#273744');
  stepped(56, 132, 32, 96, 8, '#aab1b5');
  stepped(456, 132, 32, 96, 8, '#9ca4ad');
  pixels(64, 156, 16, 48, ink);
  pixels(464, 156, 16, 48, ink);
  const blink = !still && t % 5.7 > 5.53,
    thinking = phase === 'thinking',
    look = thinking ? Math.round(Math.sin(t * 1.8)) * 8 : 0;
  ctx.save();
  ctx.translate(look, 0);
  const eyeH = blink ? 8 : thinking ? 32 : 48,
    eyeY = blink ? 164 : thinking ? 148 : 132;
  stepped(164, eyeY, 56, eyeH, 8, ink);
  stepped(324, eyeY, 56, eyeH, 8, ink);
  if (!blink && !thinking) {
    pixels(172, 140, 8, 12, '#f8ebc2');
    pixels(332, 140, 8, 12, '#f8ebc2');
  }
  ctx.restore();
  // Only sample energy opens the mouth. No sine wave or random talking animation.
  const mouth = phase === 'speaking' ? Math.round(Math.sqrt(Math.min(1, Math.max(0, level || 0))) * 5) : 0;
  if (mouth > 0) {
    const h = 8 + mouth * 8,
      w = 56 + Math.round(mouth / 2) * 8;
    stepped(272 - w / 2, 224 - h / 2, w, h, 8, ink);
    pixels(272 - w / 2 + 8, 224 - h / 2 + 8, w - 16, Math.max(0, h - 16), '#704d31');
  } else if (thinking) {
    for (let i = 0; i < 3; i++)
      pixels(248 + i * 20, 220, 12, 8, still || Math.floor(t * 3) % 3 === i ? ink : '#53625e');
  } else {
    pixels(248, 220, 48, 8, ink);
    pixels(240, 212, 8, 8, ink);
    pixels(296, 212, 8, 8, ink);
  }
  pixels(152, 252, 24, 4, '#50615e');
  pixels(368, 252, 24, 4, '#50615e');
  pixels(244, 320, 56, 16, '#77838c');
  stepped(164, 336, 216, 120, 16, '#c3c8c5');
  pixels(180, 336, 184, 8, '#e8e6d9');
  stepped(232, 356, 80, 68, 8, '#2b3940');
  // Moli's house mark, drawn on the same pixel grid.
  pixels(264, 364, 16, 8, ink);
  pixels(256, 372, 32, 8, ink);
  pixels(248, 380, 48, 8, ink);
  pixels(256, 388, 8, 24, ink);
  pixels(280, 388, 8, 24, ink);
  pixels(264, 404, 16, 8, ink);
  stepped(112, 352, 40, 88, 8, '#a8b1b5');
  pixels(120, 368, 24, 8, '#e4e4d8');
  ctx.save();
  ctx.translate(412, 360);
  if (action === 'wave') ctx.rotate(still ? -2.45 : -pulse * (2.45 + 0.24 * Math.sin(progress * Math.PI * 8)));
  ctx.translate(-412, -360);
  stepped(392, 352, 40, 88, 8, '#a8b1b5');
  pixels(400, 368, 24, 8, '#e4e4d8');
  ctx.restore();
  stepped(188, 456, 64, 32, 8, '#727f88');
  stepped(292, 456, 64, 32, 8, '#727f88');
  for (let i = 0; i < 3; i++) pixels(328 + i * 8, 440, 4, 4, i === 0 ? ink : '#6d797b');
  if (christmas) drawChristmasHat(pixels, stepped);
  ctx.restore();
}
