<script lang="ts">
	import { ArchiveRestore, ChevronDown, ChevronRight, CornerDownLeft, Search } from 'lucide-svelte'
	import { SvelteSet } from 'svelte/reactivity'
	import { BROWSER } from 'esm-env'
	import { twMerge } from 'tailwind-merge'
	import { Badge, Button, CopyButton } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import SearchItems from '$lib/components/SearchItems.svelte'
	import DevWorkspaceBadge from '$lib/components/DevWorkspaceBadge.svelte'
	import ForkPullRequestBadge from '$lib/components/ForkPullRequestBadge.svelte'
	import WorkspaceIcon from './WorkspaceIcon.svelte'
	import { superadmin, usersWorkspaceStore, type UserWorkspace } from '$lib/stores'
	import {
		ambiguousWorkspaceNames,
		buildWorkspaceHierarchy,
		type WorkspaceHierarchyItem
	} from '$lib/utils/workspaceHierarchy'
	import {
		familyLinks,
		searchedRows,
		splitFamilies,
		unfoldedRows,
		type FamilyLinks
	} from '$lib/utils/workspaceListRows'
	import {
		LONG_WORKSPACE_LIST,
		recentWorkspaceRoots,
		visitedWorkspaces
	} from '$lib/utils/recentWorkspaces'
	import { capabilitiesIn, isRestricted } from '$lib/roleCapabilities'
	import { capitalize, pluralize } from '$lib/utils'

	type Group = 'member' | 'other' | 'archived'

	interface Props {
		/** The workspaces the user is a member of, listed by family: a dev workspace under its
		 *  production workspace, forks folded under the workspace they were forked from. */
		workspaces: UserWorkspace[]
		onEnterWorkspace: (workspaceId: string) => void | Promise<void>
		/** A superadmin's view of the rest of the instance, each in a folded group after the
		 *  user's own workspaces. Search covers them too. */
		otherWorkspaces?: UserWorkspace[]
		archivedWorkspaces?: UserWorkspace[]
		onRestore?: (workspaceId: string) => Promise<void>
		/** Focus the search field when it appears. */
		autofocus?: boolean
	}

	let {
		workspaces,
		onEnterWorkspace,
		otherWorkspaces = [],
		archivedWorkspaces = [],
		onRestore,
		autofocus = false
	}: Props = $props()

	interface Row {
		workspace: UserWorkspace
		group: Group
		depth: number
		isForked: boolean
		parentName?: string
		/** Forks folded behind this row's toggle. A dev workspace is listed open, so not counted. */
		forks: number
	}

	interface Section {
		key: string
		label?: string
		count?: number
		/** A superadmin group, folded until opened. */
		group?: Group
		open?: boolean
		divider?: boolean
		rows: Row[]
	}

	let searchFilter = $state('')
	const total = $derived(workspaces.length + otherWorkspaces.length + archivedWorkspaces.length)
	const showSearch = $derived(total > LONG_WORKSPACE_LIST)
	const searching = $derived(showSearch && searchFilter.trim() !== '')
	const placeholder = $derived(
		total > workspaces.length
			? `Search all ${total} workspaces...`
			: `Search ${total} workspaces...`
	)

	const email = $derived($usersWorkspaceStore?.email)
	const ambiguousNames = $derived(
		ambiguousWorkspaceNames([...workspaces, ...otherWorkspaces, ...archivedWorkspaces])
	)

	/** One group's workspaces as families: a dev workspace under production, forks under the
	 *  workspace they were forked from. A workspace whose parent sits in another group is a root. */
	interface GroupTree {
		group: Group
		size: number
		links: FamilyLinks
		families: WorkspaceHierarchyItem[][]
	}

	function groupTree(group: Group, list: UserWorkspace[]): GroupTree {
		const hierarchy = buildWorkspaceHierarchy(list, email)
		return {
			group,
			size: list.length,
			links: familyLinks(hierarchy),
			families: splitFamilies(hierarchy)
		}
	}

	const memberTree = $derived(groupTree('member', workspaces))
	const otherTree = $derived(groupTree('other', otherWorkspaces))
	const archivedTree = $derived(groupTree('archived', archivedWorkspaces))

	// A search ranks by match, so the recent group only orders the unfiltered list.
	const recentRoots = $derived(
		searching ? new Set<string>() : recentWorkspaceRoots($visitedWorkspaces, workspaces)
	)

	const expanded = new SvelteSet<string>()
	const openGroups = new SvelteSet<Group>()

	function toggle<T>(set: SvelteSet<T>, key: T) {
		if (set.has(key)) set.delete(key)
		else set.add(key)
	}

	function treeRow(tree: GroupTree, h: WorkspaceHierarchyItem): Row {
		return {
			workspace: h.workspace,
			group: tree.group,
			depth: h.depth,
			isForked: h.isForked,
			parentName: h.parentName,
			forks: tree.links.forks.get(h.workspace.id) ?? 0
		}
	}

	function unfolded(tree: GroupTree, families = tree.families): Row[] {
		return families.flatMap((family) =>
			unfoldedRows(family, tree.links, expanded).map((h) => treeRow(tree, h))
		)
	}

	function searched(tree: GroupTree): Row[] {
		return searchedRows(tree.families, rank).map((h) => treeRow(tree, h))
	}

	type Searchable = UserWorkspace & { group: Group; marked?: string }
	// Name and id are searched as one string. uFuzzy extends a term's match over letters and digits
	// only, so no match runs across this separator, and the marked text splits back on it.
	const SEP = '\u2063'
	const searchable = $derived<Searchable[]>([
		...workspaces.map((w) => ({ ...w, group: 'member' as const })),
		...otherWorkspaces.map((w) => ({ ...w, group: 'other' as const })),
		...archivedWorkspaces.map((w) => ({ ...w, group: 'archived' as const }))
	])
	let searchMatches: Searchable[] | undefined = $state()
	const matches = $derived(searching ? (searchMatches ?? []) : [])
	const rank = $derived(new Map(matches.map((w, i) => [w.id, i])))
	const markedById = $derived(new Map(matches.map((w) => [w.id, w.marked ?? ''])))

	function markedParts(id: string): { name?: string; id?: string } {
		const marked = markedById.get(id)
		if (!marked) return {}
		const [name, idPart] = marked.split(SEP)
		return {
			name: name.includes('<mark>') ? name : undefined,
			id: idPart?.includes('<mark>') ? idPart : undefined
		}
	}

	const sections = $derived.by((): Section[] => {
		if (searching) {
			// A group's count is its matches; its rows also hold the ancestors that lead to them.
			const matched = (group: Group) => matches.filter((w) => w.group === group).length
			const other = searched(otherTree)
			const archived = searched(archivedTree)
			const labelled = other.length > 0 || archived.length > 0
			const found: Section[] = [
				{
					key: 'member',
					label: labelled ? 'Your workspaces' : undefined,
					count: matched('member'),
					rows: searched(memberTree)
				},
				{ key: 'other', label: 'Not a member', count: matched('other'), rows: other },
				{ key: 'archived', label: 'Archived', count: matched('archived'), rows: archived }
			]
			return found.filter((s) => s.rows.length > 0)
		}

		const out: Section[] = []
		const families = memberTree.families
		const recent = families.filter((rows) => recentRoots.has(rows[0].workspace.id))
		const rest = families.filter((rows) => !recentRoots.has(rows[0].workspace.id))
		if (recent.length > 0 && rest.length > 0) {
			out.push({ key: 'recent', label: 'Recent', rows: unfolded(memberTree, recent) })
			out.push({ key: 'rest', divider: true, rows: unfolded(memberTree, rest) })
		} else {
			out.push({ key: 'all', rows: unfolded(memberTree) })
		}

		let divider = workspaces.length > 0
		for (const [tree, label] of [
			[otherTree, 'Not a member'],
			[archivedTree, 'Archived']
		] as const) {
			if (tree.size === 0) continue
			const open = openGroups.has(tree.group)
			out.push({
				key: tree.group,
				label,
				count: tree.size,
				group: tree.group,
				open,
				divider,
				rows: open ? unfolded(tree) : []
			})
			divider = false
		}
		return out
	})

	function enterable(row: Row): boolean {
		return row.group !== 'archived' && !row.workspace.disabled
	}

	// Focus stays in the search field: the arrows move this highlight, and Enter opens it. Until
	// the user arrows or hovers, it rests on the best match, the user's own workspaces first.
	let listEl: HTMLDivElement | undefined = $state()
	let pickedId: string | undefined = $state()
	const enterableIds = $derived(
		sections.flatMap((s) => s.rows.filter(enterable).map((r) => r.workspace.id))
	)
	const highlightedId = $derived.by(() => {
		if (!showSearch) return undefined
		if (pickedId && enterableIds.includes(pickedId)) return pickedId
		if (!searching) return undefined
		const ranked = matches.filter((w) => enterableIds.includes(w.id))
		return (ranked.find((w) => w.group === 'member') ?? ranked[0])?.id
	})

	function moveHighlight(step: 1 | -1) {
		const order = Array.from(listEl?.querySelectorAll<HTMLElement>('[data-nav-id]') ?? []).map(
			(el) => el.dataset.navId!
		)
		if (order.length === 0) return
		const at = highlightedId ? order.indexOf(highlightedId) : -1
		const next =
			at === -1
				? step === 1
					? 0
					: order.length - 1
				: Math.min(order.length - 1, Math.max(0, at + step))
		pickedId = order[next]
		listEl
			?.querySelector(`[data-nav-id="${CSS.escape(order[next])}"]`)
			?.scrollIntoView({ block: 'nearest' })
	}

	function onSearchKeydown(e: KeyboardEvent) {
		// An IME uses arrows, Enter and Escape to pick and confirm a candidate; those keys are its own.
		if (e.isComposing || e.keyCode === 229) return
		if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
			e.preventDefault()
			moveHighlight(e.key === 'ArrowDown' ? 1 : -1)
		} else if (e.key === 'Enter') {
			if (!highlightedId) return
			e.preventDefault()
			void onEnterWorkspace(highlightedId)
		} else if (e.key === 'Escape' && searchFilter !== '') {
			e.preventDefault()
			searchFilter = ''
			pickedId = undefined
		}
	}

	let restoringId: string | undefined = $state()
	async function restore(id: string) {
		restoringId = id
		try {
			await onRestore?.(id)
		} finally {
			restoringId = undefined
		}
	}

	// A role is named only where it limits the user: a full member sees no badge.
	function limitingRole(w: UserWorkspace): string | undefined {
		if (!isRestricted(capabilitiesIn({ is_super_admin: !!$superadmin }, w))) return undefined
		return capitalize(w.role ?? 'operator')
	}

	// A touch screen applies hover just before a tap lands, so a copy button revealed on hover
	// would take the taps meant for its row: it is offered only where a pointer can hover.
	const hoverPointer = BROWSER && window.matchMedia('(hover: hover)').matches

	function creator(w: UserWorkspace): string | undefined {
		if (!w.parent_workspace_id || w.is_dev_workspace || !w.created_by) return undefined
		return w.created_by === email ? 'by you' : `by ${w.created_by.split('@')[0]}`
	}
</script>

{#snippet workspaceRow(row: Row)}
	{@const w = row.workspace}
	{@const canEnter = enterable(row)}
	{@const parts = markedParts(w.id)}
	{@const role = row.group === 'member' && !w.disabled ? limitingRole(w) : undefined}
	{@const by = creator(w)}
	{@const idShown = !!parts.id || row.group === 'archived' || ambiguousNames.has(w.name)}
	<!-- A bare <button>, as it is the row itself: <Button> would size and centre it as a control.
	     Its ::before stretches over the whole row, so a click anywhere enters the workspace.
	     Whatever has a hover of its own (the icon's tooltip, the name's title, the controls after
	     the button) sits above that layer with `relative`, painted after it. -->
	<div
		class={twMerge(
			'group relative flex items-center gap-2 min-w-0 rounded-md px-3 py-1.5 scroll-mt-12',
			canEnter &&
				'hover:bg-surface-hover [&:has(>button:first-child:focus-visible)]:bg-surface-hover',
			highlightedId === w.id && 'bg-surface-hover',
			w.disabled && 'opacity-50'
		)}
		data-nav-id={showSearch && canEnter ? w.id : undefined}
	>
		<button
			type="button"
			class={twMerge(
				"flex items-center gap-2 min-w-0 text-left font-normal focus:outline-none before:content-[''] before:absolute before:inset-0 before:rounded-md",
				canEnter ? 'cursor-pointer' : 'cursor-default'
			)}
			style:padding-left={`${row.depth * 20}px`}
			disabled={!canEnter}
			onclick={() => onEnterWorkspace(w.id)}
		>
			<span class="relative shrink-0 flex">
				<WorkspaceIcon
					workspaceColor={w.color}
					isForked={row.isForked}
					isDevWorkspace={w.is_dev_workspace}
					devWorkspaceLabel={w.dev_workspace_label}
					parentName={row.parentName}
					padding="p-1"
				/>
			</span>
			<span class="relative truncate text-xs text-primary" title={w.name}>
				{#if parts.name}
					<!-- SearchItems escapes the text; only its <mark> tags are markup. -->
					{@html parts.name}
				{:else}
					{w.name}
				{/if}
			</span>
			{#if w.is_dev_workspace}
				<DevWorkspaceBadge
					label={w.dev_workspace_label}
					color={w.color}
					fallbackClass="dark:bg-surface-accent-primary text-white dark:text-white"
					class="text-3xs px-1 py-0"
				/>
			{/if}
			{#if role}
				<Badge small>{role}</Badge>
			{/if}
			{#if w.disabled}
				<Badge small>Disabled</Badge>
			{/if}
		</button>
		{#if row.isForked && row.group !== 'archived'}
			<span class="relative shrink-0 flex">
				<ForkPullRequestBadge workspace={w.id} place="workspace_list" />
			</span>
		{/if}
		{#if by}
			<span class="shrink-0 text-xs text-secondary">{by}</span>
		{/if}
		<!-- `basis-0`: the id takes only the room left over, so a narrow screen cuts it before the
		     name. Unless it tells two rows apart, it shows on hover or keyboard focus. -->
		<span
			class={twMerge(
				'flex-1 basis-0 min-w-0 truncate font-mono text-2xs text-secondary',
				!idShown && 'opacity-0 group-hover:opacity-100 group-has-[:focus-visible]:opacity-100'
			)}
		>
			{#if parts.id}
				{@html parts.id}
			{:else}
				{w.id}
			{/if}
		</span>
		{#if hoverPointer}
			<!-- Transparent, not removed, until the row is hovered or has keyboard focus: removed,
			     the button would vanish as Tab moved focus off the name and never receive it. -->
			<span class="relative shrink-0 flex">
				<CopyButton
					value={w.id}
					title={`Copy id: ${w.id}`}
					class="opacity-0 group-hover:opacity-100 group-has-[:focus-visible]:opacity-100"
				/>
			</span>
		{/if}
		{#if searching && highlightedId === w.id}
			<span class="shrink-0 flex items-center gap-1 text-2xs text-secondary">
				<CornerDownLeft size={12} />
				Enter to open
			</span>
		{/if}
		{#if row.forks > 0 && !searching}
			{@const open = expanded.has(w.id)}
			<span class="relative shrink-0 flex">
				<Button
					variant="subtle"
					unifiedSize="xs"
					endIcon={{ icon: open ? ChevronDown : ChevronRight }}
					aria-expanded={open}
					onClick={() => toggle(expanded, w.id)}
				>
					{pluralize(row.forks, 'fork', 'forks')}
				</Button>
			</span>
		{/if}
		{#if row.group === 'archived' && onRestore}
			<div class="relative shrink-0">
				<Button
					variant="default"
					unifiedSize="xs"
					startIcon={{ icon: ArchiveRestore }}
					loading={restoringId === w.id}
					onClick={() => restore(w.id)}
				>
					Restore
				</Button>
			</div>
		{/if}
	</div>
{/snippet}

{#if showSearch}
	<SearchItems
		filter={searchFilter}
		items={searchable}
		bind:filteredItems={searchMatches}
		f={(w) => w.name + SEP + w.id}
	/>
	<!-- Sticky so the field stays in reach while a long list scrolls under it. A sticky element
	     pins at its scroller's content edge, and both pages render this in CenteredModal, whose
	     scroller has `p-4`: `-top-4` pins it at the window's edge instead, or rows would show
	     through that padding. -->
	<div class="sticky -top-4 z-10 bg-surface py-2">
		<div class="relative">
			<TextInput
				bind:value={searchFilter}
				size="sm"
				inputProps={{
					placeholder,
					'aria-label': 'Search workspaces',
					autofocus,
					onkeydown: onSearchKeydown,
					oninput: () => (pickedId = undefined)
				}}
				class="!pr-8"
			/>
			<Search
				size={14}
				class="text-secondary absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none"
			/>
		</div>
	</div>
{/if}

<!-- Hovering a row moves the highlight there, so Enter opens what the pointer is on; leaving the
     list hands it back to the best match. -->
<div
	bind:this={listEl}
	class="flex flex-col"
	role="none"
	onpointermove={(e) => {
		const id = (e.target as HTMLElement | null)?.closest<HTMLElement>('[data-nav-id]')?.dataset
			.navId
		if (id && pickedId !== id) pickedId = id
	}}
	onpointerleave={() => (pickedId = undefined)}
>
	{#each sections as section (section.key)}
		{#if section.divider}
			<div class="my-2 border-t border-border-light" role="separator"></div>
		{/if}
		{#if section.group}
			{@const group = section.group}
			<Button
				variant="subtle"
				unifiedSize="sm"
				btnClasses="justify-start"
				startIcon={{ icon: section.open ? ChevronDown : ChevronRight }}
				aria-expanded={section.open}
				onClick={() => toggle(openGroups, group)}
			>
				{section.label}
				<span class="text-secondary">{section.count}</span>
			</Button>
		{:else if section.label}
			<div class="px-3 pt-2 pb-1 text-xs text-secondary">
				{section.label}{#if searching && section.count !== undefined}&nbsp;· {section.count}{/if}
			</div>
		{/if}
		{#each section.rows as row (row.workspace.id)}
			{@render workspaceRow(row)}
		{/each}
	{/each}
	{#if searching && sections.length === 0}
		<p class="px-3 py-2 text-xs text-secondary">No workspaces match “{searchFilter.trim()}”</p>
	{/if}
</div>
