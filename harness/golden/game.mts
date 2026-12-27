// Records what the reference client makes of the game files, as fixtures for crates/client/tests:
// decoded configs and interfaces, collision maps, and walking routes.
import fs from 'node:fs';
import module from 'node:module';
import path from 'node:path';
import zlib from 'node:zlib';
import { pathToFileURL } from 'node:url';

const ROOT = path.resolve(import.meta.dirname, '../..');
const SRC = path.join(ROOT, '.harness/client-ts/src');
const PACK = path.join(ROOT, '.harness/engine/data/pack');
(globalThis as any).document = { getElementById: () => null, createElement: () => ({ getContext: () => null }) };
(module as any).registerHooks({
    resolve(specifier: string, context: any, next: any) {
        // The real one needs a browser, and nothing recorded here uses it.
        if (specifier === '#/client/Client.js') return { url: 'data:text/javascript,export class Client { static loopCycle = 0; }', shortCircuit: true };
        return next(specifier, context);
    }
});
const load = async (name: string): Promise<any> => await import(pathToFileURL(path.join(SRC, name + '.ts')).href);
const get = async (name: string): Promise<any> => (await load(name)).default;

const JagFile = await get('io/JagFile');
const jag = (name: string) => new JagFile(new Uint8Array(fs.readFileSync(path.join(PACK, 'client', name))));
const out: string[] = [];
const crc = (data: string | Uint8Array) => (zlib.crc32(data) >>> 0).toString(16).padStart(8, '0');

// Configs, one line per record: values in a fixed order, lists joined, absent ones empty.
const config = jag('config');
const [LocType, NpcType, ObjType, SeqType, SpotType, VarBitType, IdkType, IfType] = await Promise.all(
    ['Loc', 'Npc', 'Obj', 'Seq', 'Spot', 'VarBit', 'Idk', 'If'].map(n => get(`config/${n}Type`)));
const show = (v: any): string => (v === null || v === undefined ? '' : typeof v === 'boolean' ? (v ? '1' : '0') : typeof v === 'object' ? Array.from(v as any[], show).join('/') : String(v));
const line = (...v: any[]) => v.map(show).join(';');
const ops = (o: any) => o ?? [null, null, null, null, null];
const pairs = (a: any, b: any) => (a ? Array.from(a as any[], (x, i) => `${x}>${b[i]}`) : null);
function configs(name: string, count: number, record: (id: number) => string) {
    const lines = Array.from({ length: count }, (_, id) => record(id) + '\n');
    out.push(`config ${name} ${count} ${crc(lines.join(''))}`);
    if (process.env.DUMP) fs.writeFileSync(`${process.env.DUMP}/${name}.ts.txt`, lines.join(''));
}
LocType.init(config);
configs('loc', LocType.numDefinitions, id => {
    const t = LocType.list(id);
    return line(t.shape ? pairs(t.model, t.shape) : t.model, t.name, t.desc, pairs(t.recol_s, t.recol_d), t.width, t.length, t.blockwalk, t.blockrange, t.active, t.hillskew, t.sharelight,
        t.occlude, t.anim, t.wallwidth, t.ambient, t.contrast, ops(t.op), t.mapfunction, t.mapscene, t.mirror, t.shadow, t.resizex, t.resizey, t.resizez, t.offsetx, t.offsety, t.offsetz,
        t.forceapproach, t.forcedecor, t.breakroutefinding, t.raiseobject, t.multiloc, t.multivarbit);
});
NpcType.init(config);
configs('npc', NpcType.numDefinitions, id => {
    const t = NpcType.list(id);
    return line(t.name, t.desc, t.size, t.model, t.head, t.readyanim, t.walkanim, t.walkanim_b, t.walkanim_r, t.walkanim_l, pairs(t.recol_s, t.recol_d), ops(t.op), t.minimap, t.vislevel,
        t.resizeh, t.resizev, t.alwaysontop, t.ambient, t.contrast, t.headicon, t.turnspeed);
});
ObjType.init(config, true);
configs('obj', ObjType.numDefinitions, id => {
    const t = ObjType.list(id);
    return line(t.model, t.name, t.desc, pairs(t.recol_s, t.recol_d), t.zoom2d, t.xan2d, t.yan2d, t.zan2d, t.xof2d, t.yof2d, t.stackable, t.cost, t.members, ops(t.op), ops(t.iop),
        t.manwear, t.manwear2, t.manwear3, t.manwearOffset, t.womanwear, t.womanwear2, t.womanwear3, t.womanwearOffset, t.manhead, t.manhead2, t.womanhead, t.womanhead2,
        t.countobj ? pairs(t.countobj, t.countco)!.filter(p => p !== '0>0') : null, t.certlink, t.certtemplate, t.resizex, t.resizey, t.resizez, t.ambient, t.contrast, t.team);
});
SeqType.init(config);
configs('seq', SeqType.numDefinitions, id => {
    const t = SeqType.list[id];
    return line(t.frames, t.iframes, t.delay, t.loops, t.walkmerge, t.reachforward, t.priority, t.replaceheldleft, t.replaceheldright, t.maxloops, t.preanim_move, t.postanim_move, t.duplicatebehaviour);
});
SpotType.init(config);
configs('spot', SpotType.numDefinitions, id => {
    const t = SpotType.list[id];
    return line(t.model, t.anim, t.recol_s, t.recol_d, t.resizeh, t.resizev, t.angle, t.ambient, t.contrast);
});
VarBitType.init(config);
configs('varbit', VarBitType.numDefinitions, id => {
    const t = VarBitType.list[id];
    return line(t.basevar, t.startbit, t.endbit);
});
IdkType.init(config);
configs('idk', IdkType.numDefinitions, id => {
    const t = IdkType.list[id];
    return line(t.part, t.model, t.recol_s, t.recol_d, t.head, t.disable);
});
IfType.init(jag('interface'), null, [0, 1, 2, 3].map(id => ({ id })) as any);
configs('interface', IfType.list.length, id => {
    const t = IfType.list[id];
    if (!t) return '';
    const target = t.buttonType === 2 || t.type === 2;
    return line(t.layerId, t.type, t.buttonType, t.clientCode, t.width, t.height, t.trans, t.overLayerId, t.scriptComparator, t.scriptOperand, t.scripts,
        t.type === 0 ? [t.scrollHeight, t.hide, t.children, t.childX, t.childY] : null,
        t.type === 2 ? [t.objSwap, t.objOps, t.objUse, t.objReplace, t.marginX, t.marginY] : null,
        t.type === 3 ? [t.fill] : null,
        t.type === 4 ? [t.font.id, t.centre, t.shadow, t.text, t.text2] : null,
        t.type === 3 || t.type === 4 ? [t.colour, t.colour2, t.colourOver, t.colour2Over] : null,
        t.type === 6 ? [t.model1Type ? t.model1Id : -1, t.model2Type ? t.model2Id : -1, t.modelAnim, t.modelAnim2, t.modelZoom, t.modelXAn, t.modelYAn] : null,
        t.type === 7 ? [t.font.id, t.centre, t.shadow, t.colour, t.marginX, t.marginY, t.objOps] : null,
        t.iop, target ? [t.targetVerb, t.targetBase, t.targetMask] : null, t.buttonText);
});

// Collision, as a scene without a renderer builds it.
LocType.prototype.getModel = () => null;
const ClientBuild = await get('client/ClientBuild');
const { default: CollisionMap, BuildArea } = await load('dash3d/CollisionMap');
const { Int32Array3d, Uint8Array3d } = await load('util/Arrays');
ClientBuild.lowMem = false;

const dat = fs.readFileSync(path.join(PACK, 'main_file_cache.dat'));
const idx = fs.readFileSync(path.join(PACK, 'main_file_cache.idx4'));
function mapFile(id: number): Uint8Array | null {
    if (id * 6 + 6 > idx.length) return null;
    const size = idx.readUIntBE(id * 6, 3);
    let sector = idx.readUIntBE(id * 6 + 3, 3);
    if (!size || !sector) return null;
    const parts: Buffer[] = [];
    for (let have = 0; have < size; have += 512) {
        parts.push(dat.subarray(sector * 520 + 8, sector * 520 + 8 + Math.min(512, size - have)));
        sector = dat.readUIntBE(sector * 520 + 4, 3);
    }
    return new Uint8Array(zlib.gunzipSync(Buffer.concat(parts).subarray(0, size - 2)));
}
const index = Buffer.from(jag('versionlist').read('map_index'));
const squares = new Map<number, [number, number]>();
for (let i = 0; i + 7 <= index.length; i += 7) squares.set(index.readUInt16BE(i), [index.readUInt16BE(i + 2), index.readUInt16BE(i + 4)]);

// Client.ts itself cannot run here, but its route finder can be lifted out of it.
const source = fs.readFileSync(path.join(SRC, 'client/Client.ts'), 'utf8');
const start = source.indexOf('    private tryMove(');
const body = source.slice(start, source.indexOf('\n    }\n', start) + 7).replace('private tryMove', 'function tryMove');
const { CollisionFlag } = await load('dash3d/CollisionFlag');
const { DirectionFlag } = await load('dash3d/DirectionFlag');
const { LocShape } = await load('dash3d/LocShape');
const { ClientProt } = await load('io/ClientProt');
const tryMove = new Function('BuildArea', 'CollisionMap', 'CollisionFlag', 'DirectionFlag', 'LocShape', 'ClientProt', (module as any).stripTypeScriptTypes(body) + '; return tryMove;')(
    BuildArea, CollisionMap, CollisionFlag, DirectionFlag, LocShape, ClientProt);

// Every interface script, on the state that script.rs makes up.
{
    const lift = (name: string) => {
        const from = source.indexOf(`    private ${name}(`);
        return (module as any).stripTypeScriptTypes(source.slice(from, source.indexOf('\n    }\n', from) + 7).replace('private ', 'function '));
    };
    const Skills = await get('client/Skills');
    const n = Array.from({ length: 25 }, (_, i) => i);
    const skillxp: number[] = [];
    for (let i = 0, acc = 0; i < 99; i++) {
        acc += Math.trunc(i + 1 + Math.pow(2, (i + 1) / 7) * 300);
        skillxp.push(Math.trunc(acc / 4));
    }
    const Client = { memServer: true, skillxp, readbit: Array.from({ length: 32 }, (_, i) => (i === 31 ? -1 : 2 ** (i + 1) - 1)) };
    const [getIfActive, getIfVar] = ['getIfActive', 'getIfVar'].map(f =>
        new Function('IfType', 'ObjType', 'VarBitType', 'Client', 'Skills', `${lift(f)}; return ${f};`)(IfType, ObjType, VarBitType, Client, Skills));
    const state: any = {
        getIfVar, runenergy: 77, runweight: -12, mapBuildBaseX: 3222, mapBuildBaseZ: 3218, localPlayer: { combatLevel: 88, x: 0, z: 0 },
        statXP: n.map(i => i * 12345), statEffectiveLevel: n.map(i => ((i * 7) % 99) + 1), statBaseLevel: n.map(i => ((i * 13) % 99) + 1),
        var: Array.from({ length: 4000 }, (_, i) => Math.imul(i, 0x9e3779b1))
    };
    const coms = IfType.list.filter((c: any) => c?.scripts);
    for (const script of coms.flatMap((c: any) => c.scripts)) {
        for (let i = 0; i < script.length; ) {
            const inv = IfType.list[script[i + 1]];
            if ((script[i] === 4 || script[i] === 10) && i + 2 < script.length && inv?.linkObjType?.length) {
                const obj = script[i + 2], slot = obj % inv.linkObjType.length;
                [inv.linkObjType[slot], inv.linkObjNumber[slot]] = [obj + 1, (obj % 1000) + 1];
            }
            i += [4, 10, 13].includes(script[i]) ? 3 : [1, 2, 3, 5, 6, 7, 14, 20].includes(script[i]) ? 2 : 1;
        }
    }
    const lines = coms.map((c: any) => [c.id, getIfActive.call(state, c) ? 1 : 0, ...c.scripts.map((_: any, i: number) => getIfVar.call(state, c, i))].join(' ') + '\n');
    out.push(`scripts ${lines.length} ${crc(lines.join(''))}`);
    if (process.env.DUMP) fs.writeFileSync(`${process.env.DUMP}/scripts.ts.txt`, lines.join(''));
}

// The same generator as in golden.rs.
let seed = 0x2545f491;
function below(n: number): number {
    seed ^= seed << 13;
    seed ^= seed >>> 17;
    seed ^= seed << 5;
    return (seed >>> 0) % n;
}

const S = BuildArea.SIZE;
for (const id of [...squares.keys()].sort((a, b) => a - b).filter((_, i) => i % 9 === 0)) {
    const [zx, zz] = [(id >> 8) * 8 + below(8), (id & 0xff) * 8 + below(8)];
    const mapl = new Uint8Array3d(4, S, S);
    const build = new ClientBuild(S, S, new Int32Array3d(4, S + 1, S + 1), mapl);
    const collision = [0, 1, 2, 3].map(() => new CollisionMap());
    const [baseX, baseZ] = [(zx - 6) * 8, (zz - 6) * 8];
    const sq = Math.trunc(zx / 8), sqz = Math.trunc(zz / 8);
    const tutorial = ((sq === 48 || sq === 49) && sqz === 48) || (sq === 48 && sqz === 148);
    const near: [number, number, number, number][] = [];
    for (let x = Math.trunc((zx - 6) / 8); x <= Math.trunc((zx + 6) / 8); x++) {
        for (let z = Math.trunc((zz - 6) / 8); z <= Math.trunc((zz + 6) / 8); z++) {
            if (tutorial && (z === 49 || z === 149 || z === 147 || x === 50 || (x === 49 && z === 47))) continue;
            const files = squares.get((x << 8) + z);
            if (files) near.push([x * 64 - baseX, z * 64 - baseZ, ...files]);
        }
    }
    for (const [x, z, land] of near) {
        const data = mapFile(land);
        if (data) build.loadGround(data, baseX, baseZ, x, z);
    }
    for (const [x, z, , locs] of near) {
        const data = mapFile(locs);
        if (data) build.loadLocations(data, x, z, null, collision);
    }
    for (let l = 0; l < 4; l++) for (let x = 0; x < S; x++) for (let z = 0; z < S; z++) {
        const level = l - ((mapl[1][x][z] & 2) !== 0 ? 1 : 0);
        if ((mapl[l][x][z] & 1) !== 0 && level >= 0) collision[level].blockGround(x, z);
    }

    const routes: number[] = [];
    let found = 0;
    for (let i = 0; i < 100; i++) {
        const sent: number[] = [];
        const put = (v: number) => sent.push(v & 0xffff);
        const fake = {
            collision, minusedlevel: below(8) === 0 ? 1 : 0, dirMap: new Int32Array(S * S), distMap: new Int32Array(S * S), routeX: new Int32Array(4000), routeZ: new Int32Array(4000),
            out: { p1enc: put, p1: put, p2: put }, keyHeld: [], mapBuildBaseX: 0, mapBuildBaseZ: 0
        };
        const [x, z] = [1 + below(102), 1 + below(102)];
        const [dx, dz] = [Math.min(Math.max(x + below(41) - 20, 0), 103), Math.min(Math.max(z + below(41) - 20, 0), 103)];
        const kind = below(3), a = below(4), b = below(4), c = below(16), shape = below(10);
        const ok = kind === 0 ? tryMove.call(fake, x, z, dx, dz, a === 0, 0, 0, 0, 0, 0, 0)
            : kind === 1 ? tryMove.call(fake, x, z, dx, dz, false, a + 1, b + 1, 0, 0, c, 0)
            : tryMove.call(fake, x, z, dx, dz, false, 0, 0, a, shape + 1, 0, 0);
        if (ok) found++;
        routes.push(sent.length, ...sent);
    }
    out.push(`zone ${zx} ${zz} ${collision.map(c => crc(new Uint8Array(c.flags.buffer, c.flags.byteOffset, c.flags.byteLength))).join(' ')} ${found} ${crc(new Uint8Array(Uint16Array.from(routes).buffer))}`);
}
fs.writeFileSync(path.join(ROOT, 'crates/client/tests/golden.txt'), out.join('\n') + '\n');
console.log(`${out.length} records`);
