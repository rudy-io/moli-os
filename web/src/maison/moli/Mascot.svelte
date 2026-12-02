<script>
  import { onMount } from 'svelte';
  import { ACTION_MS } from '../lib/mascot/animation.js';
  import { drawMascot } from '../lib/mascot/renderer.js';
  import { gestures, mascot } from '../lib/mascot/store.svelte.js';

  let { size = 40, state: phase = 'idle', level = 0, animated = false } = $props();
  let canvas = $state();
  let visible = $state(false);
  let reduced = $state(false);
  let density = $state(1);

  onMount(() => {
    const media = matchMedia('(prefers-reduced-motion: reduce)');
    let onScreen = false;
    const sync = () => {
      visible = onScreen && !document.hidden;
      reduced = media.matches;
      density = Math.min(3, window.devicePixelRatio || 1);
    };
    const observer = new IntersectionObserver(([entry]) => {
      onScreen = entry.isIntersecting;
      sync();
    });
    observer.observe(canvas);
    media.addEventListener('change', sync);
    document.addEventListener('visibilitychange', sync);
    return () => {
      observer.disconnect();
      media.removeEventListener('change', sync);
      document.removeEventListener('visibilitychange', sync);
    };
  });

  $effect(() => {
    if (!visible || !canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const options = { phase, level, outfit: mascot.outfit, accent: mascot.accent, reducedMotion: reduced, scene: false };
    const width = Math.round(size * density);
    const live = animated;
    if (live) void mascot.revision;
    let frame, timeout, last = -Infinity, hadAction = false;
    function paint(now) {
      const pose = live ? gestures.view(now) : {};
      if (now - last >= 32 || (hadAction && !pose.active)) {
        drawMascot(ctx, { ...options, ...pose, width, height: width, time: now / 1000 });
        last = now;
      }
      hadAction = pose.active;
      if (live && !options.reducedMotion && (pose.active || options.phase !== 'idle')) frame = requestAnimationFrame(paint);
      else if (pose.active) {
        const remaining = ACTION_MS[pose.action] * (1 - pose.progress);
        timeout = setTimeout(() => paint(performance.now()), Math.ceil(remaining) + 1);
      }
    }
    paint(performance.now());
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(timeout);
    };
  });
</script>

<canvas bind:this={canvas} aria-hidden="true" width={Math.round(size * density)} height={Math.round(size * density)} style="--size: {size}px"></canvas>

<style>
  canvas {
    display: inline-block;
    width: var(--size);
    height: var(--size);
    flex: none;
    vertical-align: middle;
  }
</style>
