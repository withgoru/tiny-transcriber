import { fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import type { Api, Meeting, RecordingStatus, Snapshot } from './api';
import Meetings from './Meetings.svelte';

const meeting = (over: Partial<Meeting>): Meeting => ({
	id: 1,
	title: '주간 회의',
	created_at: 0,
	state: 'done',
	error: null,
	progress: null,
	lost_seconds: 0,
	...over
});

const recording = (over: Partial<RecordingStatus> = {}): RecordingStatus => ({
	meeting_id: 2,
	seconds: 65,
	level: 0.5,
	silent_seconds: 0,
	problem: null,
	...over
});

function fake(initial: Partial<Snapshot> = {}) {
	const state: Snapshot = { recording: null, recording_error: null, meetings: [], ...initial };
	const api = {
		snapshot: vi.fn(async () => structuredClone(state)),
		startRecording: vi.fn(async () => {
			state.recording = recording();
			return 2;
		}),
		stopRecording: vi.fn(async () => {
			state.recording = null;
		}),
		transcript: vi.fn(async () => [
			{ track: 'mic' as const, start_s: 61.5, end_s: 63, text: '안녕하세요' }
		]),
		retryTranscription: vi.fn(async () => {}),
		exportTranscript: vi.fn(async () => true)
	} satisfies Api;
	return { api, state };
}

/** Lets pending calls resolve and the next refresh happen. */
const tick = () => vi.advanceTimersByTimeAsync(250);

beforeEach(() => {
	vi.useFakeTimers();
});
afterEach(() => {
	vi.useRealTimers();
});

const button = (name: string) => screen.queryByRole('button', { name });

test('offers to start a recording, then to stop it', async () => {
	const { api } = fake();
	render(Meetings, { api });
	await tick();
	expect(button('녹음 정지')).toBeNull();

	await fireEvent.input(screen.getByLabelText('회의 제목'), { target: { value: '설계 검토' } });
	await fireEvent.click(button('녹음 시작')!);
	await tick();

	expect(api.startRecording).toHaveBeenCalledWith('설계 검토', '');
	expect(button('녹음 시작')).toBeNull();
	expect(screen.getByText('녹음 중 01:05')).toBeDefined();
	expect((screen.getByLabelText('마이크 입력') as HTMLMeterElement).value).toBe(0.5);

	await fireEvent.click(button('녹음 정지')!);
	await tick();
	expect(api.stopRecording).toHaveBeenCalled();
	expect(button('녹음 시작')).not.toBeNull();
});

test('names a meeting after the time when no title is given', async () => {
	vi.setSystemTime(new Date(2027, 0, 2, 9, 5));
	const { api } = fake();
	render(Meetings, { api });
	await tick();

	await fireEvent.click(button('녹음 시작')!);

	expect(api.startRecording).toHaveBeenCalledWith('회의 2027-01-02 09:05', '');
});

test('warns when nothing has been heard for a while', async () => {
	const { api, state } = fake({ recording: recording({ silent_seconds: 9 }) });
	render(Meetings, { api });
	await tick();
	expect(screen.queryByRole('alert')).toBeNull();

	state.recording = recording({ silent_seconds: 10 });
	await tick();

	expect(screen.getByRole('alert').textContent).toContain('소리가 들리지 않습니다');
});

test('warns when no audio is coming in', async () => {
	const { api } = fake({ recording: recording({ problem: 'no microphone' }) });
	render(Meetings, { api });
	await tick();

	expect(screen.getByRole('alert').textContent).toContain('녹음되지 않고 있습니다');
});

test('says why a recording ended by itself', async () => {
	const { api } = fake({ recording_error: 'the disk is full' });
	render(Meetings, { api });
	await tick();

	expect(screen.getByRole('alert').textContent).toContain('녹음이 중단됐습니다');
	expect(screen.getByRole('alert').textContent).toContain('디스크 공간이 부족합니다');
});

test('says why a recording could not start', async () => {
	const { api } = fake();
	api.startRecording.mockRejectedValue('no microphone');
	render(Meetings, { api });
	await tick();

	await fireEvent.click(button('녹음 시작')!);
	await tick();

	expect(screen.getByRole('alert').textContent).toContain('마이크를 찾을 수 없습니다');
});

test('shows how far each meeting has got', async () => {
	const { api } = fake({
		meetings: [
			meeting({ id: 4, state: 'transcribing', progress: 0.424 }),
			meeting({ id: 3, state: 'transcribing' }),
			meeting({ id: 2, state: 'done', lost_seconds: 2.4 })
		]
	});
	render(Meetings, { api });
	await tick();

	expect(screen.getByText('전사 중 42%')).toBeDefined();
	expect(screen.getByText('전사 대기')).toBeDefined();
	expect(screen.getByText('전사 완료')).toBeDefined();
	expect(screen.getByText('녹음에서 2초가 빠졌습니다')).toBeDefined();
});

test('can record while an earlier meeting is transcribed', async () => {
	const { api } = fake({ meetings: [meeting({ state: 'transcribing', progress: 0.1 })] });
	render(Meetings, { api });
	await tick();

	expect((button('녹음 시작') as HTMLButtonElement).disabled).toBe(false);
});

test('shows a failed transcription and retries it', async () => {
	const { api } = fake({ meetings: [meeting({ state: 'failed', error: 'model is broken' })] });
	render(Meetings, { api });
	await tick();
	expect(screen.getByText('전사 실패')).toBeDefined();
	expect(screen.getByText('model is broken')).toBeDefined();

	await fireEvent.click(button('다시 시도')!);

	expect(api.retryTranscription).toHaveBeenCalledWith(1);
});

test('shows the transcript of the chosen meeting', async () => {
	const { api } = fake({ meetings: [meeting({})] });
	render(Meetings, { api });
	await tick();

	await fireEvent.click(button('주간 회의')!);
	await tick();

	expect(api.transcript).toHaveBeenCalledWith(1);
	expect(screen.getByText('01:01')).toBeDefined();
	expect(screen.getByText('안녕하세요')).toBeDefined();
});

test('translates the error of a failed transcription', async () => {
	const { api } = fake({ meetings: [meeting({ state: 'failed', error: 'the disk is full' })] });
	render(Meetings, { api });
	await tick();

	expect(screen.getByText('디스크 공간이 부족합니다.')).toBeDefined();
});

test('drops the refresh error once the state can be read again', async () => {
	const { api } = fake();
	api.snapshot.mockRejectedValueOnce('database error: busy');
	render(Meetings, { api });
	await vi.advanceTimersByTimeAsync(0);
	expect(screen.getByRole('alert').textContent).toContain('상태를 읽지 못했습니다');

	await tick();

	expect(screen.queryByRole('alert')).toBeNull();
});

test('reads a finished transcript once, and a growing one again', async () => {
	const { api, state } = fake({ meetings: [meeting({ state: 'transcribing' })] });
	render(Meetings, { api });
	await tick();
	await fireEvent.click(button('주간 회의')!);
	await tick();
	await tick();
	expect(api.transcript.mock.calls.length).toBeGreaterThan(2);

	state.meetings = [meeting({ state: 'done' })];
	await tick();
	api.transcript.mockClear();
	await tick();
	await tick();

	expect(api.transcript).not.toHaveBeenCalled();
});

test('does not show an earlier transcript under the meeting chosen after it', async () => {
	const { api } = fake({ meetings: [meeting({ id: 2, title: '둘째' }), meeting({})] });
	let answer: (segments: unknown[]) => void = () => {};
	api.transcript.mockImplementationOnce(
		() => new Promise((resolve) => (answer = resolve as typeof answer))
	);
	api.transcript.mockImplementation(async () => []);
	render(Meetings, { api });
	await tick();

	await fireEvent.click(button('주간 회의')!);
	await fireEvent.click(button('둘째')!);
	answer([{ track: 'mic', start_s: 0, end_s: 1, text: '첫째의 말' }]);
	await vi.advanceTimersByTimeAsync(0);

	expect(screen.queryByText('첫째의 말')).toBeNull();
});

async function openMeeting() {
	await tick();
	await fireEvent.click(button('주간 회의')!);
	await tick();
}

test.each([
	['Markdown으로 저장', 'markdown'],
	['TXT로 저장', 'text']
])('saves the transcript with "%s"', async (name, format) => {
	const created = new Date(2027, 0, 2, 9, 5).getTime() / 1000;
	const { api } = fake({ meetings: [meeting({ created_at: created })] });
	render(Meetings, { api });
	await openMeeting();

	await fireEvent.click(button(name)!);
	await tick();

	expect(api.exportTranscript).toHaveBeenCalledWith(1, format, '2027-01-02 09:05');
	expect(screen.getByRole('status').textContent).toBe('저장했습니다.');
});

test('says nothing when no place to save was chosen', async () => {
	const { api } = fake({ meetings: [meeting({})] });
	api.exportTranscript.mockResolvedValue(false);
	render(Meetings, { api });
	await openMeeting();

	await fireEvent.click(button('TXT로 저장')!);
	await tick();

	expect(screen.queryByRole('status')).toBeNull();
	expect(screen.queryByRole('alert')).toBeNull();
});

test('says why the transcript could not be saved', async () => {
	const { api } = fake({ meetings: [meeting({})] });
	api.exportTranscript.mockRejectedValue('the disk is full');
	render(Meetings, { api });
	await openMeeting();

	await fireEvent.click(button('TXT로 저장')!);
	await tick();

	expect(screen.getByRole('alert').textContent).toContain('저장하지 못했습니다');
	expect(screen.getByRole('alert').textContent).toContain('디스크 공간이 부족합니다');
});

test('offers no file while the transcript is still being made', async () => {
	const { api } = fake({ meetings: [meeting({ state: 'transcribing' })] });
	render(Meetings, { api });
	await openMeeting();

	expect(screen.getByText('안녕하세요')).toBeDefined();
	expect(button('TXT로 저장')).toBeNull();
});

test('can still stop the recording while the save dialog is open', async () => {
	const { api } = fake({ recording: recording(), meetings: [meeting({})] });
	api.exportTranscript.mockImplementation(() => new Promise(() => {}));
	render(Meetings, { api });
	await openMeeting();

	await fireEvent.click(button('TXT로 저장')!);

	expect((button('녹음 정지') as HTMLButtonElement).disabled).toBe(false);
	expect((button('TXT로 저장') as HTMLButtonElement).disabled).toBe(true);
});

const names = () => screen.getByLabelText('고유명사') as HTMLTextAreaElement;

test('sends the names typed for a meeting, one per line', async () => {
	const { api } = fake();
	render(Meetings, { api });
	await tick();

	await fireEvent.input(names(), { target: { value: '몰도바\n동방정교' } });
	await fireEvent.click(button('녹음 시작')!);

	expect(api.startRecording).toHaveBeenCalledWith(expect.any(String), '몰도바\n동방정교');
});

test('says how many names will be used', async () => {
	const { api } = fake();
	render(Meetings, { api });
	await tick();

	await fireEvent.input(names(), { target: { value: ' 가나 \n\n다라, 가나' } });

	expect(screen.getByText('2개 / 64개')).toBeDefined();
	expect(screen.queryByRole('alert')).toBeNull();
});

test('warns when there are more names than are read', async () => {
	const { api } = fake();
	render(Meetings, { api });
	await tick();
	const many = Array.from({ length: 65 }, (_, n) => `이름${n}`).join('\n');

	await fireEvent.input(names(), { target: { value: many } });

	expect(screen.getByRole('alert').textContent).toContain('앞의 64개만');
});
