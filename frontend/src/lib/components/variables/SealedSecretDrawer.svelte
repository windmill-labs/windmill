<script lang="ts">
	// A sealed secret is encrypted to its folder's or user's vault, and decrypted here, in the
	// browser, by a member of that vault: the server stores the ciphertext and each member's copy
	// of the vault key, never the key or the value (docs/sealed-secrets.md). It has no drafts,
	// since a draft would store the value in clear.
	import { Alert, Badge, Button, Drawer, DrawerContent } from '$lib/components/common'
	import Path from '$lib/components/Path.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { UserService, VariableService, type SealedVault } from '$lib/gen'
	import { userStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { randomUUID } from '$lib/utils/uuid'
	import { b64urlDecode, fingerprint } from '$lib/sealedSecrets/crypto'
	import {
		passkeysSupported,
		unlockedIdentity,
		unlockWithPasskey,
		type StoredKeys
	} from '$lib/sealedSecrets/identity'
	import {
		newVaultKey,
		openValue,
		publicVault,
		parseEnvelope,
		sealValue,
		unwrapVaultKey,
		vaultScope,
		wrapVaultKey,
		type Recipient,
		type VaultKey
	} from '$lib/sealedSecrets/secret'
	import { Eye, Lock, RefreshCw, Save, Trash, UserPlus } from 'lucide-svelte'

	// The operating workspace: a fork's when the page is hosted in a session on one.
	let { workspace, onChange }: { workspace: string; onChange?: () => void } = $props()

	let drawer: Drawer | undefined = $state()
	let mode: 'create' | 'open' = $state('create')
	let path = $state('')
	let initialPath = $state('')
	let pathError = $state('')
	let description = $state('')
	let value = $state('')
	let stored = $state('')
	let revealed = $state(false)
	let keys: StoredKeys | undefined = $state()
	let vault: SealedVault | undefined = $state()
	let vaultKey: VaultKey | undefined = $state()
	let busy = $state(false)
	let error = $state('')

	const me = $derived($userStore?.email ?? '')
	const member = $derived(!!vault?.wrapped_key)
	const scope = $derived(vaultScope(mode == 'create' ? path : initialPath))
	const lostAccess = $derived(vault?.members.filter((m) => !m.has_access) ?? [])

	export async function initNew() {
		mode = 'create'
		reset()
		drawer?.openDrawer()
		await run(loadKeys)
	}

	export async function open(p: string) {
		mode = 'open'
		reset()
		path = p
		initialPath = p
		drawer?.openDrawer()
		await run(async () => {
			await loadKeys()
			stored = await storedValue(p)
			await loadVault()
		})
	}

	function reset() {
		path = ''
		initialPath = ''
		description = ''
		value = ''
		stored = ''
		revealed = false
		vault = undefined
		vaultKey = undefined
		error = ''
	}

	async function loadKeys() {
		keys = ((await UserService.getEncryptionKeys()) ?? undefined) as StoredKeys | undefined
	}

	async function storedValue(p: string) {
		return (await VariableService.getVariable({ workspace, path: p })).value ?? ''
	}

	async function loadVault() {
		if (!scope) throw new Error('A sealed secret must be in a folder or a user path')
		vault = await VariableService.getSealedVault({ workspace, path: scope })
		if (vaultKey && vaultKey.keyVersion != vault.vault?.key_version) vaultKey = undefined
	}

	async function run(f: () => Promise<void>) {
		busy = true
		error = ''
		try {
			await f()
		} catch (e) {
			error = e?.body ?? e?.message ?? String(e)
		} finally {
			busy = false
		}
	}

	function requireKeys(): StoredKeys {
		if (!keys) throw new Error('Set up your sealed secret keys in your user settings first')
		return keys
	}

	async function unlockVault(): Promise<VaultKey> {
		if (vaultKey) return vaultKey
		const k = requireKeys()
		const id = unlockedIdentity(k.public_key) ?? (await unlockWithPasskey(k)).identity
		vaultKey = await unwrapVaultKey(id, vault!.vault!, vault!.wrapped_key!)
		return vaultKey
	}

	// The first secret of a folder or user sets up its vault, with its creator as the only member:
	// that takes their public key only, no passkey.
	async function ensureVault(s: string) {
		const v = await VariableService.getSealedVault({ workspace, path: s })
		// A vault with nothing sealed to it that the creator cannot open is replaced, which the
		// server allows, rather than sealing a first value they could never read back.
		if (v.vault && (v.wrapped_key || v.sealed_paths.length)) return v.vault
		const k = requireKeys()
		const vk = await newVaultKey(randomUUID(), 1)
		const copy = await wrapVaultKey(vk, { email: me, public_key: k.public_key })
		const pub = publicVault(vk)
		await VariableService.createSealedVault({
			workspace,
			path: s,
			requestBody: {
				vault_id: pub.vault_id,
				public_key: pub.public_key,
				wrapped_key: copy.wrapped_key
			}
		})
		return pub
	}

	const create = () =>
		run(async () => {
			if (!scope) throw new Error('A sealed secret must be in a folder or a user path')
			const pub = await ensureVault(scope)
			await VariableService.createVariable({
				workspace,
				requestBody: { path, value: await sealValue(value, pub), is_secret: true, description }
			})
			sendUserToast(`Sealed secret ${path} created`)
			onChange?.()
			drawer?.closeDrawer()
		})

	const reveal = () =>
		run(async () => {
			value = await openValue(stored, await unlockVault())
			revealed = true
		})

	// Sealing takes only the vault's public key: a writer who is not a member can replace the value
	// without being able to read it.
	const saveValue = () =>
		run(async () => {
			const v = await sealValue(value, vault!.vault!)
			await VariableService.updateVariable({ workspace, path, requestBody: { value: v } })
			stored = v
			sendUserToast('Value updated')
			onChange?.()
		})

	// Given to the key whose fingerprint was shown, not to one looked up again.
	const addMembers = (recipients: Recipient[]) =>
		run(async () => {
			const vk = await unlockVault()
			await VariableService.addSealedVaultMembers({
				workspace,
				path: scope!,
				requestBody: {
					key_version: vk.keyVersion,
					copies: await Promise.all(recipients.map((r) => wrapVaultKey(vk, r)))
				}
			})
			sendUserToast(`Added ${recipients.map((r) => r.email).join(', ')}`)
			await loadVault()
		})

	// One who held the vault key can open what is sealed to it, so removing a member replaces the
	// key and seals every secret of the vault again. Members who lost read access go too.
	const rotate = (remove: string[] = []) =>
		run(async () => {
			const vk = await unlockVault()
			const next = await newVaultKey(vk.vaultId, vk.keyVersion + 1)
			const pub = publicVault(next)
			const values: Record<string, string> = {}
			const previous: Record<string, string> = {}
			for (const p of vault!.sealed_paths) {
				previous[p] = await storedValue(p)
				// Any writer can store a value that does not open: name it, so it can be fixed.
				let opened: string
				try {
					opened = await openValue(previous[p], vk)
				} catch {
					const { vaultId, keyVersion } = parseEnvelope(previous[p])
					throw new Error(
						vaultId == vk.vaultId && keyVersion > vk.keyVersion
							? `The vault of ${scope} was rotated meanwhile: reopen it and try again`
							: `${p} does not open with the vault key: replace or delete it, then rotate`
					)
				}
				values[p] = await sealValue(opened, pub)
			}
			const remaining = vault!.members.filter((m) => m.has_access && !remove.includes(m.email))
			await VariableService.rotateSealedVault({
				workspace,
				path: scope!,
				requestBody: {
					key_version: next.keyVersion,
					public_key: pub.public_key,
					copies: await Promise.all(remaining.map((m) => wrapVaultKey(next, m))),
					values,
					previous
				}
			})
			vaultKey = next
			sendUserToast(`Rotated the vault of ${scope}`)
			await loadVault()
			stored = await storedValue(initialPath)
		})

	const fp = (publicKey: string) => fingerprint(b64urlDecode(publicKey))
</script>

<Drawer bind:this={drawer} size="50rem">
	<DrawerContent
		title={mode == 'create' ? 'Add a sealed secret' : `Sealed secret ${initialPath}`}
		on:close={() => drawer?.closeDrawer()}
	>
		<div class="flex flex-col gap-6">
			<Alert type="info" title="Encrypted end to end" size="xs">
				The value is encrypted in your browser to the vault of its folder or user, which only its
				members open, each with their passkey. Windmill stores only the ciphertext: no admin, export
				or API call can read it, and git sync carries it as it is.
			</Alert>
			{#if !passkeysSupported()}
				<Alert type="error" title="Passkeys are not available in this browser" size="xs" />
			{:else if keys === undefined && !busy}
				<Alert type="warning" title="No sealed secret keys" size="xs">
					Set up your sealed secret keys in your user settings to create or open sealed secrets.
				</Alert>
			{/if}
			{#if error}
				<Alert type="error" title={error} size="xs" />
			{/if}

			{#if mode == 'create'}
				<div class="flex flex-col gap-1">
					<span class="text-xs font-semibold text-emphasis">Path</span>
					<Path
						bind:path
						bind:error={pathError}
						initialPath=""
						namePlaceholder="secret"
						kind="variable"
						workspaceOverride={workspace}
					/>
					{#if scope}
						<span class="text-2xs text-secondary">
							Sealed to the vault of {scope}: whoever can read {scope} can be given its key by a member.
						</span>
					{/if}
				</div>
				<div class="flex flex-col gap-1">
					<span class="text-xs font-semibold text-emphasis">Description</span>
					<TextInput bind:value={description} />
				</div>
			{/if}

			{#if mode == 'create' || revealed || (vault?.vault && !member && vault.can_write)}
				<div class="flex flex-col gap-1">
					<span class="text-xs font-semibold text-emphasis">
						{mode == 'open' && !member ? 'Replace the value' : 'Value'}
					</span>
					<TextInput bind:value inputProps={{ type: 'password', autocomplete: 'off' }} />
				</div>
			{/if}

			{#if mode == 'open' && vault?.vault}
				<div class="flex flex-row gap-2 items-center">
					<Badge color="blue">Vault {vault.scope}</Badge>
					<Badge color="gray">Key version {vault.vault.key_version}</Badge>
					{#if member}
						<Badge color="green">You are a member</Badge>
					{/if}
				</div>
				<div class="flex flex-row gap-2">
					{#if member && !revealed}
						<Button unifiedSize="sm" startIcon={{ icon: Eye }} loading={busy} onClick={reveal}>
							Reveal with passkey
						</Button>
					{:else if revealed || vault.can_write}
						<Button
							unifiedSize="sm"
							startIcon={{ icon: Save }}
							loading={busy}
							disabled={value == ''}
							onClick={saveValue}
						>
							Save value
						</Button>
					{/if}
				</div>
				{#if !vault.members.some((m) => m.has_access)}
					<Alert type="warning" title="No one can read these values" size="xs">
						None of the vault's members can still read {vault.scope}, so no one can add a member.
						Its values can only be replaced. To start over with a vault you can read, delete every
						sealed secret in {vault.scope}.
					</Alert>
				{:else if !member}
					<span class="text-xs text-secondary">
						A member of the vault adds you from here: they see you as waiting once you can read
						{vault.scope} and have set up your keys.
					</span>
				{/if}

				<div class="flex flex-col gap-2">
					<span class="text-xs font-semibold text-emphasis">Members</span>
					{#each vault.members as m (m.email)}
						<div class="flex flex-row items-center gap-2 text-xs">
							<Lock size={12} />
							<span>{m.email}</span>
							{#await fp(m.public_key) then f}
								<span class="font-mono text-2xs text-secondary">{f}</span>
							{/await}
							{#if !m.has_access}
								<Badge color="red">No longer reads {vault.scope}</Badge>
							{/if}
							{#if member && vault.can_write && m.email != me}
								<Button
									unifiedSize="xs"
									variant="subtle"
									startIcon={{ icon: Trash }}
									iconOnly
									title="Remove: replaces the vault key and seals its secrets again"
									onClick={() => rotate([m.email])}
								/>
							{/if}
						</div>
					{/each}
				</div>

				{#if member && lostAccess.length}
					<Alert type="warning" title="Members without access still hold the key" size="xs">
						{lostAccess.map((m) => m.email).join(', ')} can no longer read {vault.scope} but kept the
						vault key. Rotate it to remove them and seal the {vault.sealed_paths.length}
						secrets of the vault again.
					</Alert>
				{/if}

				{#if vault.pending.length}
					<div class="flex flex-col gap-2">
						<span class="text-xs font-semibold text-emphasis">Waiting for the vault key</span>
						<span class="text-2xs text-secondary">
							They can read {vault.scope}. Compare each fingerprint with the one the member sees in
							their user settings before you add them.
						</span>
						{#each vault.pending as p (p.email)}
							<div class="flex flex-row items-center gap-2 text-xs">
								<span>{p.email}</span>
								{#await fp(p.public_key) then f}
									<span class="font-mono text-2xs text-secondary">{f}</span>
								{/await}
								{#if member}
									<Button unifiedSize="xs" loading={busy} onClick={() => addMembers([p])}>
										Add
									</Button>
								{/if}
							</div>
						{/each}
						{#if member && vault.pending.length > 1}
							<div class="flex">
								<Button
									unifiedSize="sm"
									startIcon={{ icon: UserPlus }}
									loading={busy}
									onClick={() => addMembers(vault!.pending)}
								>
									Add all {vault.pending.length}
								</Button>
							</div>
						{/if}
					</div>
				{/if}

				{#if member && vault.can_write}
					<div class="flex">
						<Button
							unifiedSize="sm"
							variant="default"
							startIcon={{ icon: RefreshCw }}
							loading={busy}
							onClick={() => rotate()}
						>
							Rotate the vault key
						</Button>
					</div>
				{/if}
			{/if}
		</div>
		{#snippet actions()}
			{#if mode == 'create'}
				<Button
					variant="accent"
					unifiedSize="md"
					startIcon={{ icon: Lock }}
					loading={busy}
					disabled={!keys || !path || pathError != '' || value == '' || !scope}
					onClick={create}
				>
					Seal and save
				</Button>
			{/if}
		{/snippet}
	</DrawerContent>
</Drawer>
