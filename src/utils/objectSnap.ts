export interface Point2D {
  x: number;
  y: number;
}

export interface RectPx {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface ObjectSnapResult {
  rect: RectPx;
  snapped: boolean;
}

interface RgbCluster {
  r: number;
  g: number;
  b: number;
  std: number;
  count: number;
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

function colorDistSq(
  r1: number,
  g1: number,
  b1: number,
  r2: number,
  g2: number,
  b2: number
): number {
  const dr = r1 - r2;
  const dg = g1 - g2;
  const db = b1 - b2;
  // Perceptually weighted RGB distance squared
  return 0.299 * dr * dr + 0.587 * dg * dg + 0.114 * db * db;
}

/**
 * Fast 2-means clustering on RGB pixel samples (< 0.2ms for ~800 border pixels).
 */
function clusterBackgroundRgb(samples: number[]): RgbCluster[] {
  const n = Math.floor(samples.length / 3);
  if (n === 0) {
    return [{ r: 15, g: 15, b: 20, std: 10, count: 1 }];
  }

  let c0r = samples[0],
    c0g = samples[1],
    c0b = samples[2];
  // Pick farthest point as second seed
  let farIdx = 0;
  let farD = -1;
  for (let i = 1; i < n; i++) {
    const r = samples[i * 3];
    const g = samples[i * 3 + 1];
    const b = samples[i * 3 + 2];
    const d = colorDistSq(r, g, b, c0r, c0g, c0b);
    if (d > farD) {
      farD = d;
      farIdx = i;
    }
  }
  let c1r = samples[farIdx * 3],
    c1g = samples[farIdx * 3 + 1],
    c1b = samples[farIdx * 3 + 2];

  const useTwo = Math.sqrt(farD) > 26;
  if (!useTwo) {
    let sr = 0,
      sg = 0,
      sb = 0;
    for (let i = 0; i < n; i++) {
      sr += samples[i * 3];
      sg += samples[i * 3 + 1];
      sb += samples[i * 3 + 2];
    }
    const mr = sr / n;
    const mg = sg / n;
    const mb = sb / n;
    let varSum = 0;
    for (let i = 0; i < n; i++) {
      varSum += colorDistSq(samples[i * 3], samples[i * 3 + 1], samples[i * 3 + 2], mr, mg, mb);
    }
    return [{ r: mr, g: mg, b: mb, std: Math.sqrt(varSum / n), count: n }];
  }

  for (let iter = 0; iter < 5; iter++) {
    let s0r = 0,
      s0g = 0,
      s0b = 0,
      k0 = 0;
    let s1r = 0,
      s1g = 0,
      s1b = 0,
      k1 = 0;
    for (let i = 0; i < n; i++) {
      const r = samples[i * 3];
      const g = samples[i * 3 + 1];
      const b = samples[i * 3 + 2];
      const d0 = colorDistSq(r, g, b, c0r, c0g, c0b);
      const d1 = colorDistSq(r, g, b, c1r, c1g, c1b);
      if (d0 <= d1) {
        s0r += r;
        s0g += g;
        s0b += b;
        k0++;
      } else {
        s1r += r;
        s1g += g;
        s1b += b;
        k1++;
      }
    }
    if (k0 > 0) {
      c0r = s0r / k0;
      c0g = s0g / k0;
      c0b = s0b / k0;
    }
    if (k1 > 0) {
      c1r = s1r / k1;
      c1g = s1g / k1;
      c1b = s1b / k1;
    }
  }

  let v0 = 0,
    k0 = 0,
    v1 = 0,
    k1 = 0;
  for (let i = 0; i < n; i++) {
    const r = samples[i * 3];
    const g = samples[i * 3 + 1];
    const b = samples[i * 3 + 2];
    const d0 = colorDistSq(r, g, b, c0r, c0g, c0b);
    const d1 = colorDistSq(r, g, b, c1r, c1g, c1b);
    if (d0 <= d1) {
      v0 += d0;
      k0++;
    } else {
      v1 += d1;
      k1++;
    }
  }

  const out: RgbCluster[] = [];
  if (k0 >= n * 0.14) {
    out.push({ r: c0r, g: c0g, b: c0b, std: Math.sqrt(v0 / Math.max(1, k0)), count: k0 });
  }
  if (k1 >= n * 0.14) {
    out.push({ r: c1r, g: c1g, b: c1b, std: Math.sqrt(v1 / Math.max(1, k1)), count: k1 });
  }
  if (out.length === 0) {
    out.push({ r: c0r, g: c0g, b: c0b, std: Math.sqrt(v0 / Math.max(1, k0)), count: Math.max(1, k0) });
  }
  return out;
}

function dilate3x3(src: Uint8Array, w: number, h: number): Uint8Array {
  const dst = new Uint8Array(w * h);
  for (let y = 0; y < h; y++) {
    const y0 = y > 0 ? y - 1 : 0;
    const y1 = y < h - 1 ? y + 1 : h - 1;
    for (let x = 0; x < w; x++) {
      const x0 = x > 0 ? x - 1 : 0;
      const x1 = x < w - 1 ? x + 1 : w - 1;
      let hit = 0;
      for (let ny = y0; ny <= y1 && !hit; ny++) {
        const row = ny * w;
        for (let nx = x0; nx <= x1; nx++) {
          if (src[row + nx]) {
            hit = 1;
            break;
          }
        }
      }
      dst[y * w + x] = hit;
    }
  }
  return dst;
}

function erode3x3(src: Uint8Array, w: number, h: number): Uint8Array {
  const dst = new Uint8Array(w * h);
  for (let y = 1; y < h - 1; y++) {
    for (let x = 1; x < w - 1; x++) {
      const idx = y * w + x;
      if (
        src[idx] &&
        src[idx - 1] &&
        src[idx + 1] &&
        src[idx - w] &&
        src[idx + w]
      ) {
        dst[idx] = 1;
      }
    }
  }
  return dst;
}

/**
 * Flood-fills background (0) starting from the ROI border.
 * Any interior pocket NOT reachable from the ROI border is enclosed inside an object and gets filled to 1!
 */
function fillEnclosedHoles(mask: Uint8Array, w: number, h: number): Uint8Array {
  const n = w * h;
  const visited = new Uint8Array(n);
  const queue = new Int32Array(n);
  let head = 0;
  let tail = 0;

  const pushIfBg = (idx: number) => {
    if (!visited[idx] && mask[idx] === 0) {
      visited[idx] = 1;
      queue[tail++] = idx;
    }
  };

  for (let x = 0; x < w; x++) {
    pushIfBg(x);
    pushIfBg((h - 1) * w + x);
  }
  for (let y = 1; y < h - 1; y++) {
    pushIfBg(y * w);
    pushIfBg(y * w + (w - 1));
  }

  while (head < tail) {
    const cur = queue[head++];
    const cx = cur % w;
    const cy = (cur - cx) / w;
    if (cx > 0) pushIfBg(cur - 1);
    if (cx < w - 1) pushIfBg(cur + 1);
    if (cy > 0) pushIfBg(cur - w);
    if (cy < h - 1) pushIfBg(cur + w);
  }

  const out = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    out[i] = visited[i] ? 0 : 1;
  }
  return out;
}

/**
 * Snaps a freehand lasso/circle stroke (circle, oval, lasso, or underline/scribble)
 * to the actual visual object / UI card / thumbnail / text block underneath it in < 10ms.
 */
export function snapStrokeToObject(
  sourceCanvas: HTMLCanvasElement | null,
  points: Point2D[],
  viewportW: number,
  viewportH: number
): ObjectSnapResult {
  let minX = Infinity,
    minY = Infinity,
    maxX = -Infinity,
    maxY = -Infinity;
  for (const p of points) {
    if (p.x < minX) minX = p.x;
    if (p.y < minY) minY = p.y;
    if (p.x > maxX) maxX = p.x;
    if (p.y > maxY) maxY = p.y;
  }

  const sw = Math.max(1, maxX - minX);
  const sh = Math.max(1, maxY - minY);
  const fallbackRect: RectPx = {
    x: clamp(minX - 6, 0, viewportW - 16),
    y: clamp(minY - 6, 0, viewportH - 16),
    w: clamp(sw + 12, 16, viewportW),
    h: clamp(sh + 12, 16, viewportH),
  };

  if (
    !sourceCanvas ||
    sourceCanvas.width === 0 ||
    sourceCanvas.height === 0 ||
    points.length < 3 ||
    viewportW <= 0 ||
    viewportH <= 0
  ) {
    return { rect: fallbackRect, snapped: false };
  }

  const isHorizScribble = sh < 34 && sw > sh * 2.8;
  const isVertScribble = sw < 34 && sh > sw * 2.8;
  const isScribble = isHorizScribble || isVertScribble;

  const padX = isVertScribble
    ? clamp(sh * 0.35, 48, 130)
    : clamp(sw * 0.42, 40, 180);
  const padY = isHorizScribble
    ? clamp(sw * 0.32, 48, 130)
    : clamp(sh * 0.42, 40, 180);

  const rx1 = Math.max(0, Math.floor(minX - padX));
  const ry1 = Math.max(0, Math.floor(minY - padY));
  const rx2 = Math.min(viewportW, Math.ceil(maxX + padX));
  const ry2 = Math.min(viewportH, Math.ceil(maxY + padY));
  const rw = rx2 - rx1;
  const rh = ry2 - ry1;
  if (rw < 16 || rh < 16) {
    return { rect: fallbackRect, snapped: false };
  }

  // Downsample ROI onto a fast working grid (max 220px) for ~3-8ms execution
  const maxGrid = 220;
  const gridScale = Math.min(1, maxGrid / Math.max(rw, rh));
  const gw = Math.max(24, Math.round(rw * gridScale));
  const gh = Math.max(24, Math.round(rh * gridScale));

  const workCanvas = document.createElement("canvas");
  workCanvas.width = gw;
  workCanvas.height = gh;
  const wCtx = workCanvas.getContext("2d", { willReadFrequently: true });
  if (!wCtx) return { rect: fallbackRect, snapped: false };

  const srcScaleX = sourceCanvas.width / viewportW;
  const srcScaleY = sourceCanvas.height / viewportH;
  wCtx.drawImage(
    sourceCanvas,
    rx1 * srcScaleX,
    ry1 * srcScaleY,
    rw * srcScaleX,
    rh * srcScaleY,
    0,
    0,
    gw,
    gh
  );
  const rgba = wCtx.getImageData(0, 0, gw, gh).data;

  // Rasterize user's freehand stroke & enclosed interior into grid masks
  const maskCanvas = document.createElement("canvas");
  maskCanvas.width = gw;
  maskCanvas.height = gh;
  const mCtx = maskCanvas.getContext("2d", { willReadFrequently: true });
  if (!mCtx) return { rect: fallbackRect, snapped: false };

  const toGx = (vx: number) => ((vx - rx1) / rw) * gw;
  const toGy = (vy: number) => ((vy - ry1) / rh) * gh;

  // 1) Filled interior polygon
  mCtx.clearRect(0, 0, gw, gh);
  mCtx.beginPath();
  mCtx.moveTo(toGx(points[0].x), toGy(points[0].y));
  for (let i = 1; i < points.length; i++) {
    mCtx.lineTo(toGx(points[i].x), toGy(points[i].y));
  }
  mCtx.closePath();
  mCtx.fillStyle = "#ffffff";
  mCtx.fill();
  const fillData = mCtx.getImageData(0, 0, gw, gh).data;

  // 2) Rasterized stroke path
  mCtx.clearRect(0, 0, gw, gh);
  mCtx.beginPath();
  mCtx.moveTo(toGx(points[0].x), toGy(points[0].y));
  for (let i = 1; i < points.length; i++) {
    mCtx.lineTo(toGx(points[i].x), toGy(points[i].y));
  }
  mCtx.lineCap = "round";
  mCtx.lineJoin = "round";
  mCtx.lineWidth = Math.max(3, Math.round(Math.min(gw, gh) * 0.032));
  mCtx.strokeStyle = "#ffffff";
  mCtx.stroke();
  const strokeData = mCtx.getImageData(0, 0, gw, gh).data;

  const n = gw * gh;
  const interiorMask = new Uint8Array(n);
  const strokeMask = new Uint8Array(n);
  let interiorCount = 0;
  let strokeCount = 0;
  for (let i = 0; i < n; i++) {
    if (fillData[i * 4 + 3] > 64) {
      interiorMask[i] = 1;
      interiorCount++;
    }
    if (strokeData[i * 4 + 3] > 64) {
      strokeMask[i] = 1;
      strokeCount++;
    }
  }

  const isClosedLoop = !isScribble && interiorCount > strokeCount * 0.85;
  const seedMask = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    seedMask[i] = isClosedLoop ? interiorMask[i] : strokeMask[i] | interiorMask[i];
  }

  // Compute grayscale & Sobel edge magnitude across ROI
  const gray = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    gray[i] =
      0.299 * rgba[i * 4] + 0.587 * rgba[i * 4 + 1] + 0.114 * rgba[i * 4 + 2];
  }
  const gradX = new Float32Array(n);
  const gradY = new Float32Array(n);
  const gradMag = new Float32Array(n);
  for (let y = 1; y < gh - 1; y++) {
    const row = y * gw;
    for (let x = 1; x < gw - 1; x++) {
      const idx = row + x;
      const gx =
        -gray[idx - gw - 1] +
        gray[idx - gw + 1] -
        2 * gray[idx - 1] +
        2 * gray[idx + 1] -
        gray[idx + gw - 1] +
        gray[idx + gw + 1];
      const gy =
        -gray[idx - gw - 1] -
        2 * gray[idx - gw] -
        gray[idx - gw + 1] +
        gray[idx + gw - 1] +
        2 * gray[idx + gw] +
        gray[idx + gw + 1];
      gradX[idx] = Math.abs(gx) * 0.25;
      gradY[idx] = Math.abs(gy) * 0.25;
      gradMag[idx] = Math.hypot(gx, gy) * 0.25;
    }
  }

  // Sample background from both ROI outer perimeter AND the stroke ring itself
  const borderSamples: number[] = [];
  const pushSample = (arr: number[], idx: number) => {
    arr.push(rgba[idx * 4], rgba[idx * 4 + 1], rgba[idx * 4 + 2]);
  };
  for (let x = 0; x < gw; x += 2) {
    pushSample(borderSamples, x);
    pushSample(borderSamples, gw + x);
    pushSample(borderSamples, (gh - 1) * gw + x);
    pushSample(borderSamples, (gh - 2) * gw + x);
  }
  for (let y = 2; y < gh - 2; y += 2) {
    pushSample(borderSamples, y * gw);
    pushSample(borderSamples, y * gw + 1);
    pushSample(borderSamples, y * gw + (gw - 1));
    pushSample(borderSamples, y * gw + (gw - 2));
  }

  const ringSamples: number[] = [];
  for (let i = 0; i < n; i++) {
    if (strokeMask[i] && gradMag[i] < 24) {
      pushSample(ringSamples, i);
    }
  }

  const borderClusters = clusterBackgroundRgb(borderSamples);
  const ringClusters =
    ringSamples.length >= 60 ? clusterBackgroundRgb(ringSamples) : borderClusters;

  const avgStd = (cs: RgbCluster[]) =>
    cs.reduce((acc, c) => acc + c.std * c.count, 0) /
    Math.max(1, cs.reduce((acc, c) => acc + c.count, 0));

  const ringStd = avgStd(ringClusters);
  const borderStd = avgStd(borderClusters);
  // Prefer the cleaner local background model (stroke ring wins when circling an object inside a card/window!)
  const bgClusters =
    isClosedLoop && ringStd + 3 < borderStd ? ringClusters : borderClusters;
  const bgStd = Math.min(ringStd, borderStd);

  const colorThresh = clamp(bgStd * 2.2 + 19, 20, 52);
  const colorThreshSq = colorThresh * colorThresh;
  const edgeThresh = clamp(bgStd * 0.9 + 24, 24, 48);

  const rawFg = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    const r = rgba[i * 4];
    const g = rgba[i * 4 + 1];
    const b = rgba[i * 4 + 2];
    let minD = Infinity;
    for (let c = 0; c < bgClusters.length; c++) {
      const cl = bgClusters[c];
      const d = colorDistSq(r, g, b, cl.r, cl.g, cl.b);
      if (d < minD) minD = d;
    }
    if (minD > colorThreshSq || gradMag[i] > edgeThresh) {
      rawFg[i] = 1;
    }
  }

  // Seal thin gaps -> fill enclosed interiors of photos/cards -> erode back to crisp outer boundaries
  const closedFg = erode3x3(fillEnclosedHoles(dilate3x3(rawFg, gw, gh), gw, gh), gw, gh);

  // Connected component labeling (8-connected BFS)
  interface CompStats {
    minX: number;
    minY: number;
    maxX: number;
    maxY: number;
    area: number;
    seedOverlap: number;
    interiorOverlap: number;
    borderBits: number;
  }

  const labels = new Int32Array(n);
  const queue = new Int32Array(n);
  const comps: CompStats[] = [];

  for (let i = 0; i < n; i++) {
    if (!closedFg[i] || labels[i] !== 0) continue;
    const id = comps.length + 1;
    const st: CompStats = {
      minX: gw,
      minY: gh,
      maxX: 0,
      maxY: 0,
      area: 0,
      seedOverlap: 0,
      interiorOverlap: 0,
      borderBits: 0,
    };
    let head = 0;
    let tail = 0;
    labels[i] = id;
    queue[tail++] = i;

    while (head < tail) {
      const cur = queue[head++];
      const cx = cur % gw;
      const cy = (cur - cx) / gw;
      st.area++;
      if (cx < st.minX) st.minX = cx;
      if (cx > st.maxX) st.maxX = cx;
      if (cy < st.minY) st.minY = cy;
      if (cy > st.maxY) st.maxY = cy;
      if (seedMask[cur]) st.seedOverlap++;
      if (interiorMask[cur]) st.interiorOverlap++;
      if (cy <= 1) st.borderBits |= 1;
      if (cy >= gh - 2) st.borderBits |= 2;
      if (cx <= 1) st.borderBits |= 4;
      if (cx >= gw - 2) st.borderBits |= 8;

      for (let dy = -1; dy <= 1; dy++) {
        const ny = cy + dy;
        if (ny < 0 || ny >= gh) continue;
        const row = ny * gw;
        for (let dx = -1; dx <= 1; dx++) {
          if (dx === 0 && dy === 0) continue;
          const nx = cx + dx;
          if (nx < 0 || nx >= gw) continue;
          const nIdx = row + nx;
          if (closedFg[nIdx] && labels[nIdx] === 0) {
            labels[nIdx] = id;
            queue[tail++] = nIdx;
          }
        }
      }
    }
    comps.push(st);
  }

  const popcount4 = (b: number) =>
    (b & 1) + ((b >> 1) & 1) + ((b >> 2) & 1) + ((b >> 3) & 1);

  const validComps = comps.filter((c) => {
    if (c.area < 6 || c.seedOverlap === 0) return false;
    const touches = popcount4(c.borderBits);
    // Reject background leaks that flood out across 3+ sides of the ROI
    if (touches >= 3 && c.area > n * 0.55) return false;
    if (touches === 4) return false;
    return true;
  });

  // Stroke bounds in grid space for containment scoring
  const sGx1 = toGx(minX);
  const sGy1 = toGy(minY);
  const sGx2 = toGx(maxX);
  const sGy2 = toGy(maxY);
  const sGw = Math.max(1, sGx2 - sGx1);
  const sGh = Math.max(1, sGy2 - sGy1);

  let objMinX = gw,
    objMinY = gh,
    objMaxX = 0,
    objMaxY = 0;
  let pickedCount = 0;

  if (validComps.length > 0) {
    // Sort by seedOverlap descending
    validComps.sort((a, b) => b.seedOverlap - a.seedOverlap);
    const totalSeedOverlap = validComps.reduce((s, c) => s + c.seedOverlap, 0);
    const top = validComps[0];

    // If a single coherent object (e.g., thumbnail, card, icon, character) dominates the circled region
    if (
      top.seedOverlap >= totalSeedOverlap * 0.52 &&
      top.area >= 20 &&
      (top.maxX - top.minX + 1) <= gw * 0.94 &&
      (top.maxY - top.minY + 1) <= gh * 0.94
    ) {
      objMinX = top.minX;
      objMinY = top.minY;
      objMaxX = top.maxX;
      objMaxY = top.maxY;
      pickedCount = 1;
    } else {
      // Multi-component object (e.g., formula, paragraph, icon+label group inside the circle)
      for (const c of validComps) {
        const insideRatio = c.seedOverlap / Math.max(1, c.area);
        const cx = (c.minX + c.maxX) / 2;
        const cy = (c.minY + c.maxY) / 2;
        const centroidNearStroke =
          cx >= sGx1 - sGw * 0.25 &&
          cx <= sGx2 + sGw * 0.25 &&
          cy >= sGy1 - sGh * 0.25 &&
          cy <= sGy2 + sGh * 0.25;

        if (insideRatio >= 0.32 || (centroidNearStroke && c.seedOverlap >= 6)) {
          objMinX = Math.min(objMinX, c.minX);
          objMinY = Math.min(objMinY, c.minY);
          objMaxX = Math.max(objMaxX, c.maxX);
          objMaxY = Math.max(objMaxY, c.maxY);
          pickedCount++;
        }
      }
    }
  }

  // Fallback for complex textured photos where color segmentation leaked:
  // Use high-saliency Sobel gradient density strictly inside the user's stroke polygon!
  if (pickedCount === 0 && isClosedLoop) {
    let eMinX = gw,
      eMinY = gh,
      eMaxX = 0,
      eMaxY = 0;
    let eCount = 0;
    // Compute 65th percentile edge energy inside interiorMask
    let sumG = 0;
    let cntG = 0;
    for (let i = 0; i < n; i++) {
      if (interiorMask[i]) {
        sumG += gradMag[i];
        cntG++;
      }
    }
    const meanG = sumG / Math.max(1, cntG);
    const strongG = Math.max(22, meanG * 1.45);
    for (let y = 1; y < gh - 1; y++) {
      const row = y * gw;
      for (let x = 1; x < gw - 1; x++) {
        const idx = row + x;
        if (interiorMask[idx] && gradMag[idx] >= strongG) {
          if (x < eMinX) eMinX = x;
          if (x > eMaxX) eMaxX = x;
          if (y < eMinY) eMinY = y;
          if (y > eMaxY) eMaxY = y;
          eCount++;
        }
      }
    }
    if (eCount >= 12 && eMaxX - eMinX >= 6 && eMaxY - eMinY >= 6) {
      objMinX = eMinX;
      objMinY = eMinY;
      objMaxX = eMaxX;
      objMaxY = eMaxY;
      pickedCount = 1;
    }
  }

  if (pickedCount === 0 || objMaxX <= objMinX || objMaxY <= objMinY) {
    return { rect: fallbackRect, snapped: false };
  }

  // Precision Edge-Line Refinement: if a crisp straight edge lies within ±4 grid px of a side, lock onto it!
  const refineEdgeX = (targetX: number, y0: number, y1: number): number => {
    const spanY = Math.max(1, y1 - y0);
    if (spanY < 10) return targetX;
    let bestX = targetX;
    let bestScore = 0;
    const xLo = Math.max(1, targetX - 4);
    const xHi = Math.min(gw - 2, targetX + 4);
    for (let x = xLo; x <= xHi; x++) {
      let score = 0;
      for (let y = y0; y <= y1; y++) {
        score += gradX[y * gw + x];
      }
      const avg = score / spanY;
      if (avg > bestScore) {
        bestScore = avg;
        bestX = x;
      }
    }
    return bestScore >= 24 ? bestX : targetX;
  };

  const refineEdgeY = (targetY: number, x0: number, x1: number): number => {
    const spanX = Math.max(1, x1 - x0);
    if (spanX < 10) return targetY;
    let bestY = targetY;
    let bestScore = 0;
    const yLo = Math.max(1, targetY - 4);
    const yHi = Math.min(gh - 2, targetY + 4);
    for (let y = yLo; y <= yHi; y++) {
      let score = 0;
      const row = y * gw;
      for (let x = x0; x <= x1; x++) {
        score += gradY[row + x];
      }
      const avg = score / spanX;
      if (avg > bestScore) {
        bestScore = avg;
        bestY = y;
      }
    }
    return bestScore >= 24 ? bestY : targetY;
  };

  const rMinX = refineEdgeX(objMinX, objMinY, objMaxY);
  const rMaxX = refineEdgeX(objMaxX, objMinY, objMaxY);
  const rMinY = refineEdgeY(objMinY, objMinX, objMaxX);
  const rMaxY = refineEdgeY(objMaxY, objMinX, objMaxX);

  if (rMaxX > rMinX + 4 && rMaxY > rMinY + 4) {
    objMinX = rMinX;
    objMaxX = rMaxX;
    objMinY = rMinY;
    objMaxY = rMaxY;
  }

  // Convert back from grid coords to viewport CSS pixels
  let vx1 = rx1 + (objMinX / gw) * rw;
  let vy1 = ry1 + (objMinY / gh) * rh;
  let vx2 = rx1 + ((objMaxX + 1) / gw) * rw;
  let vy2 = ry1 + ((objMaxY + 1) / gh) * rh;

  const rawW = vx2 - vx1;
  const rawH = vy2 - vy1;
  // Tight 3px breathing margin for large cards/thumbnails, 6px for small formulas/text
  const margin = Math.min(rawW, rawH) < 70 ? 6 : 3;
  vx1 = clamp(vx1 - margin, 0, viewportW - 16);
  vy1 = clamp(vy1 - margin, 0, viewportH - 16);
  vx2 = clamp(vx2 + margin, vx1 + 16, viewportW);
  vy2 = clamp(vy2 + margin, vy1 + 16, viewportH);

  const finalW = vx2 - vx1;
  const finalH = vy2 - vy1;

  // Final sanity check: avoid degenerate micro-specks or runaway full-screen explosions
  if (finalW < 18 || finalH < 18) {
    return { rect: fallbackRect, snapped: false };
  }
  if (isClosedLoop && finalW > sw * 2.5 && finalH > sh * 2.5) {
    return { rect: fallbackRect, snapped: false };
  }

  const diff =
    Math.abs(vx1 - fallbackRect.x) +
    Math.abs(vy1 - fallbackRect.y) +
    Math.abs(finalW - fallbackRect.w) +
    Math.abs(finalH - fallbackRect.h);

  return {
    rect: { x: vx1, y: vy1, w: finalW, h: finalH },
    snapped: diff > 14,
  };
}
