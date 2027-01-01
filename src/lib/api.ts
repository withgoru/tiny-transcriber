import { invoke } from '@tauri-apps/api/core';

export type MeetingState = 'recording' | 'transcribing' | 'done' | 'failed';

export interface Meeting {
	id: number;
	title: string;
	/** Seconds since 1970. */
	created_at: number;
	state: MeetingState;
	error: string | null;
	/** From 0 to 1 while this meeting is being transcribed. */
	progress: number | null;
	lost_seconds: number;
}

export interface RecordingStatus {
	meeting_id: number;
	seconds: number;
	level: number;
	silent_seconds: number;
	problem: string | null;
}

export interface Snapshot {
	recording: RecordingStatus | null;
	recording_error: string | null;
	meetings: Meeting[];
}

export interface Segment {
	track: 'mic' | 'system';
	start_s: number;
	end_s: number;
	text: string;
}

export type ExportFormat = 'markdown' | 'text';

export interface Api {
	snapshot(): Promise<Snapshot>;
	/** `names` are separated by line breaks or commas. */
	startRecording(title: string, names: string): Promise<number>;
	stopRecording(): Promise<void>;
	transcript(id: number): Promise<Segment[]>;
	retryTranscription(id: number): Promise<void>;
	/** `false` if the user chose nowhere to save. */
	exportTranscript(id: number, format: ExportFormat, date: string): Promise<boolean>;
}

export const tauriApi: Api = {
	snapshot: () => invoke('snapshot'),
	startRecording: (title, names) => invoke('start_recording', { title, names }),
	stopRecording: () => invoke('stop_recording'),
	transcript: (id) => invoke('transcript', { id }),
	retryTranscription: (id) => invoke('retry_transcription', { id }),
	exportTranscript: (id, format, date) => invoke('export_transcript', { id, format, date })
};
