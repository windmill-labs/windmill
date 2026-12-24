<script lang="ts">
	import { stopPropagation, createBubbler } from 'svelte/legacy'

	const bubble = createBubbler()
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import { classNames, displayDate, emptyString, sendUserToast } from '$lib/utils'
	import { type Flow, FlowService, type FlowVersion } from '$lib/gen'
	import { Skeleton } from '$lib/components/common'
	import Button from '../common/button/Button.svelte'
	import { ArrowRight, Loader2, Pencil, X } from 'lucide-svelte'
	import { getContext } from 'svelte'
	import type { FlowEditorContext } from './types'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import GitItemHistory from '$lib/components/gitModel/GitItemHistory.svelte'
	import { gitModelState } from '$lib/components/gitModel/gitModel.svelte'
	import { editsInFork, gitModelOn } from '$lib/components/gitModel/editClick'
	import { userStore } from '$lib/stores'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		path: string
		allowFork?: boolean
		onHistoryRestore?: () => void
	}

	let { path, allowFork = false, onHistoryRestore }: Props = $props()

	const flowEditorContext = getContext<FlowEditorContext>('FlowEditorContext')
	let opWs = $derived(flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)
	// Live under the Git model changes through a review; a direct redeploy is an admin's bypass.
	const liveUnderModel = $derived(editsInFork(gitModelState(opWs)))

	let loading: boolean = $state(false)

	let versions: FlowVersion[] = $state([])

	let selectedVersion: FlowVersion | undefined = $state(undefined)
	let selected: Flow | undefined = $state(undefined)
	let deploymentMsgUpdateMode = $state(false)
	let deploymentMsgUpdate: string | undefined = $state(undefined)
	let selectedVersionIndex: number | undefined = $state(undefined)

	async function loadFlow(version: number) {
		selected = await FlowService.getFlowVersion({
			workspace: opWs!,
			version
		})
	}

	async function loadVersions() {
		loading = true
		versions = await FlowService.getFlowHistory({
			workspace: opWs!,
			path: path
		})
		loading = false
	}

	async function updateDeploymentMsg(version: number | undefined) {
		if (
			selectedVersion === undefined ||
			version === undefined ||
			emptyString(deploymentMsgUpdate)
		) {
			return
		}
		await FlowService.updateFlowHistory({
			workspace: opWs!,
			version,
			requestBody: {
				deployment_msg: deploymentMsgUpdate!
			}
		})
		selectedVersion.deployment_msg = deploymentMsgUpdate
		deploymentMsgUpdateMode = false
		loadVersions()
	}

	async function restoreVersion(flow: Flow | undefined) {
		if (!flow) return
		await FlowService.updateFlow({
			workspace: opWs!,
			requestBody: {
				...flow,
				path
			},
			path
		})
		onHistoryRestore?.()
		sendUserToast('Flow restored from previous deployment')
	}

	loadVersions()

	$effect.pre(() => {
		selectedVersion !== undefined && loadFlow(selectedVersion.id)
	})

	// Get available versions for comparison (versions after selected one)
	let availableVersions = $derived(
		selectedVersionIndex !== undefined ? versions.slice(selectedVersionIndex + 1) : []
	)

	function selectVersion(id: number) {
		const versionIndex = versions.findIndex((v) => v.id === id)
		if (versionIndex === -1) {
			sendUserToast('This version is no longer kept', true)
			return
		}
		selectedVersion = versions[versionIndex]
		selectedVersionIndex = versionIndex
		deploymentMsgUpdate = undefined
		deploymentMsgUpdateMode = false
	}

	function versionsBefore(before: string | undefined): FlowVersion[] {
		if (!before) return versions
		const cutoff = new Date(before).getTime()
		return versions.filter((v) => new Date(v.created_at).getTime() < cutoff)
	}

	function versionMeta(version: FlowVersion): string {
		return [version.created_by, displayDate(version.created_at)].filter(Boolean).join(' · ')
	}
</script>

<Splitpanes class="!overflow-visible">
	<Pane size={20}>
		<div class="flex flex-col gap-2 w-full px-2 py-2">
			{#if !loading}
				<GitItemHistory
					workspace={opWs}
					kind="flow"
					{path}
					selected={selectedVersion ? String(selectedVersion.id) : undefined}
					onselect={(v) => selectVersion(Number(v))}
				>
					{#snippet older(before)}
						{@const listed = versionsBefore(before)}
						{#if listed.length > 0}
							<div class="flex gap-2 flex-col">
								{#each listed as version (version.id)}
									<!-- svelte-ignore a11y_click_events_have_key_events -->
									<div
										class={classNames(
											'border flex gap-1 truncate justify-between flex-row w-full items-center p-2 rounded-md cursor-pointer hover:bg-surface-hover hover:text-primary',
											selectedVersion?.id == version.id ? 'bg-surface-selected text-primary' : ''
										)}
										role="button"
										tabindex="0"
										onclick={() => selectVersion(version.id)}
									>
										<div class="flex flex-col gap-0.5 truncate">
											<span class="text-xs truncate">
												{#if emptyString(version.deployment_msg)}Version {version.id}{:else}{version.deployment_msg}{/if}
											</span>
											<span class="text-2xs text-tertiary truncate" title={versionMeta(version)}>
												{versionMeta(version)}
											</span>
										</div>
									</div>
								{/each}
							</div>
						{:else if !before}
							<div class="text-sm text-primary">No items</div>
						{/if}
					{/snippet}
				</GitItemHistory>
			{:else}
				<Skeleton layout={[[40], [40], [40], [40], [40]]} />
			{/if}
		</div>
	</Pane>
	<Pane size={80}>
		<div class="h-full w-full overflow-auto pt-2">
			{#if selectedVersion}
				{#if selected}
					<div class="px-2 flex flex-col gap-2">
						<div class="flex justify-between">
							<span class="flex flex-row text-sm p-1 text-primary">
								{#if deploymentMsgUpdateMode}
									<div class="flex w-full">
										<input
											type="text"
											bind:value={deploymentMsgUpdate}
											class="!w-auto grow"
											onclick={stopPropagation(() => {})}
											onkeydown={stopPropagation(bubble('keydown'))}
											onkeypress={(e) => {
												e.stopPropagation()
												if (e.key === 'Enter') updateDeploymentMsg(selectedVersion?.id)
											}}
										/>
										<Button
											size="xs"
											color="blue"
											buttonType="button"
											btnClasses="!p-1 !w-[34px] !ml-1"
											aria-label="Save deployment message"
											on:click={() => {
												updateDeploymentMsg(selectedVersion?.id)
											}}
										>
											<ArrowRight size={14} />
										</Button>
										<Button
											size="xs"
											color="light"
											buttonType="button"
											btnClasses="!p-1 !w-[34px] !ml-1"
											aria-label="Abort"
											on:click={() => {
												deploymentMsgUpdateMode = false
												deploymentMsgUpdate = undefined
											}}
										>
											<X size={14} />
										</Button>
									</div>
								{:else}
									{#if selectedVersion.deployment_msg}
										{selectedVersion.deployment_msg}
									{:else}
										Deployed {displayDate(selected.edited_at)} by {selected.edited_by}
									{/if}
									<button
										onclick={() => {
											deploymentMsgUpdate = selectedVersion?.deployment_msg
											deploymentMsgUpdateMode = true
										}}
										title="Update commit message"
										class="flex items-center px-1 rounded-sm hover:text-primary text-secondary h-5"
										aria-label="Update commit message"
									>
										<Pencil size={14} />
									</button>
								{/if}
							</span>
							<div class="flex p-1 gap-2">
								{#if allowFork && !gitModelOn(gitModelState(opWs))}
									<div class="flex">
										<Button
											size="sm"
											variant="accent"
											href={`/flows/add?template_id=${selectedVersion?.id}&template=${path}&workspace=${$operatingWorkspace}`}
											target="_blank"
										>
											Restore as fork
										</Button>
									</div>
								{/if}

								{#if !liveUnderModel}
									<div class="flex">
										<Button size="sm" variant="accent" on:click={() => restoreVersion(selected)}
											>Redeploy with that version
										</Button>
									</div>
								{:else if $userStore?.is_admin}
									<div class="flex">
										<Button
											unifiedSize="sm"
											variant="default"
											on:click={() => restoreVersion(selected)}
											title="Deploys this version to live directly, as an admin, without a review"
											>Deploy to live without review
										</Button>
									</div>
								{/if}
							</div>
						</div>
						{#await import('$lib/components/FlowViewer.svelte')}
							<Loader2 class="animate-spin" />
						{:then Module}
							<Module.default
								flow={selected}
								{availableVersions}
								selectedVersionId={selectedVersion?.id}
							/>
						{/await}
					</div>
				{:else}
					<Skeleton layout={[[40]]} />
				{/if}
			{:else}
				<div class="text-sm p-2 text-primary">Select a deployment version to see its details</div>
			{/if}
		</div>
	</Pane>
</Splitpanes>
