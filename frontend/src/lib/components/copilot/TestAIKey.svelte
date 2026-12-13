<script lang="ts">
	import type { Snippet } from 'svelte'
	import type { AIProvider } from '$lib/gen'
	import Button from '../common/button/Button.svelte'
	import TextInput from '../text_input/TextInput.svelte'
	import InputError from '../InputError.svelte'
	import { AI_PROVIDERS, testKey } from './lib'
	import { summarizeProviderError } from './providerError'
	import { untrack } from 'svelte'

	interface Props {
		disabled?: boolean
		apiKey?: string | undefined
		workspace?: string | undefined
		resourcePath?: string | undefined
		/** An unsaved resource value to test as is, instead of a stored resource. */
		resourceValue?: Record<string, any> | undefined
		aiProvider: AIProvider
		model?: string | undefined
		/** The key or resource field the button tests, laid out on the same row so the
		 * result can sit under both. */
		children?: Snippet
	}

	let {
		disabled = false,
		apiKey = undefined,
		workspace = undefined,
		resourcePath = undefined,
		resourceValue = undefined,
		aiProvider,
		model = undefined,
		children
	}: Props = $props()

	let loading = $state(false)
	// For an unsaved resource, or without a model from the caller, the model is only a
	// guess: deployment-named providers (Azure, Bedrock, custom endpoints) reject a model
	// the account lacks, which would read as an invalid key, so the guess stays editable.
	let typedModel = $state(untrack(() => model ?? AI_PROVIDERS[aiProvider]?.defaultModels[0] ?? ''))
	let modelEditable = $derived(!!resourceValue || !model)
	let testedModel = $derived(modelEditable ? typedModel.trim() : model)

	// A result describes the values it was run on; once any of them changes it is hidden
	// rather than left under a key or resource it was never about.
	const testedValues = $derived(
		JSON.stringify([aiProvider, apiKey, workspace, resourcePath, resourceValue, testedModel])
	)
	let result = $state<{ for: string; ok: boolean; text: string } | undefined>(undefined)
	const shownResult = $derived(result?.for === testedValues ? result : undefined)

	async function runTest() {
		const testing = testedValues
		loading = true
		try {
			const abortController = new AbortController()
			setTimeout(() => {
				abortController.abort()
			}, 10000)

			await testKey({
				apiKey,
				workspace,
				resourcePath,
				resourceValue,
				messages: [
					{
						role: 'user',
						content: "this is a test, simply reply with 'ok'"
					}
				],
				abortController,
				aiProvider,
				model: testedModel
			})
			result = { for: testing, ok: true, text: `The key works: ${testedModel} answered.` }
		} catch (err) {
			const text =
				err?.message === 'Request was aborted.'
					? 'The key test got no answer within 10 s.'
					: `The key test failed. ${summarizeProviderError(err).text}`
			result = { for: testing, ok: false, text }
		} finally {
			loading = false
		}
	}
</script>

<div class="flex flex-col min-w-0">
	<div class="flex flex-row items-center gap-1">
		{@render children?.()}
		{#if modelEditable}
			<TextInput
				bind:value={typedModel}
				size="md"
				inputProps={{ placeholder: 'Model to test', 'aria-label': 'Model to test' }}
			/>
		{/if}
		<Button
			unifiedSize="md"
			variant="default"
			disabled={disabled || !testedModel}
			{loading}
			onClick={runTest}
			>Test key
		</Button>
	</div>
	{#if shownResult?.ok}
		<div class="text-secondary text-xs mt-1">{shownResult.text}</div>
	{:else}
		<InputError error={shownResult?.text} />
	{/if}
</div>
