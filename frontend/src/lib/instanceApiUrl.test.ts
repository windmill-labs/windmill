import { describe, expect, it } from 'vitest'
import {
	cssHasInstanceApiUrl,
	isInstanceApiSubresource,
	srcsetHasInstanceApiUrl
} from './instanceApiUrl'

const page = 'https://wm.example.com/scripts/get/abc?workspace=demo'

describe('isInstanceApiSubresource', () => {
	it.each([
		'/api/w/demo/jobs/run_wait_result/p/u/x/y?payload=e30',
		'../../api/w/demo/jobs/run_wait_result/p/u/x/y',
		'https://wm.example.com/api/w/demo/jobs/run_and_stream/f/u/x/y',
		'//wm.example.com/api/users/logout',
		'/x\\..\\api\\w\\demo\\jobs\\run_wait_result\\p\\u\\x\\y',
		'/x/%2e%2e/api/w/demo/jobs_u/resume/a/0/b',
		'/x/..%2fapi/w/demo/jobs/run_wait_result/p/u/x/y',
		'/API/w/demo/jobs/run_wait_result/p/u/x/y',
		'/api'
	])('drops %s', (url) => {
		expect(isInstanceApiSubresource(url, page)).toBe(true)
	})

	it.each([
		'https://images.example.org/api/logo.png',
		'/static/logo.png',
		'/apis/logo.png',
		'data:image/png;base64,AAAA',
		'/api/w/demo/job_helpers/load_image_preview?file_key=a.png',
		'/api/w/demo/job_helpers/download_s3_file?file_key=a.png',
		'/api/w/demo/apps_u/download_s3_file/f/app/x?s3=a.png',
		'not a url ::'
	])('keeps %s', (url) => {
		expect(isInstanceApiSubresource(url, page)).toBe(false)
	})

	it('keeps a file preview path only when the whole path is one', () => {
		expect(
			isInstanceApiSubresource(
				'/api/w/demo/job_helpers/load_image_preview/../../jobs/run_wait_result/p/u/x',
				page
			)
		).toBe(true)
	})
})

describe('srcset and css', () => {
	it('checks every srcset candidate', () => {
		expect(
			srcsetHasInstanceApiUrl('https://cdn.example.org/a.png 1x, /api/w/d/jobs/x 2x', page)
		).toBe(true)
		expect(srcsetHasInstanceApiUrl('https://cdn.example.org/a.png 1x, /b.png 2x', page)).toBe(false)
	})

	it('reads url() and @import', () => {
		expect(
			cssHasInstanceApiUrl('background:url("/api/w/d/jobs/run_wait_result/p/u/x")', page)
		).toBe(true)
		expect(cssHasInstanceApiUrl("@import '/api/w/d/x';", page)).toBe(true)
		expect(cssHasInstanceApiUrl('background:url(https://cdn.example.org/bg.png)', page)).toBe(false)
	})
})
