<script lang="ts">
    let { message, dismiss, onDismiss }: { message: string; dismiss: string; onDismiss: () => void } = $props();
</script>

<div class="notice" role="alert">
    <span>{message}</span>
    <button class="btn quiet" type="button" onclick={onDismiss}>{dismiss}</button>
</div>
