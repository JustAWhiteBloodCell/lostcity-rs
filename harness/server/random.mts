// The same numbers every time, so that answers can be compared between runs.
let seed = 20040329;
export function below(n: number): number {
    seed = (Math.imul(seed, 1664525) + 1013904223) | 0;
    return Math.floor(((seed >>> 0) / 4294967296) * n);
}
export const pick = <T>(from: T[]): T => from[below(from.length)];
