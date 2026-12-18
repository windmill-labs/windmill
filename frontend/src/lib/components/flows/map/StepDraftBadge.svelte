<script lang="ts">
	import { Button } from '$lib/components/common'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { ExternalLink, Pencil, Trash2 } from 'lucide-svelte'
	import { sendUserToast } from '$lib/toast'
	import type { Item } from '$lib/utils'
	import { getLinkedDraftsContext, type LinkedDraftKind } from '../linkedDrafts.svelte'

	interface Props {
		kind: LinkedDraftKind
		path: string
	}

	let { kind, path }: Props = $props()

	const linkedDrafts = getLinkedDraftsContext()
	const label = $derived(kind === 'agent' ? 'agent' : 'script')

	let confirmOpen = $state(false)
	let discarding = $state(false)

	const items: Item[] = $derived([
		{
			sectionTitle: `Test runs use your draft of this ${label}`,
			displayName: 'Open draft',
			icon: ExternalLink,
			href: `${kind === 'agent' ? '/agents/edit/' : '/scripts/edit/'}${path}${
				linkedDrafts?.workspaceId ? `?workspace=${encodeURIComponent(linkedDrafts.workspaceId)}` : ''
			}`,
			hrefTarget: '_blank'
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
			variant="default"
			unifiedSize="2xs"
			wrapperClasses="bg-surface rounded-md"
			btnClasses="px-1.5 text-indigo-600 dark:text-indigo-400"
			title="Test runs use your draft of {path}"
		>
			<span class="flex flex-row items-center gap-1 text-2xs">
				<Pencil size={11} />
				Draft
			</span>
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
