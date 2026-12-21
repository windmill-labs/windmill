import { describe, expect, it } from 'vitest'
import { hpkeOpen, hpkeSeal } from './crypto'

const hex = (s: string) => Uint8Array.from(s.match(/../g)!.map((b) => parseInt(b, 16)))
const toHex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('')

// RFC 9180 A.1.1: DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-128-GCM, base mode, sequence 0.
const V = {
	info: '4f6465206f6e2061204772656369616e2055726e',
	pkEm: '37fda3567bdbd628e88668c3c8d7e97d1d1253b6d4ea6d44c150f741f1bf4431',
	skEm: '52c4a758a802cd8b936eceea314432798d5baf2d7e9235dc084ab1b9cfa2f736',
	pkRm: '3948cfe0ad1ddb695d780e59077195da6c56506b027329794ab02bca80815c4d',
	skRm: '4612c550263fc8ad58375df3f557aac531d26850903e55a9f23f21d8534e8ac8',
	pt: '4265617574792069732074727574682c20747275746820626561757479',
	aad: '436f756e742d30',
	ct: 'f938558b5d72f1a23810b4be2ab4f84331acc02fc97babc53a52ae8218a355a96d8770ac83d07bea87e13c512a'
}

describe('hpke', () => {
	it('matches the RFC 9180 base mode vector', async () => {
		const sealed = await hpkeSeal(hex(V.pkRm), hex(V.info), hex(V.aad), hex(V.pt), {
			publicKey: hex(V.pkEm),
			privateKey: hex(V.skEm)
		})
		expect(toHex(sealed)).toBe(V.pkEm + V.ct)
		const opened = await hpkeOpen(
			{ publicKey: hex(V.pkRm), privateKey: hex(V.skRm) },
			hex(V.info),
			hex(V.aad),
			sealed
		)
		expect(toHex(opened)).toBe(V.pt)
	})
})

describe('sealed values', () => {
	it('opens through a member copy of the vault key, and only under that key', async () => {
		const { generateX25519, b64urlEncode } = await import('./crypto')
		const secret = await import('./secret')
		const id = await generateX25519()
		const vk = await secret.newVaultKey('6f1c1f6e-6a43-4d2b-9a07-6a3c2b1d0e9f', 1)
		const pub = secret.publicVault(vk)
		const value = await secret.sealValue('hunter2', pub)
		const copy = await secret.wrapVaultKey(vk, {
			email: 'a@x',
			public_key: b64urlEncode(id.publicKey)
		})
		const opened = await secret.unwrapVaultKey(id, pub, copy.wrapped_key)
		expect(await secret.openValue(value, opened)).toBe('hunter2')
		await expect(
			secret.unwrapVaultKey(id, { ...pub, key_version: 2 }, copy.wrapped_key)
		).rejects.toThrow()
		const next = await secret.newVaultKey(vk.vaultId, 2)
		await expect(secret.openValue(value, next)).rejects.toThrow()
	})
})
