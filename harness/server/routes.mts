// Asks the original's route finder about a random map: routes.mts OUT
import fs from 'node:fs';
import route from '#/engine/routefinder/index.js';
import { below, pick } from './random.mts';

const out: string[] = [];
const say = (...line: unknown[]) => out.push(JSON.stringify(line));
const X = 3180, Z = 3180, SIZE = 88;
const at = () => [X + below(SIZE), Z + below(SIZE)];
const yes = () => below(2) === 1;

for (let x = X - 8; x < X + SIZE + 8; x += 8) {
    for (let z = Z - 8; z < Z + SIZE + 8; z += 8) {
        route.allocateIfAbsent(x, z, 0);
        say('zone', x, z);
    }
}
function change(add: boolean, x: number, z: number, what: number, a: number, b: number, c: number, range: boolean) {
    if (what < 5) {
        route.changeWall(x, z, 0, a, b % 4, range, add);
        say('loc', add, b % 4, a, range, 1, 1, x, z);
    } else if (what < 7) {
        // As the engine calls it: turned sideways, width and length change places.
        const [w, l] = a & 1 ? [c, 1 + (b % 3)] : [1 + (b % 3), c];
        route.changeLoc(x, z, 0, w, l, range, add);
        say('loc', add, 10, a, range, 1 + (b % 3), c, x, z);
    } else {
        const kinds: [string, () => void][] = [
            ['floor', () => route.changeFloor(x, z, 0, add)],
            ['npc', () => route.changeNpc(x, z, 0, c, add)],
            ['block', () => route.changeBlock(x, z, 0, c, add)],
            ['player', () => route.changePlayerOcc(x, z, 0, c, add)],
            ['roof', () => route.changeRoof(x, z, 0, add)]
        ];
        const [name, run] = kinds[b % 5];
        run();
        say(name, add, c, x, z);
    }
}
const changes: Parameters<typeof change>[] = [];
for (let i = 0; i < 1100; i++) {
    const [x, z] = at();
    const one: Parameters<typeof change> = [true, x, z, below(9), below(4), below(20), 1 + below(3), yes()];
    changes.push(one);
    change(...one);
}
for (let i = 0; i < 100; i++) {
    const one = pick(changes);
    change(false, one[1], one[2], one[3], one[4], one[5], one[6], one[7]);
}

const extras = [0, 0x80000, 0x100000, 0x400000];
for (let i = 0; i < 6000; i++) {
    const [x, z] = at();
    const near = yes() ? 4 : 30;
    const [tx, tz] = [x + below(near * 2 + 1) - near, z + below(near * 2 + 1) - near];
    const size = pick([1, 1, 1, 2, 3, 5]);
    const [w, l] = [1 + below(3), 1 + below(3)];
    const [sw, sl] = [1 + below(3), 1 + below(3)];
    const shape = pick([-2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 22]);
    const [angle, closed, extra, terrain] = [below(4), pick([0, 0, below(16)]), pick(extras), below(5)];
    const [dx, dz] = [below(3) - 1, below(3) - 1];
    say('travel', x, z, dx, dz, size, extra, terrain, route.canTravel(0, x, z, dx, dz, size, extra, terrain as never));
    say('sight', x, z, sw, sl, tx, tz, w, l, extra, route.hasLineOfSight(0, x, z, tx, tz, sw, sl, w, l, extra));
    say('walk', x, z, sw, sl, tx, tz, w, l, route.hasLineOfWalk(0, x, z, tx, tz, sw, sl, w, l, 0));
    say('reach', x, z, size, tx, tz, w, l, angle, shape, closed, route.reached(0, x, z, tx, tz, w, l, size, angle, shape, closed));
    const path = Array.from(route.findPath(0, x, z, tx, tz, size, w, l, angle, shape, true, closed, 25, 0), c => [(c >> 14) & 0x3fff, c & 0x3fff]);
    say('path', x, z, size, tx, tz, w, l, angle, shape, closed, path);
    const apart = tx >= x + size || tx + w <= x || tz >= z + size || tz + l <= z;
    if (apart) {
        const naive = Array.from(route.findNaivePath(0, x, z, tx, tz, size, size, w, l, extra, terrain as never), c => [(c >> 14) & 0x3fff, c & 0x3fff]);
        say('naive', x, z, size, tx, tz, w, l, extra, terrain, naive);
    }
}
fs.writeFileSync(process.argv[2], out.join('\n') + '\n');
console.log(`${out.length} lines about routes`);
