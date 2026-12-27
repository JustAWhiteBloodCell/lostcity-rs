// Every sound effect, played once and three times over.
import { Rng, jag, load, record, save } from './env.mts';

const r = new Rng(5);
Math.random = () => r.next() / 2 ** 32;
const JagFX = (await load('sound/JagFX')).default, Packet = (await load('io/Packet')).default;
JagFX.init(new Packet(jag('sounds').read('sounds.dat')));
for (let id = 0; id < 1000; id++) {
    if (!JagFX.synth[id]) continue;
    for (const loops of [0, 1, 3]) {
        const wave = JagFX.generate(id, loops);
        record(`sound/${id}/${loops}/${JagFX.delays[id]}`, wave.data.slice(44, wave.pos));
    }
}
save('sounds.txt');
