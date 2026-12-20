// A member's sealed-secret identity: an X25519 keypair whose private key the server stores only
// encrypted, once per passkey under a key derived from the passkey's PRF output, and once under
// the recovery code. See docs/sealed-secrets.md.

import {
	b64urlDecode,
	b64urlEncode,
	concat,
	deriveKey,
	generateX25519,
	hpkeOpen,
	hpkeSeal,
	open,
	randomBytes,
	seal,
	type X25519KeyPair
} from './crypto'

const enc = new TextEncoder()
const PASSKEY_KEK = 'windmill/sealed-secrets/v1/passkey-kek'
const RECOVERY_KEK = 'windmill/sealed-secrets/v1/recovery-kek'
// The wrapped private key is bound to the public key next to it, so a server cannot pair one
// member's encrypted private key with another public key.
const privateKeyAad = (publicKey: Uint8Array) =>
	concat(enc.encode('windmill/sealed-secrets/v1/private-key\0'), publicKey)

export type StoredPasskey = {
	id: string
	credential_id: string
	prf_salt: string
	wrapped_private_key: string
	algorithm: number
	name: string
	created_at: string
}

export type StoredKeys = {
	public_key: string
	recovery_wrapped_private_key: string
	created_at: string
	passkeys: StoredPasskey[]
}

export type NewPasskey = {
	credential_id: string
	public_key: string
	algorithm: number
	prf_salt: string
	wrapped_private_key: string
	name: string
}

export class SealedSecretsError extends Error {}

export function passkeysSupported(): boolean {
	return typeof window !== 'undefined' && !!window.PublicKeyCredential && window.isSecureContext
}

// --- recovery code: 32 random bytes in RFC 4648 base32, in groups of four ---

const B32 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'

function base32(bytes: Uint8Array): string {
	let bits = 0,
		value = 0,
		out = ''
	for (const b of bytes) {
		value = (value << 8) | b
		bits += 8
		while (bits >= 5) {
			out += B32[(value >>> (bits - 5)) & 31]
			bits -= 5
		}
	}
	if (bits > 0) out += B32[(value << (5 - bits)) & 31]
	return out
}

function unbase32(s: string): Uint8Array {
	let bits = 0,
		value = 0
	const out: number[] = []
	for (const c of s) {
		const v = B32.indexOf(c)
		if (v < 0) throw new SealedSecretsError('The recovery code contains an invalid character')
		value = (value << 5) | v
		bits += 5
		if (bits >= 8) {
			out.push((value >>> (bits - 8)) & 0xff)
			bits -= 8
		}
	}
	return Uint8Array.from(out)
}

function newRecoveryCode(): { code: string; bytes: Uint8Array } {
	const bytes = randomBytes(32)
	return {
		code: base32(bytes)
			.match(/.{1,4}/g)!
			.join('-'),
		bytes
	}
}

function parseRecoveryCode(code: string): Uint8Array {
	const bytes = unbase32(code.toUpperCase().replace(/[^A-Z2-7]/g, ''))
	if (bytes.length !== 32) throw new SealedSecretsError('The recovery code is incomplete')
	return bytes
}

// --- wrapping the private key ---

async function wrap(kekMaterial: Uint8Array, info: string, id: X25519KeyPair) {
	return seal(await deriveKey(kekMaterial, info), id.privateKey, privateKeyAad(id.publicKey))
}

async function unwrap(
	kekMaterial: Uint8Array,
	info: string,
	wrapped: Uint8Array,
	publicKey: Uint8Array
): Promise<X25519KeyPair> {
	let privateKey: Uint8Array
	try {
		privateKey = await open(await deriveKey(kekMaterial, info), wrapped, privateKeyAad(publicKey))
	} catch {
		throw new SealedSecretsError('This passkey or recovery code does not unlock your keys')
	}
	const id = { publicKey, privateKey }
	// A private key that does not match the public key would encrypt shares nobody can open.
	const probe = randomBytes(16)
	const info2 = enc.encode('windmill/sealed-secrets/v1/probe')
	const back = await hpkeOpen(
		id,
		info2,
		probe,
		await hpkeSeal(publicKey, info2, probe, probe)
	).catch(() => undefined)
	if (!back) throw new SealedSecretsError('The stored keys do not match each other')
	return id
}

// --- WebAuthn ---

type PrfResults = { results?: { first?: ArrayBuffer }; enabled?: boolean }

function prfOf(cred: PublicKeyCredential): PrfResults | undefined {
	return (cred.getClientExtensionResults() as { prf?: PrfResults }).prf
}

// The browser's messages name WebAuthn internals ("relying party"): say what happened instead.
async function webauthn<T>(f: () => Promise<T>): Promise<T> {
	try {
		return await f()
	} catch (e) {
		const name = e instanceof DOMException ? e.name : undefined
		if (name === 'InvalidStateError') {
			throw new SealedSecretsError(
				'This authenticator already holds one of your passkeys: use another one, such as a password manager or a security key'
			)
		}
		if (name === 'NotAllowedError') {
			throw new SealedSecretsError('The passkey prompt was cancelled or timed out')
		}
		throw e
	}
}

function rpId(): string {
	return window.location.hostname
}

async function assertPrf(
	passkeys: StoredPasskey[],
	challenge: Uint8Array
): Promise<{ passkey: StoredPasskey; prf: Uint8Array; assertion: PublicKeyCredential }> {
	if (!passkeysSupported()) throw new SealedSecretsError('This browser does not support passkeys')
	const evalByCredential: Record<string, { first: BufferSource }> = {}
	for (const p of passkeys)
		evalByCredential[p.credential_id] = { first: b64urlDecode(p.prf_salt) as BufferSource }
	const cred = (await webauthn(() =>
		navigator.credentials.get({
			publicKey: {
				challenge: challenge as BufferSource,
				rpId: rpId(),
				userVerification: 'required',
				allowCredentials: passkeys.map((p) => ({
					type: 'public-key' as const,
					id: b64urlDecode(p.credential_id) as BufferSource
				})),
				extensions: { prf: { evalByCredential } } as AuthenticationExtensionsClientInputs
			}
		})
	)) as PublicKeyCredential | null
	if (!cred) throw new SealedSecretsError('No passkey was used')
	const used = b64urlEncode(new Uint8Array(cred.rawId))
	const passkey = passkeys.find((p) => p.credential_id === used)
	if (!passkey) throw new SealedSecretsError('This passkey is not registered for sealed secrets')
	const first = prfOf(cred)?.results?.first
	if (!first) throw new SealedSecretsError('This passkey does not support the PRF extension')
	return { passkey, prf: new Uint8Array(first), assertion: cred }
}

/** Registers a new passkey and returns its PRF output for `prfSalt`. */
async function createPasskey(
	email: string,
	name: string,
	prfSalt: Uint8Array,
	exclude: StoredPasskey[]
): Promise<{
	credentialId: Uint8Array
	publicKey: Uint8Array
	algorithm: number
	prf: Uint8Array
}> {
	if (!passkeysSupported()) throw new SealedSecretsError('This browser does not support passkeys')
	const cred = (await webauthn(() =>
		navigator.credentials.create({
			publicKey: {
				rp: { name: 'Windmill', id: rpId() },
				user: {
					id: randomBytes(16) as BufferSource,
					name: email,
					displayName: `${email} (${name})`
				},
				challenge: randomBytes(32) as BufferSource,
				pubKeyCredParams: [
					{ type: 'public-key', alg: -7 },
					{ type: 'public-key', alg: -8 },
					{ type: 'public-key', alg: -257 }
				],
				authenticatorSelection: { residentKey: 'preferred', userVerification: 'required' },
				excludeCredentials: exclude.map((p) => ({
					type: 'public-key' as const,
					id: b64urlDecode(p.credential_id) as BufferSource
				})),
				attestation: 'none',
				extensions: { prf: { eval: { first: prfSalt } } } as AuthenticationExtensionsClientInputs
			}
		})
	)) as PublicKeyCredential | null
	if (!cred) throw new SealedSecretsError('No passkey was created')
	const response = cred.response as AuthenticatorAttestationResponse
	const spki = response.getPublicKey()
	if (!spki) throw new SealedSecretsError('The passkey did not return its public key')
	const credentialId = new Uint8Array(cred.rawId)
	let first = prfOf(cred)?.results?.first
	if (!first) {
		if (prfOf(cred)?.enabled === false) {
			throw new SealedSecretsError(
				'This passkey does not support the PRF extension: use another authenticator or password manager'
			)
		}
		// Some authenticators only evaluate PRF on an assertion.
		const stored: StoredPasskey = {
			id: '',
			credential_id: b64urlEncode(credentialId),
			prf_salt: b64urlEncode(prfSalt),
			wrapped_private_key: '',
			algorithm: response.getPublicKeyAlgorithm(),
			name,
			created_at: ''
		}
		first = buf((await assertPrf([stored], randomBytes(32))).prf)
	}
	return {
		credentialId,
		publicKey: new Uint8Array(spki),
		algorithm: response.getPublicKeyAlgorithm(),
		prf: new Uint8Array(first)
	}
}

function buf(b: Uint8Array): ArrayBuffer {
	return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength) as ArrayBuffer
}

async function newPasskeyFor(
	email: string,
	name: string,
	id: X25519KeyPair,
	exclude: StoredPasskey[]
): Promise<NewPasskey> {
	const prfSalt = randomBytes(32)
	const created = await createPasskey(email, name, prfSalt, exclude)
	return {
		credential_id: b64urlEncode(created.credentialId),
		public_key: b64urlEncode(created.publicKey),
		algorithm: created.algorithm,
		prf_salt: b64urlEncode(prfSalt),
		wrapped_private_key: b64urlEncode(await wrap(created.prf, PASSKEY_KEK, id)),
		name
	}
}

// --- the operations the UI runs ---

/** A new identity, its first passkey, and the recovery code to show once. */
export async function setupIdentity(email: string, passkeyName: string) {
	const id = await generateX25519()
	const recovery = newRecoveryCode()
	const passkey = await newPasskeyFor(email, passkeyName, id, [])
	return {
		identity: id,
		recoveryCode: recovery.code,
		request: {
			public_key: b64urlEncode(id.publicKey),
			recovery_wrapped_private_key: b64urlEncode(await wrap(recovery.bytes, RECOVERY_KEK, id)),
			passkey
		}
	}
}

// Both name the identity they extend, so a write prepared before a reset is refused rather than
// attaching the old identity's private key to the new one.
export async function addPasskey(email: string, name: string, id: X25519KeyPair, keys: StoredKeys) {
	return {
		...(await newPasskeyFor(email, name, id, keys.passkeys)),
		for_public_key: b64urlEncode(id.publicKey)
	}
}

export async function newRecovery(id: X25519KeyPair) {
	const recovery = newRecoveryCode()
	return {
		recoveryCode: recovery.code,
		request: {
			for_public_key: b64urlEncode(id.publicKey),
			recovery_wrapped_private_key: b64urlEncode(await wrap(recovery.bytes, RECOVERY_KEK, id))
		}
	}
}

/**
 * Unlocks with a passkey. `challenge` defaults to a random one: pass the server's when the
 * assertion itself is sent along as proof of presence.
 */
export async function unlockWithPasskey(keys: StoredKeys, challenge: Uint8Array = randomBytes(32)) {
	if (keys.passkeys.length === 0) throw new SealedSecretsError('No passkey is registered')
	const { passkey, prf, assertion } = await assertPrf(keys.passkeys, challenge)
	const identity = await unwrap(
		prf,
		PASSKEY_KEK,
		b64urlDecode(passkey.wrapped_private_key),
		b64urlDecode(keys.public_key)
	)
	remember(identity)
	return { identity, passkey, assertion }
}

export async function unlockWithRecoveryCode(keys: StoredKeys, code: string) {
	const identity = await unwrap(
		parseRecoveryCode(code),
		RECOVERY_KEK,
		b64urlDecode(keys.recovery_wrapped_private_key),
		b64urlDecode(keys.public_key)
	)
	remember(identity)
	return identity
}

// The unlocked identity is kept in this tab's memory for a few minutes, so a member confirming
// several shares unlocks once. It is never written to storage.
const UNLOCK_TTL_MS = 5 * 60 * 1000
let unlocked: { identity: X25519KeyPair; until: number } | undefined

function remember(identity: X25519KeyPair) {
	unlocked = { identity, until: Date.now() + UNLOCK_TTL_MS }
}

export function unlockedIdentity(publicKey: string): X25519KeyPair | undefined {
	if (!unlocked || unlocked.until < Date.now()) {
		unlocked = undefined
		return undefined
	}
	return b64urlEncode(unlocked.identity.publicKey) === publicKey ? unlocked.identity : undefined
}

export function lock() {
	unlocked = undefined
}
