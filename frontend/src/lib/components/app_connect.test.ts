import { describe, expect, it } from 'vitest'
import { defaultSecretFields } from './app_connect'

const s = (password?: boolean) => ({ type: 'string', password })

describe('defaultSecretFields', () => {
	it('selects every credential, not only the best-scoring one', () => {
		expect(
			defaultSecretFields('reddit', {
				clientId: s(),
				clientSecret: s(),
				password: s(),
				username: s()
			})
		).toEqual(['clientSecret', 'password'])
	})

	it('skips identifiers and public halves of a credential', () => {
		expect(
			defaultSecretFields('discord_bot_configuration', {
				application_id: s(),
				public_key: s(),
				bot_token: s()
			})
		).toEqual(['bot_token'])
		expect(
			defaultSecretFields('gcloud', { private_key_id: s(), private_key: s(), token_uri: s() })
		).toEqual(['private_key'])
	})

	it('takes a bare key only when nothing stronger exists', () => {
		expect(defaultSecretFields('trello', { key: s(), token: s() })).toEqual(['token'])
		expect(defaultSecretFields('azure_blob', { accountName: s(), accessKey: s() })).toEqual([
			'accessKey'
		])
	})

	it('always selects a field flagged as a password, whatever its name', () => {
		expect(defaultSecretFields('x', { credentials: s(true), public_key: s() })).toEqual([
			'credentials'
		])
	})
})
