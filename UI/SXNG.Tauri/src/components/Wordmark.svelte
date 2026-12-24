<script lang="ts">
  const label = "SXNG";
</script>

<span class="wordmark" role="img" aria-label={label}
  ><span aria-hidden="true">S<b>X</b>NG</span></span
>

<style>
  .wordmark {
    display: inline-block;
    font-family: var(--font-display);
    font-size: 2.2rem;
    font-weight: 900;
    font-stretch: 125%;
    line-height: 1;
    letter-spacing: -0.035em;
    white-space: nowrap;
  }
  .wordmark > span {
    display: inline-block;
    padding-inline: 0.06em;
    transform: skewX(-20deg) scaleX(1.16);
    transform-origin: 0 60%;
    background: linear-gradient(#fff 42%, #b9c5cd 78%) text;
    color: transparent;
  }
  b {
    font-weight: inherit;
    background: linear-gradient(#4ffaf4 30%, #0fbdb8 82%) text;
  }
</style>
