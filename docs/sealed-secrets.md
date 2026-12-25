# Sealed secrets

A sealed secret is a secret variable the server cannot decrypt. Its value is encrypted to the
vault of its folder or user, and only the vault's members can read it, each time approving the
read with a passkey. Its code is in the `*_ee.rs` files, which CE images compile too (`private`
without `enterprise`); only a build without `private` serves none of its routes. Without a valid
license, sealed secrets are for one user of the instance, as SSO is limited in CE
(`ensure_licensed`): setting up keys, adding passkeys, sealing and adding members are refused
once another account holds keys. A license that lapses over several key holders therefore
freezes sealed secrets rather than locking anyone out: members still reveal, unseal, remove
members and reset their keys.

## What the server holds, and what it never does

| Held by the server | Never on the server |
|---|---|
| each member's X25519 public key | a member's private key in clear |
| the private key encrypted under a key derived from each passkey's PRF output, and under the recovery code | a passkey's PRF output, the recovery code |
| passkey public keys (SPKI), to verify assertions | |

A database dump, a leaked workspace key, an admin or superadmin acting through the API, and the
AI and MCP tools therefore cannot read a sealed secret. What it does not protect against: a server
that is actively malicious (it serves the frontend's code, and could swap the keys it relays,
which is why members compare fingerprints), and the code a member approves, which sees the value
by design.

## A member's keys (`users/encryption_keys`)

- `frontend/src/lib/sealedSecrets/identity.ts` makes the keypair, registers a passkey with the
  WebAuthn PRF extension, and encrypts the private key (AES-256-GCM under HKDF of the PRF output)
  once per passkey and once under a 256-bit recovery code shown at setup. The wrapped private key
  is bound to the public key next to it.
- `windmill-api-users/src/encryption_keys_ee.rs` stores those blobs and checks only shapes and
  ownership. Its writes refuse jobs, read-only and scoped tokens: whoever controls a member's key
  controls what later vault copies for that member are encrypted to. Every change is mailed to the
  member.
- Keys are instance-wide and keyed by the account (`password.email`, cascading on rename and
  delete). `reset` drops them with every vault copy; a member then has to be added to each vault
  again.
- Passkeys are bound to the hostname the instance is reached at (the WebAuthn relying party).
  An instance reached under several hostnames needs a passkey per hostname.

## Vaults and sealed variables (`variables/sealed`)

- A vault (`sealed_vault`) belongs to a folder (`f/<name>`) or a user (`u/<name>`) of a workspace,
  and every sealed variable under that path is encrypted to it. It is an X25519 key pair: the
  public key is served to any member of the workspace (so a CI token can seal without reading
  the scope; the key reveals nothing), and the private key exists only as copies
  HPKE-sealed in a member's browser to each member's own key (`sealed_vault_member`).
- A value is `$sealed:v1:<vault id>:<key version>:<base64url(HPKE enc ‖ ct)>`, HPKE-sealed to
  the vault's public key with the vault id and key version in the info. Sealing takes no private
  key, so any writer of the variable can set a value they cannot read, and a value is
  self-contained: git sync and `wmill sync` carry it as is, and it opens wherever the same vault
  is. A fork copies the vaults with their members, in the statement that copies the variables.
  Within a vault, nothing binds a value to its path: whoever can write the database can swap two
  of its values.
- Who may hold a vault follows read access to its scope (the folder's owners and `extra_perms`,
  directly or through a group, the user of a user vault, and the workspace's admins), and only
  members of the workspace with keys qualify. Access to a single variable does not make anyone a
  member. Those who qualify and hold no copy are listed as waiting; only a member's browser can
  give them the key, after comparing fingerprints, since the server cannot make a copy.
- The first sealed value of a scope sets up its vault (`create_vault`, writers only), with its
  creator as the only member: that takes their public key, no passkey.
- Removing a member rotates the vault (`rotate`): a new key pair at the next key version, copies
  for everyone kept, and every sealed value of the scope decrypted and sealed again, all in one
  request that the server applies only if it covers every sealed variable of the scope, and
  carries each value as the browser read it: a value written since refuses the rotation rather
  than being overwritten with the older one. Rotating rewrites values, so it takes write access
  to the scope as well as membership. A member who lost read access keeps their copy until then,
  and is flagged to the others. Git history
  keeps the values sealed to the old key, which a removed member can still open: rotating the
  vault does not rotate the credentials themselves.
- A write of a sealed value is checked in `sealed_secrets_ee::check_write`: it must be a secret,
  under a folder or user path, sealed to the current key of that scope's vault, and not from a
  job. Moving a sealed variable to another scope is refused: it would need sealing again.
  Renaming a user, and offboarding one onto a path with no vault, move the `u/` vault with its
  variables instead; offboarding onto a path that has its own vault is refused while sealed
  values remain, and drops the user's vault when none do. A refusal can come after other
  workspaces were moved: external-backend secrets are therefore moved only as the transaction's
  last step before commit (`ExternalSecretMoves`), so a refused rename never reaches the backend.
  Renaming a resource into another
  scope is refused while it owns a sealed variable.
- A vault with no sealed value under its scope is replaced by the next one created there: its
  members may all have left or reset their keys, and nothing is lost. A username rename deletes
  such a vault left under the new name. A vault whose members have all lost read access (its
  only member offboarded) can no longer be read by anyone: its values can only be replaced, and
  the drawer says so; once they are deleted, the next sealed secret starts a new vault.
- Every server-side decrypt (`get_secret_value`, `get_value`, `$var:` in a job's arguments,
  exports, key rotation, secret-backend migrations) refuses or skips a sealed value through
  `sealed_secrets::is_sealed_value`; `resolves_externally` counts it as not workspace ciphertext.
  A sealed value is never written to an external secret backend.
- `wmill instance push` of users replaces every account; the keys, passkeys and vault copies of
  the accounts it reinstates are kept (`overwrite_global_users`).
- Sealing a secret an external backend (Vault, AWS, Azure) held deletes its entry there, in the
  sealing transaction under the row lock: if the delete fails, the seal does not happen. Such a
  seal cannot rename the variable in the same update.
- The UI has its own drawer (`variables/SealedSecretDrawer.svelte`) rather than the variable
  editor, whose drafts are saved to the server.

## Jobs reading a sealed secret (`variables/sealed/request*`)

- The server's refusal to decrypt carries `SEALED_REFUSAL`. On it, a worker resolving `$var:` or
  `$jsonvar:` in a job's arguments makes a one-time X25519 key pair in memory (`JobKey`), posts a
  request with its public key, logs the approval link with that key's fingerprint, and
  long-polls the request. A member's browser opens the value with the vault key, seals the
  plaintext to the job's key (info `windmill/sealed-secrets/v1/request\0<request id>`), and posts
  that. The worker opens it, registers it for log masking, and goes on. The server only ever
  holds the value sealed to a key it does not have, and clears it once the job collects it.
- Only a job may ask, with a token that can read the variable, and as its run-as user, who
  must still read it. Only the asking job waits on a request; only a member of the vault who can
  still read its scope approves or denies, and only while the request is pending and unexpired
  (10 minutes). Approving needs no license, as revealing does not.
- The waiting job keeps its worker: one job at a time on that worker until it is answered, denied,
  expires or is canceled. Each wait call holds 15 s, under the worker HTTP client's 20 s timeout,
  and refreshes the job's ping, so the zombie sweep leaves it alone; a cancel ends the wait and
  marks the request denied.
- The approval page (`/sealed_requests`) computes each job key's fingerprint itself rather than
  trusting the server's, so a server swapping the key shows a fingerprint that does not match the
  job's log. The sidebar shows a "Secret requests" link while requests are pending; with SMTP set
  up, the vault's members who could decide it (still eligible for the vault) are mailed when a
  request is made.
- A flow's `flow_env` is resolved again at every step, so a sealed `$var:` in it is left as the
  reference: a step given it through an input transform asks for it once, as its own argument,
  and a denial fails that step. An expression computing on the entry sees the reference string.
- A job restarted after its worker died keeps its id: its new request replaces the one made
  before the restart, whose key died with that worker, without mailing the vault again.
- Not covered yet: `wmill.getVariable` from inside a script, a sealed `$var:` inside a resource,
  and workflows as code suspending rather than holding the worker while they wait.

## Cryptography

- HPKE is RFC 9180 base mode, DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-128-GCM. The browser
  implements it on WebCrypto (`sealedSecrets/crypto.ts`, tested against the RFC's A.1.1 vector),
  with the info strings of `sealedSecrets/secret.ts`; the worker opens a job's response with
  `windmill-common`'s `sealed_secrets::JobKey`, tested against the same vector. Anything else that
  seals or opens a value must use the same suite and info.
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
authenticator. The backend must run with `private`; add `enterprise` and a license to test
several key holders.
