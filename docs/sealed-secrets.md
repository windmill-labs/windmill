# Sealed secrets

A sealed secret is a secret variable the server cannot decrypt. Its value is encrypted in a
member's browser, and only members who hold it can read it, each time approving the read with a
passkey. Enterprise only: a CE build serves none of its routes. A lapsed license freezes
sealed secrets rather than locking anyone out: setting up keys, adding passkeys, sealing,
sharing and asking to join are refused, while holders still reveal, unseal, remove holders and
reset their keys.

## What the server holds, and what it never does

| Held by the server | Never on the server |
|---|---|
| each member's X25519 public key | a member's private key in clear |
| the private key encrypted under a key derived from each passkey's PRF output, and under the recovery code | a passkey's PRF output, the recovery code |
| passkey public keys (SPKI), to verify assertions | |

A database dump, a leaked workspace key, an admin or superadmin acting through the API, and the
AI and MCP tools therefore cannot read a sealed secret. What it does not protect against: a server
that is actively malicious (it serves the frontend's code, and could swap the keys it relays,
which is why members compare fingerprints), and the code a holder approves, which sees the value
by design.

## A member's keys (`users/encryption_keys`)

- `frontend/src/lib/sealedSecrets/identity.ts` makes the keypair, registers a passkey with the
  WebAuthn PRF extension, and encrypts the private key (AES-256-GCM under HKDF of the PRF output)
  once per passkey and once under a 256-bit recovery code shown at setup. The wrapped private key
  is bound to the public key next to it.
- `windmill-api-users/src/encryption_keys_ee.rs` stores those blobs and checks only shapes and
  ownership. Its writes refuse jobs, read-only and scoped tokens: whoever controls a member's key
  controls what later shares to that member are encrypted to. Every change is mailed to the
  member.
- Keys are instance-wide and keyed by the account (`password.email`, cascading on rename and
  delete). `reset` drops them; a member then has to be shared every sealed secret again.
- Passkeys are bound to the hostname the instance is reached at (the WebAuthn relying party).
  An instance reached under several hostnames needs a passkey per hostname.

## Sealed variables (`variables/sealed`)

- The value is `$sealed:v1:<secret id>:<key version>:<base64url(nonce ‖ AES-256-GCM ct)>`, under a
  random 32-byte data key, with the secret id and key version as associated data. Each holder's
  share is the data key HPKE-sealed to their public key (`sealed_secret_share`), with the secret
  id and key version in the HPKE info. Neither names the workspace, so a fork's copy, which
  copies the shares, opens the same way.
- Read access to the variable is what lets a member see it, ask to hold it
  (`sealed_secret_join_request`) and, later, run jobs that ask for it. Holding it takes a share,
  which only a holder's browser can make: an admin who grants themselves read access still
  cannot read the value. A share stays until the holder is removed, but is served only under
  read access.
- Removing a holder re-encrypts the value under a new data key at the next key version, shared
  with everyone else: the removed member may have kept the old one. A write of a sealed value is
  checked in `sealed_secrets_ee::check_write`: the same key version only from a holder, a higher
  one only with the full set of shares including the writer's, never from a job.
- Every server-side decrypt (`get_secret_value`, `get_value`, `$var:` in a job's arguments,
  exports, key rotation, secret-backend migrations) refuses or skips a sealed value through
  `sealed_secrets::is_sealed_value`; `resolves_externally` counts it as not workspace ciphertext.
  A sealed value is never written to an external secret backend.
- Git sync and `wmill sync` carry the envelope as the value. Pushing it back unchanged leaves
  the value alone, so metadata edits sync; creating it elsewhere is refused, since the shares do
  not travel with it.
- `wmill instance push` of users replaces every account; the keys, passkeys and shares of the
  accounts it reinstates are kept (`overwrite_global_users`).
- Sealing a secret an external backend (Vault, AWS, Azure) held deletes its entry there, in the
  sealing transaction under the row lock: if the delete fails, the seal does not happen. Such a
  seal cannot rename the variable in the same update.
- Deleting a sealed variable deletes its shares: restored from the trash, it opens for no one.
- The UI has its own drawer (`variables/SealedSecretDrawer.svelte`) rather than the variable
  editor, whose drafts are saved to the server.

## Cryptography

- HPKE is RFC 9180 base mode, DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-128-GCM. The browser
  implements it on WebCrypto (`sealedSecrets/crypto.ts`, tested against the RFC's A.1.1 vector);
  the worker implements the same suite in Rust. Change both together.
- Fingerprints are the first 10 bytes of the SHA-256 of a public key, in hex groups.

## Testing locally

Chrome's virtual authenticator supports PRF. With the Playwright MCP:

```js
const cdp = await page.context().newCDPSession(page)
await cdp.send('WebAuthn.enable')
await cdp.send('WebAuthn.addVirtualAuthenticator', { options: {
  protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'internal', hasResidentKey: true,
  hasUserVerification: true, isUserVerified: true, hasPrf: true, automaticPresenceSimulation: true } })
```

Chrome allows one `internal` authenticator per browser; add a second passkey with
`transport: 'usb'`. With several, a prompt that allows every passkey is answered by the newest
authenticator. The backend must run with `enterprise,private`.
