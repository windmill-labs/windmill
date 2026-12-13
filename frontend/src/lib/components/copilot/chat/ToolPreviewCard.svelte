<script lang="ts">
	import { Eye, Pen } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import ItemIcon from '$lib/components/common/table/ItemIcon.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { workspaceItemRegistry } from './workspaceItems.svelte'
	import type { IconType } from '$lib/utils'
	import { runToolDisplayAction } from './createdResourceActions.svelte'
	import { openItemPreviewAction, type PreviewCardKind } from './shared'
	import { isNewTabClick } from '$lib/navigation'

	interface Props {
		card: { kind: PreviewCardKind | 'agent'; path: string }
		/** Opens something other than the item's own preview — the run card opens the call
		 * it owns, which is a form before it is a run. */
		onOpen?: () => void
		title?: string
		/** The kind icon says what the chip opens. A card that already names its own runnable
		 * in the row above has said it, and repeating it there reads as a second subject. */
		kindIcon?: boolean
		/** Which side of the item the chip opens, shown as the same pen/eye the preview
		 * tabs use. Defaults to the editor: a card sits on a write-tool result, and the
		 * draft it just wrote is what the reader is being offered. */
		mode?: 'edit' | 'view'
		/** The page the chip opens, when it is one: middle and ⌘/Ctrl-click then open it in a new
		 * tab, while a plain click still opens it where `onOpen` puts it. */
		href?: string
	}

	let { card, onOpen, title, kindIcon = true, mode = 'edit', href }: Props = $props()

	const kindLabel = $derived(card.kind === 'raw_app' ? 'app' : card.kind)
	const operatingWorkspace = useOperatingWorkspace()
	// The deployed app's icon, once the chat has loaded the workspace's items.
	const appIcon = $derived(
		card.kind === 'raw_app' && $operatingWorkspace
			? workspaceItemRegistry.resolve($operatingWorkspace, card.path)?.icon
			: undefined
	)

	let opening = $state(false)
	async function open() {
		if (opening) return
		if (onOpen) {
			onOpen()
			return
		}
		opening = true
		try {
			// An agent is not a live editor the panel hosts: its editor opens as a page tab.
			await runToolDisplayAction(
				card.kind === 'agent'
					? {
							id: `open-agent:${card.path}`,
							type: 'open_created_resource',
							label: 'Open agent',
							resource: 'agent',
							path: card.path
						}
					: openItemPreviewAction(card.kind, card.path, mode)
			)
		} finally {
			opening = false
		}
	}
</script>

<Button
	variant="default"
	unifiedSize="2xs"
	disabled={opening}
	title={title ??
		(mode === 'view'
			? `Open the deployed ${kindLabel}: ${card.path}`
			: `Open ${kindLabel} preview: ${card.path}`)}
	{href}
	onClick={(e) => {
		if (href) {
			if (e instanceof MouseEvent && isNewTabClick(e)) return
			e?.preventDefault()
		}
		open()
	}}
	startIcon={kindIcon
		? {
				icon: ItemIcon as unknown as IconType,
				props: {
					kind: card.kind,
					path: card.path,
					icon: appIcon,
					workspace: $operatingWorkspace,
					size: 12
				}
			}
		: undefined}
	endIcon={{ icon: mode === 'view' ? Eye : Pen }}
	wrapperClasses="shrink-0"
>
	<!-- The chip renders inside the tool row's font-mono scope; the label is UI text.
	     (font-main, not font-sans — this Tailwind config only defines main/mono.) -->
	<span class="font-main">Preview</span>
</Button>
