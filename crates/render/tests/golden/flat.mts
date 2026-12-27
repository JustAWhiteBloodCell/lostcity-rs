// 2D primitives, sprites, text and single triangles.
import { Pix2D, Pix3D, Rng, backdrop, canvas, jag, load, record, save, shot } from './env.mts';

const Pix8 = (await load('graphics/Pix8')).default;
const Pix32 = (await load('graphics/Pix32')).default;
const PixFont = (await load('graphics/PixFont')).default;

const [title, media, textures] = [jag('title'), jag('media'), jag('textures')];
const CLIPS = [[0, 0, 512, 334], [37, 21, 300, 211]];

function clipped(name: string, draw: () => void): void {
    CLIPS.forEach((c, i) => {
        canvas(512, 334);
        backdrop();
        Pix2D.setClipping(...c);
        draw();
        shot(`${name}/clip${i}`);
    });
}

clipped('2d/rects', () => {
    const r = new Rng(1);
    for (let i = 0; i < 300; i++) {
        const [x, y, w, h, rgb, a] = [r.in(-60, 520), r.in(-60, 340), r.in(1, 90), r.in(1, 90), r.in(0, 1 << 24), r.in(0, 257)];
        switch (i % 8) {
            case 0: Pix2D.fillRect(x, y, w, h, rgb); break;
            case 1: Pix2D.fillRectTrans(x, y, w, h, rgb, a); break;
            case 2: Pix2D.drawRect(x, y, w, h, rgb); break;
            case 3: Pix2D.drawRectTrans(x, y, w, h, rgb, a); break;
            case 4: Pix2D.hline(x, y, w, rgb); break;
            case 5: Pix2D.vline(x, y, h, rgb); break;
            case 6: Pix2D.hlineTrans(x, y, w, rgb, a); break;
            case 7: Pix2D.vlineTrans(x, y, h, rgb, a); break;
        }
    }
});

const SPRITES: [string, number][] = [['mapback', 0], ['compass', 0], ['invback', 0], ['cross', 0], ['cross', 3], ['cross', 7], ['headicons', 0], ['headicons', 2], ['mapscene', 0], ['mapscene', 5], ['mapfunction', 0], ['mapfunction', 9], ['hitmarks', 1], ['sideicons', 3], ['scrollbar', 0], ['mod_icons', 1]];
for (const [name, n] of SPRITES) {
    clipped(`sprite/${name}${n}`, () => {
        const r = new Rng(n + 7);
        const a = Pix8.depack(media, name, n);
        const b = Pix32.depack(media, name, n);
        for (let i = 0; i < 24; i++) {
            const [x, y, alpha] = [r.in(-40, 512), r.in(-40, 334), r.in(0, 257)];
            switch (i % 4) {
                case 0: a.plotSprite(x, y); break;
                case 1: b.plotSprite(x, y); break;
                case 2: b.transPlotSprite(x, y, alpha); break;
                case 3: b.quickPlotSprite(x, y); break;
            }
        }
        a.rgbAdjust(40, -30, 90); b.rgbAdjust(-50, 60, 10);
        a.plotSprite(60, 40); b.plotSprite(140, 40);
        a.hflip(); b.hflip();
        a.plotSprite(60, 100); b.plotSprite(140, 100);
        a.vflip(); b.vflip();
        a.plotSprite(60, 160); b.plotSprite(140, 160);
        a.trim(); b.trim();
        a.plotSprite(220, 40); b.plotSprite(220, 100);
        a.halveSize();
        a.plotSprite(220, 160);
    });
}

canvas(512, 334);
backdrop();
{
    const compass = Pix32.depack(media, 'compass', 0);
    const lines = Int32Array.from({ length: 33 }, (_, i) => Math.abs(i - 16) >> 1);
    const widths = lines.map(l => 33 - 2 * l);
    for (let i = 0; i < 40; i++) {
        const [x, y] = [(i % 10) * 50, ((i / 10) | 0) * 80];
        compass.rotatePlotSprite(x, y, 33, 33, 25, 25, i * 0.37, 100 + i * 9);
        compass.scanlineRotatePlotSprite(x, y + 38, 33, 33, 25, 25, i * 51, 100 + i * 9, lines, widths);
    }
    const mask = new Pix8(512, 334, new Int32Array(2));
    for (let i = 0; i < mask.data.length; i++) mask.data[i] = (i % 7) & 1;
    Pix32.depack(media, 'headicons', 1).scanlinePlotSprite(mask, 300, 200);
    Pix32.depack(media, 'headicons', 1).scanlinePlotSprite(mask, -5, 320);
}
shot('sprite/rotated');

const TEXTS = ['The quick brown fox jumps over 13 lazy dogs!', '@red@Red @gre@green@str@ struck @or2@orange', 'No @end tag @@@ here @x@', 'Caf\u00e9 \u00a350, 100% [ok] {no} ~`^|\\'];
for (const [name, quill] of [['p11_full', false], ['p12_full', false], ['b12_full', false], ['q8_full', true]] as [string, boolean][]) {
    const font = PixFont.depack(title, name, quill);
    record(`font/${name}/metrics`, [font.height, ...TEXTS.map(t => font.stringWid(t)), ...TEXTS.map(t => font.stringWidTag(t)), ...font.charAdvance]);
    clipped(`font/${name}`, () => {
        TEXTS.forEach((t, i) => {
            const y = 20 + i * 80;
            font.drawString(t, -10, y, 0xffcc00);
            font.centreString(t, 256, y + 10, 0x00ccff);
            font.drawStringTag(t, 20, y + 20, 0xffffff, i % 2 === 0);
            font.centreStringTag(t, 250, y + 30, 0x808080, i % 2 === 1);
            font.drawStringAntiMacro(t, 30, y + 40, 0xff8800, i % 2 === 0, 1234 + i);
            font.centreStringWave(t, 256, y + 50, 0xff00ff, 17 + i);
            font.centreStringWave2(t, 256, y + 60, 0xffff00, 29 + i);
            font.centreStringWave3(t, 256, y + 70, 0x00ffff, 31 + i, i * 25);
            font.drawStringRight(t, 511, y + 75, 0x33ff66);
        });
    });
}

record('table/sin', Pix3D.sinTable);
record('table/cos', Pix3D.cosTable);
for (const lowMem of [false, true]) {
    Pix3D.lowMem = lowMem;
    Pix3D.unpackTextures(textures);
    for (const brightness of [0.9, 0.8, 0.7, 0.6]) {
        Pix3D.clearTexels();
        Pix3D.initPool(50);
        Pix3D.initColourTable(brightness);
        if (!lowMem) record(`table/colours${brightness}`, Pix3D.colourTable);
        for (let id = 0; id < 50; id++) {
            if (Pix3D.textures[id]) record(`table/texture${id}-${brightness}-${lowMem ? 'low' : 'high'}`, (Pix3D as any).getTexels(id).subarray(0, lowMem ? 16384 : 65536));
        }
    }
}

// Triangles in every size class: small ones, screen-sized ones, and ones reaching far outside.
const RANGES = [[[0, 512], [0, 334], 24], [[-80, 600], [-80, 420], 700], [[-3000, 3000], [-3000, 3000], 6000], [[0, 511], [-40, 380], 200]] as [number[], number[], number][];
for (const lowMem of [false, true]) {
    Pix3D.lowMem = lowMem;
    Pix3D.clearTexels();
    Pix3D.unpackTextures(textures);
    Pix3D.initPool(20);
    Pix3D.initColourTable(0.8);
    for (const kind of ['flat', 'gouraud', 'smooth', 'textured']) {
        if (lowMem && kind !== 'textured') continue;
        for (let range = 0; range < RANGES.length; range++) {
            for (const trans of kind === 'textured' ? [0] : [0, 100, 255]) {
                canvas(512, 334);
                backdrop();
                const [xs, ys, size] = RANGES[range];
                const r = new Rng(range * 10 + trans + 3);
                Pix3D.lowDetail = kind !== 'smooth';
                Pix3D.trans = trans;
                for (let i = 0; i < 400; i++) {
                    const [ox, oy] = [r.in(xs[0], xs[1]), r.in(ys[0], ys[1])];
                    const x = [0, 0, 0].map(() => ox + r.in(-size, size + 1));
                    const y = [0, 0, 0].map(() => oy + r.in(-size, size + 1));
                    if (i % 9 === 0) y[1] = y[0];
                    if (i % 11 === 0) y[2] = y[1];
                    if (i % 13 === 0) x[2] = x[0];
                    const c = [r.in(0, 65536), r.in(0, 65536), r.in(0, 65536)];
                    const p = [0, 0, 0, 0, 0, 0, 0, 0, 0].map((_, k) => (k % 3 === 2 ? r.in(50, 3000) : r.in(-1500, 1500)));
                    const texture = r.in(0, 50);
                    Pix3D.hclip = x.some(v => v < 0 || v > Pix2D.sizeX);
                    if (kind === 'flat') Pix3D.flatTriangle(...x, ...y, Pix3D.colourTable[c[0]]);
                    else if (kind === 'textured') Pix3D.textureTriangle(...x, ...y, ...c.map(v => v & 0x7f), p[0], p[1], p[2], p[3], p[6], p[4], p[7], p[5], p[8], texture);
                    else Pix3D.gouraudTriangle(...x, ...y, ...c);
                }
                shot(`triangle/${kind}${lowMem ? '-low' : ''}/${range}/${trans}`);
            }
        }
    }
    Pix3D.lowDetail = true;
    Pix3D.trans = 0;
}
save('flat.txt');
