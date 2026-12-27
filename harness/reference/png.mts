// Just enough PNG for screenshots: 8-bit RGB without filters.
import zlib from 'node:zlib';

export function png(width: number, height: number, pixels: Uint32Array): Buffer {
    const raw = Buffer.alloc((width * 3 + 1) * height);
    let at = 0;
    for (let y = 0; y < height; y++) {
        at++;
        for (let x = 0; x < width; x++) at = raw.writeUIntBE(pixels[y * width + x] & 0xffffff, at, 3);
    }
    const header = Buffer.from([0, 0, 0, 0, 0, 0, 0, 0, 8, 2, 0, 0, 0]);
    header.writeUInt32BE(width, 0);
    header.writeUInt32BE(height, 4);
    const chunk = (kind: string, body: Buffer) => {
        const named = Buffer.concat([Buffer.from(kind, 'latin1'), body]);
        const ends = Buffer.alloc(8);
        ends.writeUInt32BE(body.length, 0);
        ends.writeUInt32BE(zlib.crc32(named), 4);
        return Buffer.concat([ends.subarray(0, 4), named, ends.subarray(4)]);
    };
    return Buffer.concat([Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'), chunk('IHDR', header), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}

export function read(file: Buffer): { width: number; height: number; pixels: Uint32Array } {
    const [width, height] = [file.readUInt32BE(16), file.readUInt32BE(20)];
    const parts: Buffer[] = [];
    for (let at = 8; at < file.length; at += file.readUInt32BE(at) + 12) {
        if (file.toString('latin1', at + 4, at + 8) === 'IDAT') parts.push(file.subarray(at + 8, at + 8 + file.readUInt32BE(at)));
    }
    const raw = zlib.inflateSync(Buffer.concat(parts));
    const pixels = Uint32Array.from({ length: width * height }, (_, i) => raw.readUIntBE(i * 3 + Math.floor(i / width) + 1, 3));
    return { width, height, pixels };
}
