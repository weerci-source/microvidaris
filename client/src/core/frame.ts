import type { Mode } from "./camera";

export function unpackFrame(mode: Mode, raw: Uint8Array): Uint8ClampedArray<ArrayBuffer> {
    const { width, height, fourcc, stride } = mode;
    const yuv = fourcc === "YUYV" || fourcc === "UYVY";
    const rgb = fourcc === "RGB3" || fourcc === "BGR3";
    const rowBytes = yuv ? Math.ceil(width / 2) * 4 : width * (rgb ? 3 : 1);
    if ((!yuv && !rgb && fourcc !== "GREY") || stride < rowBytes || raw.length < (height - 1) * stride + rowBytes) {
        throw new Error("Invalid preview frame");
    }
    const output = new Uint8ClampedArray(width * height * 4);
    for (let row = 0; row < height; row++) {
        const input = row * stride;
        let out = row * width * 4;
        for (let x = 0; x < width; x++, out += 4) {
            if (yuv) {
                const pair = input + (x >> 1) * 4;
                const firstY = fourcc === "YUYV" ? 0 : 1;
                const y = Math.max(0, raw[pair + firstY + (x & 1) * 2] - 16) * 298;
                const u = raw[pair + (1 - firstY)] - 128;
                const v = raw[pair + (3 - firstY)] - 128;
                output[out] = (y + 409 * v + 128) >> 8;
                output[out + 1] = (y - 100 * u - 208 * v + 128) >> 8;
                output[out + 2] = (y + 516 * u + 128) >> 8;
            } else if (rgb) {
                const pixel = input + x * 3;
                const first = fourcc === "RGB3" ? 0 : 2;
                output[out] = raw[pixel + first];
                output[out + 1] = raw[pixel + 1];
                output[out + 2] = raw[pixel + 2 - first];
            } else {
                output[out] = output[out + 1] = output[out + 2] = raw[input + x];
            }
            output[out + 3] = 255;
        }
    }
    return output;
}

export async function renderFrame(canvas: HTMLCanvasElement, mode: Mode, bytes: ArrayBuffer, current: () => boolean): Promise<void> {
    const context = canvas.getContext("2d");
    if (!context) throw new Error("Canvas unavailable");
    if (mode.fourcc === "MJPG" || mode.fourcc === "JPEG") {
        const image = await createImageBitmap(new Blob([bytes], { type: "image/jpeg" }));
        try {
            if (!current()) return;
            if (image.width !== mode.width || image.height !== mode.height) throw new Error("Invalid JPEG dimensions");
            resize(canvas, mode);
            context.drawImage(image, 0, 0);
        } finally {
            image.close();
        }
    } else if (current()) {
        const image = new ImageData(unpackFrame(mode, new Uint8Array(bytes)), mode.width, mode.height);
        resize(canvas, mode);
        context.putImageData(image, 0, 0);
    }
}

function resize(canvas: HTMLCanvasElement, mode: Mode): void {
    if (canvas.width !== mode.width) canvas.width = mode.width;
    if (canvas.height !== mode.height) canvas.height = mode.height;
}
