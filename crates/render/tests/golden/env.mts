// Loads the reference client's renderer in Node, with browser globals and randomness stubbed.
import fs from 'node:fs';
import module from 'node:module';
import path from 'node:path';
import zlib from 'node:zlib';
import { pathToFileURL } from 'node:url';

export const ROOT = path.resolve(import.meta.dirname, '../../../..');
const SRC = path.join(ROOT, '.harness/client-ts/src');
const PACK = path.join(ROOT, '.harness/engine/data/pack');

Math.random = () => 0.5;
(globalThis as any).document = { getElementById: () => null, createElement: () => ({ getContext: () => null }) };
(module as any).registerHooks({
    resolve(specifier: string, context: any, next: any) {
        if (specifier === '#/client/Client.js') {
            return { url: pathToFileURL(path.join(import.meta.dirname, 'client_stub.mts')).href, shortCircuit: true };
        }
        return next(specifier, context);
    }
});

export async function load(name: string): Promise<any> {
    return await import(pathToFileURL(path.join(SRC, name + '.ts')).href);
}

const JagFile = (await load('io/JagFile')).default;
export const Pix2D = (await load('graphics/Pix2D')).default;
export const Pix3D = (await load('dash3d/Pix3D')).default;

export function jag(name: string): any {
    return new JagFile(new Uint8Array(fs.readFileSync(path.join(PACK, 'client', name))));
}

// The on-disk cache: 6-byte index entries pointing at chains of 520-byte sectors.
const dat = fs.readFileSync(path.join(PACK, 'main_file_cache.dat'));
export function cacheFile(index: number, id: number): Uint8Array | null {
    const idx = fs.readFileSync(path.join(PACK, 'main_file_cache.idx' + index));
    if (id * 6 + 6 > idx.length) return null;
    const size = idx.readUIntBE(id * 6, 3);
    let sector = idx.readUIntBE(id * 6 + 3, 3);
    if (size === 0 || sector === 0) return null;
    const parts: Buffer[] = [];
    for (let have = 0; have < size; ) {
        const n = Math.min(512, size - have);
        parts.push(dat.subarray(sector * 520 + 8, sector * 520 + 8 + n));
        sector = dat.readUIntBE(sector * 520 + 4, 3);
        have += n;
    }
    return new Uint8Array(zlib.gunzipSync(Buffer.concat(parts).subarray(0, size - 2)));
}
export function cacheCount(index: number): number {
    return fs.statSync(path.join(PACK, 'main_file_cache.idx' + index)).size / 6;
}

// The same generator as `Rng` in golden.rs.
export class Rng {
    constructor(private s: number) {}
    next(): number {
        this.s ^= this.s << 13;
        this.s ^= this.s >>> 17;
        this.s ^= this.s << 5;
        return this.s >>> 0;
    }
    /** An integer in lo..hi. */
    in(lo: number, hi: number): number {
        return lo + (this.next() % (hi - lo));
    }
}

const lines: string[] = [];
/** Records a CRC-32 of 32-bit values and how many of them are not zero. */
export function record(name: string, values: ArrayLike<number>): void {
    const v = Int32Array.from(values);
    let set = 0;
    for (const x of v) if (x !== 0) set++;
    lines.push(`${name} ${(zlib.crc32(new Uint8Array(v.buffer)) >>> 0).toString(16).padStart(8, '0')} ${set}`);
}
/** Records the canvas. The top byte is dropped, as PixMap does when it shows an image: the
 *  reference leaves sign bits there after blending. */
export function shot(name: string): void {
    record(name, Pix2D.pixels.map((p: number) => p & 0xffffff));
}
export function save(file: string): void {
    fs.writeFileSync(path.join(import.meta.dirname, file), lines.join('\n') + '\n');
    console.log(`${file}: ${lines.length} records`);
    lines.length = 0;
}

export function canvas(w: number, h: number): void {
    Pix2D.setPixels(new Int32Array(w * h), w, h);
    Pix3D.setRenderClipping();
}
/** Fills the canvas with a pattern, so that blending has something to blend with. */
export function backdrop(): void {
    for (let i = 0; i < Pix2D.pixels.length; i++) Pix2D.pixels[i] = Math.imul(i, 0x9e3779b1) & 0xffffff;
}
