// Sealed values and vault keys (docs/sealed-secrets.md). A value is encrypted (HPKE) to the public
// key of its folder's or user's vault, so writing one takes no private key. The vault's key pair is
// held only as copies encrypted (HPKE) to each member's own public key. The server stores
// ciphertext and copies, never a private key.

import {
	b64urlDecode,
	b64urlEncode,
	concat,
	generateX25519,
	hpkeOpen,
	hpkeSeal,
	type X25519KeyPair
} from './crypto'

const enc = new TextEncoder()
const dec = new TextDecoder()
const PREFIX = '$sealed:v1:'

export type Envelope = { vaultId: string; keyVersion: number; ciphertext: Uint8Array }
export type Recipient = { email: string; public_key: string }
export type VaultCopy = { email: string; wrapped_key: string }
export type VaultKey = { vaultId: string; keyVersion: number; keyPair: X25519KeyPair }
export type PublicVault = { vault_id: string; key_version: number; public_key: string }

export function isSealed(value: string | undefined | null): boolean {
	return !!value && value.startsWith('$sealed:')
}

/** The vault scope of a path: `f/<folder>` or `u/<user>`. */
export function vaultScope(path: string): string | undefined {
	const [kind, name, ...rest] = path.split('/')
	return (kind == 'f' || kind == 'u') && name && rest.length ? `${kind}/${name}` : undefined
}

export function parseEnvelope(value: string): Envelope {
	if (!value.startsWith(PREFIX)) throw new Error('Not a sealed value')
	const [vaultId, version, ct] = value.slice(PREFIX.length).split(':')
	return { vaultId, keyVersion: parseInt(version), ciphertext: b64urlDecode(ct) }
}

// A value is bound to its vault and key version, and a copy to its vault, key version and member,
// so the server cannot pass one vault's data off as another's. The CLI's `wmill variable seal`
// must build the same info.
const valueInfo = (vaultId: string, keyVersion: number) =>
	enc.encode(`windmill/sealed-secrets/v1/value\0${vaultId}\0${keyVersion}`)
const copyInfo = (vaultId: string, keyVersion: number) =>
	enc.encode(`windmill/sealed-secrets/v1/vault\0${vaultId}\0${keyVersion}`)

/** Encrypts `plaintext` to a vault's public key: what any writer of the path can do. */
export async function sealValue(plaintext: string, vault: PublicVault): Promise<string> {
	const ct = await hpkeSeal(
		b64urlDecode(vault.public_key),
		valueInfo(vault.vault_id, vault.key_version),
		new Uint8Array(0),
		enc.encode(plaintext)
	)
	return `${PREFIX}${vault.vault_id}:${vault.key_version}:${b64urlEncode(ct)}`
}

/**
 * A value sealed to a job's one-time public key, bound to its request: the worker opens it with the
 * same info (`request_info` in `windmill-common/src/sealed_secrets.rs`).
 */
export async function sealForJob(
	plaintext: string,
	requestId: string,
	jobPublicKey: string
): Promise<string> {
	const ct = await hpkeSeal(
		b64urlDecode(jobPublicKey),
		enc.encode(`windmill/sealed-secrets/v1/request\0${requestId}`),
		new Uint8Array(0),
		enc.encode(plaintext)
	)
	return b64urlEncode(ct)
}

export async function openValue(value: string, vault: VaultKey): Promise<string> {
	const e = parseEnvelope(value)
	if (e.vaultId != vault.vaultId || e.keyVersion != vault.keyVersion) {
		throw new Error('This value is sealed to another vault key: seal it again')
	}
	return dec.decode(
		await hpkeOpen(
			vault.keyPair,
			valueInfo(e.vaultId, e.keyVersion),
			new Uint8Array(0),
			e.ciphertext
		)
	)
}

export async function newVaultKey(vaultId: string, keyVersion: number): Promise<VaultKey> {
	return { vaultId, keyVersion, keyPair: await generateX25519() }
}

export function publicVault(vault: VaultKey): PublicVault {
	return {
		vault_id: vault.vaultId,
		key_version: vault.keyVersion,
		public_key: b64urlEncode(vault.keyPair.publicKey)
	}
}

/** The vault's key pair encrypted to a member. It carries the public key, so a member can tell
 * that the vault's published key is the one they hold. */
export async function wrapVaultKey(vault: VaultKey, member: Recipient): Promise<VaultCopy> {
	const pk = b64urlDecode(member.public_key)
	const kp = vault.keyPair
	const sealed = await hpkeSeal(
		pk,
		copyInfo(vault.vaultId, vault.keyVersion),
		pk,
		concat(kp.privateKey, kp.publicKey)
	)
	return { email: member.email, wrapped_key: b64urlEncode(sealed) }
}

export async function unwrapVaultKey(
	identity: X25519KeyPair,
	vault: PublicVault,
	wrappedKey: string
): Promise<VaultKey> {
	const raw = await hpkeOpen(
		identity,
		copyInfo(vault.vault_id, vault.key_version),
		identity.publicKey,
		b64urlDecode(wrappedKey)
	)
	const keyPair = { privateKey: raw.slice(0, 32), publicKey: raw.slice(32) }
	if (b64urlEncode(keyPair.publicKey) != vault.public_key) {
		throw new Error("The vault's published key is not the one its members hold")
	}
	return { vaultId: vault.vault_id, keyVersion: vault.key_version, keyPair }
}
