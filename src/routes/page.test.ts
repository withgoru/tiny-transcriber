import { render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import Page from './+page.svelte';

test('shows the app name as the page heading', () => {
	render(Page);
	expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('tiny-transcriber');
});
