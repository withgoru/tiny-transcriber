<script lang="ts">
	import { onMount } from 'svelte';
	import { Button } from '#lib/components/ui/button/index.js';
	import { Input } from '#lib/components/ui/input/index.js';
	import type { Api, ExportFormat, Meeting, Segment, Snapshot } from './api';

	let { api }: { api: Api } = $props();

	/** Seconds without sound before warning. */
	const SILENCE_WARNING = 10;
	const REFRESH_MS = 200;
	/** The recognizer reads no more than this many names (see `app::phrases`). */
	const MAX_NAMES = 64;

	let snapshot = $state<Snapshot>();
	let title = $state('');
	let names = $state('');
	const nameCount = $derived(
		new Set(
			names
				.split(/[\n,]/)
				.map((name) => name.trim())
				.filter(Boolean)
		).size
	);
	let busy = $state(false);
	/** Apart from `busy`: an open save dialog must not block stopping a recording. */
	let saving = $state(false);
	let saved = $state(false);
	let failure = $state('');
	let unread = $state('');
	let chosen = $state<number>();
	let segments = $state<Segment[]>([]);
	/** The state the chosen meeting was in when its transcript was last complete. */
	let settled: string | undefined;
	const recording = $derived(snapshot?.recording);

	const known: Record<string, string> = {
		'no microphone': '마이크를 찾을 수 없습니다.',
		'the disk is full': '디스크 공간이 부족합니다.'
	};

	function explain(error: unknown): string {
		const detail = String(error);
		const found = Object.entries(known).find(([text]) => detail.includes(text));
		return found ? found[1] : detail;
	}

	const two = (n: number) => String(n).padStart(2, '0');

	function clock(seconds: number): string {
		const total = Math.floor(seconds);
		const hours = Math.floor(total / 3600);
		const rest = `${two(Math.floor(total / 60) % 60)}:${two(total % 60)}`;
		return hours > 0 ? `${hours}:${rest}` : rest;
	}

	function date(value: Date): string {
		const day = `${value.getFullYear()}-${two(value.getMonth() + 1)}-${two(value.getDate())}`;
		return `${day} ${two(value.getHours())}:${two(value.getMinutes())}`;
	}

	function label(meeting: Meeting): string {
		switch (meeting.state) {
			case 'recording':
				return '녹음 중';
			case 'transcribing':
				return meeting.progress === null
					? '전사 대기'
					: `전사 중 ${Math.floor(meeting.progress * 100)}%`;
			case 'done':
				return '전사 완료';
			case 'failed':
				return '전사 실패';
		}
	}

	async function refresh() {
		try {
			const next = await api.snapshot();
			snapshot = next;
			unread = '';
			const id = chosen;
			if (id === undefined) return;
			const state = next.meetings.find((meeting) => meeting.id === id)?.state;
			// A transcript only grows while its meeting is transcribed.
			if (state === settled) return;
			const read = await api.transcript(id);
			// Another meeting may have been chosen meanwhile.
			if (id !== chosen) return;
			segments = read;
			settled = state === 'transcribing' ? undefined : state;
		} catch (error) {
			unread = `상태를 읽지 못했습니다. ${explain(error)}`;
		}
	}

	async function act(what: string, action: () => Promise<unknown>) {
		busy = true;
		failure = '';
		try {
			await action();
		} catch (error) {
			failure = `${what} ${explain(error)}`;
		}
		busy = false;
		await refresh();
	}

	async function save(meeting: Meeting, format: ExportFormat) {
		saving = true;
		saved = false;
		failure = '';
		try {
			const when = date(new Date(meeting.created_at * 1000));
			saved = await api.exportTranscript(meeting.id, format, when);
		} catch (error) {
			failure = `저장하지 못했습니다. ${explain(error)}`;
		}
		saving = false;
	}

	function start() {
		const name = title.trim() || `회의 ${date(new Date())}`;
		void act('녹음을 시작하지 못했습니다.', async () => {
			await api.startRecording(name, names);
			title = '';
			names = '';
		});
	}

	async function choose(id: number) {
		chosen = id;
		segments = [];
		saved = false;
		settled = undefined;
		await refresh();
	}

	onMount(() => {
		let timer: ReturnType<typeof setTimeout>;
		let mounted = true;
		// One refresh at a time, however long it takes.
		async function loop() {
			await refresh();
			if (mounted) timer = setTimeout(loop, REFRESH_MS);
		}
		void loop();
		return () => {
			mounted = false;
			clearTimeout(timer);
		};
	});
</script>

{#each [failure, unread].filter(Boolean) as message (message)}
	<p role="alert" class="text-destructive">{message}</p>
{/each}

{#if snapshot}
	{#if snapshot.recording_error}
		<p role="alert" class="text-destructive">
			녹음이 중단됐습니다. {explain(snapshot.recording_error)}
		</p>
	{/if}

	{#if recording}
		<section class="flex flex-col items-start gap-2">
			<p>녹음 중 {clock(recording.seconds)}</p>
			<meter class="w-64" aria-label="마이크 입력" min="0" max="1" value={recording.level}></meter>
			{#if recording.problem}
				<p role="alert" class="text-destructive">
					녹음되지 않고 있습니다. 마이크 연결을 확인해 주세요.
				</p>
			{:else if recording.silent_seconds >= SILENCE_WARNING}
				<p role="alert" class="text-destructive">
					{Math.floor(recording.silent_seconds)}초 동안 소리가 들리지 않습니다. 마이크를 확인해
					주세요.
				</p>
			{/if}
			<Button
				variant="destructive"
				disabled={busy}
				onclick={() => act('녹음 정지 실패.', () => api.stopRecording())}
			>
				녹음 정지
			</Button>
		</section>
	{:else}
		<form
			class="flex flex-col items-start gap-2"
			onsubmit={(event) => {
				event.preventDefault();
				start();
			}}
		>
			<div class="flex w-full gap-2">
				<Input aria-label="회의 제목" placeholder="회의 제목" bind:value={title} />
				<Button type="submit" disabled={busy}>녹음 시작</Button>
			</div>
			<textarea
				class="w-full rounded-lg border border-input bg-transparent px-2.5 py-1 text-sm"
				rows="2"
				aria-label="고유명사"
				placeholder="고유명사 (사람·제품 이름, 줄이나 쉼표로 구분)"
				bind:value={names}></textarea>
			{#if nameCount > MAX_NAMES}
				<p role="alert" class="text-sm text-destructive">
					앞의 {MAX_NAMES}개만 반영됩니다. ({nameCount}개 입력)
				</p>
			{:else if nameCount > 0}
				<p class="text-sm text-muted-foreground">{nameCount}개 / {MAX_NAMES}개</p>
			{/if}
		</form>
	{/if}

	<ul class="flex flex-col gap-3">
		{#each snapshot.meetings as meeting (meeting.id)}
			<li class="flex flex-col items-start gap-1 border-t pt-3">
				<Button variant="link" class="h-auto p-0" onclick={() => choose(meeting.id)}>
					{meeting.title}
				</Button>
				<p class="text-sm text-muted-foreground">{date(new Date(meeting.created_at * 1000))}</p>
				<p class="text-sm">{label(meeting)}</p>
				{#if meeting.lost_seconds >= 1}
					<p class="text-sm">녹음에서 {Math.round(meeting.lost_seconds)}초가 빠졌습니다</p>
				{/if}
				{#if meeting.state === 'failed'}
					{#if meeting.error}
						<p class="text-sm text-destructive">{explain(meeting.error)}</p>
					{/if}
					<Button
						variant="outline"
						size="sm"
						disabled={busy}
						onclick={() =>
							act('다시 시도하지 못했습니다.', () => api.retryTranscription(meeting.id))}
					>
						다시 시도
					</Button>
				{/if}
				{#if chosen === meeting.id}
					{#if segments.length > 0 && (meeting.state === 'done' || meeting.state === 'failed')}
						<div class="flex items-center gap-2">
							<Button
								variant="outline"
								size="sm"
								disabled={saving}
								onclick={() => save(meeting, 'markdown')}
							>
								Markdown으로 저장
							</Button>
							<Button
								variant="outline"
								size="sm"
								disabled={saving}
								onclick={() => save(meeting, 'text')}
							>
								TXT로 저장
							</Button>
							{#if saved}
								<p role="status" class="text-sm">저장했습니다.</p>
							{/if}
						</div>
					{/if}
					<ol class="flex flex-col gap-1">
						{#each segments as segment (`${segment.track} ${segment.start_s}`)}
							<li class="flex gap-3">
								<span class="text-muted-foreground tabular-nums">{clock(segment.start_s)}</span>
								<span>{segment.text}</span>
							</li>
						{/each}
					</ol>
				{/if}
			</li>
		{/each}
	</ul>
{/if}
