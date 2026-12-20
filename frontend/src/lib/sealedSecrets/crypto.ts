// Client-side cryptography for sealed secrets (docs/sealed-secrets.md). Every key that can read a
// sealed secret exists in clear only here, in the browser, or in the memory of the job that asked
// for it: the server stores and relays ciphertext only.
//
// HPKE is RFC 9180 base mode, DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-128-GCM, written on
// WebCrypto. The worker implements the same suite in Rust: change both together, and keep the
// RFC vector test passing.

const enc = new TextEncoder()

export function b64urlEncode(bytes: Uint8Array): string {
	let s = ''
	for (const b of bytes) s += String.fromCharCode(b)
	return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

export function b64urlDecode(s: string): Uint8Array {
	const b64 = s.replace(/-/g, '+').replace(/_/g, '/')
	const bin = atob(b64 + '='.repeat((4 - (b64.length % 4)) % 4))
	return Uint8Array.from(bin, (c) => c.charCodeAt(0))
}

export function concat(...parts: Uint8Array[]): Uint8Array {
	const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
	let o = 0
	for (const p of parts) {
		out.set(p, o)
		o += p.length
	}
	return out
}

function i2osp(n: number, len: number): Uint8Array {
	const out = new Uint8Array(len)
	for (let i = len - 1; i >= 0; i--) {
		out[i] = n & 0xff
		n >>= 8
	}
	return out
}

function buf(b: Uint8Array): ArrayBuffer {
	return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength) as ArrayBuffer
}

export function randomBytes(n: number): Uint8Array {
	return crypto.getRandomValues(new Uint8Array(n))
}

// --- HKDF (RFC 5869), on HMAC so HPKE's labeled extract and expand can run separately ---

async function hmac(key: Uint8Array, data: Uint8Array): Promise<Uint8Array> {
	// An empty HMAC key is the same as a block of zeros, and WebCrypto refuses empty keys.
	const k = await crypto.subtle.importKey(
		'raw',
		buf(key.length ? key : new Uint8Array(32)),
		{ name: 'HMAC', hash: 'SHA-256' },
		false,
		['sign']
	)
	return new Uint8Array(await crypto.subtle.sign('HMAC', k, buf(data)))
}

async function hkdfExtract(salt: Uint8Array, ikm: Uint8Array): Promise<Uint8Array> {
	return hmac(salt, ikm)
}

async function hkdfExpand(prk: Uint8Array, info: Uint8Array, len: number): Promise<Uint8Array> {
	const out = new Uint8Array(len)
	let t = new Uint8Array(0)
	for (let i = 1, o = 0; o < len; i++) {
		t = new Uint8Array(await hmac(prk, concat(t, info, new Uint8Array([i]))))
		out.set(t.subarray(0, Math.min(t.length, len - o)), o)
		o += t.length
	}
	return out
}

/** A 32-byte key derived from high-entropy input material (a PRF output, a recovery code). */
export async function deriveKey(ikm: Uint8Array, info: string): Promise<Uint8Array> {
	return hkdfExpand(await hkdfExtract(new Uint8Array(0), ikm), enc.encode(info), 32)
}

// --- X25519 ---

export type X25519KeyPair = { publicKey: Uint8Array; privateKey: Uint8Array }

export async function generateX25519(): Promise<X25519KeyPair> {
	const kp = (await crypto.subtle.generateKey({ name: 'X25519' }, true, [
		'deriveBits'
	])) as CryptoKeyPair
	const jwk = await crypto.subtle.exportKey('jwk', kp.privateKey)
	return { publicKey: b64urlDecode(jwk.x!), privateKey: b64urlDecode(jwk.d!) }
}

async function x25519(
	privateKey: Uint8Array,
	ownPublicKey: Uint8Array,
	peerPublicKey: Uint8Array
): Promise<Uint8Array> {
	const priv = await crypto.subtle.importKey(
		'jwk',
		{ kty: 'OKP', crv: 'X25519', d: b64urlEncode(privateKey), x: b64urlEncode(ownPublicKey) },
		{ name: 'X25519' },
		false,
		['deriveBits']
	)
	const pub = await crypto.subtle.importKey(
		'raw',
		buf(peerPublicKey),
		{ name: 'X25519' },
		false,
		[]
	)
	return new Uint8Array(await crypto.subtle.deriveBits({ name: 'X25519', public: pub }, priv, 256))
}

// --- AES-GCM ---

async function aesGcm(
	op: 'encrypt' | 'decrypt',
	key: Uint8Array,
	nonce: Uint8Array,
	data: Uint8Array,
	aad: Uint8Array
): Promise<Uint8Array> {
	const k = await crypto.subtle.importKey('raw', buf(key), { name: 'AES-GCM' }, false, [op])
	const params = { name: 'AES-GCM', iv: buf(nonce), additionalData: buf(aad) }
	return new Uint8Array(
		op === 'encrypt'
			? await crypto.subtle.encrypt(params, k, buf(data))
			: await crypto.subtle.decrypt(params, k, buf(data))
	)
}

/** `nonce ‖ ciphertext ‖ tag` under a 32-byte key. */
export async function seal(key: Uint8Array, plaintext: Uint8Array, aad: Uint8Array) {
	const nonce = randomBytes(12)
	return concat(nonce, await aesGcm('encrypt', key, nonce, plaintext, aad))
}

export async function open(key: Uint8Array, sealed: Uint8Array, aad: Uint8Array) {
	return aesGcm('decrypt', key, sealed.subarray(0, 12), sealed.subarray(12), aad)
}

// --- HPKE (RFC 9180) base mode ---

const KEM_ID = 0x0020
const KDF_ID = 0x0001
const AEAD_ID = 0x0001
const HPKE_V1 = enc.encode('HPKE-v1')
const KEM_SUITE = concat(enc.encode('KEM'), i2osp(KEM_ID, 2))
const HPKE_SUITE = concat(enc.encode('HPKE'), i2osp(KEM_ID, 2), i2osp(KDF_ID, 2), i2osp(AEAD_ID, 2))

function labeledExtract(suite: Uint8Array, salt: Uint8Array, label: string, ikm: Uint8Array) {
	return hkdfExtract(salt, concat(HPKE_V1, suite, enc.encode(label), ikm))
}

function labeledExpand(
	suite: Uint8Array,
	prk: Uint8Array,
	label: string,
	info: Uint8Array,
	len: number
) {
	return hkdfExpand(prk, concat(i2osp(len, 2), HPKE_V1, suite, enc.encode(label), info), len)
}

async function kemSharedSecret(dh: Uint8Array, kemContext: Uint8Array) {
	const prk = await labeledExtract(KEM_SUITE, new Uint8Array(0), 'eae_prk', dh)
	return labeledExpand(KEM_SUITE, prk, 'shared_secret', kemContext, 32)
}

async function keySchedule(sharedSecret: Uint8Array, info: Uint8Array) {
	const empty = new Uint8Array(0)
	const pskIdHash = await labeledExtract(HPKE_SUITE, empty, 'psk_id_hash', empty)
	const infoHash = await labeledExtract(HPKE_SUITE, empty, 'info_hash', info)
	const context = concat(new Uint8Array([0]), pskIdHash, infoHash)
	const secret = await labeledExtract(HPKE_SUITE, sharedSecret, 'secret', empty)
	return {
		key: await labeledExpand(HPKE_SUITE, secret, 'key', context, 16),
		nonce: await labeledExpand(HPKE_SUITE, secret, 'base_nonce', context, 12)
	}
}

/**
 * Encrypts `plaintext` to `recipient`. Returns `enc ‖ ciphertext ‖ tag`. `ephemeral` is for test
 * vectors only.
 */
export async function hpkeSeal(
	recipient: Uint8Array,
	info: Uint8Array,
	aad: Uint8Array,
	plaintext: Uint8Array,
	ephemeral?: X25519KeyPair
): Promise<Uint8Array> {
	const e = ephemeral ?? (await generateX25519())
	const dh = await x25519(e.privateKey, e.publicKey, recipient)
	const shared = await kemSharedSecret(dh, concat(e.publicKey, recipient))
	const { key, nonce } = await keySchedule(shared, info)
	return concat(e.publicKey, await aesGcm('encrypt', key, nonce, plaintext, aad))
}

export async function hpkeOpen(
	own: X25519KeyPair,
	info: Uint8Array,
	aad: Uint8Array,
	sealed: Uint8Array
): Promise<Uint8Array> {
	const ephemeralPublic = sealed.subarray(0, 32)
	const dh = await x25519(own.privateKey, own.publicKey, ephemeralPublic)
	const shared = await kemSharedSecret(dh, concat(ephemeralPublic, own.publicKey))
	const { key, nonce } = await keySchedule(shared, info)
	return aesGcm('decrypt', key, nonce, sealed.subarray(32), aad)
}

/** What a person compares to tell two public keys apart: 20 hex digits of its SHA-256. */
export async function fingerprint(publicKey: Uint8Array): Promise<string> {
	const h = new Uint8Array(await crypto.subtle.digest('SHA-256', buf(publicKey)))
	const hex = Array.from(h.subarray(0, 10), (b) => b.toString(16).padStart(2, '0')).join('')
	return hex.match(/.{4}/g)!.join('-').toUpperCase()
}
