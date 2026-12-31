<script lang="ts">
	import Button from '../common/button/Button.svelte'
	import { sendUserToast } from '$lib/toast'
	import {
		DEFAULT_AI_FIX_REQUEST,
		getUserCustomPrompts,
		setUserAiFixRequest,
		setUserCustomPrompts,
		userAiFixRequest
	} from '$lib/aiStore'
	import { get } from 'svelte/store'
	import CustomPromptField from './CustomPromptField.svelte'
	import SettingCard from '../instanceSettings/SettingCard.svelte'
	import { ExternalLink } from 'lucide-svelte'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'

	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)

	const storedPrompt = getUserCustomPrompts().global ?? ''
	let initialPrompt = $state(storedPrompt)
	let prompt = $state(storedPrompt)
	let initialFixRequest = $state(get(userAiFixRequest))
	let fixRequest = $state(get(userAiFixRequest))

	function savePrompt() {
		if (!setUserCustomPrompts({ global: prompt })) {
			sendUserToast('Could not save: your account is still loading', true)
			return
		}
		initialPrompt = prompt
		sendUserToast('Custom system prompt saved')
	}

	function saveFixRequest() {
		setUserAiFixRequest(fixRequest)
		fixRequest = fixRequest.trim()
		initialFixRequest = fixRequest
		sendUserToast('AI Fix request saved')
	}
</script>

{#snippet actions(changed: boolean, discard: () => void, save: () => void)}
	<div class="flex gap-2 shrink-0">
		{#if changed}
			<Button unifiedSize="sm" variant="default" onclick={discard}>Discard</Button>
		{/if}
		<Button unifiedSize="sm" variant="accent" disabled={!changed} onclick={save}>Save</Button>
	</div>
{/snippet}

<div class="mt-6 flex flex-col gap-4">
	<SettingCard label="Your custom system prompt">
		{#snippet headerAction()}
			{@render actions(prompt !== initialPrompt, () => (prompt = initialPrompt), savePrompt)}
		{/snippet}
		<p class="text-xs text-secondary">
			Customize AI behavior with a system prompt. It applies in addition to the {#if actingUser?.is_admin || actingUser?.is_super_admin}<a
					href="/workspace_settings?tab=ai"
					>workspace-level prompt <ExternalLink size={12} class="inline-block" /></a
				>{:else}workspace-level prompt{/if}. Stored locally in your browser.
		</p>
		<CustomPromptField bind:prompt />
	</SettingCard>

	<SettingCard label="AI Fix request">
		{#snippet headerAction()}
			{@render actions(
				fixRequest.trim() !== initialFixRequest,
				() => (fixRequest = initialFixRequest),
				saveFixRequest
			)}
		{/snippet}
		<p class="text-xs text-secondary">
			What the AI Fix button asks for after a failed run. It is sent as your own message, so it
			takes precedence over the system prompt above. Leave empty for the default.
		</p>
		<CustomPromptField
			bind:prompt={fixRequest}
			label="AI Fix request"
			placeholder={DEFAULT_AI_FIX_REQUEST}
			maxLength={2000}
			rows={2}
		/>
	</SettingCard>
</div>
