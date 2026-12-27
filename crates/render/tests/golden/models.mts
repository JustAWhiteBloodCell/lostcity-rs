// Models: decoding, lighting, animation, assembling, drawing and picking.
import { Pix2D, Pix3D, Rng, backdrop, cacheCount, canvas, record, save, shot } from './env.mts';
import { AnimFrame, ClientLocAnim, ClientNpc, ClientPlayer, ClientProj, IdkType, LocType, MapSpotAnim, Model, NpcType, ObjType, SeqType, SpotType, frameOf, move, player, randomSeq, textures, values } from './game.mts';

textures(false);

const MODELS = cacheCount(1);
for (let from = 0; from < MODELS; from += 100) {
    const all: number[] = [];
    for (let id = from; id < Math.min(from + 100, MODELS); id++) {
        const m = Model.load(id);
        m.calculateNormals(64, 768, -50, -10, -50, true);
        for (const v of values(m)) all.push(v);
    }
    record(`data/${from}`, all);
}

/** Draws a model a few times over one canvas, turned and near and far. */
function show(name: string, m: any, seed: number): void {
    const r = new Rng(seed);
    canvas(512, 334);
    backdrop();
    for (let i = 0; i < 5; i++) {
        const zoom = [2000, 900, 450, 1300, 250][i];
        m.objRender(i === 3 ? r.in(0, 2048) : 0, r.in(0, 2048), i === 4 ? r.in(0, 2048) : 0, r.in(0, 512), r.in(-zoom, zoom) >> 2, (r.in(-zoom, zoom) >> 2) + (m.minY >> 1), zoom);
    }
    shot(name);
}

for (const [mode, low, smooth, step] of [['high', false, false, 17], ['low', true, false, 101], ['smooth', false, true, 103]] as [string, boolean, boolean, number][]) {
    textures(low);
    Pix3D.lowDetail = !smooth;
    for (let id = 0; id < MODELS; id += step) {
        const m = Model.load(id);
        m.calculateNormals(64, 768, -50, -10, -50, true);
        show(`draw/${mode}/${id}`, m, id + 1);
    }
}
textures(false);
Pix3D.lowDetail = true;

for (let id = 0; id < ObjType.numDefinitions; id += 37) {
    const m = ObjType.list(id).getModelLit([1, 5, 30, 1000][id & 3]);
    if (m) show(`obj/${id}`, m, id + 1);
}

// Locs, still and in the first frames of their animation.
for (let id = 0; id < LocType.numDefinitions; id++) {
    const type = LocType.list(id);
    if (!type.model || (type.anim === -1 && id % 23) || id % 3) continue;
    const r = new Rng(id + 1);
    const shape = type.shape ? type.shape[r.in(0, type.shape.length)] : 10;
    const all: number[] = [];
    const frames = type.anim === -1 ? [-1, -1] : [...SeqType.list[type.anim].frames.slice(0, 3)];
    for (const frame of frames) {
        const heights = [0, 0, 0, 0].map(() => r.in(-300, 0));
        const m = type.getModel(shape, r.in(0, 8), ...heights, frame);
        if (!m) continue;
        if (!type.sharelight) for (const v of values(m)) all.push(v);
        all.push(m.objRaise, m.minY, ...m.pointY);
    }
    record(`loc/${id}`, all);
}

for (let id = 0; id < NpcType.numDefinitions; id += 9) {
    const r = new Rng(id + 1);
    const npc = new ClientNpc();
    npc.type = NpcType.list(id);
    if (!npc.type.model) continue;
    npc.readyanim = npc.type.readyanim;
    npc.walkanim = npc.type.walkanim;
    move(r, npc, r.in(0, 2) ? randomSeq(r, s => s.numFrames > 1) : -1);
    const m = npc.getTempModel();
    record(`npc/${id}/size`, [npc.height, m.minY, m.radius, m.minDepth, m.maxDepth, +m.useAABBMouseCheck]);
    show(`npc/${id}`, m, id + 1);
}

for (let id = 0; id < 150; id++) {
    const r = new Rng(id + 1);
    const p = player(r, id);
    const m = p.getTempModel();
    if (!m) { record(`player/${id}/size`, [-1]); continue; }
    record(`player/${id}/size`, [p.height, m.minY, m.radius, m.minDepth, m.maxDepth, +m.useAABBMouseCheck]);
    show(`player/${id}`, m, id + 1);
}

for (let id = 0; id < SpotType.numDefinitions; id += 5) {
    const r = new Rng(id + 1);
    const type = SpotType.list[id];
    const frame = type.seq ? r.in(0, type.seq.numFrames) : 0;
    const proj = new ClientProj(id, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    proj.pitch = r.in(0, 2048);
    proj.animFrame = frame;
    show(`proj/${id}`, proj.getTempModel(), id + 1);
    const spot = new MapSpotAnim(id, 0, 0, 0, 0, 0, 0);
    spot.animFrame = frame;
    show(`spot/${id}`, spot.getTempModel(), id + 1);
}

// In the world: around and behind the near plane, at the edges of the screen, and under the mouse.
Model.mouseCheck = true;
for (let n = 0; n < 120; n++) {
    const r = new Rng(n + 1);
    canvas(512, 334);
    if (n % 3 === 0) Pix2D.setClipping(0, 0, 400, 250);
    backdrop();
    Model.pickedCount = 0;
    Model.mouseX = r.in(0, 512);
    Model.mouseY = r.in(0, 334);
    const [pitch, yaw] = [r.in(128, 384), r.in(0, 2048)];
    for (let i = 0; i < 30; i++) {
        let m = Model.load(r.in(0, MODELS));
        m.calculateNormals(64, 768, -50, -10, -50, true);
        if (i % 5 === 4) m = ObjType.list(r.in(0, 500)).getModelLit(1);
        const far = n & 1 ? 150 : 1200;
        const at = [r.in(-far, far), r.in(-100, 800), r.in(-far, far)];
        m.worldRender(r.in(0, 4) * 512 + r.in(0, 2), Pix3D.sinTable[pitch], Pix3D.cosTable[pitch], Pix3D.sinTable[yaw], Pix3D.cosTable[yaw], ...at, i + 1);
    }
    shot(`world/${n}`);
    record(`world/${n}/picked`, [Model.pickedCount, ...Model.pickedEntityTypecode.subarray(0, Model.pickedCount)]);
}
save('models.txt');
