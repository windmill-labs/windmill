import { describe, expect, it } from 'vitest'
import { approvalPageHref, resumeRequestCredentials, signedResumeUrl } from './approvalResultUrls'

const base = 'https://wm.example.com/run/abc?workspace=demo'
const job = '01a2230e-229e-7897-1356-31f6444b03e6'
const sig = 'ab'.repeat(32)
const resume = `https://wm.example.com/api/w/demo/jobs_u/resume/${job}/0/${sig}`
const cancel = `https://wm.example.com/api/w/demo/jobs_u/cancel/${job}/0/${sig}`
const otherResume = `https://wm-internal.example.net/api/w/demo/jobs_u/resume/${job}/0/${sig}`

describe('signedResumeUrl', () => {
	it('accepts the signed urls the instance generates, on any origin', () => {
		expect(signedResumeUrl(resume, 'resume', base)).toBe(resume)
		expect(signedResumeUrl(cancel, 'cancel', base)).toBe(cancel)
		expect(signedResumeUrl(otherResume, 'resume', base)).toBe(otherResume)
		expect(signedResumeUrl(`${resume}?approver=bob%40x.com`, 'resume', base)).toBe(
			`${resume}?approver=bob%40x.com`
		)
		expect(signedResumeUrl(`/api/w/demo/jobs_u/resume/${job}/3/${sig}`, 'resume', base)).toBe(
			`https://wm.example.com/api/w/demo/jobs_u/resume/${job}/3/${sig}`
		)
	})

	it('refuses any other url', () => {
		for (const value of [
			undefined,
			'',
			42,
			cancel, // wrong operation for the button
			`/api/w/demo/jobs_u/flow/resume_suspended/${job}`,
			'/api/w/demo/workspaces/archive',
			`/api/w/demo/jobs_u/resume/${job}/0/${sig}/../../../../workspaces/archive`,
			`/api/w/demo/jobs_u/resume/${job}/0/${sig}?x=1`,
			`/api/w/demo/jobs_u/resume/${job}/0/${sig}#x`,
			`/api/w/demo/jobs_u/resume/${job}/0/nothex`,
			`/api/w/demo/jobs_u/resume/not-a-uuid/0/${sig}`,
			`ftp://wm.example.com/api/w/demo/jobs_u/resume/${job}/0/${sig}`,
			`javascript:fetch('/api/w/demo/jobs_u/resume/${job}/0/${sig}')`
		]) {
			expect(signedResumeUrl(value, 'resume', base)).toBeUndefined()
		}
	})
})

describe('resumeRequestCredentials', () => {
	it('sends the session only to this instance', () => {
		expect(resumeRequestCredentials(resume, base)).toBe('same-origin')
		expect(resumeRequestCredentials(otherResume, base)).toBe('omit')
	})
})

describe('approvalPageHref', () => {
	it('keeps a link to this instance or to the resume url instance', () => {
		const page = `https://wm.example.com/approve/demo/${job}?token=t`
		expect(approvalPageHref(page, base, undefined)).toBe(page)
		expect(approvalPageHref(`/approve/demo/${job}`, base, undefined)).toBe(
			`https://wm.example.com/approve/demo/${job}`
		)
		const internal = `https://wm-internal.example.net/approve/demo/${job}?token=t`
		expect(approvalPageHref(internal, base, otherResume)).toBe(internal)
	})

	it('drops a link elsewhere or with another scheme', () => {
		expect(approvalPageHref('javascript:alert(1)', base, resume)).toBeUndefined()
		expect(approvalPageHref('data:text/html,hi', base, resume)).toBeUndefined()
		expect(approvalPageHref('https://other.example.com/approve', base, resume)).toBeUndefined()
		expect(approvalPageHref('//other.example.com/approve', base, undefined)).toBeUndefined()
		expect(approvalPageHref(undefined, base, resume)).toBeUndefined()
	})
})
