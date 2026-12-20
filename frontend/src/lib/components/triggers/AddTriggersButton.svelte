<script lang="ts">
	// Aliased to the desaturated map: every mark below is a dropdown row sitting beside
	// lucide glyphs, where a coloured brand mark reads as a different kind of thing.
	import {
		triggerIconMapMono as triggerIconMap,
		triggerKindLabels,
		type TriggerType
	} from './utils'
	import type { Item } from '$lib/utils'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import SchedulePollIcon from '$lib/components/icons/SchedulePollIcon.svelte'
	import type { Placement } from '@floating-ui/core'
	import { isCloudHosted } from '$lib/cloud'
	import { CloudOff } from 'lucide-svelte'
	import { isServiceAvailable } from './native/utils'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useScheduleLock, useTriggerLock } from '$lib/operatorWriteRights'

	const operatingWorkspace = useOperatingWorkspace()
	const scheduleLock = useScheduleLock()
	const triggerLock = useTriggerLock()

	interface Props {
		setDropdownWidthToButtonWidth?: boolean
		children?: import('svelte').Snippet
		triggerScriptPicker?: import('svelte').Snippet | undefined
		class?: string
		placement?: Placement
		isEditor?: boolean
		showSchedule?: boolean
		onAddDraftTrigger?: (type: TriggerType) => void
		onAddScheduledPoll?: () => void
		onClose?: () => void
	}

	let {
		setDropdownWidthToButtonWidth = false,
		children,
		class: className,
		placement = 'bottom-start',
		isEditor = false,
		showSchedule = true,
		onAddDraftTrigger,
		onAddScheduledPoll,
		onClose
	}: Props = $props()

	let dropdown = $state<DropdownV2>()

	const cloudHosted = isCloudHosted()
	let nextcloudAvailable = $state(false)
	let googleAvailable = $state(false)
	let githubAvailable = $state(false)

	async function setNextcloudState() {
		nextcloudAvailable = await isServiceAvailable('nextcloud', $operatingWorkspace!)
	}

	async function setGoogleState() {
		googleAvailable = await isServiceAvailable('google', $operatingWorkspace!)
	}

	async function setGithubState() {
		githubAvailable = await isServiceAvailable('github', $operatingWorkspace!)
	}

	setNextcloudState()
	setGoogleState()
	setGithubState()

	type Entry = Item & { group: string; hidden?: boolean; schedule?: boolean }

	const entries: Entry[] = $derived(
		[
			{
				group: 'Scheduled',
				displayName: triggerKindLabels.schedule,
				description: 'Run it at set times',
				hidden: !showSchedule,
				schedule: true,
				action: () => onAddDraftTrigger?.('schedule'),
				icon: triggerIconMap.schedule
			},
			{
				group: 'Scheduled',
				displayName: triggerKindLabels.poll,
				description: 'Check a service for new items',
				schedule: true,
				action: () => {
					onAddDraftTrigger?.('poll')
					onAddScheduledPoll?.()
				},
				icon: SchedulePollIcon,
				hidden: !isEditor
			},
			{
				group: 'HTTP and email',
				displayName: triggerKindLabels.http,
				description: 'Your own URL, method and authentication',
				action: () => onAddDraftTrigger?.('http'),
				icon: triggerIconMap.http
			},
			{
				group: 'HTTP and email',
				displayName: triggerKindLabels.email,
				description: 'An email address you choose',
				action: () => onAddDraftTrigger?.('email'),
				icon: triggerIconMap.email,
				extra: cloudHosted ? extra : undefined
			},
			{
				group: 'Queues and streams',
				displayName: 'WebSocket',
				action: () => onAddDraftTrigger?.('websocket'),
				icon: triggerIconMap.websocket,
				extra: cloudHosted ? extra : undefined
			},
			...(['postgres', 'kafka', 'nats', 'mqtt', 'amqp', 'sqs', 'gcp', 'azure'] as const).map(
				(type) => ({
					group: 'Queues and streams',
					displayName: triggerKindLabels[type],
					action: () => onAddDraftTrigger?.(type),
					icon: triggerIconMap[type],
					extra: cloudHosted ? extra : undefined
				})
			),
			{
				group: 'Apps',
				displayName: triggerKindLabels.nextcloud,
				action: () => onAddDraftTrigger?.('nextcloud'),
				icon: triggerIconMap.nextcloud,
				hidden: !nextcloudAvailable
			},
			{
				group: 'Apps',
				displayName: triggerKindLabels.google,
				action: () => onAddDraftTrigger?.('google'),
				icon: triggerIconMap.google,
				hidden: !googleAvailable
			},
			{
				group: 'Apps',
				displayName: triggerKindLabels.github,
				action: () => onAddDraftTrigger?.('github'),
				icon: triggerIconMap.github,
				hidden: !githubAvailable
			}
		].filter((item: Entry) => !item.hidden && !(item.schedule ? $scheduleLock : $triggerLock))
	)

	// A section is titled on its first row left once the locked and unavailable kinds are gone.
	const addTriggerItems: Item[] = $derived(
		entries.map(({ group, hidden: _, schedule: __, ...item }, i) => ({
			...item,
			sectionTitle: group !== entries[i - 1]?.group ? group : undefined,
			separatorTop: i > 0 && group !== entries[i - 1]?.group
		}))
	)

	let triggersButtonWidth = $state(0)

	export function close() {
		dropdown?.close()
	}
</script>

{#snippet extra()}
	<p
		class="text-xs text-yellow-700 dark:text-yellow-100/90 bg-yellow-50 dark:bg-yellow-900/40 rounded-md p-1 px-2 -my-1"
		title="Disabled in multi-tenant cloud"
	>
		<CloudOff size={14} />
	</p>
{/snippet}

{#if addTriggerItems.length}
	<DropdownV2
		enableFlyTransition
		bind:this={dropdown}
		items={addTriggerItems}
		{placement}
		class={className}
		customWidth={setDropdownWidthToButtonWidth ? triggersButtonWidth : undefined}
		usePointerDownOutside
		on:close={() => onClose?.()}
	>
		{#snippet buttonReplacement()}
			<div class={className} bind:clientWidth={triggersButtonWidth}>
				{@render children?.()}
			</div>
		{/snippet}
	</DropdownV2>
{/if}
