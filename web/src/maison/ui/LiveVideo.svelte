<script>
  import { onDestroy, onMount } from 'svelte';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from './Icon.svelte';

  /** A device's live video, played by this browser (WebRTC): Moli only
   *  passes the offer and the answer (/api/devices/{id}/live); the video
   *  comes straight from the device. So it plays at home, where the
   *  browser reaches the device; elsewhere it says so, or tells `onfail`
   *  (the page then shows the device's images instead). `onsize(w, h)`:
   *  the video's proportions, once known and when they change. */
  let { id, onfail = null, onsize = null } = $props();

  let video = $state(null);
  let status = $state('connecting'); // connecting | playing | failed
  let reason = $state('');
  // The first image actually shown: connected is not seen yet (a camera
  // sends a picture a browser can start from only every few seconds).
  let shown = $state(false);
  // While it connects, the device's last image, blurred, behind the loader
  // (none for a device without images: the loader alone).
  let poster = $state(true);
  let pc = null;
  let giveUp = null;

  /** No video within this: the way from the device to this browser is shut
   *  (away from home, a firewall). */
  const PATIENCE = 15_000;

  /** Every candidate in the offer: the device takes one offer, no trickle. */
  function gathered(peer, ms = 3000) {
    if (peer.iceGatheringState === 'complete') return Promise.resolve();
    return new Promise((resolve) => {
      const done = () => peer.iceGatheringState === 'complete' && resolve();
      peer.addEventListener('icegatheringstatechange', done);
      setTimeout(resolve, ms);
    });
  }

  async function start() {
    stop();
    status = 'connecting';
    reason = '';
    shown = false;
    try {
      const peer = new RTCPeerConnection();
      pc = peer;
      peer.addTransceiver('video', { direction: 'recvonly' });
      peer.ontrack = (e) => {
        if (video) {
          video.srcObject = e.streams[0] ?? new MediaStream([e.track]);
          // Without a click first (a page opened as is, a wall tablet), the
          // browser plays by itself only a video it knows is silent: say it
          // (the attribute alone is not always read in time), then play.
          video.muted = true;
          video.play().catch(() => {});
        }
      };
      const unreachable = () => {
        if (pc !== peer || status === 'playing') return;
        stop();
        failed(t('salon.impression.camera_injoignable'));
      };
      peer.onconnectionstatechange = () => {
        if (peer.connectionState === 'connected') {
          clearTimeout(giveUp);
          status = 'playing';
        }
        if (peer.connectionState === 'failed') unreachable();
      };
      giveUp = setTimeout(unreachable, PATIENCE);
      await peer.setLocalDescription(await peer.createOffer());
      await gathered(peer);
      const res = await fetch(`/api/devices/${encodeURIComponent(id)}/live`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'x-moli-origin': 'ui' },
        body: JSON.stringify({ sdp: peer.localDescription.sdp }),
      });
      const body = await res.json().catch(() => ({}));
      if (res.status === 502) throw new Error(t('salon.impression.camera_injoignable'));
      if (!res.ok) throw new Error(body.error ?? res.statusText);
      if (pc !== peer) return; // stopped meanwhile
      await peer.setRemoteDescription({ type: 'answer', sdp: body.sdp });
    } catch (e) {
      stop();
      failed(e.message);
    }
  }

  function failed(why) {
    status = 'failed';
    reason = why;
    onfail?.(why);
  }

  function stop() {
    clearTimeout(giveUp);
    if (pc) pc.close();
    pc = null;
    if (video) video.srcObject = null;
  }

  // A tab in the background holds no video open.
  function onVisibility() {
    if (document.visibilityState === 'visible') start();
    else stop();
  }

  onMount(() => {
    start();
    document.addEventListener('visibilitychange', onVisibility);
    return () => document.removeEventListener('visibilitychange', onVisibility);
  });
  onDestroy(stop);
</script>

<div class="live" data-status={status}>
  <!-- svelte-ignore a11y_media_has_caption -->
  <video bind:this={video} autoplay muted playsinline onresize={() => onsize?.(video.videoWidth, video.videoHeight)} onloadeddata={() => (shown = true)} onplaying={() => (shown = true)}></video>
  {#if status !== 'failed'}
    <div class="loading" class:gone={shown} aria-hidden={shown}>
      {#if poster}<img class="poster" src="/api/devices/{encodeURIComponent(id)}/snapshot" alt="" onerror={() => (poster = false)} />{/if}
      <div class="wait" role="status">
        <span class="ring" aria-hidden="true"></span>
        <span>{t('salon.impression.camera_connexion')}</span>
      </div>
    </div>
  {/if}
  {#if shown && status === 'playing'}
    <span class="badge on"><i></i>{t('salon.impression.camera_direct')}</span>
  {:else if status === 'failed'}
    <div class="failed">
      <Icon name="camera" size={22} />
      <span>{t('salon.impression.camera_indisponible')}</span>
      {#if reason}<small>{reason}</small>{/if}
      <button onclick={start}>{t('salon.impression.camera_reessayer')}</button>
    </div>
  {/if}
</div>

<style>
  .live {
    position: relative;
    aspect-ratio: 16 / 9;
    border-radius: var(--r-md);
    overflow: hidden;
    background: #000;
  }

  video {
    width: 100%;
    height: 100%;
    object-fit: contain;
    display: block;
  }

  .badge {
    position: absolute;
    top: 10px;
    left: 10px;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border-radius: 999px;
    background: rgb(0 0 0 / 0.55);
    color: #fff;
    font-size: 12px;
    font-weight: 650;
  }

  /* Waiting for the first image: the last one, blurred, and a ring in the
     middle; it fades out once the video shows. */
  .loading {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: #000;
    transition: opacity 0.4s var(--ease, ease);
  }

  .loading.gone {
    opacity: 0;
    pointer-events: none;
  }

  .poster {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    filter: blur(8px) brightness(0.55) saturate(0.8);
    transform: scale(1.08);
  }

  .wait {
    position: relative;
    display: grid;
    justify-items: center;
    gap: 10px;
    padding: 14px 18px;
    border-radius: 16px;
    background: rgb(0 0 0 / 0.35);
    backdrop-filter: blur(4px);
    color: #fff;
    font-size: 13px;
    font-weight: 600;
    text-align: center;
  }

  .ring {
    width: 34px;
    height: 34px;
    border-radius: 50%;
    border: 3px solid rgb(255 255 255 / 0.25);
    border-top-color: #fff;
    animation: turn 0.9s linear infinite;
  }

  @keyframes turn {
    to {
      transform: rotate(1turn);
    }
  }

  @keyframes breathe {
    50% {
      opacity: 0.35;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .ring {
      animation: breathe 1.6s ease-in-out infinite;
    }
  }

  .badge.on i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #e5484d;
  }

  .failed {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 6px;
    padding: 16px;
    text-align: center;
    color: #fff;
    font-size: 14px;
  }

  .failed small {
    max-width: 36ch;
    opacity: 0.75;
    font-size: 12px;
  }

  .failed button {
    margin-top: 4px;
    border: 0;
    border-radius: 999px;
    padding: 7px 14px;
    font: inherit;
    font-weight: 650;
    background: rgb(255 255 255 / 0.15);
    color: #fff;
    cursor: pointer;
  }
</style>
