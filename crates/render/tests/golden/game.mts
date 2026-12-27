// The reference client with all configs, models, animations and textures loaded.
import { Client } from './client_stub.mts';
import { Pix3D, Rng, cacheCount, cacheFile, jag, load } from './env.mts';

export const LocType = (await load('config/LocType')).default;
export const NpcType = (await load('config/NpcType')).default;
export const ObjType = (await load('config/ObjType')).default;
export const IdkType = (await load('config/IdkType')).default;
export const SeqType = (await load('config/SeqType')).default;
export const SpotType = (await load('config/SpotType')).default;
export const FloType = (await load('config/FloType')).default;
export const VarBitType = (await load('config/VarBitType')).default;
export const Model = (await load('dash3d/Model')).default;
export const AnimFrame = (await load('dash3d/AnimFrame')).default;
export const ClientNpc = (await load('dash3d/ClientNpc')).default;
export const ClientPlayer = (await load('dash3d/ClientPlayer')).default;
export const ClientProj = (await load('dash3d/ClientProj')).default;
export const MapSpotAnim = (await load('dash3d/MapSpotAnim')).default;
export const ClientLocAnim = (await load('dash3d/ClientLocAnim')).default;
export const ClientObj = (await load('dash3d/ClientObj')).default;
export { Client };

const config = jag('config');
FloType.init(config);
SeqType.init(config);
LocType.init(config);
ObjType.init(config, true);
NpcType.init(config);
IdkType.init(config);
SpotType.init(config);
VarBitType.init(config);
ClientLocAnim.app = new Client();

Model.init(cacheCount(1), { requestModel: (id: number) => { throw new Error('model ' + id); } });
for (let id = 0; id < cacheCount(1); id++) Model.unpack(id, cacheFile(1, id));
AnimFrame.init(cacheCount(2) * 256);
for (let id = 0; id < cacheCount(2); id++) {
    const file = cacheFile(2, id);
    if (file) AnimFrame.unpack(file);
}

export function textures(lowMem: boolean): void {
    Pix3D.lowMem = lowMem;
    Pix3D.clearTexels();
    Pix3D.unpackTextures(jag('textures'));
    Pix3D.initPool(20);
    Pix3D.initColourTable(0.8);
}

// Set for good as soon as a player has been drawn, which in the client is always.
Model.tempModel.useAABBMouseCheck = true;

/** Everything about a model that later drawing depends on. */
export function values(m: any): number[] {
    const out = [m.numPoints, m.numFaces, m.numT, m.minY, m.maxY, m.radius, m.minDepth, m.maxDepth];
    for (const a of [m.pointX, m.pointY, m.pointZ]) for (let i = 0; i < m.numPoints; i++) out.push(a[i]);
    for (let f = 0; f < m.numFaces; f++) {
        const type = m.faceRenderType?.[f] ?? 0;
        out.push(m.faceVertexA[f], m.faceVertexB[f], m.faceVertexC[f], type, m.facePriority?.[f] ?? m.priority, m.faceAlpha?.[f] ?? 0, m.faceColourA[f]);
        if ((type & 1) === 0) out.push(m.faceColourB[f], m.faceColourC[f]);
        if ((type & 2) !== 0) out.push(m.faceColour[f]);
    }
    for (let i = 0; i < m.numT; i++) out.push(m.faceTextureP[i], m.faceTextureM[i], m.faceTextureN[i]);
    return out;
}

export function randomSeq(r: Rng, wanted: (seq: any) => boolean): number {
    for (;;) {
        const id = r.in(0, SeqType.numDefinitions);
        if (wanted(SeqType.list[id])) return id;
    }
}
export const frameOf = (r: Rng, seq: number) => (seq === -1 ? 0 : r.in(0, SeqType.list[seq].numFrames));

export function move(r: Rng, e: any, anim: number): void {
    e.secondaryAnim = [e.readyanim, e.walkanim][r.in(0, 2)];
    e.secondaryAnimFrame = frameOf(r, e.secondaryAnim);
    e.primaryAnim = anim;
    e.primaryAnimFrame = frameOf(r, anim);
    e.primaryAnimDelay = r.in(0, 5) === 0 ? 1 : 0;
    e.spotanimId = -1;
    if (r.in(0, 3) === 0) {
        e.spotanimId = r.in(0, SpotType.numDefinitions);
        const seq = SpotType.list[e.spotanimId].seq;
        e.spotanimFrame = seq ? r.in(0, seq.numFrames) : 0;
        e.spotanimHeight = r.in(0, 200);
    }
}

const wearable = [...Array(ObjType.numDefinitions).keys()].filter(id => ObjType.list(id).manwear !== -1);

/** A player in random clothes, doing something. */
export function player(r: Rng, id: number): any {
    const p = new ClientPlayer();
    p.ready = true;
    p.baseId = BigInt(id + 1) << 40n;
    p.gender = id & 1;
    for (let slot = 0; slot < 12; slot++) {
        const kind = r.in(0, 3);
        if (kind === 1) p.appearance[slot] = 256 + r.in(0, IdkType.numDefinitions);
        if (kind === 2) p.appearance[slot] = 512 + wearable[r.in(0, wearable.length)];
    }
    for (let part = 0; part < 5; part++) p.colour[part] = r.in(0, ClientPlayer.recol1d[part].length);
    p.readyanim = 808;
    p.walkanim = 819;
    const kind = r.in(0, 4);
    move(r, p, kind === 0 ? -1 : randomSeq(r, s => s.numFrames > 1 && (kind !== 1 || s.walkmerge) && (kind !== 2 || s.replaceheldright >= 0)));
    if (id % 10 === 9) p.transmog = NpcType.list(r.in(0, 100));
    if (id % 10 === 8) p.lowMemory = true;
    return p;
}
