import { describe, expect, it } from 'vitest'
import { cssHasActingApiUrl, isActingInstanceApiUrl, srcsetHasActingApiUrl } from './instanceApiUrl'

const page = 'https://wm.example.com/scripts/get/u/admin/doc?workspace=demo'
const run = '/api/w/demo/jobs/run_wait_result/p/u/admin/s'

describe('isActingInstanceApiUrl', () => {
	it.each([
		run,
		`https://wm.example.com${run}`,
		'/api/w/demo/jobs/run_and_stream/h/abc',
		'/api/w/demo/jobs_u/resume/0000/0/sig',
		'/api/w/demo/capture_u/http/script/u/a/b',
		'/api/r/my/route',
		'/api/auth/logout',
		'/api/users/refresh_token',
		'/api/oauth/connect/github',
		'/api/mcp/oauth/start',
		'../../../../../api/w/demo/jobs/run_wait_result/p/u/admin/s',
		'/x\\..\\api\\w\\demo\\jobs\\run_wait_result\\p\\u\\a\\s',
		'/x/%2e%2e/api/w/demo/jobs/run_wait_result/p/u/a/s',
		'/x/..%2fapi/w/demo/jobs/run_wait_result/p/u/a/s',
		'/API/W/demo/JOBS/run_wait_result/p/u/a/s'
	])('drops %s', (value) => {
		expect(isActingInstanceApiUrl(value, page)).toBe(true)
	})

	it.each([
		`https://other.example.com${run}`,
		'/api/w/demo/job_helpers/load_image_preview?file_key=a.png',
		'/api/w/demo/jobs_u/get_root_job_id/abc',
		'/api/w/demo/scripts/get/p/u/a/b',
		'/static/logo.png',
		'/apis/run',
		'data:image/png;base64,AAAA',
		'::not a url'
	])('keeps %s', (value) => {
		expect(isActingInstanceApiUrl(value, page)).toBe(false)
	})
})

describe('srcset and css', () => {
	it('finds an acting address among srcset candidates', () => {
		expect(srcsetHasActingApiUrl(`/a.png 1x, ${run} 2x`, page)).toBe(true)
		expect(srcsetHasActingApiUrl('/a.png 1x, https://cdn.example.com/b.png 2x', page)).toBe(false)
	})

	it('finds an acting address in url() and @import', () => {
		expect(cssHasActingApiUrl(`background: url("${run}")`, page)).toBe(true)
		expect(cssHasActingApiUrl(`@import '${run}';`, page)).toBe(true)
		expect(cssHasActingApiUrl('background: url(/static/bg.png)', page)).toBe(false)
	})

	it('reads CSS escapes and SVG url() attribute values', () => {
		expect(cssHasActingApiUrl('background: url(\\2f api\\2fw/demo/jobs/run/p/u/a/s)', page)).toBe(true)
		expect(cssHasActingApiUrl('background: url(\\00002Fapi/w/demo/jobs/run/p/u/a/s)', page)).toBe(true)
		expect(cssHasActingApiUrl(`url(${run}#f)`, page)).toBe(true)
		expect(cssHasActingApiUrl(`background: image-set("${run}" 1x)`, page)).toBe(true)
		expect(cssHasActingApiUrl('url(#local-filter)', page)).toBe(false)
	})
})
