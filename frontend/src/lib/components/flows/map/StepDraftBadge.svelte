<script lang="ts">
	import { Badge, Button } from '$lib/components/common'
	import { userColorClass, userInitials } from '$lib/components/userInitials'
	import { userStore } from '$lib/stores'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { Pencil, Trash2 } from 'lucide-svelte'
	import { getContext } from 'svelte'
	import type { FlowEditorContext } from '../types'
	import { openAgentEditor } from '../agentEditorStore.svelte'
	import { sendUserToast } from '$lib/toast'
	import type { Item } from '$lib/utils'
	import { getLinkedDraftsContext, type LinkedDraftKind } from '../linkedDrafts.svelte'

	interface Props {
		kind: LinkedDraftKind
		path: string
		/** Drawn as a tab on top of a step card, as its warning icon is. */
		tab?: boolean
	}

	let { kind, path, tab = false }: Props = $props()

	const linkedDrafts = getLinkedDraftsContext()
	const label = $derived(kind === 'agent' ? 'agent' : 'script')
	const scriptEditorDrawer = getContext<FlowEditorContext | undefined>('FlowEditorContext')
		?.scriptEditorDrawer
	const openInPlace = $derived.by(() => {
		if (kind === 'agent') {
			return () => openAgentEditor({ path, workspace: linkedDrafts?.workspaceId })
		}
		const drawer = scriptEditorDrawer ? $scriptEditorDrawer : undefined
		return drawer ? () => void drawer.openDrawer(undefined, () => {}, path) : undefined
	})

	let confirmOpen = $state(false)
	let discarding = $state(false)

	const items: Item[] = $derived([
		{
			sectionTitle: `Test runs use your draft of this ${label}`,
			displayName: 'Open draft',
			icon: Pencil,
			// In place, in the editors this flow editor holds: the drawer starts from the draft and its
			// Save deploys it. A host that renders neither opens the full editor instead.
			...(openInPlace
				? { action: openInPlace }
				: {
						href: `${kind === 'agent' ? '/agents/edit/' : '/scripts/edit/'}${path}${
							linkedDrafts?.workspaceId
								? `?workspace=${encodeURIComponent(linkedDrafts.workspaceId)}`
								: ''
						}`,
						hrefTarget: '_blank'
					})
		},
		{
			displayName: 'Discard draft',
			description: 'Test runs use the deployed version again',
			icon: Trash2,
			type: 'delete',
			action: () => (confirmOpen = true)
		}
	])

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
			title="Test runs use your draft of {path}"
		>
			<!-- The same pill as the home listing's draft badge, with the caller's own circle. -->
			<Badge small color="indigo" class={tab ? 'gap-0.5 rounded-b-none' : 'gap-0.5'}>
				<span
					class="inline-flex h-3 w-3 items-center justify-center rounded-full text-[8px] font-semibold text-white ring-1 ring-indigo-100 dark:ring-indigo-700/40 {userColorClass(
						$userStore?.username
					)}"
				>
					{userInitials($userStore?.username)}
				</span>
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
		Your unsaved changes to this {label} are lost, and test runs of this flow use its deployed version
		again.
	</p>
</ConfirmationModal>
