<script module lang="ts">
	export type SealedKeysAction = 'setup' | 'add_passkey' | 'recovery' | 'reset'
</script>

<script lang="ts">
	import { ApiError, UserService, type EncryptionKeys } from '$lib/gen'
	import { Alert, Button } from '$lib/components/common'
	import Modal from '../common/modal/Modal.svelte'
	import TextInput from '../text_input/TextInput.svelte'
	import Checkbox from '../common/checkbox/Checkbox.svelte'
	import CopyableCodeBlock from '../details/CopyableCodeBlock.svelte'
	import { plaintext } from 'svelte-highlight/languages'
	import { download } from '$lib/utils'
	import { sendUserToast } from '$lib/toast'
	import type { X25519KeyPair } from '$lib/sealedSecrets/crypto'
	import {
		addPasskey,
		lock,
		newRecovery,
		setupIdentity,
		unlockedIdentity,
		unlockWithPasskey,
		unlockWithRecoveryCode
	} from '$lib/sealedSecrets/identity'

	interface Props {
		action: SealedKeysAction | undefined
		keys: EncryptionKeys | undefined
		email: string
		onClose: () => void
	}

	let { action = $bindable(), keys, email, onClose }: Props = $props()

	let passkeyName = $state(defaultPasskeyName())
	let recoveryInput = $state('')
	let recoveryCode = $state<string | undefined>(undefined)
	let saved = $state(false)
	let busy = $state(false)
	let error = $state<string | undefined>(undefined)
	let identity = $state<X25519KeyPair | undefined>(undefined)

	function defaultPasskeyName() {
		const ua = typeof navigator !== 'undefined' ? navigator.userAgent : ''
		// Before Mac: an iPhone's user agent says "like Mac OS X".
		const os = /iPhone|iPad/.test(ua)
			? 'iPhone'
			: /Mac/.test(ua)
				? 'Mac'
				: /Android/.test(ua)
					? 'Android'
					: /Windows/.test(ua)
						? 'Windows'
						: /Linux/.test(ua)
							? 'Linux'
							: 'This device'
		return `${os} passkey`
	}

	const title = $derived(
		action == 'setup'
			? 'Set up sealed secret keys'
			: action == 'add_passkey'
				? 'Add a passkey'
				: action == 'recovery'
					? 'New recovery code'
					: 'Reset sealed secret keys'
	)

	// Closing drops the identity and the recovery code from the page.
	function close() {
		recoveryCode = undefined
		unconfirmed = undefined
		recoveryInput = ''
		saved = false
		error = undefined
		identity = undefined
		passkeyName = defaultPasskeyName()
		action = undefined
		onClose()
	}

	const needsUnlock = $derived(action == 'add_passkey' || action == 'recovery')
	$effect(() => {
		if (needsUnlock && keys && !identity) identity = unlockedIdentity(keys.public_key)
	})

	async function run(f: () => Promise<void>) {
		busy = true
		error = undefined
		try {
			await f()
		} catch (e) {
			error = e instanceof Error ? e.message : String(e)
		} finally {
			busy = false
		}
	}

	const unlockPasskey = () =>
		run(async () => {
			identity = (await unlockWithPasskey(keys!)).identity
		})

	const unlockRecovery = () =>
		run(async () => {
			identity = await unlockWithRecoveryCode(keys!, recoveryInput)
			recoveryInput = ''
		})

	const setup = () =>
		run(async () => {
			const r = await setupIdentity(email, passkeyName.trim())
			await UserService.setupEncryptionKeys({ requestBody: r.request })
			recoveryCode = r.recoveryCode
		})

	const add = () =>
		run(async () => {
			const p = await addPasskey(email, passkeyName.trim(), identity!, keys!)
			await UserService.addEncryptionPasskey({ requestBody: p })
			sendUserToast(`Passkey ${p.name} added`)
			close()
		})

	// The code is shown before it is sent: a replacement can commit without its response
	// arriving, and the old code no longer works by then. Sending the same request again is safe.
	let unconfirmed = $state<Awaited<ReturnType<typeof newRecovery>>['request'] | undefined>()
	const sendRecovery = () =>
		run(async () => {
			try {
				await UserService.replaceEncryptionRecovery({ requestBody: unconfirmed! })
			} catch (e) {
				// A refusal (4xx) left the previous code in place: drop the new one. Anything else,
				// a gateway error included, may have come after the replacement committed.
				if (e instanceof ApiError && e.status >= 400 && e.status < 500) {
					recoveryCode = undefined
					unconfirmed = undefined
					saved = false
				}
				throw e
			}
			unconfirmed = undefined
		})
	const recovery = () =>
		run(async () => {
			const r = await newRecovery(identity!)
			recoveryCode = r.recoveryCode
			unconfirmed = r.request
		}).then(() => unconfirmed && sendRecovery())

	const reset = () =>
		run(async () => {
			sendUserToast(await UserService.resetEncryptionKeys())
			lock()
			close()
		})
</script>

<Modal
	{title}
	bind:open={
		() => action != undefined,
		// The old recovery code stops working as soon as a new one is requested, so the dialog
		// stays while that request runs and until the new code is saved.
		(v) => !v && action != undefined && !busy && (!recoveryCode || (saved && !unconfirmed)) && close()
	}
	kind={recoveryCode ? 'X' : 'button'}
>
	<div class="flex flex-col gap-4">
		{#if recoveryCode}
			{#if action == 'setup'}
				<Alert type="success" title="Sealed secret keys are set up" size="xs">
					Your passkey now unlocks the sealed secrets shared with you.
				</Alert>
			{/if}
			<div class="flex flex-col gap-1">
				<span class="text-xs text-emphasis font-semibold">Recovery code</span>
				<span class="text-xs text-secondary font-normal">
					It unlocks your sealed secret keys if you lose every passkey. Windmill cannot recover it
					for you.
				</span>
				<CopyableCodeBlock code={recoveryCode} language={plaintext} />
				<div class="flex">
					<Button
						unifiedSize="sm"
						variant="default"
						onClick={() => download('windmill-sealed-secrets-recovery-code.txt', recoveryCode!)}
					>
						Download
					</Button>
				</div>
			</div>
			<Alert type="warning" title="Save this code now" size="xs">
				It is shown only once. Keep it somewhere other than this device, such as a password manager.
			</Alert>
			<label class="flex flex-row gap-2 items-center text-xs text-primary font-normal">
				<Checkbox checked={saved} onChange={() => (saved = !saved)} />
				I saved my recovery code
			</label>
			{#if unconfirmed && !busy}
				<Alert type="error" title="Windmill has not confirmed the new code" size="xs">
					Keep this code and retry: until it is confirmed, it may or may not have replaced the
					previous one.
				</Alert>
			{/if}
			<div class="flex justify-end gap-2">
				{#if unconfirmed}
					<Button unifiedSize="sm" variant="default" loading={busy} onClick={sendRecovery}>
						Retry
					</Button>
				{/if}
				<Button
					unifiedSize="sm"
					variant="accent"
					disabled={!saved || !!unconfirmed}
					onClick={close}>Done</Button
				>
			</div>
		{:else if action == 'reset'}
			<Alert type="error" title="You lose access to every sealed secret shared with you" size="xs">
				Your keys are deleted, with every copy of a sealed secret encrypted to them. A holder of
				each secret has to share it with you again after you set up new keys.
			</Alert>
		{:else if needsUnlock && !identity}
			<span class="text-xs text-secondary font-normal">
				Unlock your keys first, with one of your passkeys or your recovery code.
			</span>
			{#if keys?.passkeys.length}
				<div class="flex">
					<Button unifiedSize="sm" variant="accent" loading={busy} onClick={unlockPasskey}>
						Unlock with a passkey
					</Button>
				</div>
			{/if}
			<label class="flex flex-col gap-1">
				<span class="text-xs text-emphasis font-semibold">Or a recovery code</span>
				<div class="flex flex-row gap-1">
					<TextInput bind:value={recoveryInput} inputProps={{ autocomplete: 'off' }} />
					<Button
						unifiedSize="sm"
						variant="default"
						disabled={!recoveryInput.trim()}
						onClick={unlockRecovery}
					>
						Unlock
					</Button>
				</div>
			</label>
		{:else if action == 'setup' || action == 'add_passkey'}
			{#if action == 'setup'}
				<span class="text-xs text-secondary font-normal">
					Sealed secrets are encrypted in your browser and can only be read with the passkey of a
					member who holds them. Your browser creates a key pair for you and a passkey that unlocks
					it. The passkey must support the PRF extension: recent platform passkeys (iCloud Keychain,
					Google Password Manager, Windows Hello), password managers such as 1Password or Bitwarden,
					and security keys such as a YubiKey 5 do.
				</span>
			{/if}
			<label class="flex flex-col gap-1">
				<span class="text-xs text-emphasis font-semibold">Passkey name</span>
				<TextInput bind:value={passkeyName} />
			</label>
		{:else if action == 'recovery'}
			<span class="text-xs text-secondary font-normal">
				A new recovery code replaces the current one, which stops working.
			</span>
		{/if}
		{#if error}
			<Alert type="error" title="Failed" size="xs">{error}</Alert>
		{/if}
	</div>

	{#snippet actions()}
		{#if !recoveryCode}
			{#if action == 'setup'}
				<Button
					unifiedSize="sm"
					variant="accent"
					disabled={!passkeyName.trim()}
					loading={busy}
					onClick={setup}
				>
					Create passkey
				</Button>
			{:else if action == 'add_passkey' && identity}
				<Button
					unifiedSize="sm"
					variant="accent"
					disabled={!passkeyName.trim()}
					loading={busy}
					onClick={add}
				>
					Create passkey
				</Button>
			{:else if action == 'recovery' && identity}
				<Button unifiedSize="sm" variant="accent" loading={busy} onClick={recovery}>
					Create new code
				</Button>
			{:else if action == 'reset'}
				<Button unifiedSize="sm" variant="accent" destructive loading={busy} onClick={reset}>
					Reset keys
				</Button>
			{/if}
		{/if}
	{/snippet}
</Modal>
