// Downloads the models the app bundles, from a pinned tinyasr commit, and verifies them.
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gunzipSync } from 'node:zlib';

// The same commit as the vendored source (vendor/tinyasr/VENDORED.md).
const BASE =
	'https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/models';

export const MODELS = [
	{
		name: 'ko.tzf',
		url: `${BASE}/ko.tzf.gz`,
		compressedSha256: '90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0',
		sha256: 'e35c44fd5da9f41daed7a7a2f18ef5cf3c00946a828de698258a28dce367dc4b'
	},
	{
		name: 'silero_vad.onnx',
		url: `${BASE}/silero_vad.onnx.gz`,
		compressedSha256: '4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13',
		sha256: 'f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31'
	}
];

/** @param {Buffer} data */
const sha256 = (data) => createHash('sha256').update(data).digest('hex');

/** @param {string} url */
async function downloadFile(url) {
	const response = await fetch(url);
	if (!response.ok) throw new Error(`Download failed (${response.status}): ${url}`);
	return Buffer.from(await response.arrayBuffer());
}

/**
 * @param {string} path
 * @param {string} expected
 */
function isVerified(path, expected) {
	try {
		return sha256(readFileSync(path)) === expected;
	} catch (error) {
		if (/** @type {NodeJS.ErrnoException} */ (error).code === 'ENOENT') return false;
		throw error;
	}
}

/**
 * @param {Buffer} data
 * @param {string} expected
 * @param {string} name
 */
function verify(data, expected, name) {
	if (sha256(data) !== expected) throw new Error(`SHA-256 mismatch for ${name}`);
}

/**
 * @param {(typeof MODELS)[number]} model
 * @param {string} dir
 * @param {(url: string) => Promise<Buffer>} [download]
 */
export async function fetchModel(model, dir, download = downloadFile) {
	const path = join(dir, model.name);
	if (isVerified(path, model.sha256)) return;

	const compressed = await download(model.url);
	verify(compressed, model.compressedSha256, model.name);
	const content = gunzipSync(compressed);
	verify(content, model.sha256, model.name);

	mkdirSync(dir, { recursive: true });
	// Rename into place so that an interrupted write never looks like a model.
	writeFileSync(`${path}.part`, content);
	renameSync(`${path}.part`, path);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
	const dir = fileURLToPath(new URL('../models', import.meta.url));
	for (const model of MODELS) {
		await fetchModel(model, dir);
		console.log(`ok ${model.name}`);
	}
}
