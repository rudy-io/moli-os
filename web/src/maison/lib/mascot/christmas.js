// Seasonal drawing stays separate from the avatar and its audio timeline.
const colors = {
  red: 'oklch(56% .16 25)',
  redLight: 'oklch(66% .15 26)',
  redShade: 'oklch(43% .12 24)',
  ivory: 'oklch(92% .025 87)',
  furShade: 'oklch(79% .025 90)',
  pine: 'oklch(43% .065 160)',
  pineLight: 'oklch(51% .07 155)',
  pineDark: 'oklch(35% .055 163)',
  gold: 'oklch(80% .13 78)',
  blue: 'oklch(73% .10 250)',
};
const flakes = Array.from({ length: 18 }, (_, i) => ({
  x: 40 + ((i * 173) % 920),
  y: (i * 101) % 570,
  size: i % 4 === 0 ? 4 : 2,
  speed: 5 + (i % 4) * 2,
}));
const bulbs = [
  [830, 277],
  [798, 321],
  [854, 340],
  [777, 385],
  [824, 397],
  [883, 413],
  [756, 457],
  [811, 478],
  [860, 470],
  [907, 503],
  [789, 511],
];
export function drawChristmasScene(ctx, time, still) {
  const rect = (x, y, w, h, color) => {
    ctx.fillStyle = color;
    ctx.fillRect(x, y, w, h);
  };
  ctx.save();
  // Sparse, slow snow. Only drawn while the voice overlay is visible.
  for (const f of flakes) {
    const y = still ? f.y : (f.y + time * f.speed) % 600;
    ctx.globalAlpha = f.size === 4 ? 0.28 : 0.15;
    rect(f.x, Math.round(y), f.size, f.size, colors.ivory);
    if (f.size === 4) {
      rect(f.x - 4, Math.round(y) + 2, 12, 2, colors.ivory);
      rect(f.x + 1, Math.round(y) - 3, 2, 12, colors.ivory);
    }
  }
  ctx.globalAlpha = 1;
  rect(816, 520, 28, 60, 'oklch(43% .05 61)');
  rect(816, 520, 8, 60, 'oklch(35% .04 62)');
  const tier = (y, rows, color) => {
    for (let row = 0; row < rows; row++) {
      const half = 12 + row * 12;
      rect(830 - half, y + row * 16, half * 2, 16, color);
      rect(830 - half, y + row * 16, 8, 16, colors.pineLight);
    }
  };
  tier(389, 9, colors.pineDark);
  tier(325, 7, colors.pine);
  tier(261, 6, colors.pineLight);
  // Three small stepped strands, with generous dark gaps between ornaments.
  for (const [x, y, n] of [
    [794, 319, 7],
    [768, 399, 12],
    [740, 477, 17],
  ])
    for (let i = 0; i < n; i++)
      rect(x + i * 10, y + Math.round(Math.sin((i / (n - 1)) * Math.PI) * 18), 8, 4, colors.gold);
  for (let i = 0; i < bulbs.length; i++) {
    const [x, y] = bulbs[i];
    ctx.globalAlpha = still ? 1 : 0.8 + 0.2 * Math.sin(time * 0.8 + i);
    rect(x, y, 8, 8, [colors.redLight, colors.gold, colors.blue][i % 3]);
    rect(x, y, 3, 3, colors.ivory);
  }
  ctx.globalAlpha = 1;
  // Eight-bit star and gifts, sharing the robot's square-pixel vocabulary.
  rect(824, 225, 12, 44, colors.gold);
  rect(808, 241, 44, 12, colors.gold);
  rect(816, 233, 28, 28, colors.gold);
  rect(824, 241, 12, 12, colors.ivory);
  rect(731, 548, 62, 36, colors.red);
  rect(755, 548, 10, 36, colors.gold);
  rect(727, 544, 70, 10, colors.redLight);
  rect(755, 540, 10, 14, colors.gold);
  rect(873, 554, 54, 30, 'oklch(60% .06 165)');
  rect(893, 550, 9, 34, colors.ivory);
  rect(869, 550, 62, 8, 'oklch(70% .06 165)');
  rect(893, 550, 9, 8, colors.ivory);
  ctx.restore();
}
export function drawChristmasHat(pixels, stepped) {
  pixels(112, 4, 304, 40, colors.red);
  pixels(128, -20, 264, 24, colors.red);
  pixels(160, -44, 208, 24, colors.red);
  pixels(208, -60, 144, 16, colors.red);
  pixels(264, -68, 72, 8, colors.red);
  // Folded stocking tip, with a hanging ivory pompom.
  pixels(336, -52, 48, 20, colors.red);
  pixels(352, -36, 64, 20, colors.red);
  pixels(384, -20, 56, 24, colors.red);
  pixels(408, 0, 40, 24, colors.red);
  pixels(128, -4, 16, 40, colors.redLight);
  pixels(144, -20, 16, 24, colors.redLight);
  pixels(176, -36, 40, 12, colors.redLight);
  pixels(216, -52, 48, 12, colors.redLight);
  pixels(376, 12, 40, 24, colors.redShade);
  pixels(400, -4, 16, 24, colors.redShade);
  stepped(448, 12, 48, 48, 12, colors.furShade);
  stepped(448, 8, 44, 44, 12, colors.ivory);
  stepped(80, 36, 392, 40, 8, colors.furShade);
  stepped(80, 32, 392, 36, 8, colors.ivory);
  for (let x = 96; x < 456; x += 32) pixels(x, 64, 16, 8, colors.furShade);
}
