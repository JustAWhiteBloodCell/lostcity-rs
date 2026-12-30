// Runs scripts that need no world on the original's interpreter: scripts.mts OUT
import fs from 'node:fs';
import '#/engine/entity/NetworkPlayer.js';
import World from '#/engine/World.js';
import ScriptRunner from '#/engine/script/ScriptRunner.js';
import ScriptProvider from '#/engine/script/ScriptProvider.js';
import ScriptFile from '#/engine/script/ScriptFile.js';
import { ScriptOpcodeMap } from '#/engine/script/ScriptOpcode.js';
import { below, pick } from './random.mts';

void World;
const files = 'ParamType ObjType LocType NpcType EnumType StructType MesanimType DbTableType DbRowType FontType InvType SeqType'.split(' ');
for (const name of files) {
    const type = (await import(`#/cache/config/${name}.js`)).default;
    type.load('data/pack', true);
}
(await import('#/cache/config/DbTableIndex.js')).default.init();
ScriptProvider.load('data/pack');

const op = (name: string) => ScriptOpcodeMap.get(name)!;
const barred = new Set(['RANDOM', 'RANDOMINC', 'DATE_MINUTES', 'DATE_RUNEDAY', 'TEXT_GENDER', 'PUSH_VARP', 'POP_VARP', 'PUSH_VARBIT', 'POP_VARBIT', 'PUSH_VARN', 'POP_VARN', 'PUSH_VARS', 'POP_VARS', 'GOSUB', 'JUMP'].map(op));
const plain = (o: number) => !barred.has(o) && (o < 100 || (o >= 4000 && o < 4300) || (o >= 4400 && o < 4800) || (o >= 7500 && o < 7600) || o === op('ERROR'));

const all: ScriptFile[] = [];
for (let id = 0; id < 20000; id++) {
    const script = ScriptProvider.get(id);
    if (script) all.push(script);
}
// Leave out whatever uses the world, then whatever calls that, until nothing changes.
const pure = new Set(all.filter(s => s.opcodes.every(plain)).map(s => s.id));
for (let before = -1; before !== pure.size; ) {
    before = pure.size;
    for (const id of [...pure]) {
        const s = ScriptProvider.get(id)!;
        const calls = [...s.opcodes].flatMap((o, i) => (o === op('GOSUB_WITH_PARAMS') || o === op('JUMP_WITH_PARAMS') ? [s.intOperands[i]] : []));
        if (calls.some(c => !pure.has(c))) pure.delete(id);
    }
}

const out: string[] = [];
console.error = () => {};
const log = console.log;
console.log = () => {};
function run(script: ScriptFile, args: (number | string)[], what: unknown) {
    const state = ScriptRunner.init(script, null, null, args);
    const status = ScriptRunner.execute(state);
    const done = status === 1;
    const ints = done ? state.intStack.slice(0, state.isp).map(v => (v ?? 0) | 0) : [];
    const strs = done ? state.stringStack.slice(0, state.ssp).map(v => v ?? '') : [];
    out.push(JSON.stringify([what, args, status, state.opcount, ints, strs]));
}
const EDGES = [0, 1, -1, 2, 3, 7, 10, 31, 32, 99, 100, 255, 1000, 65535, 2147483647, -2147483648];
const number = () => pick([() => pick(EDGES), () => below(20), () => below(5000), () => below(4294967296) | 0])();
const TEXT = ['', 'a', 'Cook', "What's wrong?", 'one two three four five six seven eight nine ten eleven twelve', '<p,happy>Hello there, how are you today my good friend?|Fine!', '@red@Red text that goes on for quite a while and must be split', 'b', 'abc'];

for (const id of pure) {
    const script = ScriptProvider.get(id)!;
    for (let i = 0; i < 6; i++) {
        run(script, script.info.parameterTypes.map(t => (t === 115 ? pick(TEXT) : number())), id);
    }
}
const scripts = out.length;

// Every command by itself, even those that content does not use.
function program(steps: [string, number | string][]) {
    const script = new ScriptFile(-1);
    const code: [number, number][] = [];
    for (const [name, operand] of [...steps, ['RETURN', 0] as [string, number]]) {
        code.push([op(name), typeof operand === 'string' ? script.stringOperands.push(operand) - 1 : operand]);
    }
    script.opcodes = Uint16Array.from(code, c => c[0]);
    script.intOperands = Int32Array.from(code, c => c[1]);
    run(script, [], { code, texts: script.stringOperands });
}
const int = (v = number()): [string, number] => ['PUSH_CONSTANT_INT', v];
const str = (s = pick(TEXT)): [string, string] => ['PUSH_CONSTANT_STRING', s];
const numbers: Record<string, number> = { INTERPOLATE: 5, SCALE: 3, SETBIT_RANGE: 3, CLEARBIT_RANGE: 3, GETBIT_RANGE: 3, SETBIT_RANGE_TOINT: 4, BITCOUNT: 1, ABS: 1, SIN_DEG: 1, COS_DEG: 1 };
for (const [name, id] of ScriptOpcodeMap) {
    for (let i = 0; i < 60; i++) {
        if (id >= 4600 && id < 4700 && plain(id)) {
            const args = Array.from({ length: numbers[name] ?? 2 }, () => number());
            if (name.includes('_RANGE')) {
                args[args.length - 1] = below(32);
                args[args.length - 2] = below(args[args.length - 1] + 1);
            }
            program([...args.map(v => int(v)), [name, 0]]);
        } else if ((id >= 4000 && id < 4300 && !['NC_OP', 'LC_OP', 'OC_OP', 'OC_IOP'].includes(name)) || name === 'STRUCT_PARAM') {
            program([int(pick([below(100), below(1500), number()])), ...(name.endsWith('PARAM') ? [int(below(260))] : []), [name, 0]]);
        }
    }
}
for (let i = 0; i < 200; i++) {
    for (const [name, strs, ints] of [['APPEND_NUM', 1, 1], ['APPEND_SIGNNUM', 1, 1], ['APPEND', 2, 0], ['LOWERCASE', 1, 0], ['TOSTRING', 0, 1], ['COMPARE', 2, 0], ['TEXT_SWITCH', 2, 1], ['STRING_LENGTH', 1, 0], ['STRING_INDEXOF_STRING', 2, 0]] as [string, number, number][]) {
        program([...Array.from({ length: strs }, () => str()), ...Array.from({ length: ints }, () => int()), [name, 0]]);
    }
    program([str(), int(below(30) - 3), int(below(30) - 3), ['SUBSTRING', 0]]);
    program([str(), int(97 + below(26)), ['STRING_INDEXOF_CHAR', 0]]);
    program([str(), int(97 + below(26)), ['APPEND_CHAR', 0]]);
    const split: [string, number | string][] = [str(), int(30 + below(400)), int(1 + below(4)), int(below(4)), ['SPLIT_INIT', 0], ['SPLIT_PAGECOUNT', 0]];
    const page = below(3);
    program([...split, int(page), int(below(4)), ['SPLIT_GET', 0], int(page), ['SPLIT_LINECOUNT', 0], int(page), ['SPLIT_GETANIM', 0]]);
}
fs.writeFileSync(process.argv[2], out.join('\n') + '\n');
log(`${pure.size} of ${all.length} scripts need no world: ${scripts} runs of them and ${out.length - scripts} of single commands`);
process.exit(0);
