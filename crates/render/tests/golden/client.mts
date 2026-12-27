// Methods cut out of the reference's client/Client.ts, which cannot be loaded without a browser.
import fs from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { ROOT, Pix2D, jag, load } from './env.mts';
import { ClientLocAnim, LocType } from './game.mts';

const esbuild = createRequire(path.join(ROOT, '.harness/engine/package.json'))('esbuild');
const source = fs.readFileSync(path.join(ROOT, '.harness/client-ts/src/client/Client.ts'), 'utf8');

function method(name: string): string {
    const start = source.indexOf(`\n    private ${name}(`);
    const end = source.indexOf('\n    }\n', start);
    if (start === -1 || end === -1) throw new Error(`no method ${name}`);
    return source.slice(start, end + 7);
}

const names = {
    LocType, ClientLocAnim,
    ...(await load('dash3d/CollisionMap')), ...(await load('dash3d/CollisionFlag')), ...(await load('dash3d/LocAngle')), ...(await load('dash3d/LocShape')),
    ...(await load('dash3d/MapFlag')), ...(await load('io/ServerProt'))
};
const code = `class Client { static cyclelogic3 = -1e9; ${['minimapBuildBuffer', 'drawDetail', 'zonePacket'].map(method).join('')} }`;
delete (names as any).default;
const Methods = new Function(...Object.keys(names), `${esbuild.transformSync(code, { loader: 'ts' }).code}; return Client;`)(...Object.values(names));
const { ServerProt } = names as any;

const Pix8 = (await load('graphics/Pix8')).default;
const mapscene: any[] = [];
try {
    for (;;) mapscene.push(Pix8.depack(jag('media'), 'mapscene', mapscene.length));
} catch (_e) {
    // That was all of them.
}

/** What the methods use of the client. */
export class Scene {
    client = new Methods();

    constructor(world: any, groundh: any, mapl: any) {
        Object.assign(this.client, {
            world, groundh, mapl, mapscene,
            collision: [],
            mapfunction: Array.from({ length: 256 }, (_, i) => i),
            activeMapFunctions: [], activeMapFunctionX: [], activeMapFunctionZ: []
        });
        const data = new Int32Array(512 * 512);
        this.client.minimap = { data, setPixels: () => Pix2D.setPixels(data, 512, 512) };
    }

    /** Returns the pixels of the map and the symbols on it. */
    map(level: number): [Int32Array, number[]] {
        const c = this.client;
        c.minusedlevel = level;
        c.minimapBuildBuffer(level);
        const functions: number[] = [];
        for (let i = 0; i < c.activeMapFunctionCount; i++) functions.push(c.activeMapFunctions[i], c.activeMapFunctionX[i], c.activeMapFunctionZ[i]);
        return [c.minimap.data, functions];
    }

    animate(level: number, x: number, z: number, shape: number, angle: number, seq: number): void {
        const c = this.client;
        [c.minusedlevel, c.zoneUpdateX, c.zoneUpdateZ] = [level, x, z];
        const bytes = [0, (shape << 2) + angle];
        c.zonePacket({ g1: () => bytes.shift(), g2: () => seq }, ServerProt.LOC_ANIM);
    }
}
