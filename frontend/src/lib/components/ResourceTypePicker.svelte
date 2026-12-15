<script lang="ts">
	import { createEventDispatcher } from 'svelte'

	import { ResourceService } from '$lib/gen'
	import IconedResourceType from './IconedResourceType.svelte'
	import { Button, ClearableInput } from './common'
	import Label from './Label.svelte'
	import Tooltip from './Tooltip.svelte'
	import Badge from './common/badge/Badge.svelte'
	import { untrack } from 'svelte'
	import {
		resourceTypeSearchText,
		setResourceTypeDisplayNames,
		sortResourceTypesByMatch
	} from './resourceTypeDisplay'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	interface Props {
		value: string | undefined
		notPickable?: boolean
		nonePickable?: boolean
	}

	let { value = $bindable(), notPickable = false, nonePickable = false }: Props = $props()

	let resources: {
		name: string
		description?: string
		deprecated?: boolean
		searchText: string
	}[] = $state([])

	async function loadResources() {
		const types = await ResourceService.listResourceType({ workspace: $operatingWorkspace! })
		setResourceTypeDisplayNames(types)
		resources = types.map((t) => ({
			name: t.name,
			description: t.description,
			deprecated: t.deprecated,
			searchText: resourceTypeSearchText(t.name, t.description)
		}))
	}

	const dispatch = createEventDispatcher()

	function onClick(resource: string | undefined) {
		value = resource
		dispatch('click', resource)
	}

	$effect(() => {
		if ($operatingWorkspace) {
			untrack(() => {
				loadResources()
			})
		}
	})
	let search: string = $state('')

	let filteredResources = $derived(
		sortResourceTypesByMatch(
			resources.filter((r) => r.searchText.toLowerCase().includes(search.trim().toLowerCase())),
			search,
			(r) => r.name,
			(r) => r.description
		).sort((a, b) => Number(!!a.deprecated) - Number(!!b.deprecated))
	)
</script>

<Label label="Resource type" class="w-full mb-4">
	{#snippet header()}
		<Tooltip light small>Select a resource type to narrow down the object type.</Tooltip>

		<div class="flex flex-row items-center w-full justify-between">
			<Badge selected={!!value}>
				{value ?? 'None'}
			</Badge>
		</div>
	{/snippet}

	<div class="mt-2">
		<ClearableInput bind:value={search} placeholder="Search resource..." />

		<div class="overflow-y-scroll max-h-[330px] h-full mt-1">
			<div
				class="grid sm:grid-cols-2 md:grid-cols-3 gap-x-2 gap-y-1 items-center overflow-x-hidden"
			>
				{#if nonePickable && search === ''}
					{@const isPicked = value === undefined}
					<Button
						size="sm"
						variant="subtle"
						selected={isPicked}
						disabled={notPickable}
						on:click={() => {
							onClick(undefined)
							close()
						}}
					>
						None
					</Button>
				{/if}
				{#each filteredResources as r}
					{@const isPicked = value === r.name}
					<Button
						size="sm"
						variant="subtle"
						btnClasses="justify-start"
						selected={isPicked}
						disabled={notPickable}
						on:click={() => {
							onClick(r.name)
							close()
						}}
					>
						<IconedResourceType name={r.name} after={true} width="20px" height="20px" />
						{#if r.deprecated}
							<Badge verySmall class="px-2 shrink-0 ml-1">Deprecated</Badge>
						{/if}
					</Button>
				{/each}

				{#if filteredResources.length === 0 && search !== ''}
					<div class="text-primary text-sm">No resources found</div>
				{/if}
			</div>
		</div>
	</div>
</Label>
