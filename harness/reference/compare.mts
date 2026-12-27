// Counts the pixels that differ between two screenshots, per part of the screen.
// Usage: compare.mts OURS THEIRS [DIFF]
import fs from 'node:fs';
import { png, read } from './png.mts';

const PARTS: [string, number, number, number, number][] = [
    ['game', 4, 4, 512, 334],
    ['map', 550, 4, 172, 156],
    ['side', 553, 205, 190, 261],
    ['chat', 17, 357, 479, 96],
    ['top tabs', 516, 160, 249, 45],
    ['bottom tabs', 496, 466, 269, 37],
    ['modes', 0, 453, 496, 50],
    ['border', 0, 0, 765, 503]
];
const [ours, theirs] = process.argv.slice(2, 4).map(f => read(fs.readFileSync(f)));
const counts = PARTS.map(() => 0);
const boxes = PARTS.map(() => [1e9, 1e9, -1, -1]);
const diff = new Uint32Array(ours.pixels.length);
for (let i = 0; i < diff.length; i++) {
    const [x, y] = [i % ours.width, Math.floor(i / ours.width)];
    diff[i] = (theirs.pixels[i] >> 2) & 0x3f3f3f;
    if (ours.pixels[i] === theirs.pixels[i]) continue;
    diff[i] = 0xff00ff;
    const part = PARTS.findIndex(([, l, t, w, h]) => x >= l && x < l + w && y >= t && y < t + h);
    counts[part]++;
    const b = boxes[part];
    [b[0], b[1], b[2], b[3]] = [Math.min(b[0], x), Math.min(b[1], y), Math.max(b[2], x), Math.max(b[3], y)];
}
console.log(PARTS.map(([name], i) => `${name} ${counts[i]}${counts[i] ? ` in ${boxes[i].join(',')}` : ''}`).join('; '));
if (process.argv[4]) fs.writeFileSync(process.argv[4], png(ours.width, ours.height, diff));
