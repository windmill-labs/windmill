<script lang="ts">
	import { Badge, Button } from '$lib/components/common'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import type {
		AuthorLevel,
		RoleHub,
		RoleCapabilities,
		RoleCapabilitiesPatch,
		RoleVisibility
	} from '$lib/gen'
	import {
		capabilitiesError,
		isEmptyPatch,
		pickingWays,
		picksScripts,
		resolveCapabilities,
		VISIBILITY_KEYS
	} from '$lib/workspaceRoles'
	import { RotateCcw } from 'lucide-svelte'
	import RoleHubAccess from './RoleHubAccess.svelte'
	import type { Snippet } from 'svelte'

	interface Props {
		/** The layer an unset field falls through to. */
		base: RoleCapabilities
		/** Fields whose `base` value is not known here, as `code` or `visibility.runs`. */
		unknownBase?: string[]
		/** Whether a layer `base` includes sets `fork`; otherwise an unset one is derived. */
		baseSetsFork?: boolean
		patch: RoleCapabilitiesPatch
		/** What the layer below is called: "default" on the instance, "instance" in a workspace. */
		baseName: string
		/** Marks a field this layer sets, and one it leaves to `base`. */
		setText: string
		inheritedText: string
		disabled?: boolean
		onchange?: (patch: RoleCapabilitiesPatch) => void
		/** The Hub setting this layer sets, edited from the Write code row. */
		hub?: RoleHub
		/** `hub` as saved. */
		savedHub?: RoleHub
		/** The layer below's Hub setting. */
		inheritedHub?: RoleHub
		roleLabel?: string
		onhubchange?: (hub: RoleHub | undefined) => void
	}

	let {
		base,
		unknownBase = [],
		baseSetsFork = false,
		patch,
		baseName,
		setText,
		inheritedText,
		disabled = false,
		onchange,
		hub,
		savedHub,
		inheritedHub,
		roleLabel = '',
		onhubchange
	}: Props = $props()

	const effective = $derived(resolveCapabilities(base, patch, baseSetsFork))
	const error = $derived(capabilitiesError(effective))

	type BoolKey = 'code' | 'manage_schedules' | 'manage_triggers' | 'run' | 'fork' | 'fork_data'
	type LevelKey = 'flows' | 'apps'

	function boolValue(path: string): boolean {
		if (path.startsWith('visibility.')) {
			return effective.visibility[path.slice('visibility.'.length) as keyof RoleVisibility]
		}
		return effective[path as BoolKey]
	}

	function isSet(path: string): boolean {
		if (path.startsWith('visibility.')) {
			return patch.visibility?.[path.slice('visibility.'.length)] != null
		}
		return patch[path as keyof RoleCapabilitiesPatch] != null
	}

	function update(path: string, value: boolean | AuthorLevel | undefined) {
		// A role gaining a way to pick scripts gets every Hub integration, unless some layer already
		// says what it gets. Unset allows nothing, so roles stored before the setting stay closed.
		// Per capability, since a new role already manages schedules and triggers. Read before
		// `onchange`, which `effective` follows at once.
		const before = pickingWays(effective)
		const next: RoleCapabilitiesPatch = structuredClone($state.snapshot(patch))
		if (path.startsWith('visibility.')) {
			const vis = { ...(next.visibility ?? {}) }
			const k = path.slice('visibility.'.length)
			if (value === undefined) delete vis[k]
			else vis[k] = value as boolean
			next.visibility = Object.keys(vis).length > 0 ? vis : undefined
			if (next.visibility === undefined) delete next.visibility
		} else if (value === undefined) {
			delete next[path as keyof RoleCapabilitiesPatch]
		} else {
			;(next as Record<string, unknown>)[path] = value
		}
		onchange?.(next)
		const gains = pickingWays(resolveCapabilities(base, next, baseSetsFork)) > before
		if (gains && hub === undefined && inheritedHub === undefined) onhubchange?.('all')
	}

	function resetAll() {
		onchange?.({})
	}

	const authoring: { key: BoolKey | LevelKey; label: string; description: string }[] = [
		{
			key: 'code',
			label: 'Write code',
			description:
				'Author scripts and run code of their own: previews, dependency jobs, dynamic selects. Required for full flow or app authoring. Previews also need Can run.'
		},
		{
			key: 'flows',
			label: 'Flows and AI agents',
			description:
				'Compose builds flows and AI agents out of deployed scripts and flows, without code of their own.'
		},
		{
			key: 'apps',
			label: 'Apps',
			description:
				'Compose builds full-code apps out of deployed runnables, always sandboxed. Low-code apps need full.'
		}
	]

	const management: { key: BoolKey; label: string; description: string }[] = [
		{
			key: 'run',
			label: 'Can run',
			description:
				'Start runs of the scripts, flows and AI agents folder permissions let them see. Without it they view runs, logs and results only. Approving a suspended step stays open.'
		},
		{
			key: 'manage_schedules',
			label: 'Manage schedules',
			description: 'Create, edit and delete schedules where folder permissions allow.'
		},
		{
			key: 'manage_triggers',
			label: 'Manage triggers',
			description: 'Create, edit and delete triggers where folder permissions allow.'
		},
		{
			key: 'fork',
			label: 'Fork the workspace',
			description:
				'Create forks of this workspace. Their role in the fork is this one, unless a ruleset maps it.'
		},
		{
			key: 'fork_data',
			label: 'Fork with data',
			description:
				'Copy the rows of data tables into their forks, not only the schema. The copy holds every row, whatever this role can read here. Data tables under roles stay schema only.'
		}
	]
</script>

{#snippet line(
	label: string,
	description: string | undefined,
	control: Snippet,
	set: boolean,
	reset: () => void,
	unknown = false
)}
	<div class="flex items-center gap-4">
		<div class="flex flex-col grow min-w-0">
			<span class="text-xs font-semibold text-emphasis">{label}</span>
			{#if description}
				<span class="text-2xs text-secondary">{description}</span>
			{/if}
		</div>
		<div class="flex justify-end w-60 shrink-0">{@render control()}</div>
		<div class="flex items-center justify-end gap-1 w-32 shrink-0">
			{#if set}
				<Badge color="blue" verySmall>{setText}</Badge>
				<Button
					variant="subtle"
					unifiedSize="xs"
					iconOnly
					startIcon={{ icon: RotateCcw }}
					title="Reset to the {baseName} value"
					aria-label="Reset to the {baseName} value"
					{disabled}
					onclick={reset}
				/>
			{:else if unknown}
				<span class="text-2xs text-hint text-right">{inheritedText}, shown after saving</span>
			{:else}
				<span class="text-2xs text-hint">{inheritedText}</span>
			{/if}
		</div>
	</div>
{/snippet}

{#snippet row(label: string, description: string | undefined, path: string)}
	{#snippet control()}
		{#if path === 'flows' || path === 'apps'}
			{@const key = path as LevelKey}
			<ToggleButtonGroup
				noWFull
				{disabled}
				selected={effective[key]}
				onSelected={(v) => update(key, v as AuthorLevel)}
			>
				{#snippet children({ item })}
					<ToggleButton value="none" label="None" small {item} />
					<ToggleButton value="compose" label="Compose" small {item} />
					<ToggleButton
						value="full"
						label="Full"
						small
						disabled={!effective.code}
						tooltip={effective.code ? undefined : 'Requires the code capability'}
						{item}
					/>
				{/snippet}
			</ToggleButtonGroup>
		{:else}
			<Toggle
				size="xs"
				{disabled}
				checked={boolValue(path)}
				on:change={(e) => update(path, e.detail)}
			/>
		{/if}
	{/snippet}
	{#snippet hubControl()}
		<RoleHubAccess
			caps={effective}
			{hub}
			{savedHub}
			inherited={inheritedHub}
			{roleLabel}
			{disabled}
			onchange={(h) => onhubchange?.(h)}
		/>
	{/snippet}
	<div class="flex flex-col gap-2 py-1.5">
		{@render line(
			label,
			description,
			control,
			isSet(path),
			() => update(path, undefined),
			unknownBase.includes(path)
		)}
		{#if path === 'code' && onhubchange && !effective.code && picksScripts(effective)}
			{@render line(
				'Hub scripts',
				'Approved Hub scripts this role can add to flows, apps, schedules and triggers. At Read, only scripts marked read-only.',
				hubControl,
				hub !== undefined,
				() => onhubchange(undefined)
			)}
		{/if}
	</div>
{/snippet}

<div class="flex flex-col gap-4">
	<div class="flex flex-col divide-y">
		<span class="text-xs font-semibold text-secondary pb-1">Authoring</span>
		{#each authoring as f (f.key)}
			{@render row(f.label, f.description, f.key)}
		{/each}
	</div>
	{#if error}
		<span class="text-xs text-red-600 dark:text-red-400">{error}</span>
	{/if}

	<div class="flex flex-col divide-y">
		<span class="text-xs font-semibold text-secondary pb-1">Management</span>
		{#each management as f (f.key)}
			{@render row(f.label, f.description, f.key)}
		{/each}
	</div>

	<div class="flex flex-col divide-y">
		<span class="text-xs font-semibold text-secondary pb-1">
			Pages in their menu
			<span class="font-normal">(hides a page, does not block the API)</span>
		</span>
		{#each VISIBILITY_KEYS as v (v.key)}
			{@render row(v.label, undefined, `visibility.${v.key}`)}
		{/each}
	</div>

	{#if !isEmptyPatch(patch)}
		<div>
			<Button
				variant="subtle"
				unifiedSize="sm"
				startIcon={{ icon: RotateCcw }}
				{disabled}
				onclick={resetAll}
			>
				Reset all to the {baseName} values
			</Button>
		</div>
	{/if}
</div>
