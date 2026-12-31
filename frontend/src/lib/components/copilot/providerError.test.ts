import { describe, expect, it } from 'vitest'
import { summarizeProviderError } from './providerError'

describe('summarizeProviderError', () => {
	it('reads an Anthropic body, flags a key refused with a 400, and keeps its request ID', () => {
		const err = Object.assign(new Error('400 {"type":"error"}'), {
			status: 400,
			error: {
				type: 'error',
				error: { type: 'authentication_error', message: 'invalid x-api-key' },
				request_id: 'req_011abc'
			}
		})
		const summary = summarizeProviderError(err, { provider: 'anthropic', model: 'claude-x' })
		expect(summary.text).toBe('400: invalid x-api-key')
		expect(summary.auth).toBe(true)
		expect(summary.details).toEqual([
			{ label: 'Request ID', value: 'req_011abc' },
			{ label: 'Error type', value: 'authentication_error' },
			{ label: 'Provider', value: 'anthropic' },
			{ label: 'Model', value: 'claude-x' }
		])
		expect(summary.raw).toContain('"request_id": "req_011abc"')
	})

	it('reads an OpenAI-style body and does not flag an unknown model', () => {
		const err = Object.assign(new Error('404 The model does not exist'), {
			status: 404,
			error: { message: 'The model `nope` does not exist', type: 'invalid_request_error' }
		})
		const summary = summarizeProviderError(err)
		expect(summary.text).toBe('404: The model `nope` does not exist')
		expect(summary.auth).toBe(false)
	})

	it('keeps the whole message of a long error that has no provider body', () => {
		const long = 'x'.repeat(400)
		const summary = summarizeProviderError(new Error(long))
		expect(summary.text).toHaveLength(300)
		expect(summary.raw).toBe(long)
	})

	it('flags an OpenAI invalid key by its code, under an unrelated type', () => {
		const err = Object.assign(new Error('400 Incorrect API key provided'), {
			status: 400,
			error: {
				message: 'Incorrect API key provided: sk-abc.',
				type: 'invalid_request_error',
				code: 'invalid_api_key'
			}
		})
		const summary = summarizeProviderError(err)
		expect(summary.text).toBe('400: Incorrect API key provided: sk-abc.')
		expect(summary.auth).toBe(true)
		expect(summary.details).toContainEqual({ label: 'Error code', value: 'invalid_api_key' })
	})
})
