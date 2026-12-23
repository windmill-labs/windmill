<script lang="ts">
	import { Badge, Button } from '$lib/components/common'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { ExternalLink, Pencil, Trash2 } from 'lucide-svelte'
	import { openAgentEditor } from '../agentEditorStore.svelte'
	import { getContext } from 'svelte'
	import { get } from 'svelte/store'
	import type { FlowEditorContext } from '../types'
	import { ResourceService, ScriptService } from '$lib/gen'
	import { sendUserToast } from '$lib/toast'
	import type { Item } from '$lib/utils'
	import { getLinkedDraftsContext, type LinkedDraftKind } from '../linkedDrafts.svelte'

	interface Props {
		kind: LinkedDraftKind
		path: string
		/** The step, for the agent editor to re-resolve its tool nodes once the agent deploys. */
		moduleId?: string
		/** Drawn as a tab on top of a step card, as its warning icon is. */
		tab?: boolean
	}

	let { kind, path, moduleId, tab = false }: Props = $props()

	const flowEditorContext = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const pathStore = flowEditorContext?.pathStore
	const scriptEditorDrawer = flowEditorContext?.scriptEditorDrawer

	const linkedDrafts = getLinkedDraftsContext()
	const label = $derived(kind === 'agent' ? 'agent' : 'script')
	const scriptDrawer = $derived(scriptEditorDrawer ? $scriptEditorDrawer : undefined)
	let confirmOpen = $state(false)
	let discarding = $state(false)
	let neverDeployed = $state(false)

	const items: Item[] = $derived([
		{
			sectionTitle: 'Test runs use your draft',
			displayName: 'Open draft',
			icon: kind === 'agent' || scriptDrawer ? Pencil : ExternalLink,
			// In place, in the editors this flow editor holds. A host that renders no script drawer opens
			// the full editor instead.
			...(kind === 'agent'
				? {
						action: () =>
							openAgentEditor({
								path,
								workspace: linkedDrafts?.workspaceId,
								// The flow editor opens only an agent editor that names its flow.
								host: pathStore && moduleId ? { flowPath: get(pathStore), moduleId } : undefined
							})
					}
				: scriptDrawer
					? { action: () => void scriptDrawer.openDrawer(path) }
					: {
							href: `/scripts/edit/${path}${
								linkedDrafts?.workspaceId
									? `?workspace=${encodeURIComponent(linkedDrafts.workspaceId)}`
									: ''
							}`,
							hrefTarget: '_blank'
						})
		},
		{
			displayName: 'Discard draft',
			icon: Trash2,
			type: 'delete',
			action: () => void askDiscard()
		}
	])

	async function askDiscard() {
		const at = { workspace: linkedDrafts?.workspaceId ?? '', path, getDraft: true }
		// A failed lookup leaves the general warning, which is true of any draft.
		const item = await (
			kind === 'agent' ? ResourceService.getResource(at) : ScriptService.getScriptByPath(at)
		).catch(() => undefined)
		neverDeployed = item?.no_deployed === true
		confirmOpen = true
	}

	async function discard() {
		// Discarding drops the badge, and an unmounted component's props read as undefined.
		const target = { kind, path }
		discarding = true
		try {
			await linkedDrafts?.discard(target.kind, target.path)
			sendUserToast(`Discarded your draft of ${target.path}`)
		} catch (e: any) {
			sendUserToast(`Could not discard the draft: ${e.body ?? e.message}`, true)
		} finally {
			discarding = false
			confirmOpen = false
		}
	}
</script>

<DropdownV2 {items} placement="bottom-end" usePointerDownOutside fixedHeight={false}>
	{#snippet buttonReplacement()}
		<Button
			nonCaptureEvent
			variant="subtle"
			unifiedSize="2xs"
			btnClasses="p-0 h-auto hover:bg-transparent"
			aria-label="Test runs use your draft of {path}"
		>
			<!-- The home listing's draft pill, with its compact variant's pencil: the draft is always the caller's own. -->
			<Badge small color="indigo" class={tab ? 'gap-0.5 rounded-b-none' : 'gap-0.5'}>
				<Pencil size={10} />
				Draft
			</Badge>
		</Button>
	{/snippet}
</DropdownV2>

<ConfirmationModal
	open={confirmOpen}
	alwaysPortal
	title="Discard your draft of {path}?"
	confirmationText="Discard"
	loading={discarding}
	onConfirmed={() => void discard()}
	onCanceled={() => (confirmOpen = false)}
>
	<p class="text-sm">
		{#if neverDeployed}
			This {label} was never deployed, so discarding your draft deletes it. Steps that use it will fail.
		{:else}
			Your draft changes to this {label} are lost, and test runs of this flow use its deployed version
			again.
		{/if}
	</p>
</ConfirmationModal>
