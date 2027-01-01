<script lang="ts">
	import Meetings from '#lib/Meetings.svelte';
	import { tauriApi } from '#lib/api.js';
</script>

<main class="flex flex-col gap-4 p-6">
	<h1 class="text-xl font-semibold">tiny-transcriber</h1>
	<Meetings api={tauriApi} />
</main>
