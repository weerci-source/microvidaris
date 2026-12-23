import { invoke, isTauri, type InvokeArgs, type InvokeOptions } from "@tauri-apps/api/core";
import type { Lang } from "./i18n";

export interface ApiError {
    code: string;
    key: string;
    severity: "info" | "warning" | "error" | "critical";
    args: string[];
    request_id?: number;
}

export function toApiError(error: unknown): ApiError {
    if (typeof error === "object" && error !== null && "key" in error && typeof error.key === "string"
        && "code" in error && typeof error.code === "string" && "severity" in error
        && (error.severity === "info" || error.severity === "warning" || error.severity === "error" || error.severity === "critical")
        && "args" in error && Array.isArray(error.args) && error.args.every((value: unknown) => typeof value === "string")) {
        return error as ApiError;
    }
    return { code: "internal", key: "client_internal_error", severity: "error", args: [] };
}

async function call<T>(command: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
    if (!isTauri()) {
        throw { code: "transport", key: "client_desktop_required", severity: "error", args: [] } satisfies ApiError;
    }
    return invoke<T>(command, args, options);
}

export interface Device { path: string; node: string; name: string }
export interface Rate { fps: number; interval: [number, number] }
export type Size =
    | { kind: "discrete"; width: number; height: number; rates: Rate[] }
    | { kind: "range"; min: [number, number]; max: [number, number]; step: [number, number] };
export interface Format { fourcc: string; description: string; sizes: Size[] }
export interface Control {
    id: number;
    name: string;
    kind: "integer" | "boolean" | "menu";
    current: number | null;
    min: number | null;
    max: number | null;
    step: number | null;
    editable: boolean;
    menu: { index: number; label: string }[];
}
export interface DeviceSettings { video: boolean; formats: Format[]; controls: Control[] }
export interface Mode {
    width: number;
    height: number;
    fourcc: string;
    stride: number;
    interval: [number, number] | null;
}
interface FrameMetadata { sequence: number; received_unix_ms: number | null }
export interface PhotoMetadata extends FrameMetadata {
    mode: Mode;
    device_name: string | null;
}
export interface PreviewRequest {
    path: string;
    fourcc: string;
    width?: number;
    height?: number;
    interval?: [number, number];
}
export type RecordingStatus =
    | { state: "idle" | "recording" | "finishing" }
    | { state: "saved"; filename: string }
    | { state: "failed"; error: ApiError };
export type PreviewStatus = (
    | { state: "starting" | "stopped" }
    | { state: "running"; mode: Mode }
    | { state: "failed"; error: ApiError }
) & { recording: RecordingStatus };

export const camera = {
    list: () => call<Device[]>("list_devices"),
    inspect: (path: string) => call<DeviceSettings>("inspect_device", { path }),
    control: (path: string, id: number, value: number) => call<Control[]>("set_camera_control", { path, id, value }),
    start: (request: PreviewRequest) => call<number>("start_preview", { request }),
    stop: (id: number) => call<void>("stop_preview", { id }),
    status: (id: number) => call<PreviewStatus>("preview_status", { id }),
    startRecording: (id: number, language: Lang) => call<boolean>("start_recording", { id, language }),
    stopRecording: (id: number) => call<void>("stop_recording", { id }),
    frame: async (id: number) => {
        const result = await call<ArrayBuffer | number[]>("preview_frame", { id });
        const packet = Array.isArray(result) ? Uint8Array.from(result).buffer : result;
        if (packet.byteLength === 0) return null;
        const header = new DataView(packet);
        if (packet.byteLength <= 12) {
            throw { code: "capture", key: "preview_frame_invalid", severity: "error", args: [] } satisfies ApiError;
        }
        return {
            sequence: header.getUint32(0, true),
            received_unix_ms: Number(header.getBigUint64(4, true)) || null,
            bytes: new Uint8Array(packet, 12),
        };
    },
    savePhoto: (bytes: ArrayBuffer, metadata: PhotoMetadata, lang: Lang) => {
        const header = new TextEncoder().encode(JSON.stringify(metadata));
        const packet = new Uint8Array(4 + header.byteLength + bytes.byteLength);
        new DataView(packet.buffer).setUint32(0, header.byteLength, true);
        packet.set(header, 4);
        packet.set(new Uint8Array(bytes), 4 + header.byteLength);
        return call<string | null>("save_preview_photo", packet, { headers: { "X-Microvidaris-Language": lang } });
    },
};
