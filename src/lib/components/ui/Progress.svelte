<!-- Progress bar. Without a number, a Volt piece goes from one side to the other
     (BarreAttente.qml in the go-to-linux windows), or stays still if the desktop
     refuses animations. -->
<script lang="ts">
  let { ratio = null, label }: { ratio?: number | null; label: string } = $props();
</script>

<div
  class="bar"
  class:bar--waiting={ratio === null}
  role="progressbar"
  aria-label={label}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={ratio === null ? undefined : Math.floor(ratio * 100)}
>
  <span style:width={ratio === null ? undefined : `${ratio * 100}%`}></span>
</div>

<style>
  .bar {
    overflow: hidden;
    height: 4px;
    background: var(--color-border);
  }

  span {
    display: block;
    height: 100%;
    background: var(--color-volt);
  }

  .bar--waiting span {
    width: 40%;
    animation: pass 1.5s linear infinite;
  }

  @keyframes pass {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(250%);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .bar--waiting span {
      width: 100%;
      opacity: 0.4;
      animation: none;
    }
  }
</style>
