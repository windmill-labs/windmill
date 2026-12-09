<script lang="ts">
	import {
		AI_USER_DISABLED_SETTING_NAME,
		aiUserDisabled,
		codeCompletionSessionEnabled,
		metadataCompletionEnabled,
		stepInputCompletionEnabled
	} from '$lib/stores'
	import { getLocalSetting, storeLocalSetting } from '$lib/utils'
	import Toggle from '../Toggle.svelte'
	import type { Writable } from 'svelte/store'
	import UserAIPromptsSettings from './UserAIPromptsSettings.svelte'
	import Label from '../Label.svelte'
	import TextInput from '../text_input/TextInput.svelte'
	import { DEFAULT_AI_FIX_REQUEST, setUserAiFixRequest, userAiFixRequest } from '$lib/aiStore'

	$effect(() => {
		loadSettings()
	})

	function loadSettings() {
		$aiUserDisabled = (getLocalSetting(AI_USER_DISABLED_SETTING_NAME) ?? 'false') == 'true'
		$codeCompletionSessionEnabled =
			(getLocalSetting('codeCompletionSessionEnabled') ?? 'true') == 'true'
		$metadataCompletionEnabled = (getLocalSetting('metadataCompletionEnabled') ?? 'true') == 'true'
		$stepInputCompletionEnabled =
			(getLocalSetting('stepInputCompletionEnabled') ?? 'true') == 'true'
	}

	function updateSetting(store: Writable<boolean>, value: boolean, setting: string) {
		store.set(value)
		storeLocalSetting(setting, value.toString())
	}

	// The toggle reads as enablement; the stored flag is the inverse (opt-out).
	function updateAiEnabled(enabled: boolean) {
		$aiUserDisabled = !enabled
		storeLocalSetting(AI_USER_DISABLED_SETTING_NAME, (!enabled).toString())
	}
</script>

<div>
	<div class="flex flex-col gap-4">
		<Toggle
			on:change={(e) => {
				updateAiEnabled(e.detail)
			}}
			checked={!$aiUserDisabled}
			options={{
				right: 'Windmill AI',
				rightTooltip:
					'Enable Windmill AI for your account on this device. Turning this off hides the AI chat, code completion, metadata completion and flow step input completion.'
			}}
		/>

		<div class="flex flex-col gap-4 pl-2 border-l border-border-light">
			<Toggle
				disabled={$aiUserDisabled}
				on:change={(e) => {
					updateSetting(codeCompletionSessionEnabled, e.detail, 'codeCompletionSessionEnabled')
				}}
				checked={$codeCompletionSessionEnabled}
				options={{
					right: 'Code completion',
					rightTooltip: 'AI completion in the code editors'
				}}
			/>

			<Toggle
				disabled={$aiUserDisabled}
				on:change={(e) => {
					updateSetting(metadataCompletionEnabled, e.detail, 'metadataCompletionEnabled')
				}}
				checked={$metadataCompletionEnabled}
				options={{
					right: 'Metadata completion',
					rightTooltip: 'AI completion for summaries and descriptions'
				}}
			/>
			<Toggle
				disabled={$aiUserDisabled}
				on:change={(e) => {
					updateSetting(stepInputCompletionEnabled, e.detail, 'stepInputCompletionEnabled')
				}}
				checked={$stepInputCompletionEnabled}
				options={{
					right: 'Flow step input completion',
					rightTooltip: 'AI completion for flow step inputs'
				}}
			/>
		</div>
	</div>

	<UserAIPromptsSettings />

	<div class="mt-4">
		<Label label="AI Fix request" for="ai-fix-request">
			<div class="flex flex-col gap-2">
				<p class="text-xs text-secondary">
					What the AI Fix button asks for after a failed test run. It is sent as your own message,
					so it takes precedence over your system prompts. Leave empty for the default. Stored
					locally in your browser.
				</p>
				<TextInput
					value={$userAiFixRequest}
					underlyingInputEl="textarea"
					inputProps={{
						id: 'ai-fix-request',
						placeholder: DEFAULT_AI_FIX_REQUEST,
						rows: 2,
						maxlength: 2000,
						onchange: (e) => setUserAiFixRequest(e.currentTarget.value)
					}}
					class="min-h-12 resize-y"
					size="sm"
				/>
			</div>
		</Label>
	</div>
</div>
