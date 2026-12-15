// A composition of one to three photos without cropping any: the layout
// (alone, side by side, one big and two small…) and the order that cover the
// most of the frame, for the photos' real proportions. From the Moli TV
// dashboard. Tested in photo-layout.test.js.

/** `photos`: [{ width, height, … }] (the first three used) → { kind, frames: [{ photo, x, y, w, h }], coverage }. */
export function choosePhotoLayout(photos, width = 1120, height = 992, gap = 12) {
  const items = photos.filter((p) => Number.isFinite(p.width) && Number.isFinite(p.height) && p.width > 0 && p.height > 0).slice(0, 3);
  if (!items.length) return { kind: 'empty', frames: [], coverage: 0 };
  const splits = [0.35, 0.4, 0.45, 0.5, 0.55, 0.6, 0.65];
  const rect = (x, y, w, h) => ({ x, y, w, h });
  const candidates = [];
  if (items.length === 1) candidates.push({ kind: 'single', boxes: [rect(0, 0, width, height)] });
  if (items.length === 2) {
    for (const s of splits) {
      const x = (width - gap) * s;
      const y = (height - gap) * s;
      candidates.push({ kind: 'pair-columns', boxes: [rect(0, 0, x, height), rect(x + gap, 0, width - x - gap, height)] });
      candidates.push({ kind: 'pair-rows', boxes: [rect(0, 0, width, y), rect(0, y + gap, width, height - y - gap)] });
    }
  }
  if (items.length === 3) {
    candidates.push({ kind: 'three-columns', boxes: [0, 1, 2].map((i) => rect((i * (width + gap)) / 3, 0, (width - 2 * gap) / 3, height)) });
    for (const s of splits) {
      const x = (width - gap) * s;
      const y = (height - gap) * s;
      const half = (height - gap) / 2;
      candidates.push({ kind: 'trio-left', boxes: [rect(0, 0, x, height), rect(x + gap, 0, width - x - gap, half), rect(x + gap, half + gap, width - x - gap, half)] });
      const col = (width - gap) / 2;
      candidates.push({ kind: 'trio-top', boxes: [rect(0, 0, width, y), rect(0, y + gap, col, height - y - gap), rect(col + gap, y + gap, col, height - y - gap)] });
    }
  }
  const orders =
    items.length === 3 ? [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] : items.length === 2 ? [[0, 1], [1, 0]] : [[0]];
  let best = null;
  for (const c of candidates) {
    for (const order of orders) {
      let area = 0;
      const frames = c.boxes.map((box, i) => {
        const photo = items[order[i]];
        const k = Math.min(box.w / photo.width, box.h / photo.height);
        const w = photo.width * k;
        const h = photo.height * k;
        area += w * h;
        return { photo, x: box.x + (box.w - w) / 2, y: box.y + (box.h - h) / 2, w, h };
      });
      const coverage = area / (width * height);
      if (!best || coverage > best.coverage) best = { kind: c.kind, frames, coverage };
    }
  }
  return best;
}
