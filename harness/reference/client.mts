// Runs the original client without a browser: logs in to the private world, follows the same steps
// as `lc shot`, and saves its screen. See harness/reference.sh.
import fs from 'node:fs';
import module from 'node:module';
import path from 'node:path';
import zlib from 'node:zlib';
import { pathToFileURL } from 'node:url';
import { png } from './png.mts';

const ROOT = path.resolve(import.meta.dirname, '../..');
const SRC = path.join(ROOT, '.harness/client-ts/src');
const PACK = path.join(ROOT, '.harness/engine/data/pack');
const WORLD = process.env.WORLD ?? '127.0.0.1:18888';
const [WIDTH, HEIGHT] = [765, 503];
const [name, ...steps] = process.argv.slice(2);
const g = globalThis as any;

// The client varies some colours and positions at random; this is the middle of every range.
Math.random = () => 0.5;
process.env.LOGIN_RSAE = '58778699976184461502525193738213253649000149147835990136706041084440742975821';
process.env.LOGIN_RSAN = '7162900525229798032761816791230527296329313291232324290237849263501208207972894053929065636522363163621000728841182238772712427862772219676577293600221789';

// A canvas that remembers what the game puts on it, and ignores the rest.
const screen = new Uint32Array(WIDTH * HEIGHT);
class Picture {
    data: Uint8ClampedArray;
    constructor(public width: number, public height: number) {
        this.data = new Uint8ClampedArray(width * height * 4);
    }
}
const drawing: any = new Proxy({
    createImageData: (w: number, h: number) => new Picture(w, h),
    measureText: () => ({ width: 0 }),
    putImageData(image: Picture, left: number, top: number) {
        const from = new Uint32Array(image.data.buffer);
        for (let y = Math.max(0, -top); y < Math.min(image.height, HEIGHT - top); y++)
            for (let x = Math.max(0, -left); x < Math.min(image.width, WIDTH - left); x++) screen[(y + top) * WIDTH + x + left] = from[y * image.width + x];
    }
}, { get: (t: any, k) => t[k] ?? (() => {}), set: () => true });
const element = () => ({ width: WIDTH, height: HEIGHT, style: {}, getContext: () => drawing, addEventListener() {}, removeEventListener() {}, appendChild() {} });
const canvas = element();
g.document = { getElementById: () => canvas, createElement: element, body: element() };
g.window = { location: { search: '', host: WORLD, protocol: 'http:', hostname: '127.0.0.1' }, performance, addEventListener() {}, removeEventListener() {} };
const get = g.fetch;
g.fetch = (url: string) => get(new URL(url, `http://${WORLD}`));

// On-demand files come straight from the world's own store.
const dat = fs.readFileSync(path.join(PACK, 'main_file_cache.dat'));
const indexes = [1, 2, 3, 4].map(i => fs.readFileSync(path.join(PACK, `main_file_cache.idx${i}`)));
function stored(archive: number, file: number): ArrayBuffer | null {
    const at = file * 6, index = indexes[archive];
    if (at + 6 > index.length) return null;
    const size = index.readUIntBE(at, 3);
    let sector = index.readUIntBE(at + 3, 3);
    if (!size || !sector) return null;
    const out = new Uint8Array(size);
    for (let have = 0; have < size; have += 512) {
        out.set(dat.subarray(sector * 520 + 8, sector * 520 + 8 + Math.min(512, size - have)), have);
        sector = dat.readUIntBE(sector * 520 + 4, 3);
    }
    return out.buffer;
}
g.Worker = class {
    onmessage: any;
    terminate() {}
    postMessage(m: any) {
        const reply = (data: any) => setImmediate(() => this.onmessage({ data }));
        if (m.type === 'request') reply({ type: 'completed', archive: m.archive, file: m.file, urgent: true, data: stored(m.archive, m.file) });
        else if (m.id !== undefined) reply({ type: 'ack', id: m.id });
    }
};

// Sound and on-screen keyboards play no part here, and pictures are decoded without a browser.
const stubs: [RegExp, string][] = [
    [/3rdparty\/audio/, 'export const playWave = async () => {}, setWaveVolume = () => {};'],
    [/3rdparty\/tinymidipcm/, 'export const stopMidi = () => {}, setMidiVolume = () => {}, playMidi = () => {};'],
    [/^fflate$/, `import zlib from 'node:zlib'; export const gunzipSync = d => new Uint8Array(zlib.gunzipSync(d));`],
    [/client\/MobileKeyboard/, 'export default { show() {}, hide() {}, draw() {}, isWithinCanvasKeyboard: () => false, isDisplayed: () => false };'],
    [/graphics\/Jpeg/, `import module from 'node:module';
        const jpeg = module.createRequire(${JSON.stringify(path.join(ROOT, '.harness/engine/'))})('jpeg-js');
        export const decodeJpeg = async d => { const i = jpeg.decode(d); return { width: i.width, height: i.height, data: new Uint8ClampedArray(i.data) }; };`]
];
(module as any).registerHooks({
    resolve(specifier: string, context: any, next: any) {
        const stub = stubs.find(s => s[0].test(specifier));
        return stub ? { url: 'data:text/javascript,' + encodeURIComponent(stub[1]), shortCircuit: true } : next(specifier, context);
    }
});

const load = async (file: string): Promise<any> => await import(pathToFileURL(path.join(SRC, file + '.ts')).href);
const { Client } = await load('client/Client');
const { ClientProt } = await load('io/ClientProt');
// Even the middle of the tint for the map's sprites changes black a little.
for (const file of ['Pix8', 'Pix32']) (await load(`graphics/${file}`)).default.prototype.rgbAdjust = () => {};
const sleep = (ms: number) => new Promise(r => setTimeout(r, ms));
async function until(what: string, seconds: number, done: () => boolean) {
    for (const end = Date.now() + seconds * 1000; !done(); await sleep(20)) {
        if (client.errorLoading || Date.now() > end) {
            console.error(`${what}: did not happen. ${client.errorMessage ?? ''} ${client.loginMes1} ${client.loginMes2}`);
            process.exit(1);
        }
    }
}

const client = new Client(10, false, true);
// The symbols on the map are moved a few tiles at random, unless the numbers fit no direction.
// The first four numbers colour its walls.
const build = client.minimapBuildBuffer;
client.minimapBuildBuffer = (level: number) => {
    const random = Math.random;
    let calls = 0;
    Math.random = () => (calls++ < 4 ? 0.5 : 1);
    build.call(client, level);
    Math.random = random;
};
await until('loading', 40, () => client.b12 && client.minimapMaskLineLengths[150] > 0 && client.redstone1 && client.compassMaskLineLengths[16] > 0);
await sleep(200);
if (name === '-') {
    // Nobody logs in: the title screen, with its fires out.
    client.titleFlames.close();
    client.titleFlames = null;
    for (const step of steps) {
        const [verb, ...words] = step.split(' ');
        if (verb === 'click') {
            client.mouseDown(Number(words[0]), Number(words[1]), { button: 0 });
            await sleep(100);
            client.mouseUp(Number(words[0]), Number(words[1]), { button: 0 });
        } else if (verb === 'type') {
            for (const c of words.join(' ') + '\n') {
                client.keyQueue[client.keyQueueWritePos] = c.charCodeAt(0);
                client.keyQueueWritePos = (client.keyQueueWritePos + 1) & 0x7f;
            }
        } else if (verb === 'shot') {
            const [left, right] = [client.areaTitle0, client.areaTitle1];
            await client.loadTitleBackground();
            left.draw(0, 0);
            right.draw(637, 0);
            client.redrawFrame = true;
            Client.loopCycle = 0;
            await client.titleScreenDraw();
            fs.writeFileSync(words[0], png(WIDTH, HEIGHT, Uint32Array.from(screen, p => ((p & 0xff) << 16) | (p & 0xff00) | ((p >> 16) & 0xff))));
        } else throw new Error(`unknown step ${step}`);
        await sleep(150);
    }
    process.exit(0);
}
await client.login(name, 'harness', false);
await until('login', 15, () => client.ingame && client.sceneState === 2 && client.localPlayer?.name);

// Against bots, the original slowly moves these around. Here they stay where the step `drift` puts them.
let drift = [0, 0, 0, 0, 0];
const hold = () => ['macroCameraX', 'macroCameraZ', 'macroCameraAngle', 'macroMinimapAngle', 'macroMinimapZoom'].forEach((k, i) => (client[k] = drift[i]));
for (const step of steps) {
    const [verb, ...words] = step.split(' ');
    const rest = words.join(' ');
    hold();
    if (verb === 'wait') await sleep(600 * Number(rest));
    else if (verb === 'drift') {
        drift = words.map(Number);
        hold();
    } else if (verb === 'tab') {
        client.activeIcon = Number(rest);
        client.redrawSide = client.redrawIcons = true;
    } else if (verb === 'close') client.closeModal();
    else if (['do', 'say', 'type'].includes(verb)) {
        for (const c of (verb === 'do' ? '::' : '') + rest + '\n') {
            client.keyQueue[client.keyQueueWritePos] = c.charCodeAt(0);
            client.keyQueueWritePos = (client.keyQueueWritePos + 1) & 0x7f;
        }
        await sleep(100);
    } else if (['move', 'click', 'drag', 'menu'].includes(verb)) {
        const [x, y, toX, toY] = words.map(Number);
        const event = { button: verb === 'menu' ? 2 : 0 };
        [client.mouseX, client.mouseY] = [x, y];
        await sleep(100);
        if (verb !== 'move') {
            client.mouseDown(x, y, event);
            await sleep(150);
            if (verb === 'drag') {
                [client.mouseX, client.mouseY] = [toX, toY];
                await sleep(100);
            }
            client.mouseUp(client.mouseX, client.mouseY, event);
            await sleep(100);
        }
    } else if (verb === 'shot') {
        [client.orbitCameraX, client.orbitCameraZ] = [client.localPlayer.x + drift[0], client.localPlayer.z + drift[1]];
        client.redrawFrame = true;
        await sleep(100);
        const pixels = Uint32Array.from(screen, p => ((p & 0xff) << 16) | (p & 0xff00) | ((p >> 16) & 0xff));
        fs.writeFileSync(rest, png(WIDTH, HEIGHT, pixels));
    } else if (verb === 'interfaces') {
        // One checksum per interface, drawn as if it were open in the game area. Models arrive in the
        // background, so each round draws everything again until none is missing.
        const Pix2D = (await load('graphics/Pix2D')).default, IfType = (await load('config/IfType')).default;
        const roots = IfType.list.filter((c: any) => c && c.layerId === c.id && c.children?.length);
        let lines: string[] = [], last: string;
        do {
            last = lines.join('');
            lines = roots.map((c: any) => {
                client.areaGame.setPixels();
                Pix2D.cls();
                client.drawInterface(c, 0, 0, 0);
                return `${c.id} ${zlib.crc32(new Uint8Array(client.areaGame.data.buffer)).toString(16).padStart(8, '0')}\n`;
            });
            await sleep(1000);
        } while (lines.join('') !== last || client.onDemand.remaining() > 0);
        fs.writeFileSync(rest, last);
    } else if (verb === 'interface') {
        const IfType = (await load('config/IfType')).default, Pix2D = (await load('graphics/Pix2D')).default;
        let pixels = new Uint32Array();
        for (let i = 0; i < 4; i++) {
            client.areaGame.setPixels();
            Pix2D.cls();
            client.drawInterface(IfType.list[Number(words[0])], 0, 0, 0);
            // The game goes on drawing into the same area.
            pixels = Uint32Array.from(client.areaGame.data);
            await sleep(500);
        }
        fs.writeFileSync(words[1], png(512, 334, pixels));
    } else throw new Error(`unknown step ${step}`);
}
// Otherwise the character stays in the world for a minute, and cannot log in elsewhere.
const IfTypes = (await load('config/IfType')).default.list;
client.out.p1enc(ClientProt.IF_BUTTON);
client.out.p2(IfTypes.find((c: any) => c?.clientCode === 205).id);
await until('logout', 15, () => !client.ingame);
process.exit(0);
