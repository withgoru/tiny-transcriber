// @vitest-environment node
import { createHash } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';
import { expect, test, vi } from 'vitest';
import { fetchModel } from './fetch-models.mjs';

const content = Buffer.from('model weights');
const compressed = gzipSync(content);
const sha256 = (data: Buffer) => createHash('sha256').update(data).digest('hex');
const model = {
	name: 'test.bin',
	url: 'https://example.invalid/test.bin.gz',
	compressedSha256: sha256(compressed),
	sha256: sha256(content)
};
const newDir = () => mkdtempSync(join(tmpdir(), 'models-'));

test('downloads, verifies and decompresses a model', async () => {
	const dir = newDir();

	await fetchModel(model, dir, async () => compressed);

	expect(readFileSync(join(dir, 'test.bin'))).toEqual(content);
});

test('rejects a download whose hash differs and writes nothing', async () => {
	const dir = newDir();

	const result = fetchModel(model, dir, async () => gzipSync('tampered'));

	await expect(result).rejects.toThrow('SHA-256 mismatch for test.bin');
	expect(existsSync(join(dir, 'test.bin'))).toBe(false);
});

test('does not download a model that is already verified', async () => {
	const dir = newDir();
	writeFileSync(join(dir, 'test.bin'), content);
	const download = vi.fn(async () => compressed);

	await fetchModel(model, dir, download);

	expect(download).not.toHaveBeenCalled();
});

test('replaces a damaged local file', async () => {
	const dir = newDir();
	writeFileSync(join(dir, 'test.bin'), 'half');

	await fetchModel(model, dir, async () => compressed);

	expect(readFileSync(join(dir, 'test.bin'))).toEqual(content);
});
