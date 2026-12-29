<script lang="ts">
	import { UserService, type EncryptionKeys } from '$lib/gen'
	import { Button } from '$lib/components/common'
	import { enterpriseLicense, usersWorkspaceStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { Trash } from 'lucide-svelte'
	import { b64urlDecode, fingerprint } from '$lib/sealedSecrets/crypto'
	import { passkeysSupported } from '$lib/sealedSecrets/identity'
	import { displayDate } from '$lib/utils'
	import SealedSecretKeysModal, { type SealedKeysAction } from './SealedSecretKeysModal.svelte'

	// undefined: not served by this build, so the section stays hidden. null: not set up.
	let keys = $state<EncryptionKeys | null | undefined>(undefined)
	let keyFingerprint = $state<string | undefined>(undefined)
	let action = $state<SealedKeysAction | undefined>(undefined)

	async function load() {
		try {
			keys = await UserService.getEncryptionKeys()
		} catch (e) {
			// Only a build without the routes hides the section; any other failure is reported.
			if ((e as { status?: number })?.status != 404) sendUserToast(`${e}`, true)
			keys = undefined
		}
		keyFingerprint = keys ? await fingerprint(b64urlDecode(keys.public_key)) : undefined
	}

	$effect(() => {
		load()
	})

	async function remove(id: string) {
		sendUserToast(await UserService.removeEncryptionPasskey({ id }))
		await load()
	}
</script>

{#if keys !== undefined}
	<div class="flex flex-col gap-1 w-120">
		<span class="text-xs text-emphasis font-semibold">Sealed secret keys</span>
		{#if !$enterpriseLicense}
			<span class="text-xs text-secondary font-normal">
				Without an enterprise license, sealed secrets are for one user of the instance: the first
				to set up their keys.
			</span>
		{/if}
		{#if !passkeysSupported()}
			<span class="text-xs text-secondary font-normal">
				This browser does not support passkeys, or the page is not served over HTTPS.
			</span>
		{:else if keys === null}
			<span class="text-xs text-secondary font-normal">
				Sealed secrets are encrypted end to end: only members who hold them can read them, by
				approving each use with a passkey. Set up your keys to be able to hold sealed secrets.
			</span>
			<div class="flex">
				<Button unifiedSize="sm" variant="default" onClick={() => (action = 'setup')}>
					Set up sealed secret keys
				</Button>
			</div>
		{:else}
			<span class="text-xs text-secondary font-normal">
				Fingerprint <span class="font-mono text-primary">{keyFingerprint}</span>. Members compare it
				when they share a sealed secret with you.
			</span>
			<div class="flex flex-col divide-y border rounded-md">
				{#each keys.passkeys as p (p.id)}
					<div class="flex flex-row items-center justify-between px-2 py-1">
						<div class="flex flex-col">
							<span class="text-xs text-primary">{p.name}</span>
							<span class="text-2xs text-secondary">
								Added {displayDate(p.created_at)}
							</span>
						</div>
						<Button
							unifiedSize="xs"
							variant="subtle"
							iconOnly
							startIcon={{ icon: Trash }}
							title="Remove passkey"
							onClick={() => remove(p.id)}
						/>
					</div>
				{/each}
				{#if keys.passkeys.length == 0}
					<span class="text-xs text-secondary px-2 py-1">
						No passkey: only your recovery code unlocks your keys.
					</span>
				{/if}
			</div>
			<div class="flex flex-row gap-1">
				<Button unifiedSize="sm" variant="default" onClick={() => (action = 'add_passkey')}>
					Add a passkey
				</Button>
				<Button unifiedSize="sm" variant="default" onClick={() => (action = 'recovery')}>
					New recovery code
				</Button>
				<Button unifiedSize="sm" variant="default" destructive onClick={() => (action = 'reset')}>
					Reset keys
				</Button>
			</div>
		{/if}
	</div>
{/if}
<SealedSecretKeysModal
	bind:action
	keys={keys ?? undefined}
	email={$usersWorkspaceStore?.email ?? ''}
	onClose={load}
/>
