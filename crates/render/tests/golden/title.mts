// The fires of the title screen, with every random number known.
import { Rng, jag, load, record, save } from './env.mts';

const stub = (await import('./client_stub.mts')).Client;
const TitleFlames = (await load('client/TitleFlames')).default;
const Pix8 = (await load('graphics/Pix8')).default;
const title = jag('title');
const runes = Array.from({ length: 12 }, (_, i) => Pix8.depack(title, 'runes', i));
// With this seed the fire turns green and blue once.
const r = new Rng(Number(process.env.SEED ?? 19));
Math.random = () => r.next() / 2 ** 32;
const side = (n: number): any => ({ data: Int32Array.from({ length: 128 * 265 }, (_, i) => Math.imul(i + n, 0x9e3779b1) & 0xffffff), draw() {} });
const [left, right] = [side(0), side(7)];
const flames: any = new TitleFlames(runes);
flames.setupFire(left, right);
flames.active = true;
const odd = [0, 0];
for (let i = 1; i <= 700; i++) {
    stub.loopCycle = i * 2;
    flames.renderFlames();
    if (TitleFlames.flameGradientCycle0 > 0) odd[0]++;
    if (TitleFlames.flameGradientCycle1 > 0) odd[1]++;
    if (i % 25 === 0) for (const [name, s] of [['left', left], ['right', right]]) record(`flames/${name}/${i}`, s.data.map((p: number) => p & 0xffffff));
}
console.log(odd.join(' '));
if (!process.env.SEED) save('title.txt');
