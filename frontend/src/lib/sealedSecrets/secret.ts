// A sealed secret's value and shares (docs/sealed-secrets.md). The value is encrypted under a
// random data key; each holder gets the data key encrypted (HPKE) to their public key. All of it
// runs in the browser: the server stores the envelope and the shares, and never the data key.

import {
	b64urlDecode,
	b64urlEncode,
	hpkeOpen,
	hpkeSeal,
	open,
	randomBytes,
	seal,
	type X25519KeyPair
} from './crypto'
import { randomUUID } from '$lib/utils/uuid'

const enc = new TextEncoder()
const dec = new TextDecoder()
const PREFIX = '$sealed:v1:'

export type Envelope = { secretId: string; keyVersion: number; ciphertext: Uint8Array }
export type Recipient = { email: string; public_key: string }
export type Share = { email: string; wrapped_key: string }

export function isSealed(value: string | undefined | null): boolean {
	return !!value && value.startsWith('$sealed:')
}

export function parseEnvelope(value: string): Envelope {
	if (!value.startsWith(PREFIX)) throw new Error('Not a sealed value')
	const [secretId, version, ct] = value.slice(PREFIX.length).split(':')
	return { secretId, keyVersion: parseInt(version), ciphertext: b64urlDecode(ct) }
}

function formatEnvelope(e: Envelope): string {
	return `${PREFIX}${e.secretId}:${e.keyVersion}:${b64urlEncode(e.ciphertext)}`
}

// The ciphertext is bound to its secret and key version, and each share to its secret, key
// version and recipient, so the server cannot pass one secret's data off as another's.
const valueAad = (secretId: string, keyVersion: number) =>
	enc.encode(`windmill/sealed-secrets/v1/value\0${secretId}\0${keyVersion}`)
const shareInfo = (secretId: string, keyVersion: number) =>
	enc.encode(`windmill/sealed-secrets/v1/share\0${secretId}\0${keyVersion}`)

export async function wrapDataKey(
	dataKey: Uint8Array,
	recipient: Recipient,
	secretId: string,
	keyVersion: number
): Promise<Share> {
	const pk = b64urlDecode(recipient.public_key)
	return {
		email: recipient.email,
		wrapped_key: b64urlEncode(await hpkeSeal(pk, shareInfo(secretId, keyVersion), pk, dataKey))
	}
}

export async function unwrapDataKey(
	identity: X25519KeyPair,
	wrappedKey: string,
	secretId: string,
	keyVersion: number
): Promise<Uint8Array> {
	return hpkeOpen(
		identity,
		shareInfo(secretId, keyVersion),
		identity.publicKey,
		b64urlDecode(wrappedKey)
	)
}

async function encryptValue(plaintext: string, dataKey: Uint8Array, secretId: string, v: number) {
	return formatEnvelope({
		secretId,
		keyVersion: v,
		ciphertext: await seal(dataKey, enc.encode(plaintext), valueAad(secretId, v))
	})
}

export async function decryptValue(value: string, dataKey: Uint8Array): Promise<string> {
	const e = parseEnvelope(value)
	return dec.decode(await open(dataKey, e.ciphertext, valueAad(e.secretId, e.keyVersion)))
}

/**
 * A value under a new data key, shared with `holders`. Without `previous`, a new secret; with it,
 * the next key version of that secret, which is how holders are removed.
 */
export async function sealNew(
	plaintext: string,
	holders: Recipient[],
	previous?: { secretId: string; keyVersion: number }
): Promise<{ value: string; shares: Share[]; dataKey: Uint8Array }> {
	const secretId = previous?.secretId ?? randomUUID()
	const keyVersion = (previous?.keyVersion ?? 0) + 1
	const dataKey = randomBytes(32)
	const value = await encryptValue(plaintext, dataKey, secretId, keyVersion)
	const shares = await Promise.all(
		holders.map((h) => wrapDataKey(dataKey, h, secretId, keyVersion))
	)
	return { value, shares, dataKey }
}

/** A new value under the current data key: holders keep their shares. */
export async function reseal(current: string, plaintext: string, dataKey: Uint8Array) {
	const e = parseEnvelope(current)
	return encryptValue(plaintext, dataKey, e.secretId, e.keyVersion)
}
