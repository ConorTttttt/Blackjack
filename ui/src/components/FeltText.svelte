<script lang="ts">
  /* The rules as they are printed on the cloth: a headline on a curve. */
  let { title, rules }: { title: string; rules: string } = $props();
  const uid = $props.id();
</script>

<div class="print">
  <svg viewBox="0 0 620 68" role="img" aria-label={title}>
    <path id="{uid}-arc" d="M 20 28 Q 310 90 600 28" fill="none" />
    <text text-anchor="middle"><textPath href="#{uid}-arc" startOffset="50%">{title}</textPath></text>
  </svg>
  <span>{rules}</span>
</div>

<style>
  .print {
    display: flex;
    flex-direction: column;
    align-items: center;
    width: 100%;
    color: var(--ink);
    text-align: center;
  }
  svg {
    width: min(100%, 38rem);
    overflow: visible;
  }
  text {
    fill: currentColor;
    font-family: var(--display);
    font-weight: 700;
    font-size: 34px;
    letter-spacing: 3px;
  }
  span {
    font-size: 0.8rem;
    color: var(--text-dim);
  }
</style>
