<script lang="ts">
    import type { Mode } from "../../core/camera";
    import { translate, type Lang } from "../../core/i18n";

    let { lang, mode, state, hasFrame, empty, canvas = $bindable() }: {
        lang: Lang;
        mode: Mode | null;
        state: "idle" | "starting" | "running" | "stopping" | "stopped" | "failed";
        hasFrame: boolean;
        empty: string;
        canvas: HTMLCanvasElement | undefined;
    } = $props();
</script>

<section class="pane viewfinder" aria-labelledby="preview-title">
    <header class="view-header">
        <h1 id="preview-title">{translate(lang, "preview_title")}</h1>
        <span class={["status", { live: state === "running", failed: state === "failed" }]} role="status">
            {translate(lang, `preview_state_${state}`)}
        </span>
    </header>
    <div class="viewer">
        <canvas bind:this={canvas} hidden={!hasFrame} aria-label={translate(lang, "preview_camera_image")}></canvas>
        {#if !hasFrame}
            <div class="viewer-empty">
                <span aria-hidden="true" class="focus-mark"></span>
                <p>{empty}</p>
            </div>
        {/if}
    </div>
    {#if mode}
        <footer class="view-meta">
            <span>{mode.width} × {mode.height}</span>
            <span>{mode.fourcc}</span>
            {#if mode.interval}
                <span>{translate(lang, "preview_fps", [new Intl.NumberFormat(lang, { maximumFractionDigits: 2 }).format(mode.interval[1] / mode.interval[0])])}</span>
            {/if}
        </footer>
    {/if}
</section>
