<script lang="ts">
	import { Badge, Button } from '$lib/components/common'
	import Modal2 from '$lib/components/common/modal/Modal2.svelte'
	import IconedResourceType from '$lib/components/IconedResourceType.svelte'
	import type { HubAccessList, RoleCapabilities, RoleHub } from '$lib/gen'
	import { HUB_DEFAULT_KEY, hubAllowance, picksScripts } from '$lib/workspaceRoles'
	import { LockOpen, RotateCcw } from 'lucide-svelte'
	import { deepEqual } from 'fast-equals'
	import HubAccessEditor from './HubAccessEditor.svelte'
	import { listHubIntegrationsShared } from '$lib/components/displayNameLoaders'
	import { disableHubStore } from '$lib/stores'

	interface Props {
		/** The role as it resolves with the edits on the page. */
		caps: RoleCapabilities
		/** What this layer sets, `undefined` when it sets nothing. */
		hub: RoleHub | undefined
		/** What this layer has saved, which Discard changes puts back. */
		savedHub: RoleHub | undefined
		/** What the layer below sets: the instance's, for an instance role in a workspace. */
		inherited?: RoleHub | undefined
		roleLabel: string
		/** Marks a list this layer sets, and one it leaves to the layer below. */
		setText: string
		inheritedText: string
		disabled?: boolean
		onchange: (hub: RoleHub | undefined) => void
	}

	let {
		caps,
		hub,
		savedHub,
		inherited,
		roleLabel,
		setText,
		inheritedText,
		disabled = false,
		onchange
	}: Props = $props()

	const shown = $derived(!caps.code && picksScripts(caps))
	const allowed = $derived(hubAllowance(caps, hub ?? inherited))
	const other = $derived(allowed[HUB_DEFAULT_KEY] ?? 'none')
	// The integrations set apart from the others' level.
	const exceptions = $derived(
		Object.entries(allowed).filter(([k, l]) => k !== HUB_DEFAULT_KEY && l !== other)
	)
	// With every integration allowed, the icons are the Hub's own, which only the Hub can list.
	let hubNames: string[] = $state([])
	$effect(() => {
		if (other === 'none' || $disableHubStore) return
		listHubIntegrationsShared().then(
			(i) => (hubNames = i.map((e) => e.name.toLowerCase())),
			() => {}
		)
	})
	const names = $derived(
		other === 'none' ? exceptions.map(([k]) => k) : hubNames.filter((n) => allowed[n] !== 'none')
	)
	const summary = $derived.by(() => {
		const n = exceptions.length
		if (other !== 'none') {
			const all = other === 'read' ? 'All integrations at Read' : 'All integrations'
			return n === 0 ? all : `${all}, ${n} exception${n > 1 ? 's' : ''}`
		}
		return n === 0 ? 'Allow integrations' : `${n} integration${n > 1 ? 's' : ''}`
	})

	let open = $state(false)
	const saved = $derived(hubAllowance(caps, savedHub ?? inherited))
	// Edits reach the page as they are made and, like the role's other fields, are written by the
	// page's Save, so an earlier opening's are still unsaved and the modal has no Save of its own.
	// A pick is kept even when it matches the layer below, as a capability switch is: dropped, an
	// all-None list would read as never set and become "all" when the role starts picking scripts again.
	const allowsAll = (list: HubAccessList) =>
		Object.keys(list).length === 1 && list[HUB_DEFAULT_KEY] === 'write'
	function set(list: HubAccessList) {
		onchange(allowsAll(list) ? 'all' : list)
	}
</script>

{#if shown}
	<!-- Lines up with the toggles and status column of RoleCapabilitiesEditor. -->
	<div class="flex items-center gap-4">
		<div class="flex flex-col grow min-w-0">
			<span class="text-xs font-semibold text-emphasis">Hub scripts</span>
			<span class="text-2xs text-secondary">
				Approved Hub scripts this role can add to flows, apps, schedules and triggers. At Read, only
				scripts marked read-only.
			</span>
		</div>
		<div class="flex justify-end w-60 shrink-0">
			<Button
				variant="default"
				unifiedSize="sm"
				btnClasses="px-2"
				title="Choose the integrations"
				{disabled}
				onclick={() => (open = true)}
			>
				<span class="flex items-center gap-2">
					{#if names.length > 0}
						<span class="flex shrink-0">
							{#each names.slice(0, 3) as name (name)}
								<span
									class="-ml-1 first:ml-0 rounded-full bg-surface ring-1 ring-border-light p-px"
								>
									<IconedResourceType {name} silent height="12px" width="12px" />
								</span>
							{/each}
							{#if names.length > 3}
								<span class="-ml-1 rounded-full bg-surface-hover px-1 text-2xs text-secondary">
									+{names.length - 3}
								</span>
							{/if}
						</span>
					{/if}
					<span class="text-xs whitespace-nowrap">{summary}</span>
				</span>
			</Button>
		</div>
		<div class="flex items-center justify-end gap-1 w-32 shrink-0">
			{#if hub !== undefined}
				<Badge color="blue" verySmall>{setText}</Badge>
				<Button
					variant="subtle"
					unifiedSize="xs"
					iconOnly
					startIcon={{ icon: RotateCcw }}
					title={inherited ? 'Use the instance setting' : "Remove this role's Hub setting"}
					aria-label={inherited ? 'Use the instance setting' : "Remove this role's Hub setting"}
					{disabled}
					onclick={() => onchange(undefined)}
				/>
			{:else}
				<span class="text-2xs text-hint">{inheritedText}</span>
			{/if}
		</div>
	</div>

	<Modal2
		bind:isOpen={open}
		title="Hub scripts for {roleLabel}"
		fixedWidth="lg"
		fixedHeight="adaptive"
	>
		<div class="flex flex-col gap-3 w-full">
			<span class="text-xs text-secondary">
				Members of this role can use the approved Hub scripts of the integrations allowed here, and
				nothing else from the Hub. Read allows only the scripts the Hub marks read-only.
			</span>
			<HubAccessEditor value={allowed} {saved} onchange={set}>
				{#snippet actions()}
					{#if inherited && hub !== undefined}
						<Button variant="default" unifiedSize="sm" onclick={() => onchange(undefined)}>
							Use the instance setting
						</Button>
					{/if}
					{#if !deepEqual(allowed, saved)}
						<Button
							variant="default"
							unifiedSize="sm"
							startIcon={{ icon: RotateCcw }}
							onclick={() => onchange(savedHub)}
						>
							Discard changes
						</Button>
					{/if}
					{#if !allowsAll(allowed)}
						<Button
							variant="default"
							unifiedSize="sm"
							startIcon={{ icon: LockOpen }}
							onclick={() => set({ [HUB_DEFAULT_KEY]: 'write' })}
						>
							Allow all integrations
						</Button>
					{/if}
				{/snippet}
			</HubAccessEditor>
		</div>
	</Modal2>
{/if}
