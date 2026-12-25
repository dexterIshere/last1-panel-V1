<!-- Last1 Panel logo, same as the taskbar icon (src-tauri/icons/source/icon.svg):
     a teal square with two sliders cut out from edge to edge. -->
<script lang="ts">
  let { size = 32 }: { size?: number } = $props();
</script>

<svg class="mark" width={size} height={size} viewBox="0 0 16 16" aria-hidden="true">
  <path d="M0 0H16V16H0ZM0 4H9V3L10 2H13V4H16V6H13V7L12 8H9V6H0ZM0 10H3V9L4 8H7V10H16V12H7V13L6 14H3V12H0Z" />
</svg>

<style>
  .mark {
    flex: none;
    fill: var(--color-panel);
    fill-rule: evenodd;
  }
</style>
