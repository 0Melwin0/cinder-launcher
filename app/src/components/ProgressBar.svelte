<script lang="ts">
  let { value, state = "running" }: { value: number; state?: "running" | "done" | "failed" } = $props();
  const pct = $derived(Math.max(0, Math.min(1, value)) * 100);
</script>

<div class="bar {state}"><div class="fill" style="width:{pct}%"></div></div>

<style>
  .bar {
    height: 6px;
    border-radius: 3px;
    background: var(--surface-3);
    overflow: hidden;
  }
  .fill {
    height: 100%;
    border-radius: 3px;
    background: var(--accent);
    transition: width 0.25s ease-out;
  }
  .done .fill {
    background: var(--text-dim);
  }
  .failed .fill {
    background: var(--danger);
  }
</style>
