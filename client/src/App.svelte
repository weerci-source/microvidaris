<script lang="ts">
    import { onMount } from "svelte";
    import Controls from "./components/preview/Controls.svelte";
    import Viewfinder from "./components/preview/Viewfinder.svelte";
    import Field from "./components/ui/Field.svelte";
    import Notice from "./components/ui/Notice.svelte";
    import { camera, toApiError, type ApiError, type Control, type Device, type DeviceSettings, type Mode, type PhotoMetadata, type RecordingStatus } from "./core/camera";
    import { renderFrame } from "./core/frame";
    import { translate, type Lang } from "./core/i18n";

    let lang = $state<Lang>(navigator.language.toLowerCase().startsWith("ru") ? "ru" : "en");
    let devices = $state<Device[]>([]);
    let path = $state("");
    let settings = $state<DeviceSettings | null>(null);
    let fourcc = $state("");
    let sizeIndex = $state(0);
    let rateIndex = $state("");
    let width = $state<number | undefined>(undefined);
    let height = $state<number | undefined>(undefined);
    let listing = $state(false);
    let inspecting = $state(false);
    let writing = $state(false);
    let error = $state<ApiError | null>(null);
    let savingPhoto = $state(false);
    let savedPhoto = $state<string | null>(null);
    let recording = $state<RecordingStatus>({ state: "idle" });
    let changingRecording = $state(false);
    const finishingVideo = $derived(recording.state === "finishing");
    let phase = $state<"idle" | "starting" | "running" | "stopping" | "stopped" | "failed">("idle");
    let session = $state<number | null>(null);
    let mode = $state<Mode | null>(null);
    let displayedFrame = $state.raw<PhotoMetadata | null>(null);
    const hasFrame = $derived(displayedFrame !== null);
    let canvas: HTMLCanvasElement | undefined = $state(undefined);
    let deviceRevision = 0;
    let streamRevision = 0;
    let mounted = false;

    const active = $derived(phase === "starting" || phase === "running" || phase === "stopping");
    const format = $derived(settings?.formats.find((candidate) => candidate.fourcc === fourcc));
    const size = $derived(format?.sizes[sizeIndex]);
    const rates = $derived(size?.kind === "discrete" ? size.rates : []);
    const fpsFormat = $derived(new Intl.NumberFormat(lang, { maximumFractionDigits: 3 }));
    const empty = $derived(translate(lang, !path ? "preview_choose_device"
        : inspecting ? "preview_reading_device"
        : phase === "starting" || phase === "running" ? "preview_waiting_frame"
        : settings && !settings.video ? "preview_no_video"
        : settings && !format ? "preview_no_format"
        : "preview_ready"));

    $effect(() => { document.documentElement.lang = lang; });

    onMount(() => {
        mounted = true;
        const preferred = localStorage.getItem("microvidaris.language");
        if (preferred === "en" || preferred === "ru") lang = preferred;
        void refresh();
        return () => {
            mounted = false;
            deviceRevision++;
            streamRevision++;
            if (session !== null) void camera.stop(session).catch(() => undefined);
        };
    });

    async function refresh() {
        listing = true;
        error = null;
        try {
            devices = await camera.list();
            if (path) await selectDevice(devices.some((device) => device.path === path) ? path : "");
        } catch (reason) {
            error = toApiError(reason);
        } finally {
            listing = false;
        }
    }

    async function selectDevice(value: string) {
        const revision = ++deviceRevision;
        path = value;
        settings = null;
        fourcc = "";
        phase = "idle";
        displayedFrame = null;
        mode = null;
        error = null;
        inspecting = value !== "";
        if (!value) return;
        try {
            const result = await camera.inspect(value);
            if (revision !== deviceRevision) return;
            settings = result;
            selectFormat(result.formats[0]?.fourcc ?? "");
        } catch (reason) {
            if (revision === deviceRevision) error = toApiError(reason);
        } finally {
            if (revision === deviceRevision) inspecting = false;
        }
    }

    function selectFormat(value: string) {
        fourcc = value;
        selectSize(0);
    }

    function selectSize(index: number) {
        sizeIndex = index;
        rateIndex = "";
        const chosen = settings?.formats.find((item) => item.fourcc === fourcc)?.sizes[index];
        width = chosen?.kind === "range" ? chosen.min[0] : undefined;
        height = chosen?.kind === "range" ? chosen.min[1] : undefined;
    }

    async function setControl(id: number, value: number): Promise<Control | undefined> {
        const revision = deviceRevision;
        if (!settings || writing) return;
        writing = true;
        error = null;
        try {
            const controls = await camera.control(path, id, value);
            if (revision !== deviceRevision || !settings) return;
            settings = { ...settings, controls };
            return controls.find((control) => control.id === id);
        } catch (reason) {
            if (revision === deviceRevision) error = toApiError(reason);
        } finally {
            writing = false;
        }
    }

    async function start() {
        if (active || finishingVideo || !path || !format || !settings?.video) return;
        const revision = ++streamRevision;
        phase = "starting";
        error = null;
        mode = null;
        displayedFrame = null;
        recording = { state: "idle" };
        const deviceName = devices.find((device) => device.path === path)?.name ?? null;
        try {
            const id = await camera.start({
                path,
                fourcc,
                width: size?.kind === "discrete" ? size.width : width,
                height: size?.kind === "discrete" ? size.height : height,
                interval: rateIndex === "" ? undefined : rates[Number(rateIndex)]?.interval,
            });
            if (!mounted || revision !== streamRevision) {
                await camera.stop(id);
                return;
            }
            session = id;
            void poll(id, revision, deviceName);
        } catch (reason) {
            if (revision === streamRevision) {
                phase = "failed";
                error = toApiError(reason);
            }
        }
    }

    async function stop() {
        if (session === null) return;
        const id = session;
        const previous = phase;
        phase = "stopping";
        try {
            await camera.stop(id);
        } catch (reason) {
            if (session === id) {
                phase = previous;
                error = toApiError(reason);
            }
        }
    }

    async function savePhoto() {
        const frame = canvas;
        const metadata = displayedFrame;
        if (!frame || !metadata || phase !== "running" || savingPhoto) return;
        savingPhoto = true;
        savedPhoto = null;
        error = null;
        try {
            const photo = await new Promise<Blob | null>((resolve) => frame.toBlob(resolve, "image/png"));
            if (!photo) {
                throw { code: "capture", key: "photo_invalid_data", severity: "error", args: [] } satisfies ApiError;
            }
            savedPhoto = await camera.savePhoto(await photo.arrayBuffer(), metadata, lang);
        } catch (reason) {
            error = toApiError(reason);
        } finally {
            savingPhoto = false;
        }
    }

    async function toggleRecording() {
        const id = session;
        if (id === null || changingRecording || finishingVideo || phase !== "running") return;
        changingRecording = true;
        error = null;
        try {
            if (recording.state === "recording") {
                await camera.stopRecording(id);
            } else {
                await camera.startRecording(id, lang);
            }
        } catch (reason) {
            error = toApiError(reason);
        } finally {
            changingRecording = false;
        }
    }

    async function poll(id: number, revision: number, deviceName: string | null) {
        const current = () => mounted && session === id && streamRevision === revision;
        try {
            while (current()) {
                const status = await camera.status(id);
                if (!current()) return;
                const nextRecording: RecordingStatus = status.recording ?? { state: "idle" };
                if (nextRecording.state === "failed" && (recording.state !== "failed" || recording.error.request_id !== nextRecording.error.request_id)) {
                    error = nextRecording.error;
                }
                recording = nextRecording;
                if (status.state === "stopped" || status.state === "failed") {
                    if (status.state === "failed" && phase !== "failed") error = status.error;
                    phase = status.state;
                    if (nextRecording.state !== "recording" && nextRecording.state !== "finishing") {
                        session = null;
                        return;
                    }
                }
                if (status.state === "running" && phase !== "stopping") {
                    if (!mode) mode = status.mode;
                    phase = "running";
                    const frame = await camera.frame(id);
                    if (!current()) return;
                    if (frame && canvas && phase === "running") {
                        try {
                            await renderFrame(canvas, status.mode, frame.bytes, () => current() && phase === "running");
                            if (current() && phase === "running") {
                                displayedFrame = {
                                    mode: status.mode,
                                    sequence: frame.sequence,
                                    received_unix_ms: frame.received_unix_ms,
                                    device_name: deviceName,
                                };
                            }
                        } catch {
                            throw { code: "capture", key: "preview_frame_invalid", severity: "error", args: [] } satisfies ApiError;
                        }
                    }
                }
                await new Promise<void>((resolve) => setTimeout(resolve, 66));
            }
        } catch (reason) {
            if (!current()) return;
            error = toApiError(reason);
            phase = "failed";
            session = null;
            void camera.stop(id).catch(() => undefined);
        }
    }
</script>

<header class="topbar">
    <div class="brand"><span class="brand-mark" aria-hidden="true"></span>Microvidaris</div>
    <label class="language">
        <span>{translate(lang, "preview_language")}</span>
        <select class="select" value={lang} onchange={(event) => {
            lang = event.currentTarget.value === "ru" ? "ru" : "en";
            localStorage.setItem("microvidaris.language", lang);
        }}>
            <option value="en">English</option>
            <option value="ru">Русский</option>
        </select>
    </label>
</header>

<main class="workspace">
    <div class="view-column">
        <Viewfinder {lang} {mode} state={phase} {hasFrame} {empty} bind:canvas />
        {#if error}
            <Notice message={translate(lang, error.key, error.args)} dismiss={translate(lang, "preview_dismiss")} onDismiss={() => { error = null; }} />
        {/if}
    </div>

    <aside class="settings" aria-label={translate(lang, "preview_settings")}>
        <form class="pane setup" onsubmit={(event) => { event.preventDefault(); void start(); }}>
            <header class="pane-heading">
                <h2>{translate(lang, "preview_settings")}</h2>
                <button class="btn quiet" type="button" disabled={active || finishingVideo || inspecting || listing || writing} onclick={refresh}>
                    {translate(lang, listing ? "preview_refreshing" : "preview_refresh")}
                </button>
            </header>
            <Field id="device" label={translate(lang, "preview_device")}>
                <select id="device" class="select" value={path} disabled={active || finishingVideo || listing || writing}
                        onchange={(event) => selectDevice(event.currentTarget.value)}>
                    <option value="">{translate(lang, !devices.length && !listing ? "preview_no_devices" : "preview_select")}</option>
                    {#each devices as device (device.path)}
                        <option value={device.path}>{device.node} · {device.name}</option>
                    {/each}
                </select>
            </Field>
            {#if format}
                <Field id="format" label={translate(lang, "preview_format")}>
                    <select id="format" class="select" value={fourcc} disabled={active || inspecting}
                            onchange={(event) => selectFormat(event.currentTarget.value)}>
                        {#each settings?.formats ?? [] as item (item.fourcc)}
                            <option value={item.fourcc}>{item.fourcc} · {item.description}</option>
                        {/each}
                    </select>
                </Field>
                <div class="mode-fields">
                    <Field id="size" label={translate(lang, "preview_size")}>
                        <select id="size" class="select" value={sizeIndex} disabled={active || !format.sizes.length}
                                onchange={(event) => selectSize(Number(event.currentTarget.value))}>
                            {#if !format.sizes.length}<option value={0}>{translate(lang, "preview_auto")}</option>{/if}
                            {#each format.sizes as item, index}
                                <option value={index}>{item.kind === "discrete" ? `${item.width} × ${item.height}`
                                    : `${item.min[0]} × ${item.min[1]} – ${item.max[0]} × ${item.max[1]}`}</option>
                            {/each}
                        </select>
                    </Field>
                    <Field id="rate" label={translate(lang, "preview_rate")}>
                        <select id="rate" class="select" bind:value={rateIndex} disabled={active || !rates.length}>
                            <option value="">{translate(lang, "preview_auto")}</option>
                            {#each rates as rate, index}
                                <option value={String(index)}>{translate(lang, "preview_fps", [fpsFormat.format(rate.fps)])}</option>
                            {/each}
                        </select>
                    </Field>
                </div>
                {#if size?.kind === "range"}
                    <div class="mode-fields">
                        <Field id="width" label={translate(lang, "preview_width")}>
                            <input id="width" class="input" type="number" min={size.min[0]} max={size.max[0]} step={size.step[0] || 1} bind:value={width} disabled={active} required />
                        </Field>
                        <Field id="height" label={translate(lang, "preview_height")}>
                            <input id="height" class="input" type="number" min={size.min[1]} max={size.max[1]} step={size.step[1] || 1} bind:value={height} disabled={active} required />
                        </Field>
                    </div>
                {/if}
            {/if}
            {#if active}
                <button class="btn stop" type="button" disabled={session === null || phase === "stopping"} onclick={stop}>
                    {translate(lang, "preview_stop")}
                </button>
            {:else}
                <button class="btn primary" type="submit" disabled={!format || !settings?.video || writing || inspecting || listing || finishingVideo}>
                    {translate(lang, "preview_start")}
                </button>
            {/if}
            <button class="btn" type="button" disabled={phase !== "running" || !hasFrame || savingPhoto} onclick={savePhoto}>
                {translate(lang, savingPhoto ? "photo_saving" : "photo_save")}
            </button>
            {#if savedPhoto}
                <p class="muted" role="status">{translate(lang, "photo_saved", [savedPhoto])}</p>
            {/if}
            <button class="btn" type="button" disabled={phase !== "running" || !hasFrame || changingRecording || finishingVideo} onclick={toggleRecording}>
                {translate(lang, recording.state === "recording" ? "recording_stop" : finishingVideo ? "recording_finishing" : "recording_start")}
            </button>
            {#if recording.state === "recording"}
                <p class="muted" role="status">{translate(lang, "recording_active")}</p>
            {:else if recording.state === "saved"}
                <p class="muted" role="status">{translate(lang, "recording_saved", [recording.filename])}</p>
            {/if}
        </form>
        {#if settings?.video}
            <Controls {lang} controls={settings.controls} disabled={writing || inspecting || phase === "starting" || phase === "stopping"} onSet={setControl} />
        {/if}
    </aside>
</main>
