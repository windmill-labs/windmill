import { describe, expect, it } from 'vitest'
import { appNavigationTarget } from './appNavigation'

const origin = 'https://wm.example.com'
const target = (href: string) => appNavigationTarget(href, origin)?.href

describe('appNavigationTarget', () => {
	it('follows app views and other sites', () => {
		expect(target('/apps/get/u/a/app?x=1#tab')).toBe(`${origin}/apps/get/u/a/app?x=1#tab`)
		expect(target('/a/my-app')).toBe(`${origin}/a/my-app`)
		expect(target('/public/ws/abc')).toBe(`${origin}/public/ws/abc`)
		expect(target(`${origin}/apps/get/u/a/other`)).toBe(`${origin}/apps/get/u/a/other`)
		expect(target('https://docs.example.org/page')).toBe('https://docs.example.org/page')
	})

	it('does not follow other pages of this instance', () => {
		for (const href of [
			'/apps/edit/u/a/app',
			'/apps/add?hub=1',
			'/apps_raw/edit/u/a/app',
			'/user/login',
			'/oauth/callback/x',
			'/api/version',
			'/apps/get/../edit/u/a/app',
			'//other.example.org/x',
			'javascript:alert(1)',
			'edit'
		]) {
			expect(target(href), href).toBeUndefined()
		}
	})
})
