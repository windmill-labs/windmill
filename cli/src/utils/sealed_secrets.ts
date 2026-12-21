// Sealing a value to a vault (docs/sealed-secrets.md), the write-only half of what the browser does
// in frontend/src/lib/sealedSecrets: HPKE (RFC 9180) base mode, DHKEM(X25519, HKDF-SHA256),
// HKDF-SHA256, AES-128-GCM, with the same info string. Opening a value is a member's, in the
// browser: nothing here can read one.

import {
  createCipheriv,
  createHmac,
  createPublicKey,
  diffieHellman,
  generateKeyPairSync,
  type KeyObject,
} from "node:crypto";

export type VaultPublicKey = {
  vault_id: string;
  key_version: number;
  public_key: string;
};

const enc = new TextEncoder();

function b64urlDecode(s: string): Uint8Array {
  return new Uint8Array(Buffer.from(s, "base64url"));
}

function b64urlEncode(b: Uint8Array): string {
  return Buffer.from(b).toString("base64url");
}

function concat(...parts: Uint8Array[]): Uint8Array {
  return new Uint8Array(Buffer.concat(parts));
}

function i2osp(n: number, len: number): Uint8Array {
  const out = new Uint8Array(len);
  for (let i = len - 1; i >= 0; i--) {
    out[i] = n & 0xff;
    n >>= 8;
  }
  return out;
}

function hmac(key: Uint8Array, data: Uint8Array): Uint8Array {
  return new Uint8Array(createHmac("sha256", key).update(data).digest());
}

function hkdfExpand(prk: Uint8Array, info: Uint8Array, len: number): Uint8Array {
  const out = new Uint8Array(len);
  let t: Uint8Array = new Uint8Array(0);
  for (let i = 1, o = 0; o < len; i++) {
    t = hmac(prk, concat(t, info, new Uint8Array([i])));
    out.set(t.subarray(0, Math.min(t.length, len - o)), o);
    o += t.length;
  }
  return out;
}

const HPKE_V1 = enc.encode("HPKE-v1");
const KEM_SUITE = concat(enc.encode("KEM"), i2osp(0x0020, 2));
const HPKE_SUITE = concat(
  enc.encode("HPKE"),
  i2osp(0x0020, 2),
  i2osp(0x0001, 2),
  i2osp(0x0001, 2)
);

const labeledExtract = (
  suite: Uint8Array,
  salt: Uint8Array,
  label: string,
  ikm: Uint8Array
) => hmac(salt, concat(HPKE_V1, suite, enc.encode(label), ikm));

const labeledExpand = (
  suite: Uint8Array,
  prk: Uint8Array,
  label: string,
  info: Uint8Array,
  len: number
) =>
  hkdfExpand(
    prk,
    concat(i2osp(len, 2), HPKE_V1, suite, enc.encode(label), info),
    len
  );

function rawPublicKey(k: KeyObject): Uint8Array {
  return b64urlDecode(k.export({ format: "jwk" }).x as string);
}

/** `enc ‖ ciphertext ‖ tag`. `ephemeral` is for test vectors only. */
export function hpkeSeal(
  recipient: Uint8Array,
  info: Uint8Array,
  aad: Uint8Array,
  plaintext: Uint8Array,
  ephemeral?: { privateKey: KeyObject; publicKey: KeyObject }
): Uint8Array {
  const e = ephemeral ?? generateKeyPairSync("x25519");
  const peer = createPublicKey({
    key: { kty: "OKP", crv: "X25519", x: b64urlEncode(recipient) },
    format: "jwk",
  });
  const dh = new Uint8Array(
    diffieHellman({ privateKey: e.privateKey, publicKey: peer })
  );
  const encapsulated = rawPublicKey(e.publicKey);
  const empty = new Uint8Array(0);
  const shared = labeledExpand(
    KEM_SUITE,
    labeledExtract(KEM_SUITE, empty, "eae_prk", dh),
    "shared_secret",
    concat(encapsulated, recipient),
    32
  );
  const context = concat(
    new Uint8Array([0]),
    labeledExtract(HPKE_SUITE, empty, "psk_id_hash", empty),
    labeledExtract(HPKE_SUITE, empty, "info_hash", info)
  );
  const secret = labeledExtract(HPKE_SUITE, shared, "secret", empty);
  const key = labeledExpand(HPKE_SUITE, secret, "key", context, 16);
  const nonce = labeledExpand(HPKE_SUITE, secret, "base_nonce", context, 12);
  const cipher = createCipheriv("aes-128-gcm", key, nonce);
  cipher.setAAD(aad);
  const ct = concat(cipher.update(plaintext), cipher.final());
  return concat(encapsulated, ct, new Uint8Array(cipher.getAuthTag()));
}

/** The stored form of `plaintext` sealed to `vault`: what a writer of the path may push. */
export function sealValue(plaintext: string, vault: VaultPublicKey): string {
  const info = enc.encode(
    `windmill/sealed-secrets/v1/value\0${vault.vault_id}\0${vault.key_version}`
  );
  const ct = hpkeSeal(
    b64urlDecode(vault.public_key),
    info,
    new Uint8Array(0),
    enc.encode(plaintext)
  );
  return `$sealed:v1:${vault.vault_id}:${vault.key_version}:${b64urlEncode(ct)}`;
}

/** `f/<folder>` or `u/<user>`, the vault a path's sealed value is encrypted to. */
export function vaultScope(path: string): string | undefined {
  const [kind, name, ...rest] = path.split("/");
  return (kind == "f" || kind == "u") && name && rest.length
    ? `${kind}/${name}`
    : undefined;
}
