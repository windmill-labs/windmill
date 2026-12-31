import { safeHref } from './safeHref'

const UUID = '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}'
// The shape `build_resume_url` (backend jobs.rs) signs: workspace, job, resume id, hex HMAC.
const SIGNED_PATH = {
	resume: new RegExp(`^/api/w/[\\w-]+/jobs_u/resume/${UUID}/\\d+/[0-9a-f]{64}$`, 'i'),
	cancel: new RegExp(`^/api/w/[\\w-]+/jobs_u/cancel/${UUID}/\\d+/[0-9a-f]{64}$`, 'i')
}

function httpUrl(value: unknown, base: string): URL | undefined {
	if (typeof value !== 'string' || !value) return undefined
	try {
		const url = new URL(value, base)
		return ['http:', 'https:'].includes(url.protocol) ? url : undefined
	} catch {
		return undefined
	}
}

/**
 * The resume or cancel URL of an approval result, when it has the shape of a signed
 * `jobs_u/resume|cancel` URL. A job result is written by whoever ran the job and the button
 * sends the request from the viewer's browser, so any other URL is refused. The origin is free:
 * the instance's BASE_URL need not be the address it is browsed at.
 */
export function signedResumeUrl(
	value: unknown,
	op: 'resume' | 'cancel',
	base: string
): string | undefined {
	const url = httpUrl(value, base)
	if (!url || url.hash || !SIGNED_PATH[op].test(url.pathname)) return undefined
	let otherParam = false
	url.searchParams.forEach((_, k) => {
		if (k !== 'approver') otherParam = true
	})
	if (otherParam) return undefined
	return url.href
}

/**
 * The signature alone authorizes a resume; the session only names the approver, so it goes
 * only to this instance.
 */
export function resumeRequestCredentials(url: string, base: string): RequestCredentials {
	return new URL(url, base).origin === new URL(base).origin ? 'same-origin' : 'omit'
}

/**
 * The approval page link of an approval result, kept only when it is an http(s) link to this
 * instance or to the instance its signed resume URL points to.
 */
export function approvalPageHref(
	value: unknown,
	base: string,
	resumeUrl: string | undefined
): string | undefined {
	const url = httpUrl(value, base)
	if (!url) return undefined
	const allowed = [new URL(base).origin, ...(resumeUrl ? [new URL(resumeUrl).origin] : [])]
	return allowed.includes(url.origin) ? safeHref(url.href, base) : undefined
}
