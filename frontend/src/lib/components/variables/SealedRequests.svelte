<script lang="ts">
	import { Alert, Badge, Button } from '$lib/components/common'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import { UserService, VariableService, type SealedRequest } from '$lib/gen'
	import { b64urlDecode, fingerprint } from '$lib/sealedSecrets/crypto'
	import {
		passkeysSupported,
		unlockedIdentity,
		unlockWithPasskey,
		type StoredKeys
	} from '$lib/sealedSecrets/identity'
	import { openValue, parseEnvelope, sealForJob, unwrapVaultKey, type VaultKey } from '$lib/sealedSecrets/secret'
	import { workspaceStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { displayDate } from '$lib/utils'
	import { base } from '$app/paths'
	import { Check, X } from 'lucide-svelte'
	import { onDestroy } from 'svelte'

	let requests: (SealedRequest & { localFingerprint: string })[] = $state([])
	let loaded = $state(false)
	let busy = $state(false)
	let error = $state('')
	// Kept apart from `error` so a later successful reload clears it without hiding an approval's.
	let loadError = $state('')
	// Vault keys opened on this page, by scope: one passkey prompt covers every request.
	const vaultKeys = new Map<string, VaultKey>()

	async function load() {
		const workspace = $workspaceStore
		if (!workspace) return
		try {
			const list = await VariableService.listSealedRequests({ workspace })
			// Computed here from the key the response is sealed to, rather than taken from the
			// server: a swapped key then shows a fingerprint that differs from the job's log.
			requests = await Promise.all(
				list.map(async (r) => ({
					...r,
					localFingerprint: await fingerprint(b64urlDecode(r.ephemeral_public_key))
				}))
			)
			loaded = true
			loadError = ''
		} catch (e) {
			loadError = e?.body ?? e?.message ?? String(e)
		}
	}

	$effect(() => {
		$workspaceStore
		vaultKeys.clear()
		load()
	})
	const timer = setInterval(() => document.visibilityState == 'visible' && load(), 5000)
	onDestroy(() => clearInterval(timer))

	async function vaultKey(workspace: string, scope: string, value: string): Promise<VaultKey> {
		// A vault rotated since its key was cached needs the new one.
		const { vaultId, keyVersion } = parseEnvelope(value)
		const cached = vaultKeys.get(scope)
		if (cached && cached.vaultId == vaultId && cached.keyVersion == keyVersion) return cached
		const keys = (await UserService.getEncryptionKeys()) as StoredKeys | undefined
		if (!keys) throw new Error('Set up your sealed secret keys in your user settings first')
		const identity = unlockedIdentity(keys.public_key) ?? (await unlockWithPasskey(keys)).identity
		const vault = await VariableService.getSealedVault({ workspace, path: scope })
		if (!vault.vault || !vault.wrapped_key)
			throw new Error(`You hold no key of the vault of ${scope}`)
		const key = await unwrapVaultKey(identity, vault.vault, vault.wrapped_key)
		vaultKeys.set(scope, key)
		return key
	}

	async function approve(rs: typeof requests) {
		const workspace = $workspaceStore!
		busy = true
		error = ''
		let approved = 0
		const failed: string[] = []
		try {
			for (const r of rs) {
				if (!r.value) {
					failed.push(`${r.path} no longer exists`)
					continue
				}
				// Unlocking stops the loop: a cancelled passkey prompt means stop, not skip.
				const key = await vaultKey(workspace, r.scope, r.value)
				try {
					const value = await openValue(r.value, key)
					const response = await sealForJob(value, r.id, r.ephemeral_public_key)
					await VariableService.approveSealedRequest({
						workspace,
						id: r.id,
						requestBody: { response }
					})
					approved++
				} catch (e) {
					failed.push(`${r.path}: ${e?.body ?? e?.message ?? String(e)}`)
				}
			}
		} catch (e) {
			failed.push(e?.body ?? e?.message ?? String(e))
		} finally {
			if (approved > 0) sendUserToast(approved == 1 ? `Approved` : `Approved ${approved} requests`)
			error = failed.join('\n')
			busy = false
			load()
		}
	}

	async function deny(r: SealedRequest) {
		busy = true
		error = ''
		try {
			await VariableService.denySealedRequest({ workspace: $workspaceStore!, id: r.id })
			sendUserToast(`Denied the read of ${r.path}`)
		} catch (e) {
			error = e?.body ?? e?.message ?? String(e)
		} finally {
			busy = false
			load()
		}
	}
</script>

<CenteredPage>
	<PageHeader
		title="Secret requests"
		tooltip="Jobs waiting to read a sealed secret of a vault you are a member of. Approving opens the value in your browser and encrypts it to a key only the waiting job holds."
	/>
	<div class="flex flex-col gap-4">
		{#if !passkeysSupported()}
			<Alert type="warning" title="Passkeys are not available in this browser" size="xs">
				Approving takes the passkey that unlocks your sealed secret keys.
			</Alert>
		{/if}
		{#if error}
			<Alert type="error" title="Could not complete" size="xs">
				<span class="whitespace-pre-line">{error}</span>
			</Alert>
		{/if}
		{#if loadError}
			<Alert type="error" title="Could not load the requests" size="xs">{loadError}</Alert>
		{/if}
		{#if loaded && requests.length == 0}
			<span class="text-sm text-secondary">No job is waiting on a vault you are a member of.</span>
		{:else if requests.length > 1}
			<div class="flex justify-end">
				<Button
					variant="accent"
					unifiedSize="md"
					startIcon={{ icon: Check }}
					loading={busy}
					onClick={() => approve(requests)}
				>
					Approve all {requests.length}
				</Button>
			</div>
		{/if}
		{#each requests as r (r.id)}
			<div class="flex flex-col gap-2 rounded-md border p-4">
				<div class="flex flex-row items-center justify-between gap-4">
					<div class="flex flex-col gap-1">
						<span class="text-sm font-semibold text-emphasis">{r.path}</span>
						<span class="text-xs text-secondary">
							Read by <a href="{base}/run/{r.job_id}?workspace={$workspaceStore}">{r.runnable}</a>,
							run as {r.run_as}, asked {displayDate(r.created_at)}, expires {displayDate(
								r.expires_at
							)}
						</span>
					</div>
					<div class="flex flex-row gap-2">
						<Button
							variant="default"
							unifiedSize="md"
							startIcon={{ icon: X }}
							disabled={busy}
							onClick={() => deny(r)}
						>
							Deny
						</Button>
						<Button
							variant="accent-secondary"
							unifiedSize="md"
							startIcon={{ icon: Check }}
							loading={busy}
							onClick={() => approve([r])}
						>
							Approve
						</Button>
					</div>
				</div>
				<div class="flex flex-row items-center gap-2">
					<Badge color="blue">Vault {r.scope}</Badge>
					<span class="text-xs text-secondary">Job key</span>
					<span class="font-mono text-xs text-secondary">{r.localFingerprint}</span>
				</div>
			</div>
		{/each}
		<span class="text-xs text-secondary">
			The job's log shows its key fingerprint: compare it before approving when in doubt.
		</span>
	</div>
</CenteredPage>
