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
