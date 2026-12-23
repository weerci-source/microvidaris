<script lang="ts">
    import Field from "../ui/Field.svelte";
    import type { Control } from "../../core/camera";
    import { translate, type Lang } from "../../core/i18n";

    let { controls, lang, disabled, onSet }: {
        controls: Control[];
        lang: Lang;
        disabled: boolean;
        onSet: (id: number, value: number) => Promise<Control | undefined>;
    } = $props();

    async function change(control: Control, input: HTMLInputElement | HTMLSelectElement, value: number) {
        const { current } = (await onSet(control.id, value)) ?? control;
        if (input instanceof HTMLInputElement && input.type === "checkbox") {
            input.checked = current === 1;
        } else {
            input.value = String(current ?? "");
        }
    }
</script>

<section class="pane control-pane" aria-labelledby="controls-title">
    <h2 id="controls-title">{translate(lang, "preview_controls")}</h2>
    {#if controls.length === 0}
        <p class="muted">{translate(lang, "preview_no_controls")}</p>
    {/if}
    {#each controls as control (control.id)}
        {const id = $derived(`control-${control.id}`)}
        <Field {id} label={control.name.replaceAll("_", " ")}>
            {#if control.kind === "menu"}
                <select class="select" {id} value={control.current ?? ""} disabled={disabled || !control.editable}
                        onchange={(event) => change(control, event.currentTarget, Number(event.currentTarget.value))}>
                    {#if control.current === null}<option value="">—</option>{/if}
                    {#each control.menu as item (item.index)}
                        <option value={item.index}>{item.label}</option>
                    {/each}
                </select>
            {:else if control.kind === "boolean"}
                <input {id} type="checkbox" checked={control.current === 1} disabled={disabled || !control.editable}
                       onchange={(event) => change(control, event.currentTarget, Number(event.currentTarget.checked))} />
            {:else}
                <div class="control-range">
                    <input {id} type="range" min={control.min ?? 0} max={control.max ?? 0} step={control.step ?? 1}
                           value={control.current ?? control.min ?? 0} disabled={disabled || !control.editable}
                           onchange={(event) => change(control, event.currentTarget, Number(event.currentTarget.value))} />
                    <output for={id}>{control.current ?? "—"}</output>
                </div>
            {/if}
        </Field>
    {/each}
</section>
