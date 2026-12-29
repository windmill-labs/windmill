<script lang="ts">
	/**
	 * Badge for a workspace locked against direct edits, with the rule names and the route into the
	 * dev workspace in its popover, and the admin bypass toggle beside it. Renders nothing for
	 * operators, who have no edit affordance for it to explain.
	 */
	import { userWorkspaces, workspaceStore } from '$lib/stores'
	import { resource } from 'runed'
	import {
		canUserBypassRuleKindInRulesets,
		fetchProtectionRulesForWorkspace,
		getActiveRulesetsForKindInRulesets,
		isRuleActiveInRulesets,
		protectionRulesState,
		type BypassKind
	} from '$lib/workspaceProtectionRules.svelte'
	import { findCanonicalDevWorkspace } from '$lib/utils/workspaceHierarchy'
	import { devLabelKey, devLabelNoun } from '$lib/utils/devWorkspaceLabel'
	import { switchWorkspace } from '$lib/storeUtils'
	import { Button, ButtonType } from './common'
	import { twMerge } from 'tailwind-merge'
	import Popover from './meltComponents/Popover.svelte'
	import Toggle from './Toggle.svelte'
	import { GitFork, Lock, ShieldOff } from 'lucide-svelte'
	import {
		useOperatingWorkspace,
		useOperatingUser,
		useReadOnlyWorkspace
	} from '$lib/components/operatingWorkspace.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { roleCanAuthor } from '$lib/editRights'

	let {
		onUpdateCanEditStatus = (value) => {},
		kind,
		bypassKind
	}: {
		onUpdateCanEditStatus?: (value: boolean) => void
		/** The item kind the host page creates. Its managers see the badge, and with it the bypass
		 * toggle, even when their role builds no code, flows or apps, as an operator's may not. */
		kind?: 'schedule' | 'trigger'
		/** What a ruleset's `bypass_by_kind` calls the kind of item the host page lists. */
		bypassKind?: BypassKind
	} = $props()

	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const roleCaps = useRoleCapabilities()
	const readOnly = useReadOnlyWorkspace()

	// The shared rules state holds the navigation workspace's rules, so a host acting on another
	// workspace (an AI session's fork) has to ask for that one's.
	const foreignRules = resource(
		() => ($operatingWorkspace !== $workspaceStore ? $operatingWorkspace : undefined),
		(workspace) => (workspace ? fetchProtectionRulesForWorkspace(workspace) : Promise.resolve([]))
	)
	let rulesets = $derived(
		$operatingWorkspace === $workspaceStore
			? (protectionRulesState.rulesets ?? [])
			: (foreignRules.current ?? [])
	)

	let activeDeployRulesets = $derived(
		getActiveRulesetsForKindInRulesets(rulesets, 'DisableDirectDeployment')
	)
	let canBypass = $derived(
		canUserBypassRuleKindInRulesets(rulesets, 'DisableDirectDeployment', operatingUser.current)
	)
	// Granted for this kind of item alone: a standing right rather than an override, so the page
	// opens without the badge or its toggle.
	let openForKind = $derived(
		!!bypassKind &&
			!canBypass &&
			canUserBypassRuleKindInRulesets(
				rulesets,
				'DisableDirectDeployment',
				operatingUser.current,
				bypassKind
			)
	)
	let canonicalDev = $derived(findCanonicalDevWorkspace($operatingWorkspace, $userWorkspaces))
	// Forking may itself be blocked by DisableWorkspaceForking, so only suggest it
	// when the user can actually fork this workspace.
	let canFork = $derived(
		!isRuleActiveInRulesets(rulesets, 'DisableWorkspaceForking') ||
			canUserBypassRuleKindInRulesets(rulesets, 'DisableWorkspaceForking', operatingUser.current)
	)
	let editAdvice = $derived(
		canFork
			? 'You will need to either fork the workspace, or make your changes locally and submit a PR to an authorized user.'
			: 'You will need to make your changes locally and submit a PR to an authorized user.'
	)
	// A session in Use edits nothing, so no rule or bypass opens the lists' create, edit and
	// delete actions there.
	let sessionReadOnly = $derived(readOnly($operatingWorkspace))
	let overrideChecked = $state(false)
	// The toggle is only offered to a user who can bypass, but the answer can change under a
	// workspace switch, so the checked flag alone never grants the edit.
	let bypassActive = $derived(canBypass && !sessionReadOnly && overrideChecked)
	let canEdit = $derived(
		!sessionReadOnly &&
			(!isRuleActiveInRulesets(rulesets, 'DisableDirectDeployment') || bypassActive || openForKind)
	)

	let showsBadge = $derived(
		kind
			? roleCanAuthor(kind, $roleCaps)
			: $roleCaps.code || $roleCaps.flows !== 'none' || $roleCaps.apps !== 'none'
	)

	$effect(() => {
		onUpdateCanEditStatus(canEdit)
	})

	let badgeLabel = $derived(
		bypassActive
			? 'Protection bypassed'
			: canonicalDev
				? `Edits in ${devLabelKey(canonicalDev.dev_workspace_label)}`
				: 'Edits restricted'
	)

	// The Popover renders its trigger as a <button>, so this wears the design system's subtle
	// button rather than containing one — a <Button> here would nest a button inside a button.
	const triggerClass = twMerge(
		'inline-flex items-center gap-1 rounded-md whitespace-nowrap transition-all',
		ButtonType.VariantStyles.subtle,
		ButtonType.UnifiedSizingClasses.sm,
		ButtonType.UnifiedHeightClasses.sm,
		ButtonType.UnifiedFontSizes.sm,
		'text-xs'
	)
</script>

{#if showsBadge && activeDeployRulesets.length > 0 && !openForKind}
	<div class="my-2 flex flex-wrap items-center gap-3">
		<Popover
			placement="bottom-start"
			class={triggerClass}
			triggerAttrs={{ 'aria-label': badgeLabel }}
		>
			{#snippet trigger()}
				{#if bypassActive}
					<ShieldOff size={ButtonType.UnifiedIconSizes.sm} class="shrink-0" />
				{:else if canonicalDev}
					<GitFork size={ButtonType.UnifiedIconSizes.sm} class="shrink-0" />
				{:else}
					<Lock size={ButtonType.UnifiedIconSizes.sm} class="shrink-0" />
				{/if}
				{badgeLabel}
			{/snippet}
			{#snippet content()}
				<div class="flex flex-col gap-3 p-4 text-xs max-w-sm">
					{#if canonicalDev}
						<p class="text-primary">
							Edits to this workspace are made in its {devLabelNoun(
								canonicalDev.dev_workspace_label
							)}
							<b>{canonicalDev.name}</b> ({canonicalDev.id}) and promoted here.
						</p>
						<div>
							<Button
								btnClasses="w-auto"
								size="xs"
								variant="accent"
								startIcon={{ icon: GitFork }}
								onclick={() => {
									if (canonicalDev) switchWorkspace(canonicalDev.id)
								}}
							>
								Go to {devLabelNoun(canonicalDev.dev_workspace_label)}
							</Button>
						</div>
					{:else}
						<p class="text-primary">
							The rule{activeDeployRulesets.length > 1 ? 's' : ''}
							<b>{activeDeployRulesets.map((r) => r.name).join(', ')}</b>
							restrict{activeDeployRulesets.length > 1 ? '' : 's'} direct edits to this workspace.
							{editAdvice}
						</p>
					{/if}
				</div>
			{/snippet}
		</Popover>
		<!-- Outside the popover: the badge reads as plain text, so a bypass behind it goes unfound. -->
		{#if canBypass && !sessionReadOnly}
			<Toggle
				size="2xs"
				color="red"
				bind:checked={overrideChecked}
				options={{ right: 'Bypass restriction' }}
			/>
		{/if}
	</div>
{/if}
