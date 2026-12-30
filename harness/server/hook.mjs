// Lets parts of the original engine run alone: its world would start threads and open the database.
import { registerHooks } from 'node:module';

const world = `
export const npcs = [];
export default {
    currentTick: 0, vars: [], varsString: [], gameMap: {},
    getNextNid: () => npcs.length + 1, addNpc: npc => npcs.push(npc), getTotalNpcs: () => npcs.length
};`;

registerHooks({
    load(url, context, next) {
        if (url.endsWith('/src/engine/World.ts')) {
            return { format: 'module', shortCircuit: true, source: world };
        }
        return next(url, context);
    }
});
