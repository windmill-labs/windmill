import { expect, test } from '@playwright/test'

test('warns about expression references before renaming an app component', async ({ page }) => {
	await page.goto('/apps/add')
	await page.getByRole('button', { name: 'Text Input', exact: true }).click()
	await page.getByRole('button', { name: 'Open component ID editor' }).click()
	await expect(page.getByText('Update references after renaming')).toBeVisible()
})
