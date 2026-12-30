// Loads the whole map with the original's code and sums it up: map.mts OUT
import fs from 'node:fs';
import '#/engine/entity/NetworkPlayer.js';
import * as World from '#/engine/World.js';
import route from '#/engine/routefinder/index.js';
import GameMap from '#/engine/GameMap.js';
import BlobStore from '#/io/BlobStore.js';
import Packet from '#/io/Packet.js';

for (const name of ['ParamType', 'ObjType', 'LocType', 'NpcType']) {
    (await import(`#/cache/config/${name}.js`)).default.load('data/pack');
}
const members = process.env.FREE !== '1';
const map = new GameMap(members);
map.init();
const npcs = (World as unknown as { npcs: { x: number; z: number; level: number; type: number }[] }).npcs;
let spawns = 0;
for (const n of npcs) spawns = (Math.imul(spawns, 31) + n.type * 7 + n.x * 3 + n.z * 5 + n.level) | 0;

const out: unknown[] = [];
let things = [0, 0];
const store = new BlobStore('data/pack/server/maps', true);
const tiles = new Packet(new Uint8Array(4 * 64 * 64));
for (const key of store.keys('m')) {
    const [mx, mz] = key.substring(1).split('_').map(Number);
    for (let level = 0; level < 4; level++) {
        tiles.pos = 0;
        for (let x = 0; x < 64; x++) {
            for (let z = 0; z < 64; z++) tiles.p4(route.collisionFlags.get((mx << 6) + x, (mz << 6) + z, level) | 0);
        }
        const sums = [0, 0];
        for (let zone = 0; zone < 64; zone++) {
            const at = map.getZone((mx << 6) + ((zone & 7) << 3), (mz << 6) + ((zone >> 3) << 3), level);
            for (const l of at.getAllLocsUnsafe()) {
                things[0]++;
                sums[0] = (Math.imul(sums[0], 31) + l.type * 7 + l.shape * 11 + l.angle * 13 + l.x * 3 + l.z * 5) | 0;
            }
            for (const o of at.getAllObjsUnsafe()) {
                things[1]++;
                sums[1] = (Math.imul(sums[1], 31) + o.type * 7 + o.count * 11 + o.x * 3 + o.z * 5) | 0;
            }
        }
        out.push([mx, mz, level, Packet.getcrc(tiles.data, 0, tiles.data.length), ...sums]);
    }
}
out.unshift([npcs.length, spawns, ...things]);
fs.writeFileSync(process.argv[2], out.map(l => JSON.stringify(l)).join('\n') + '\n');
console.log(`${members ? 'members' : 'free'}: ${npcs.length} npcs, ${things[0]} locs and ${things[1]} objs in ${(out.length - 1) / 4} squares`);
process.exit(0);
