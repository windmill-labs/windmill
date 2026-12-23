<script lang="ts">
	import ConfirmationModal from './ConfirmationModal.svelte'
	import { createEventDispatcher, untrack, type Snippet } from 'svelte'
	import type { Trigger } from '$lib/components/triggers/utils'
	import DataTable from '$lib/components/table/DataTable.svelte'
	import { twMerge } from 'tailwind-merge'
	import TriggerLabel from '$lib/components/triggers/TriggerLabel.svelte'
	import { triggerIconMap } from '$lib/components/triggers/utils'
	import { AlertTriangle, Bot, Code2, ExternalLink, Star } from 'lucide-svelte'
	import ToggleButtonGroup from '../toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '../toggleButton-v2/ToggleButton.svelte'
	import Badge from '../badge/Badge.svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import type { LinkedAgentDraft } from '$lib/components/flows/linkedAgentDrafts'
	import type { LinkedScriptDraft } from '$lib/components/flows/linkedDrafts.svelte'
	import {
		useOperatingUser,
		useOperatingWorkspaceHref
	} from '$lib/components/operatingWorkspace.svelte'

	const operatingUser = useOperatingUser()
	const operatingHref = useOperatingWorkspaceHref()
	const actingUser = $derived(operatingUser.current)

	interface Props {
		open?: boolean
		draftTriggers?: Trigger[]
		/** Saved agents this flow links to that have an unsaved draft. Scripts pass none: only a
		 *  flow step can link an agent. */
		draftAgents?: LinkedAgentDraft[]
		/** Whether this user may write each listed agent's resource, keyed by path. */
		agentCanWrite?: Record<string, boolean>
		/** Why an agent cannot be deployed, keyed by path, from the same rule the agent editor's own
		 *  Deploy button follows — so this dialog cannot offer a write that would be rejected. Decided
		 *  by the caller: this is a generic dialog the script editor mounts too, and agent validation
		 *  has no business in its bundle. */
		agentRefusal?: Record<string, string | undefined>
		/** Workspace scripts this flow runs that the user has a draft of. */
		draftScripts?: LinkedScriptDraft[]
		/** Whether this user may write each listed script, keyed by path. */
		scriptCanWrite?: Record<string, boolean>
		/** Why a script cannot be deployed, keyed by path. */
		scriptRefusal?: Record<string, string | undefined>
		isFlow?: boolean
	}

	type LinkedDraft = {
		path: string
		noDeployed: boolean
		stale?: boolean
		renamedTo?: string
		usedElsewhere?: string[]
		toolOf?: { path: string }[]
	}
	type Permission = { state: 'deploy' | 'read-only' | 'invalid-config'; reason?: string }

	let {
		open = $bindable(false),
		draftTriggers = [],
		draftAgents = [],
		agentCanWrite = {},
		agentRefusal = {},
		draftScripts = [],
		scriptCanWrite = {},
		scriptRefusal = {},
		isFlow = false
	}: Props = $props()

	let selectedTriggers: Trigger[] = $state(untrack(() => draftTriggers))
	let selectedAgents: LinkedAgentDraft[] = $state([])
	let selectedScripts: LinkedScriptDraft[] = $state([])

	const dispatch = createEventDispatcher<{
		canceled: void
		confirmed: {
			selectedTriggers: Trigger[]
			selectedAgents: LinkedAgentDraft[]
			selectedScripts: LinkedScriptDraft[]
		}
	}>()

	function toggleTrigger(trigger: Trigger, selected: 'discard' | 'deploy') {
		if (selected === 'discard') {
			if (trigger.isDraft) {
				selectedTriggers = selectedTriggers.filter((t) => !t.isDraft || t.id !== trigger.id)
			} else {
				selectedTriggers = selectedTriggers.filter(
					(t) => t.isDraft || t.type !== trigger.type || t.path !== trigger.path
				)
			}
		} else if (!isSelected(selectedTriggers, trigger)) {
			selectedTriggers = [...selectedTriggers, trigger]
		}
	}

	function isSelected(triggers: Trigger[], trigger: Trigger): boolean {
		if (trigger.isDraft) {
			return triggers.some((t) => t.id === trigger.id)
		} else {
			return triggers.some((t) => t.path === trigger.path && t.type === trigger.type)
		}
	}

	function toggled<T extends LinkedDraft>(selected: T[], draft: T, deploy: boolean): T[] {
		const others = selected.filter((d) => d.path !== draft.path)
		return deploy ? [...others, draft] : others
	}

	function checkSavePermissions(trigger: Trigger) {
		// Creating http trigger is forbidden for non-admin users
		const adminOnly =
			trigger.type === 'http' &&
			!actingUser?.is_admin &&
			!actingUser?.is_super_admin &&
			trigger.isDraft

		const invalidConfig = !trigger.draftConfig?.canSave

		return invalidConfig ? 'invalid-config' : adminOnly ? 'admin-only' : 'deploy'
	}

	function permissionOf(canWrite: boolean | undefined, refusal: string | undefined): Permission {
		if (canWrite === false) return { state: 'read-only' }
		return refusal ? { state: 'invalid-config', reason: refusal } : { state: 'deploy' }
	}

	const agentPermission = (a: LinkedAgentDraft) =>
		permissionOf(agentCanWrite[a.path], agentRefusal[a.path])
	const scriptPermission = (s: LinkedScriptDraft) =>
		permissionOf(scriptCanWrite[s.path], scriptRefusal[s.path])

	/** Whether the flow, once deployed, runs this script: one that only an agent's draft brings in
	 *  is left out with that draft. */
	const scriptUsed = (s: LinkedScriptDraft) =>
		s.viaAgents.length === 0 || selectedAgents.some((a) => s.viaAgents.includes(a.path))

	// A script never deployed is not a choice of its own: what uses it cannot run without it.
	const scriptsToDeploy = $derived(
		draftScripts.filter((s) =>
			s.noDeployed
				? scriptPermission(s).state === 'deploy' && scriptUsed(s)
				: selectedScripts.some((d) => d.path === s.path)
		)
	)

	$effect(() => {
		if (!open) return
		selectedTriggers = [...draftTriggers].filter((t) => checkSavePermissions(t) === 'deploy')
		selectedAgents = draftAgents.filter((a) => agentPermission(a).state === 'deploy')
		// A rename that breaks something else is not a default.
		selectedScripts = draftScripts.filter(
			(s) => scriptPermission(s).state === 'deploy' && s.usedElsewhere.length === 0
		)
	})

	const runnable = $derived(isFlow ? 'flow' : 'script')

	// Named after what is actually listed, so the title is not a second, vaguer copy of the section
	// headings below it. "Unsaved changes detected" is taken by the leave-the-page guard, which means
	// the opposite of this dialog: there, unlisted work is about to be lost.
	const title = $derived.by(() => {
		const kinds = [
			draftTriggers.length > 0 && 'triggers',
			draftScripts.length > 0 && 'scripts',
			draftAgents.length > 0 && 'agents'
		].filter((k) => k !== false)
		const last = kinds.pop() ?? 'triggers'
		return `Draft ${kinds.length > 0 ? `${kinds.join(', ')} and ${last}` : last} detected`
	})
</script>

{#snippet hint(trigger: Snippet, text: Snippet)}
	<!-- Above this dialog, which is over a popover's own layer. -->
	<Popover openOnHover debounceDelay={50} contentClasses="z-[10000]" {trigger}>
		{#snippet content()}
			<div class="text-xs p-3 max-w-xs text-left text-primary">{@render text()}</div>
		{/snippet}
	</Popover>
{/snippet}

{#snippet outdatedIcon()}
	<AlertTriangle size={14} class="text-orange-500" />
{/snippet}

{#snippet outdatedText()}
	Started from an older deployed version. A newer version was deployed after this draft began.
	Review the latest deploy before deploying.
{/snippet}

{#snippet linkedDrafts<T extends LinkedDraft>({
	kind,
	intro,
	drafts,
	permission,
	isUsed,
	usedBy,
	isSelected,
	toggle
}: {
	kind: 'script' | 'agent'
	intro: string
	drafts: T[]
	permission: (draft: T) => Permission
	/** Whether what gets deployed uses it. */
	isUsed: (draft: T) => boolean
	/** Named under a draft that is deployed or kept along with another one. */
	usedBy?: (draft: T) => string[]
	isSelected: (draft: T) => boolean
	toggle: (draft: T, deploy: boolean) => void
})}
	{@const Icon = kind === 'script' ? Code2 : Bot}
	<div class="flex flex-col gap-2">
		<div class="text-secondary text-xs">
			{intro}
		</div>

		<div class={drafts.length > 5 ? 'h-72' : ''}>
			<DataTable size="sm" tableFixed={true}>
				<thead>
					<tr class="bg-surface-secondary text-secondary text-2xs">
						<th class="text-left font-normal py-2 px-4"
							>{kind === 'script' ? 'Scripts' : 'Agents'} to deploy</th
						>
						<!-- Wider than the trigger table's: "Keep as draft" does not fit its w-32. -->
						<th class="w-48 text-center py-2 px-1 justify-center"> </th>
					</tr>
				</thead>
				<tbody>
					{#each drafts as draft (draft.path)}
						{@const allowed = permission(draft)}
						{@const selected = isSelected(draft)}
						<tr
							class={twMerge(
								'transition-colors border-t border-border-light',
								allowed.state === 'deploy' ? 'hover:bg-surface-hover ' : ''
							)}
						>
							<!-- No fixed height, unlike the trigger table's `h-12` row: a never-deployed one
								     carries a second line of warning under the path, so the row grows with it. -->
							<td class="py-2 px-4">
								<div class="flex flex-row items-center gap-2">
									<Icon
										size={14}
										class={twMerge('shrink-0', selected ? 'text-accent' : 'text-hint')}
									/>
									<div class="flex grow min-w-0 flex-col text-left">
										<div class="flex items-center gap-2 min-w-0">
											<!-- Dimmed rather than struck through: keeping a draft destroys nothing, so the
												     trigger table's deletion styling would say the wrong thing. -->
											<span
												class={twMerge(
													'break-all text-2xs font-mono',
													selected ? 'text-emphasis' : 'text-hint'
												)}
											>
												{draft.path}
											</span>
											{#if draft.noDeployed}
												{#snippet draftOnly()}<Badge small color="indigo">Draft only</Badge
													>{/snippet}
												{#if usedBy?.(draft).length}
													{#snippet toolOf()}
														Tool of <span class="font-mono text-2xs break-all"
															>{usedBy(draft).join(', ')}</span
														>. It is deployed or kept as a draft along with it.
													{/snippet}
													{@render hint(draftOnly, toolOf)}
												{:else}
													{@render draftOnly()}
												{/if}
											{/if}
											{#if draft.renamedTo && allowed.state === 'deploy'}
												{#snippet renamed()}
													<Badge small color={draft.usedElsewhere?.length ? 'orange' : 'gray'}>
														Renamed
													</Badge>
												{/snippet}
												{#snippet renamedText()}
													Deploying moves the script to
													<span class="font-mono text-2xs break-all">{draft.renamedTo}</span>
													and updates the steps of this flow{#if draft.toolOf?.length}, and the
														tools of
														<span class="font-mono text-2xs break-all"
															>{draft.toolOf.map((a) => a.path).join(', ')}</span
														>{/if}.
													{#if !draft.noDeployed}
														Calls to the old path from outside Windmill will fail.
													{/if}
													{#if draft.usedElsewhere?.length}
														<div class="mt-2"
															>These also use it and will break until you update them:</div
														>
														<ul class="mt-1 text-2xs break-all">
															{#each draft.usedElsewhere.slice(0, 5) as user (user)}
																<li class="font-mono">{user}</li>
															{/each}
															{#if draft.usedElsewhere.length > 5}
																<li>and {draft.usedElsewhere.length - 5} more</li>
															{/if}
														</ul>
													{/if}
												{/snippet}
												{@render hint(renamed, renamedText)}
											{/if}
											{#if allowed.state !== 'deploy'}
												{#snippet blocked()}
													<Badge small>
														{allowed.state === 'read-only'
															? 'No write access'
															: kind === 'script'
																? 'Renamed'
																: 'Invalid config'}
													</Badge>
												{/snippet}
												{#snippet blockedText()}
													<div class="flex flex-col gap-2">
														<div>
															{#if allowed.state === 'read-only'}
																You cannot edit this {kind}. The flow will run the deployed version,
																not your draft. Ask someone with write access to make the change.
															{:else}
																{allowed.reason}
															{/if}
														</div>
														<a
															class="inline-flex items-center gap-1 text-accent"
															target="_blank"
															href={operatingHref(
																`/${kind === 'script' ? 'scripts' : 'agents'}/edit/${draft.path}`
															)}
														>
															Open {kind}
															<ExternalLink size={12} />
														</a>
													</div>
												{/snippet}
												{@render hint(blocked, blockedText)}
											{/if}
											{#if draft.stale}
												{@render hint(outdatedIcon, outdatedText)}
											{/if}
										</div>
										{#if draft.noDeployed && !selected && isUsed(draft)}
											<span class="text-2xs text-red-500 whitespace-normal">
												Never deployed, so any step or agent that uses it will fail.
											</span>
										{/if}
									</div>
								</div>
							</td>

							<!-- Right-aligned, unlike the trigger column: this one is `w-48` to fit "Keep as
								     draft", so left-aligned content would float in the slack instead of lining up
								     with the trigger rows above it. -->
							<td class="text-right py-1 pr-2">
								{#if allowed.state === 'deploy' && draft.noDeployed}
									<!-- No choice: what uses it would name a path that does not resolve. -->
									<span class="text-2xs text-secondary pr-2">
										{selected ? 'Will deploy' : 'Kept as draft'}
									</span>
								{:else if allowed.state === 'deploy'}
									<div class="flex justify-end">
										<ToggleButtonGroup
											class="w-fit h-fit"
											selected={selected ? 'deploy' : 'discard'}
											on:selected={(e) => toggle(draft, e.detail === 'deploy')}
										>
											{#snippet children({ item })}
												<ToggleButton
													label="Keep as draft"
													value={'discard'}
													{item}
													small
													class="justify-center"
												/>
												<ToggleButton
													label="Update"
													value={'deploy'}
													{item}
													small
													class="data-[state=on]:bg-surface-accent-primary data-[state=on]:text-white justify-center"
												/>
											{/snippet}
										</ToggleButtonGroup>
									</div>
								{:else}
									<span class="text-2xs text-secondary pr-2">Kept as draft</span>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</DataTable>
		</div>
	</div>
{/snippet}

<ConfirmationModal
	{open}
	{title}
	confirmationText={isFlow ? 'Deploy flow' : 'Deploy script'}
	type="reload"
	showIcon={false}
	maxWidthClass="max-w-2xl"
	on:canceled={() => dispatch('canceled')}
	on:confirmed={() =>
		dispatch('confirmed', {
			selectedTriggers,
			selectedAgents,
			selectedScripts: scriptsToDeploy
		})}
>
	<div class="flex flex-col w-full gap-8 pb-4">
		{#if draftTriggers.length > 0}
			<div class="flex flex-col gap-2">
				<div class="text-secondary text-xs">
					{`Select which draft triggers to deploy with the ${runnable}. Undeployed draft triggers will be permanently deleted.`}
				</div>

				<div class={draftTriggers.length > 5 ? 'h-72' : ''}>
					<DataTable size="sm" tableFixed={true}>
						<thead>
							<tr class="bg-surface-secondary text-secondary text-2xs">
								<th class="text-left font-normal py-2 px-4">Triggers to deploy</th>
								<th class="w-32 text-center py-2 px-1 justify-center"> </th>
							</tr>
						</thead>
						<tbody>
							{#each draftTriggers as trigger}
								{@const SvelteComponent = triggerIconMap[trigger.type]}
								{@const permission = checkSavePermissions(trigger)}
								{@const isSelectedTrigger = isSelected(selectedTriggers, trigger)}
								<tr
									class={twMerge(
										'transition-colors h-12 border-t border-border-light whitespace-nowrap',
										permission === 'deploy' ? 'hover:bg-surface-hover ' : ''
									)}
								>
									<td class={twMerge('text-center py-1 px-4')}>
										<div class="flex flex-row items-center gap-2">
											<div class="relative flex justify-center items-center">
												<SvelteComponent
													size={14}
													class={isSelectedTrigger ? 'text-accent' : 'text-hint'}
												/>
												{#if trigger.isPrimary}
													<Star size={8} class="absolute -mt-3 ml-3 text-accent" />
												{/if}
											</div>
											<!-- `TriggerLabel` emits its badges as bare siblings, so the gap between them
											     is the container's to set, as the other call sites do. -->
											<div class="flex grow min-w-0 items-center gap-2 text-left">
												<TriggerLabel {trigger} discard={!isSelectedTrigger} />
											</div>
										</div>
									</td>

									<td class="text-left py-1">
										{#if permission === 'deploy'}
											<div class="flex justify-start">
												<ToggleButtonGroup
													class="w-fit h-fit"
													selected={isSelectedTrigger ? 'deploy' : 'discard'}
													on:selected={(e) => toggleTrigger(trigger, e.detail)}
												>
													{#snippet children({ item })}
														<ToggleButton
															label={!trigger.isDraft && trigger.draftConfig ? 'Reset' : 'Discard'}
															value={'discard'}
															{item}
															small
															class="data-[state=on]:text-white data-[state=on]:bg-red-500 justify-center"
														/>
														<ToggleButton
															label={!trigger.isDraft && trigger.draftConfig ? 'Update' : 'Deploy'}
															value={'deploy'}
															{item}
															small
															class="data-[state=on]:bg-surface-accent-primary data-[state=on]:text-white justify-center"
														/>
													{/snippet}
												</ToggleButtonGroup>
											</div>
										{:else if permission === 'admin-only'}
											<Badge color="red">Admin only</Badge>
										{:else if permission === 'invalid-config'}
											<Badge color="red">Invalid config</Badge>
										{/if}
									</td>
								</tr>
							{/each}
						</tbody>
					</DataTable>
				</div>
			</div>
		{/if}

		{#if draftScripts.length > 0}
			{@render linkedDrafts({
				kind: 'script',
				intro:
					'Deploying a script updates it everywhere it is used. If you keep it as a draft, the flow runs its deployed version.',
				drafts: draftScripts,
				permission: scriptPermission,
				isUsed: scriptUsed,
				usedBy: (s) => s.viaAgents,
				isSelected: (s) => scriptsToDeploy.some((d) => d.path === s.path),
				toggle: (s, deploy) => (selectedScripts = toggled(selectedScripts, s, deploy))
			})}
		{/if}

		{#if draftAgents.length > 0}
			{@render linkedDrafts({
				kind: 'agent',
				intro:
					'Deploying an agent updates it everywhere it is used. If you keep it as a draft, the flow runs its deployed version.',
				drafts: draftAgents,
				permission: agentPermission,
				isUsed: () => true,
				isSelected: (a) => selectedAgents.some((d) => d.path === a.path),
				toggle: (a, deploy) => (selectedAgents = toggled(selectedAgents, a, deploy))
			})}
		{/if}
	</div>
</ConfirmationModal>
