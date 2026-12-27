// The filter for bad language, on made-up lines full of what it looks for. The same generator is in
// `words.rs` of lc-cache.
import fs from 'node:fs';
import path from 'node:path';
import { ROOT, Rng, load, record, save } from './env.mts';

const WordFilter: any = (await load('wordfilter/WordFilter')).default, JagFile = (await load('io/JagFile')).default;
WordFilter.unpack(new JagFile(new Uint8Array(fs.readFileSync(path.join(ROOT, '.harness/engine/data/raw/wordenc')))));
const PLAIN = ['hello', 'cook', "cook's", 'Lumbridge', 'noobs', 'sheet', 'selling', 'lobsters', '10.2.0', 'class', 'http'];
const JOINTS = ['', '', ' ', ' ', '.', '@', '/', ' dot ', ' (a) ', ' slash ', ', ', '-', '\\', "'"];
const SIGNS = [...' .,/\\@()[]{}<>|!:;$^*+#013456789vxjqzypiolaesu\'"-_£€é\n\t'];
const r = new Rng(289);
const one = (from: any): any => from[r.in(0, from.length)];
const word = (from: any): string => String.fromCharCode(...one(from));
for (let i = 0; i < 400; i++) {
    const codes: number[] = [];
    for (let n = 0; n < 50; n++) {
        let text = '';
        for (let left = r.in(1, 7); left > 0; left--) {
            const kind = r.in(0, 6);
            if (kind === 0) text += word(WordFilter.badWords);
            else if (kind === 1) text += word(WordFilter.domains);
            else if (kind === 2) text += word(WordFilter.tlds);
            else if (kind === 3) text += r.in(0, 300);
            else if (kind === 4) text += one(PLAIN);
            else text += one(SIGNS) + one(SIGNS);
            text += one(JOINTS);
        }
        text = [...text].map((c) => (r.in(0, 12) === 0 ? one(SIGNS) : r.in(0, 8) === 0 ? c.toUpperCase() : c)).join('');
        for (const c of WordFilter.filter(text) + '\n') codes.push(c.charCodeAt(0));
    }
    record(`words/${i}`, codes);
}
save('words.txt');
