// Lets parts of the original engine run alone: its world would start threads and open the database.
import { registerHooks } from 'node:module';

registerHooks({
    load(url, context, next) {
        if (url.endsWith('/src/engine/World.ts')) {
            return { format: 'module', shortCircuit: true, source: 'export default { currentTick: 0, vars: [], varsString: [], gameMap: {} };' };
        }
        return next(url, context);
    }
});
