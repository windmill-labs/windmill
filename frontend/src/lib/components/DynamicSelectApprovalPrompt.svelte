<script lang="ts">
	import { resource } from 'runed'
	import { JobService } from '$lib/gen'
	import { workspaceStore } from '$lib/stores'
	import { type DynamicInput } from '$lib/utils'
	import { randomUUID } from '$lib/utils/uuid'
	import { Button } from './common'
	import HighlightCode from './HighlightCode.svelte'
	import {
		approvalEpoch,
		approvalKey as toApprovalKey,
		bumpApprovalEpoch,
		isPrompter,
		readApproval,
		registerPrompter
	} from './dynamicSelectApproval.svelte'

	interface Props {
		helperScript: DynamicInput.HelperScript | undefined
		workspace?: string
		/** Shown above a whole form: it takes the prompt from the inputs, which then point to it. */
		banner?: boolean
		/** Every input of the form is a dynamic select. */
		allOptions?: boolean
	}

	let { helperScript, workspace = undefined, banner = false, allOptions = false }: Props = $props()

	let deployed = $derived(helperScript?.source === 'deployed' ? helperScript : undefined)
	let helperWorkspace = $derived(workspace ?? $workspaceStore!)
	let key = $derived(
		deployed ? toApprovalKey(helperWorkspace, deployed.runnable_kind, deployed.path) : undefined
	)
	// Keyed on strings: a parent may build a new `helperScript` object on every update.
	const approval = resource(
		() =>
			[
				key,
				key ? approvalEpoch(key) : 0,
				helperWorkspace,
				deployed?.runnable_kind,
				deployed?.path
			] as const,
		async ([key, epoch, workspace, runnableKind, path]) =>
			key && runnableKind && path
				? readApproval(key, epoch, workspace, runnableKind, path)
				: undefined
	)
	const id = randomUUID()
	$effect(() => {
		if (key) return registerPrompter(key, id, banner)
	})
	let prompter = $derived(key ? isPrompter(key, id) : false)
	let pending = $derived(approval.current !== undefined && !approval.current.approved)

	let showCode = $state(false)
	let approving = $state(false)
	let approveError = $state<string | undefined>(undefined)
	async function approve() {
		const current = approval.current
		const k = key
		if (!deployed || !current || !k) return
		approving = true
		approveError = undefined
		try {
			await JobService.approveDynamicSelect({
				workspace: helperWorkspace,
				requestBody: {
					path: deployed.path,
					runnable_kind: deployed.runnable_kind,
					version: current.version
				}
			})
		} catch (e: any) {
			approveError = e?.body ?? String(e)
		} finally {
			approving = false
			bumpApprovalEpoch(k)
		}
	}
</script>

{#if pending && approval.current && prompter}
	<div
		class={banner
			? 'flex flex-col gap-2 rounded-md border border-light bg-surface-secondary p-3 mb-4'
			: 'flex flex-col gap-1.5 mt-1'}
	>
		<span class={banner ? 'text-xs text-primary' : 'text-2xs text-secondary'}>
			{allOptions ? 'The' : 'Some'} options of this form come from code by {approval.current.author},
			which runs as you. Approve this version to load them; you won't be asked again until it
			changes.
		</span>
		<div class="flex items-center gap-2">
			<Button
				variant="accent"
				unifiedSize={banner ? 'md' : 'sm'}
				loading={approving}
				onclick={approve}
			>
				Approve and load
			</Button>
			<Button
				variant="subtle"
				unifiedSize={banner ? 'md' : 'sm'}
				onclick={() => (showCode = !showCode)}
			>
				{showCode ? 'Hide code' : 'View code'}
			</Button>
		</div>
		{#if showCode}
			<div class="max-h-80 overflow-auto rounded-md border border-light bg-surface">
				<HighlightCode
					language={approval.current.language}
					code={approval.current.code}
					className="p-2"
				/>
			</div>
		{/if}
		{#if approveError}
			<div class="text-red-400 text-2xs">{approveError}</div>
		{/if}
	</div>
{:else if pending && !banner}
	<span class="text-2xs text-secondary mt-1">Loads once approved above.</span>
{:else if approval.error && prompter}
	<div class="text-red-400 text-2xs">{approval.error.message}</div>
{/if}
