<script>
  import { onMount } from 'svelte';
  import { hub } from './lib/hub.svelte.js';
  import Maison from './maison/Maison.svelte';
  import { mayLeave } from './lib/leave.js';
  import { watchPress } from './lib/press.js';

  // Two faces, one shell: « Maison » for the family (default), « Atelier »
  // (a page of it) for tinkering with every device. Routes live in the hash.
  const read = () => location.hash.replace(/^#\/?/, '');
  let route = $state(read());
  // Where the person is going: the menu shows it at once, the page follows
  // when that is on the screen (building one takes a wall screen a while).
  let going = $state(read());
  function painted(then) {
    if (document.hidden) return then();
    let done = false;
    const once = () => {
      if (!done) then();
      done = true;
    };
    requestAnimationFrame(() => setTimeout(once));
    setTimeout(once, 100); // a window that draws nothing
  }

  onMount(() => {
    const update = (e) => {
      const next = read();
      // A page with unsaved work may keep the person on it: the address
      // goes back to it, without a new history entry nor a new event.
      if (next !== route && !mayLeave()) {
        history.replaceState(history.state, '', e.oldURL);
        return;
      }
      going = next;
      painted(() => {
        if (going === next) route = next;
      });
    };
    addEventListener('hashchange', update);
    return () => removeEventListener('hashchange', update);
  });

  onMount(() => watchPress());

  // The Atelier is for owners: anyone else lands back on the house.
  const atelier = $derived(route === 'atelier' || route.startsWith('atelier/'));
  const allowed = $derived(hub.session.atelier !== false);
  $effect(() => {
    if (atelier && !allowed) location.replace('#/');
  });
</script>

<Maison route={atelier && !allowed ? '' : route} going={atelier && !allowed ? '' : going} />
