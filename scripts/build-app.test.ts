// @vitest-environment node
import { spawnSync } from 'node:child_process';
import { expect, test } from 'vitest';

test('refuses to build without a fixed signing identity', () => {
	const env = { ...process.env, APPLE_SIGNING_IDENTITY: '' };

	const result = spawnSync('bash', ['scripts/build-app.sh'], { env, encoding: 'utf8' });

	expect(result.status).toBe(2);
	expect(result.stderr).toContain('APPLE_SIGNING_IDENTITY');
});
