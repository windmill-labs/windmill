import { describe, expect, it } from 'vitest'
import { appNavigationTarget } from './appNavigation'

const origin = 'https://wm.example.com'
const target = (href: string) => appNavigationTarget(href, origin)?.href

describe('appNavigationTarget', () => {
	it('follows app views and other sites', () => {
		expect(target('/apps/get/u/a/app?x=1#tab')).toBe(`${origin}/apps/get/u/a/app?x=1#tab`)
		expect(target('/apps_raw/get/u/a/raw')).toBe(`${origin}/apps_raw/get/u/a/raw`)
		expect(target('/a/my-app')).toBe(`${origin}/a/my-app`)
		expect(target('/public/ws/abc')).toBe(`${origin}/public/ws/abc`)
		expect(target(`${origin}/apps/get/u/a/other`)).toBe(`${origin}/apps/get/u/a/other`)
		expect(target('https://docs.example.org/page')).toBe('https://docs.example.org/page')
	})

	it('does not follow other pages of this instance', () => {
		for (const href of [
			'/apps/edit/u/a/app',
			'/apps/add?hub=1',
			'/apps/add?template=u/a/app',
			'/apps_raw/add?template=u/a/app',
			'/apps_raw/edit/u/a/app',
			'/apps_raw/get/../edit/u/a/app',
			'/apps/get_raw/1/u/a/app',
			'/app_embed/ws/u/a/app',
			'/sessions',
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
