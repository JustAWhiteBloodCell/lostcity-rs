// Models in interfaces, through the reference's own IfType.
import { Pix2D, Pix3D, Rng, backdrop, cacheCount, canvas, load, record, save, shot } from './env.mts';
import { ClientPlayer, IdkType, Model, NpcType, ObjType, SeqType, textures, values } from './game.mts';

const IfType = (await load('config/IfType')).default;
textures(false);
const talking = [...Array(NpcType.numDefinitions).keys()].filter(id => NpcType.list(id).head);

/** The CC_DESIGN_PREVIEW case of Client.clientComponent. */
function design(parts: number[], colours: number[], ready: number): any {
    const models: any[] = [];
    for (const kit of parts) if (kit >= 0) models.push(IdkType.list[kit].getModelNoCheck());
    const model = Model.combineForAnim(models, models.length);
    for (let part = 0; part < 5; part++) {
        if (colours[part] === 0) continue;
        model.recolour(ClientPlayer.recol1d[part][0], ClientPlayer.recol1d[part][colours[part]]);
        if (part === 1) model.recolour(ClientPlayer.recol2d[0], ClientPlayer.recol2d[colours[part]]);
    }
    model.prepareAnim();
    model.animate(SeqType.list[ready].frames[0]);
    model.calculateNormals(64, 850, -30, -50, -30, true);
    return model;
}

for (let n = 0; n < 500; n++) {
    const r = new Rng(n + 1);
    const com = new IfType();
    IfType.modelCache.clear();
    let player: any = null;
    com.model1Id = 0;
    if (n % 5 === 0) {
        com.model1Type = 1;
        com.model1Id = r.in(0, cacheCount(1));
    } else if (n % 5 === 1) {
        com.model1Type = 2;
        com.model1Id = talking[r.in(0, talking.length)];
    } else if (n % 5 === 2) {
        com.model1Type = 3;
        player = new ClientPlayer();
        player.ready = true;
        player.gender = ((n / 5) | 0) & 1;
        for (let slot = 0; slot < 12; slot++) {
            const kind = r.in(0, 3);
            if (kind === 1) player.appearance[slot] = 256 + r.in(0, IdkType.numDefinitions);
            if (kind === 2) player.appearance[slot] = 512 + r.in(0, ObjType.numDefinitions);
        }
        for (let part = 0; part < 5; part++) player.colour[part] = r.in(0, ClientPlayer.recol1d[part].length);
    } else if (n % 5 === 3) {
        com.model1Type = 4;
        com.model1Id = r.in(0, ObjType.numDefinitions);
    } else {
        com.model1Type = 5;
        const parts = [0, 0, 0, 0, 0, 0, 0].map(() => r.in(-1, IdkType.numDefinitions));
        const colours = [0, 1, 2, 3, 4].map(part => r.in(0, ClientPlayer.recol1d[part].length));
        IfType.cacheModel(design(parts, colours, 808), 5, 0);
    }
    let [primary, secondary] = [-1, -1];
    if (n % 5 !== 4 && r.in(0, 3) !== 0) {
        let seq: any;
        do seq = SeqType.list[r.in(0, SeqType.numDefinitions)];
        while (!(seq.numFrames > 1 && (n % 10 < 5 || seq.iframes.some((f: number) => f !== -1))));
        const frame = r.in(0, seq.numFrames);
        [primary, secondary] = [seq.frames[frame], seq.iframes[frame]];
    }
    const m = com.getTempModel(primary, secondary, false, player);
    record(`figure/${n}/data`, values(m));
    canvas(512, 334);
    backdrop();
    Pix2D.setClipping(r.in(0, 100), r.in(0, 100), r.in(300, 512), r.in(200, 334));
    Pix3D.originX = r.in(50, 450);
    Pix3D.originY = r.in(50, 300);
    const [pitch, yaw, zoom] = [r.in(0, 2048), r.in(0, 2048), r.in(300, 1500)];
    m.objRender(0, yaw, 0, pitch, 0, (Pix3D.sinTable[pitch] * zoom) >> 16, (Pix3D.cosTable[pitch] * zoom) >> 16);
    shot(`figure/${n}`);
}
save('figures.txt');
