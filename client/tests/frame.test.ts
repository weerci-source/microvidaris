import assert from "node:assert/strict";
import { test } from "node:test";
import { unpackFrame } from "../src/core/frame.ts";

test("renders YUYV pixels and skips row padding", () => {
    const mode = { width: 2, height: 2, stride: 6, fourcc: "YUYV", interval: null };
    const data = Uint8Array.of(16, 128, 235, 128, 99, 99, 235, 128, 16, 128);
    assert.deepEqual([...unpackFrame(mode, data)], [
        0, 0, 0, 255, 255, 255, 255, 255,
        255, 255, 255, 255, 0, 0, 0, 255,
    ]);
    assert.throws(() => unpackFrame(mode, data.subarray(0, 9)));
});

test("preserves channel order for BGR and bounds for an odd YUYV row", () => {
    const mode = { width: 1, height: 1, stride: 3, fourcc: "BGR3", interval: null };
    assert.deepEqual([...unpackFrame(mode, Uint8Array.of(10, 20, 30))], [30, 20, 10, 255]);
    assert.deepEqual([...unpackFrame({ ...mode, fourcc: "YUYV", stride: 4 }, Uint8Array.of(16, 128, 235, 128))], [0, 0, 0, 255]);
});
