// Stands in for client/Client.ts, which needs a browser. Scenes read only these fields.
export class Client {
    static loopCycle = 0;
    static readbit: Int32Array = new Int32Array(32);
    var: Int32Array = new Int32Array(4000);
    static {
        let acc = 2;
        for (let i = 0; i < 32; i++) {
            this.readbit[i] = acc - 1;
            acc += acc;
        }
    }
}
