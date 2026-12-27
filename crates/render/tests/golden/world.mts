// Whole scenes: building them from map files, changing them, and drawing them with everything in it.
import { Pix2D, Pix3D, Rng, cacheFile, canvas, jag, load, record, save, shot } from './env.mts';
import { Client, ClientLocAnim, ClientNpc, ClientObj, ClientPlayer, ClientProj, LocType, MapSpotAnim, Model, NpcType, ObjType, SpotType, frameOf, move, player, randomSeq, textures } from './game.mts';
import { Scene } from './client.mts';

const World = (await load('dash3d/World')).default;
const ClientBuild = (await load('client/ClientBuild')).default;
const Packet = (await load('io/Packet')).default;
const { Int32Array3d, Uint8Array3d } = await load('util/Arrays');
const { LOC_SHAPE_TO_LAYER } = await load('dash3d/LocShape');

// Tiles, with the level the player is on.
const PLACES = [
    [3222, 3218, 0], [3210, 3424, 0], [2965, 3380, 1], [2850, 3170, 0], [3293, 3180, 0], [2660, 3305, 2],
    [3100, 9500, 0], [2850, 9580, 0], [3160, 3960, 0], [2540, 4716, 0], [2142, 4641, 1], [3208, 3220, 2]
];

const maps = new Map<number, [number, number]>();
{
    const buf = new Packet(jag('versionlist').read('map_index'));
    while (buf.pos < buf.data.length) {
        maps.set(buf.g2(), [buf.g2(), buf.g2()]);
        buf.g1();
    }
}

const distance = new Int32Array(9);
for (let x = 0; x < 9; x++) {
    const angle = x * 32 + 128 + 15;
    distance[x] = ((angle * 3 + 600) * Pix3D.sinTable[angle]) >> 16;
}
World.resetVisCalc(distance, 500, 800, 512, 334);

let textureBuffer = new Int8Array(16384);
/** Client.textureRunAnims */
function runTextures(cycle: number, ticks: number): void {
    for (const id of [17, 24]) {
        if (Pix3D.texCycle[id] < cycle) continue;
        const texture = Pix3D.textures[id];
        const bottom = texture.wi * texture.hi - 1;
        const adjustment = texture.wi * ticks * 2;
        const src = texture.data;
        for (let i = 0; i <= bottom; i++) textureBuffer[i] = src[(i - adjustment) & bottom];
        texture.data = textureBuffer;
        textureBuffer = src;
        Pix3D.pushTexture(id);
    }
}

function scene(name: string, place: number, low: boolean): void {
    const [tileX, tileZ, level] = PLACES[place];
    const [zoneX, zoneZ] = [tileX >> 3, tileZ >> 3];
    const [baseX, baseZ] = [(zoneX - 6) * 8, (zoneZ - 6) * 8];
    const r = new Rng(place + 1);
    Client.loopCycle = 1000;

    // Client.mapBuild
    const groundh = new Int32Array3d(4, 105, 105);
    const mapl = new Uint8Array3d(4, 104, 104);
    const world = new World(groundh, 104, 4, 104);
    const build = new ClientBuild(104, 104, groundh, mapl);
    const collision = [null, null, null, null];
    World.lowMem = low;
    ClientBuild.lowMem = low;
    ClientBuild.minusedlevel = level;
    const squares: { x: number; z: number; land: Uint8Array | null; locs: Uint8Array | null }[] = [];
    for (let x = ((zoneX - 6) / 8) | 0; x <= (((zoneX + 6) / 8) | 0); x++) {
        for (let z = ((zoneZ - 6) / 8) | 0; z <= (((zoneZ + 6) / 8) | 0); z++) {
            const files = maps.get((x << 8) + z);
            squares.push({ x: x * 64 - baseX, z: z * 64 - baseZ, land: files ? cacheFile(4, files[0]) : null, locs: files ? cacheFile(4, files[1]) : null });
            if (x === 33 && z >= 71 && z <= 73) ClientBuild.lowMem = false;
        }
    }
    world.fillBaseLevel(ClientBuild.lowMem ? level : 0);
    for (const s of squares) if (s.land) build.loadGround(s.land, baseX, baseZ, s.x, s.z);
    for (const s of squares) if (!s.land && zoneZ < 800) build.fadeAdjacent(s.z, s.x, 64, 64);
    for (const s of squares) if (s.locs) build.loadLocations(s.locs, s.x, s.z, world, collision);
    build.finishBuild(world, collision);
    record(`${name}/heights`, groundh.flat().flatMap((a: Int32Array) => [...a]));
    record(`${name}/flags`, mapl.flat().flatMap((a: Uint8Array) => [...a]));

    const client = new Scene(world, groundh, mapl);
    const minimaps = (when: string) => {
        for (let level = 0; level < 4; level++) {
            const [pixels, functions] = client.map(level);
            record(`${name}/map/${when}/${level}`, pixels);
            record(`${name}/symbols/${when}/${level}`, functions);
        }
    };
    minimaps('new');

    /** Client.getAvH */
    function height(sceneX: number, sceneZ: number, level: number): number {
        const tileX = sceneX >> 7;
        const tileZ = sceneZ >> 7;
        if (tileX < 0 || tileZ < 0 || tileX > 103 || tileZ > 103) return 0;
        let realLevel = level;
        if (level < 3 && (mapl[1][tileX][tileZ] & 2) !== 0) realLevel = level + 1;
        const tileLocalX = sceneX & 0x7f;
        const tileLocalZ = sceneZ & 0x7f;
        const y00 = (groundh[realLevel][tileX][tileZ] * (128 - tileLocalX) + groundh[realLevel][tileX + 1][tileZ] * tileLocalX) >> 7;
        const y11 = (groundh[realLevel][tileX][tileZ + 1] * (128 - tileLocalX) + groundh[realLevel][tileX + 1][tileZ + 1] * tileLocalX) >> 7;
        return (y00 * (128 - tileLocalZ) + y11 * tileLocalZ) >> 7;
    }

    /** Client.showObject */
    function pile(x: number, z: number, objs: any[]): void {
        let topCost = -99999999;
        let topObj: any = null;
        for (const obj of objs) {
            const type = ObjType.list(obj.id);
            let cost = type.cost;
            if (type.stackable) cost = Math.imul(cost, obj.count + 1);
            if (cost > topCost) {
                topCost = cost;
                topObj = obj;
            }
        }
        objs.splice(objs.indexOf(topObj), 1);
        objs.unshift(topObj);
        let bottomObj: any = null;
        let middleObj: any = null;
        for (const obj of objs) {
            if (obj.id !== topObj.id && bottomObj === null) bottomObj = obj;
            if (obj.id !== topObj.id && bottomObj && obj.id !== bottomObj.id && middleObj === null) middleObj = obj;
        }
        world.setObj(x, z, height(x * 128 + 64, z * 128 + 64, level), level, (x + (z << 7) + 0x60000000) | 0, topObj, middleObj, bottomObj);
    }

    /** Client.locChangeUnchecked, without collision. */
    function change(level: number, layer: number, x: number, z: number, id: number, shape: number, angle: number): void {
        if (x < 1 || z < 1 || x > 102 || z > 102) return;
        if (ClientBuild.lowMem && level !== PLACES[place][2]) return;
        const typecode = [world.wallType(level, x, z), world.decorType(level, z, x), world.sceneType(level, x, z), world.gdType(level, x, z)][layer];
        if (typecode !== 0) {
            if (layer === 0) world.delWall(level, x, z);
            else if (layer === 1) world.delDecor(level, x, z);
            else if (layer === 2) {
                world.delLoc(level, x, z);
                const type = LocType.list((typecode >> 14) & 0x7fff);
                if (x + type.width > 103 || z + type.width > 103 || x + type.length > 103 || z + type.length > 103) return;
            } else world.delGroundDecor(level, x, z);
        }
        if (id >= 0) {
            const tileLevel = level < 3 && (mapl[1][x][z] & 2) !== 0 ? level + 1 : level;
            ClientBuild.changeLocUnchecked(level, x, z, id, shape, angle, tileLevel, groundh, world, null);
        }
    }

    function randomLoc(wanted = -1): [number, number] {
        for (;;) {
            const id = r.in(0, LocType.numDefinitions);
            const type = LocType.list(id);
            if (!type.model) continue;
            let shape = type.shape ? type.shape[r.in(0, type.shape.length)] : 10;
            if (wanted !== -1 && shape !== wanted) continue;
            return [id, shape];
        }
    }

    const objs = (count: number) => {
        for (let i = 0; i < count; i++) {
            const [x, z] = [r.in(20, 84), r.in(20, 84)];
            const list: any[] = [];
            for (let n = r.in(1, 5); n > 0; n--) list.push(new ClientObj(r.in(0, ObjType.numDefinitions), r.in(1, 2000)));
            pile(x, z, list);
        }
    };
    objs(200);

    const vars = ClientLocAnim.app.var;
    let clicks = 0;
    for (let shotNo = 0; shotNo < 8; shotNo++) {
        for (let i = 0; i < vars.length; i++) vars[i] = shotNo & 1 ? r.next() | 0 : 0;
        if (shotNo > 2) {
            for (let i = 0; i < 80; i++) {
                const edge = r.in(0, 6) === 0;
                const [x, z] = edge ? [r.in(0, 104), r.in(95, 104)] : [r.in(30, 74), r.in(30, 74)];
                let [id, shape] = randomLoc(i < 60 ? -1 : 2);
                let layer = LOC_SHAPE_TO_LAYER[shape];
                const angle = r.in(0, 4);
                if (shape === 4) shape = r.in(4, 9);
                if (shape === 10) shape = r.in(10, 12);
                if (r.in(0, 4) === 0) {
                    id = -1;
                    layer = r.in(0, 4);
                }
                const on = r.in(0, 2) === 0 ? level : r.in(0, 4);
                change(on, layer, x, z, id, shape, angle);
                if (r.in(0, 2) === 0) client.animate(on, x, z, shape, angle, randomSeq(r, s => s.numFrames > 1));
            }
            objs(20);
        }

        const at = () => (shotNo % 4 === 0 ? r.in(0, 104) : r.in(30, 74)) * 128 + r.in(0, 128);
        let [camX, camZ] = [at(), at()];
        const camY = height(camX, camZ, level) - r.in(100, 1300);
        const [pitch, yaw] = [r.in(128, 384), r.in(0, 2048)];
        const top = r.in(0, 3) === 0 ? r.in(level, 4) : 3;

        const position = (e: any) => {
            e.x = (camX >> 7) * 128 + r.in(-12, 13) * 128 + 64;
            e.z = (camZ >> 7) * 128 + r.in(-12, 13) * 128 + 64;
            if (r.in(0, 2) === 0) {
                e.x += r.in(-64, 64);
                e.z += r.in(-64, 64);
            }
            e.yaw = r.in(0, 2048);
        };
        const things: [string, any, number][] = [];
        for (let i = 0; i < 40; i++) {
            if (i < 14) {
                const p = player(r, 1000 * place + 100 * shotNo + i);
                position(p);
                p.needsForwardDrawPadding = r.in(0, 2) === 0;
                if (r.in(0, 5) === 0) {
                    const [id, shape] = randomLoc();
                    const type = LocType.list(id);
                    const angle = r.in(0, 4);
                    const [x, z] = [Math.min(Math.max((p.x >> 7) + r.in(-2, 3), 0), 103), Math.min(Math.max((p.z >> 7) + r.in(-2, 3), 0), 103)];
                    const h = groundh[level];
                    p.lowMemory = false;
                    p.locModel = type.getModel(shape, angle, h[x][z], h[x + 1][z], h[x + 1][z + 1], h[x][z + 1], -1);
                    p.locStartCycle = 0;
                    p.locStopCycle = 1000000;
                    p.locOffsetX = x * 128 + 64;
                    p.locOffsetZ = z * 128 + 64;
                    p.locOffsetY = height(p.locOffsetX, p.locOffsetZ, level);
                    p.dstYaw = r.in(0, 4) * 512;
                    p.minTileX = x + r.in(-2, 1);
                    p.maxTileX = x + r.in(0, 3);
                    p.minTileZ = z + r.in(-2, 1);
                    p.maxTileZ = z + r.in(0, 3);
                }
                things.push(['player', p, i === 0 ? 2047 << 14 : i << 14]);
            } else if (i < 30) {
                const npc = new ClientNpc();
                npc.type = NpcType.list(r.in(0, NpcType.numDefinitions));
                npc.size = npc.type.size;
                npc.readyanim = npc.type.readyanim;
                npc.walkanim = npc.type.walkanim;
                move(r, npc, r.in(0, 2) ? randomSeq(r, s => s.numFrames > 1) : -1);
                position(npc);
                npc.needsForwardDrawPadding = r.in(0, 2) === 0;
                things.push(['npc', npc, (i << 14) + 0x20000000]);
            } else {
                const id = r.in(0, SpotType.numDefinitions);
                const type = SpotType.list[id];
                const frame = type.seq ? r.in(0, type.seq.numFrames) : 0;
                const e = i < 36 ? new ClientProj(id, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0) : new MapSpotAnim(id, 0, 0, 0, 0, 0, 0);
                e.animFrame = frame;
                position(e);
                e.y = height(e.x, e.z, level) - r.in(0, 200);
                if (i < 36) e.pitch = r.in(0, 2048);
                things.push([i < 36 ? 'proj' : 'spot', e, -1]);
            }
        }

        for (let again = 0; again < 2; again++) {
            const id = `${name}/${shotNo}/${again}`;
            Client.loopCycle += r.in(1, 60);
            const occupied = new Set<number>();
            for (const [kind, e, typecode] of things) {
                if (kind === 'proj' || kind === 'spot') {
                    world.addDynamic(level, e.x, e.y, e.z, e, -1, kind === 'proj' ? e.yaw : 0, 60, false);
                    continue;
                }
                const [x, z] = [e.x >> 7, e.z >> 7];
                if (x < 0 || x >= 104 || z < 0 || z >= 104) continue;
                e.y = height(e.x, e.z, level);
                if (kind === 'player' && e.locModel) {
                    world.addDynamic2(level, e.x, e.y, e.z, e.minTileX, e.minTileZ, e.maxTileX, e.maxTileZ, e, typecode, e.yaw);
                    continue;
                }
                const size = kind === 'npc' ? e.size : 1;
                if (size === 1 && (e.x & 0x7f) === 64 && (e.z & 0x7f) === 64) {
                    if (occupied.has(x * 104 + z)) continue;
                    occupied.add(x * 104 + z);
                }
                world.addDynamic(level, e.x, e.y, e.z, e, typecode, e.yaw, (size - 1) * 64 + 60, e.needsForwardDrawPadding);
            }

            canvas(512, 334);
            const cycle = Pix3D.cycle;
            Model.mouseCheck = true;
            Model.pickedCount = 0;
            Model.mouseX = r.in(0, 512);
            Model.mouseY = r.in(0, 334);
            world.updateMousePicking(r.in(0, 512), r.in(0, 334));
            world.renderAll(camX, camY, camZ, top, yaw, pitch);
            world.removeSprites();
            if (!low) runTextures(cycle, 1 + again);
            shot(id);
            record(`${id}/picked`, [Model.pickedCount, ...Model.pickedEntityTypecode.subarray(0, Model.pickedCount)]);
            record(`${id}/clicked`, [World.groundX, World.groundZ]);
            record(`${id}/heights`, things.flatMap(([kind, e]) => [e.minY, kind === 'player' || kind === 'npc' ? e.height : 200]));
            if (World.groundX !== -1) clicks++;
            camX += r.in(-60, 60);
            camZ += r.in(-60, 60);
        }
    }
    minimaps('changed');
    if (clicks === 0 && !low) throw new Error(`${name} shows no ground`);
}

for (const low of [false, true]) {
    textures(low);
    // Textures that were never drawn have cycle 0, which must not look recent.
    Pix3D.cycle = Math.max(Pix3D.cycle, 1);
    for (let place = 0; place < PLACES.length; place++) scene(`${low ? 'low' : 'high'}/${place}`, place, low);
}
save('world.txt');
