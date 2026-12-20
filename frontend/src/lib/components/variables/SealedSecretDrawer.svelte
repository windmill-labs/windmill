<script lang="ts">
	// A sealed secret is encrypted and decrypted here, in the browser: the server stores the
	// envelope and each holder's share, never the data key or the value
	// (docs/sealed-secrets.md). It has no drafts, since a draft would store the value in clear.
	import { Alert, Badge, Button, Drawer, DrawerContent } from '$lib/components/common'
	import Path from '$lib/components/Path.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import MultiSelect from '$lib/components/select/MultiSelect.svelte'
	import { UserService, VariableService, type SealedSecret } from '$lib/gen'
	import { userStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { b64urlDecode, fingerprint } from '$lib/sealedSecrets/crypto'
	import {
		passkeysSupported,
		unlockedIdentity,
		unlockWithPasskey,
		type StoredKeys
	} from '$lib/sealedSecrets/identity'
	import {
		decryptValue,
		parseEnvelope,
		reseal,
		sealNew,
		unwrapDataKey,
		wrapDataKey,
		type Recipient
	} from '$lib/sealedSecrets/secret'
	import { Eye, KeyRound, Lock, Save, Trash, UserPlus } from 'lucide-svelte'

	// The operating workspace: a fork's when the page is hosted in a session on one.
	let { workspace, onChange }: { workspace: string; onChange?: () => void } = $props()

	type Member = Recipient & { username: string; fingerprint: string }

	let drawer: Drawer | undefined = $state()
	let mode: 'create' | 'open' = $state('create')
	let path = $state('')
	let initialPath = $state('')
	let pathError = $state('')
	let description = $state('')
	let value = $state('')
	let revealed = $state(false)
	let keys: StoredKeys | undefined = $state()
	let members: Member[] = $state([])
	let holders: string[] = $state([])
	let toAdd: string[] = $state([])
	let secret: SealedSecret | undefined = $state()
	let busy = $state(false)
	let error = $state('')

	const me = $derived($userStore?.email ?? '')
	const holding = $derived(!!secret?.wrapped_key)
	const memberByEmail = $derived(Object.fromEntries(members.map((m) => [m.email, m])))
	const currentHolders = $derived(secret?.holders.filter((h) => h.current) ?? [])
	const addable = $derived(
		members.filter((m) => m.email != me && !currentHolders.some((h) => h.email == m.email))
	)
	const joinRequested = $derived(!!secret?.join_requests.some((r) => r.email == me))

	async function load() {
		const [k, pks] = await Promise.all([
			UserService.getEncryptionKeys(),
			VariableService.listSealedSecretPublicKeys({ workspace })
		])
		keys = (k ?? undefined) as StoredKeys | undefined
		// A superadmin acting in a workspace they are not a member of is not listed.
		if (keys && !pks.some((m) => m.email == me)) {
			pks.push({ email: me, username: me, public_key: keys.public_key })
		}
		members = await Promise.all(
			pks.map(async (m) => ({ ...m, fingerprint: await fingerprint(b64urlDecode(m.public_key)) }))
		)
	}

	export async function initNew() {
		mode = 'create'
		reset()
		drawer?.openDrawer()
		await run(load)
	}

	export async function open(p: string) {
		mode = 'open'
		reset()
		path = p
		initialPath = p
		drawer?.openDrawer()
		await run(async () => {
			await load()
			await refresh()
		})
	}

	function reset() {
		path = ''
		initialPath = ''
		description = ''
		value = ''
		revealed = false
		holders = []
		toAdd = []
		secret = undefined
		error = ''
	}

	async function refresh() {
		secret = await VariableService.getSealedSecret({ workspace: workspace, path })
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

	async function identity() {
		if (!keys) throw new Error('Set up your sealed secret keys in your user settings first')
		return unlockedIdentity(keys.public_key) ?? (await unlockWithPasskey(keys)).identity
	}

	async function dataKey() {
		const e = parseEnvelope(secret!.value)
		return unwrapDataKey(await identity(), secret!.wrapped_key!, e.secretId, e.keyVersion)
	}

	function recipient(email: string): Recipient {
		if (email == me && keys) return { email, public_key: keys.public_key }
		const m = memberByEmail[email]
		if (!m) throw new Error(`${email} has no sealed secret keys`)
		return m
	}

	const create = () =>
		run(async () => {
			if (!keys) throw new Error('Set up your sealed secret keys in your user settings first')
			const sealed = await sealNew(value, [me, ...holders.filter((h) => h != me)].map(recipient))
			await VariableService.createVariable({
				workspace: workspace,
				requestBody: {
					path,
					value: sealed.value,
					is_secret: true,
					description,
					sealed_shares: sealed.shares
				}
			})
			sendUserToast(`Sealed secret ${path} created`)
			onChange?.()
			drawer?.closeDrawer()
		})

	const reveal = () =>
		run(async () => {
			value = await decryptValue(secret!.value, await dataKey())
			revealed = true
		})

	const saveValue = () =>
		run(async () => {
			const v = await reseal(secret!.value, value, await dataKey())
			await VariableService.updateVariable({
				workspace: workspace,
				path,
				requestBody: { value: v }
			})
			sendUserToast('Value updated')
			await refresh()
			onChange?.()
		})

	// Shared to the key whose fingerprint was shown, not to one looked up again.
	async function shareWith(recipients: Recipient[]) {
		const e = parseEnvelope(secret!.value)
		const dk = await dataKey()
		const shares = await Promise.all(
			recipients.map((r) => wrapDataKey(dk, r, e.secretId, e.keyVersion))
		)
		const emails = recipients.map((r) => r.email)
		await VariableService.shareSealedSecret({
			workspace: workspace,
			path,
			requestBody: { key_version: e.keyVersion, shares }
		})
		sendUserToast(`Shared with ${emails.join(', ')}`)
		toAdd = []
		await refresh()
	}

	// A removed holder may have kept the data key, so removal re-encrypts the value under a new
	// one, shared with everyone else.
	const removeHolder = (email: string) =>
		run(async () => {
			const e = parseEnvelope(secret!.value)
			const plaintext = await decryptValue(secret!.value, await dataKey())
			// Holders who left the workspace cannot be shared with again, and lose it here too.
			const remaining = currentHolders.filter(
				(h) => h.email != email && (h.email == me || memberByEmail[h.email])
			)
			const sealed = await sealNew(plaintext, remaining, {
				secretId: e.secretId,
				keyVersion: e.keyVersion
			})
			await VariableService.updateVariable({
				workspace: workspace,
				path,
				requestBody: { value: sealed.value, sealed_shares: sealed.shares }
			})
			sendUserToast(`${email} no longer holds ${path}`)
			await refresh()
		})

	const askToJoin = () =>
		run(async () => {
			await VariableService.requestSealedSecretJoin({ workspace: workspace, path })
			await refresh()
		})

	const dismissJoin = (email?: string) =>
		run(async () => {
			await VariableService.dismissSealedSecretJoin({ workspace: workspace, path, email })
			await refresh()
		})
</script>

<Drawer bind:this={drawer} size="50rem">
	<DrawerContent
		title={mode == 'create' ? 'Add a sealed secret' : `Sealed secret ${initialPath}`}
		on:close={() => drawer?.closeDrawer()}
	>
		<div class="flex flex-col gap-6">
			<Alert type="info" title="Encrypted end to end" size="xs">
				The value is encrypted in your browser to the members who hold it. Windmill stores only the
				ciphertext: no admin, export or API call can read it. A holder unlocks it with their
				passkey.
			</Alert>
			{#if !passkeysSupported()}
				<Alert type="error" title="Passkeys are not available in this browser" size="xs" />
			{:else if keys === undefined && !busy}
				<Alert type="warning" title="No sealed secret keys" size="xs">
					Set up your sealed secret keys in your user settings to create or hold sealed secrets.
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
				</div>
				<div class="flex flex-col gap-1">
					<span class="text-xs font-semibold text-emphasis">Description</span>
					<TextInput bind:value={description} />
				</div>
			{/if}

			{#if mode == 'create' || revealed}
				<div class="flex flex-col gap-1">
					<span class="text-xs font-semibold text-emphasis">Value</span>
					<TextInput bind:value inputProps={{ type: 'password', autocomplete: 'off' }} />
				</div>
			{/if}

			{#if mode == 'create'}
				<div class="flex flex-col gap-1">
					<span class="text-xs font-semibold text-emphasis">Other holders</span>
					<span class="text-2xs text-secondary">
						Only members who set up sealed secret keys are listed. Anyone who can read the variable
						can ask to hold it later.
					</span>
					<MultiSelect
						items={members
							.filter((m) => m.email != me)
							.map((m) => ({ label: `${m.email} (${m.fingerprint})`, value: m.email }))}
						bind:value={holders}
						placeholder="Only you"
					/>
				</div>
			{:else if secret}
				<div class="flex flex-row gap-2 items-center">
					<Badge color="blue">Key version {secret.key_version}</Badge>
					{#if holding}
						<Badge color="green">You hold it</Badge>
					{/if}
				</div>
				{#if holding}
					<div class="flex flex-row gap-2">
						{#if !revealed}
							<Button unifiedSize="sm" startIcon={{ icon: Eye }} loading={busy} onClick={reveal}>
								Reveal with passkey
							</Button>
						{:else}
							<Button
								unifiedSize="sm"
								startIcon={{ icon: Save }}
								loading={busy}
								onClick={saveValue}
							>
								Save value
							</Button>
						{/if}
					</div>
				{:else}
					<div class="flex flex-row gap-2 items-center">
						{#if joinRequested}
							<span class="text-xs text-secondary">You asked the holders for access.</span>
							<Button unifiedSize="sm" variant="subtle" onClick={() => dismissJoin()}>
								Withdraw
							</Button>
						{:else}
							<Button
								unifiedSize="sm"
								startIcon={{ icon: KeyRound }}
								loading={busy}
								disabled={!keys}
								onClick={askToJoin}
							>
								Ask to hold it
							</Button>
						{/if}
					</div>
				{/if}

				<div class="flex flex-col gap-2">
					<span class="text-xs font-semibold text-emphasis">Holders</span>
					{#each currentHolders as h (h.email)}
						<div class="flex flex-row items-center gap-2 text-xs">
							<Lock size={12} />
							<span>{h.email}</span>
							<span class="font-mono text-2xs text-secondary">
								{memberByEmail[h.email]?.fingerprint ?? ''}
							</span>
							{#if holding && h.email != me}
								<Button
									unifiedSize="xs"
									variant="subtle"
									startIcon={{ icon: Trash }}
									iconOnly
									title="Remove: re-encrypts the value under a new key"
									onClick={() => removeHolder(h.email)}
								/>
							{/if}
						</div>
					{/each}
				</div>

				{#if secret.join_requests.length}
					<div class="flex flex-col gap-2">
						<span class="text-xs font-semibold text-emphasis">Asking to hold it</span>
						<span class="text-2xs text-secondary">
							Compare the fingerprint with the one the member sees in their user settings before you
							share.
						</span>
						{#each secret.join_requests as r (r.email)}
							<div class="flex flex-row items-center gap-2 text-xs">
								<span>{r.email}</span>
								{#await fingerprint(b64urlDecode(r.public_key)) then f}
									<span class="font-mono text-2xs text-secondary">{f}</span>
								{/await}
								{#if holding}
									<Button
										unifiedSize="xs"
										loading={busy}
										onClick={() => run(() => shareWith([r]))}
									>
										Share
									</Button>
									<Button unifiedSize="xs" variant="subtle" onClick={() => dismissJoin(r.email)}>
										Decline
									</Button>
								{/if}
							</div>
						{/each}
					</div>
				{/if}

				{#if holding && addable.length}
					<div class="flex flex-col gap-1">
						<span class="text-xs font-semibold text-emphasis">Share with</span>
						<div class="flex flex-row gap-2">
							<MultiSelect
								items={addable.map((m) => ({
									label: `${m.email} (${m.fingerprint})`,
									value: m.email
								}))}
								bind:value={toAdd}
								class="flex-1"
							/>
							<Button
								unifiedSize="md"
								startIcon={{ icon: UserPlus }}
								disabled={toAdd.length == 0}
								loading={busy}
								onClick={() => run(() => shareWith(toAdd.map(recipient)))}
							>
								Share
							</Button>
						</div>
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
					disabled={!keys || !path || pathError != '' || value == ''}
					onClick={create}
				>
					Seal and save
				</Button>
			{/if}
		{/snippet}
	</DrawerContent>
</Drawer>
