<script lang="ts">
	import { getContext } from 'svelte'
	import { Badge, ListRow } from '$lib/components/common'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import { JobService, type CompletedJob, type FlowModule } from '$lib/gen'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import { listedRuns } from './listedRuns.svelte'
	import type { FlowEditorContext } from '../types'
	import { dfs } from '../previousResults'
	import { runLabel } from './runLabel'
	import StepResultBlock from './StepResultBlock.svelte'

	let {
		open = $bindable(),
		workspace,
		tool = false,
		mod,
		current
	}: {
		open: boolean
		workspace: string
		tool?: boolean
		mod: FlowModule
		current: (string | undefined)[]
	} = $props()

	const { flowStore, pathStore } = getContext<FlowEditorContext>('FlowEditorContext')
	const session = getFlowTestSession()
	const path = $derived('path' in mod.value ? mod.value.path : undefined)
	const title = $derived(`Earlier ${tool ? 'tool' : 'step'} results · ${mod.summary || mod.id}`)
	let selected = $state<CompletedJob>()

	async function list() {
		const history = session?.history
		const base = history?.origin ?? $pathStore
		if (!path && !base && !history) return []
		const nested = !path && dfs(mod.id, flowStore.val).length > 1
		const id = mod.id
		const [steps, tests] = await Promise.all([
			path || base
				? JobService.listCompletedJobs({
						workspace,
						...(nested
							? { scriptPathStart: `${base}/` }
							: { scriptPathExact: path || `${base}/${id}` }),
						isFlowStep: path ? undefined : true,
						jobKinds: 'preview,script,flowpreview,flow,flowscript,script_hub',
						perPage: nested ? 100 : 22
					})
				: [],
			!path && base
				? JobService.listCompletedJobs({
						workspace,
						scriptPathExact: `${base}/${id}`,
						jobKinds: 'preview',
						hasNullParent: true,
						args: JSON.stringify({ _FLOW_PATH: base }),
						perPage: 22
					})
				: []
		])
		const jobs = [...steps, ...tests]
		if (!path && session && history && history.workspace === workspace) {
			history.refresh()
			const listed = listedRuns(session)
			const seen = new Set(jobs.map((job) => job.id))
			const extra = await listed.previews(seen, 22, id)
			for (const job of extra) {
				if (job.type === 'CompletedJob' && !history.test(job.id)?.iteration) jobs.push(job)
			}
			// A renamed flow's inline step ran at its old runtime path. Follow the exact
			// child job from the preview rather than listing everything at that path.
			const runs = await listed.previews(seen, 22, undefined, true)
			const ids = runs.flatMap((run) => {
				const child = run.stepJobs?.[id]
				return child && !seen.has(child) && !current.includes(child) ? [child] : []
			})
			const children = await Promise.all(
				[...new Set(ids)].map((child) => listed.detail(workspace, child).catch(() => undefined))
			)
			for (const child of children) if (child?.type === 'CompletedJob') jobs.push(child)
		}
		return jobs
			.filter(
				(job) =>
					!current.includes(job.id) &&
					!job.deleted &&
					!job.is_skipped &&
					(path || !history?.belongsElsewhere(job.parent_job ?? job.id)) &&
					(!nested || job.script_path?.endsWith(`/${id}`))
			)
			.sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at))
			.slice(0, 20)
	}

	function source(job: CompletedJob) {
		if (job.is_flow_step) {
			const iteration = !path && job.script_path?.match(/\/loop-(\d+)\//)
			return iteration ? `Iteration ${Number(iteration[1]) + 1}` : 'Step in flow run'
		}
		if (job.job_kind === 'flowpreview') return path ? 'Flow test' : 'Tested alone'
		if (job.job_kind === 'preview') return path ? 'Script test' : 'Tested alone'
		return job.job_kind === 'flow' ? 'Flow run' : 'Script run'
	}

	const jobs = $derived(list())
	const detail = $derived(
		selected && JobService.getJob({ workspace, id: selected.id, noCode: true })
	)
</script>

<Modal
	manageFocus
	bind:open
	{title}
	kind="X"
	fitHeight
	enterConfirms={false}
	class={selected ? 'sm:max-w-xl' : 'sm:max-w-sm'}
	description={path ? `Runs of ${path} across the workspace` : undefined}
	trail={selected
		? [
				{ label: title, onclick: () => (selected = undefined) },
				{ label: `${source(selected)} · ${runLabel(selected)}` }
			]
		: undefined}
>
	{#if detail}
		{#await detail}
			<p class="text-xs text-secondary">Loading result…</p>
		{:then job}
			{#if job.type === 'CompletedJob'}
				<StepResultBlock
					{tool}
					label="Earlier result"
					status={{ type: job.canceled ? 'Canceled' : job.success ? 'Success' : 'Failure' }}
					durationMs={job.duration_ms}
					jobId={job.id}
					{workspace}
					args={job.args}
					source={job}
					output={{ result: job.result, logs: job.logs, tag: job.tag, loading: false }}
				/>
			{/if}
		{:catch}
			<p class="text-xs text-secondary">This result could not be loaded.</p>
		{/await}
	{:else}
		{#await jobs}
			<p class="text-xs text-secondary">Looking for earlier results…</p>
		{:then rows}
			<div class="flex flex-col">
				{#each rows as job (job.id)}
					<ListRow onClick={() => (selected = job)} class="w-full !py-2">
						{#snippet title()}
							{runLabel(job)}
							<span class="text-secondary font-normal">{source(job)}</span>
							<Badge
								small
								class="ml-auto"
								color={job.canceled ? 'gray' : job.success ? 'green' : 'red'}
							>
								{job.canceled ? 'Canceled' : job.success ? 'Succeeded' : 'Failed'}
							</Badge>
						{/snippet}
						{#snippet subtitle()}{job.created_by} · {job.id.slice(-6)}{/snippet}
					</ListRow>
				{:else}
					<p class="text-xs text-secondary">No earlier results found in recent runs.</p>
				{/each}
			</div>
		{:catch}
			<p class="text-xs text-secondary">Earlier results could not be loaded.</p>
		{/await}
	{/if}
</Modal>
