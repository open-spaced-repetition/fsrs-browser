import { test, expect } from '@playwright/test'
import { goHome } from './util'

test('check memory state', async ({ page }) => {
	await goHome(page)
	await page.getByRole('button', { name: 'Calculate Memory State' }).click()
	await expect
		.poll(
			async () => {
				let memoryStateText = await page
					.locator('#memoryStateResponse')
					.innerText()
				return memoryStateText.split(',').map((x) => Math.round(parseFloat(x)))
			},
			{
				intervals: [200],
			},
		)
		.toEqual([19, 3, 457])
})

test('FSRS-7 reschedules using the complete example state', async ({
	page,
}) => {
	await goHome(page)
	await page.getByRole('button', { name: 'Calculate Next Interval' }).click()
	await expect
		.poll(async () =>
			Number(await page.locator('#nextIntervalResponse').innerText()),
		)
		.toBeCloseTo(52.5115, 3)
})

test('scheduling distinguishes new cards, complete states and partial states', async ({
	page,
}) => {
	await goHome(page)
	const result = await page.evaluate(async () => {
		const url = '/node_modules/fsrs-browser/fsrs_browser.js'
		const api: typeof import('fsrs-browser/fsrs_browser') = await import(url)
		await api.default()
		const v7 = new api.Fsrs()
		const v6 = new api.Fsrs(api.FSRS6_DEFAULT_PARAMETERS())
		const pair = new Float32Array([10, 5])
		const before = v7.memoryState(
			new Uint32Array([3, 3]),
			new Float32Array([0, 3]),
		)
		function expectError(call: () => unknown, message: string) {
			try {
				call()
			} catch (error) {
				if (error instanceof Error && error.message.includes(message)) return
				throw error
			}
			throw new Error(
				`Expected ${call} to throw an error containing "${message}"`,
			)
		}
		expectError(() => v7.nextIntervalForState(pair, 0.9), 'stabilityFast')
		expectError(() => v7.nextStates(pair, 0.9, 1), 'stabilityFast')
		expectError(
			() => v7.nextStates(Float32Array.of(10, 5, NaN), 0.9, 1),
			'finite',
		)
		expectError(() => v6.nextStates(Float32Array.of(10), 0.9, 1), '2 or 3')
		expectError(
			() => v6.nextIntervalForState(new Float32Array(4), 0.9),
			'2 or 3',
		)
		for (const retention of [0, 1, NaN]) {
			expectError(() => v7.nextIntervalForState(before, retention), '(0, 1)')
			expectError(() => v7.nextStates(undefined, retention, 0), '(0, 1)')
		}
		// The old new-card signature would silently pass an undefined retention.
		expectError(
			() => Reflect.apply(v7.nextStates, v7, [undefined, undefined, 0.9, 0]),
			'desired_retention',
		)
		return {
			highRetention: v7.nextIntervalForState(before, 0.999),
			highRetentionReview: v7.nextStates(before, 0.999, 6).good.interval,
			legacy: 'nextInterval' in v7,
			newCard: v7.nextStates(undefined, 0.9, 0).good.interval,
			review: v7.nextStates(before, 0.9, 6).good.interval,
			v6Interval: v6.nextIntervalForState(pair, 0.9),
			v6Review: v6.nextStates(pair, 0.9, 1.5).good.interval,
			v6NewCard: v6.nextStates(null, 0.9, 0).good.interval,
		}
	})
	expect(result.highRetention).toBeGreaterThan(0)
	expect(result.highRetentionReview).toBeGreaterThan(0)
	expect(result.legacy).toBe(false)
	expect(result.newCard).toBeCloseTo(4.7777, 3)
	expect(result.review).toBeCloseTo(52.5115, 3)
	expect(result.v6Interval).toBeCloseTo(10, 3)
	expect(result.v6Review).toBeCloseTo(15.8253, 3)
	expect(result.v6NewCard).toBeCloseTo(2.3065, 3)
})

test('check extended api', async ({ page }) => {
	await goHome(page)
	await page.getByRole('button', { name: 'Check Extended API' }).click()
	await expect(page.locator('#extendedApiPassedResult')).toHaveText('Passed!')
})

test('selects FSRS-6 for calculations and example training', async ({
	page,
}) => {
	await goHome(page)
	const version = page.getByRole('combobox', { name: 'FSRS version' })
	await expect(version).toHaveValue('7')
	await version.selectOption({ label: 'FSRS-6' })
	await page.getByRole('button', { name: 'Calculate Memory State' }).click()
	const state = page.locator('#memoryStateResponse')
	await expect
		.poll(async () =>
			(await state.innerText()).split(',').map((x) => Math.round(Number(x))),
		)
		.toEqual([36, 2, 36])
	await page.getByRole('button', { name: 'Calculate Next Interval' }).click()
	await expect(page.locator('#nextIntervalResponse')).toHaveText(/^36\.141/)
	await page.getByRole('button', { name: 'Train with example file' }).click()
	const parameters = page.locator('#parametersResult')
	await expect
		.poll(async () => (await parameters.innerText()).split(',').length, {
			timeout: 20_000,
		})
		.toBe(21)
	await version.selectOption({ label: 'FSRS-7' })
	await expect(state).toBeEmpty()
	await expect(parameters).toBeEmpty()
	await page.getByRole('button', { name: 'Calculate Next Interval' }).click()
	await expect(page.locator('#nextIntervalResponse')).toHaveText(/^52\.511/)
})

test('check progress and parameters', async ({ page }) => {
	await goHome(page)
	const progress = await page.locator('#progressNumbers').innerText()
	expect(progress).toEqual('0/0')
	await page.getByRole('button', { name: 'Train with example file' }).click()
	await expect
		.poll(
			async () => {
				let progress = await page.locator('#progressNumbers').innerText()
				let [n, d] = progress.split('/').map((x) => Math.round(parseInt(x)))
				return {
					numeratorLargerThan0: n > 0,
					numeratorNoMoreThanDenominator: n <= d,
					denominatorIsLarge: d > 100,
				}
			},
			{
				message: 'Progress goes up',
				timeout: 20_000,
				intervals: [200],
			},
		)
		.toEqual({
			numeratorLargerThan0: true,
			numeratorNoMoreThanDenominator: true,
			denominatorIsLarge: true,
		})
	await expect
		.poll(
			async () => {
				let parameters = await page.locator('#parametersResult').innerText()
				return parameters.split(',').length
			},
			{
				timeout: 20_000,
				intervals: [200],
			},
		)
		.toEqual(34)
})

test('reads final training counts before the first polling tick', async ({
	page,
}) => {
	await goHome(page)
	await page.clock.install({ time: 0 })
	await page.clock.pauseAt(1_000)
	await page
		.getByRole('button', { name: 'Train with example file' })
		.dispatchEvent('click')
	await expect(page.locator('#parametersResult')).not.toBeEmpty({
		timeout: 20_000,
	})
	const counts = await page.locator('#progressNumbers').innerText()
	const [processed, total] = counts.split('/').map(Number)
	expect(processed).toBeGreaterThan(0)
	expect(processed).toBeLessThanOrEqual(total)
	expect(total).toBeGreaterThan(100)
})
