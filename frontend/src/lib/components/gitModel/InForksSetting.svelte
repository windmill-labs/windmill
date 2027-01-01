<!--
@component
"In forks" for one resource or secret variable of a live workspace with the Git model on: what a
job in a fork gets when it reads it. Admins of live only; held by live, applied when the fork's
job runs.
-->
<script lang="ts">
	import { resource } from 'runed'
	import { Button } from '$lib/components/common'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import SchemaForm from '$lib/components/SchemaForm.svelte'
	import Password from '$lib/components/Password.svelte'
	import type { Schema } from '$lib/common'
	import { GitModelService, type GitModelConnection } from '$lib/gen'
	import { sendUserToast } from '$lib/toast'
	import { Pencil } from 'lucide-svelte'
	import { gitModelState } from './gitModel.svelte'

	interface Props {
		workspace: string
		path: string
		kind?: GitModelConnection['kind']
		/** The resource type's schema, for a resource's test value form. */
		schema?: Schema | undefined
		isAdmin: boolean
	}

	let { workspace, path, kind = 'resource', schema, isAdmin }: Props = $props()

	type Mode = GitModelConnection['mode']

	const live = $derived.by(() => {
		const s = gitModelState(workspace)
		return !!s?.enabled && !s.fork
	})

	let mode: Mode = $state('none')
	let testArgs: Record<string, any> = $state({})
	let testText: string | undefined = $state(undefined)
	let testValid = $state(true)
	let saving = $state(false)
	/** The test value's form is open: it shows the value's fields, passwords included. */
	let editingTest = $state(false)

	const fetched = resource(
		[() => workspace, () => path, () => kind, () => live && isAdmin],
		async ([ws, p, k, show]) => {
			if (!show || !p) return undefined
			const list = await GitModelService.listGitModelConnections({ workspace: ws })
			const r = list.find((c) => c.kind === k && c.path === p)
			// A response for an item the editor has since left must not reset this one's form.
			if (ws === workspace && p === path && k === kind) {
				mode = r?.mode ?? 'none'
				editingTest = false
				testArgs =
					r?.test_value && typeof r.test_value === 'object'
						? structuredClone(r.test_value as Record<string, any>)
						: {}
				testText = typeof r?.test_value === 'string' ? r.test_value : undefined
			}
			return { ws, p, k, r }
		}
	)
	const row = $derived(
		fetched.current &&
			fetched.current.ws === workspace &&
			fetched.current.p === path &&
			fetched.current.k === kind
			? fetched.current.r
			: undefined
	)

	const saved = $derived(
		(row?.test_value && typeof row.test_value === 'object' ? row.test_value : undefined) as
			| Record<string, unknown>
			| undefined
	)
	const testDatabase = $derived(text(saved?.dbname ?? saved?.database))
	const testHost = $derived(text(saved?.host))
	function text(v: unknown): string | undefined {
		return typeof v === 'string' && v ? v : undefined
	}

	async function save(next: Mode, withTestValue: boolean) {
		saving = true
		try {
			await GitModelService.setGitModelConnection({
				workspace,
				requestBody: {
					kind,
					path,
					mode: next,
					...(withTestValue
						? {
								test_value: kind === 'variable' ? (testText ?? '') : $state.snapshot(testArgs)
							}
						: {})
				}
			})
			mode = next
			sendUserToast(withTestValue ? 'Test value saved' : `In forks: ${labels[next].toLowerCase()}`)
			await fetched.refetch()
		} catch (e) {
			sendUserToast(`Could not save: ${e?.body ?? e?.message ?? e}`, true)
		} finally {
			saving = false
		}
	}

	function choose(next: Mode) {
		if (next === mode) return
		// A test value has to exist before forks can be given it: picking it opens the form.
		if (next === 'test' && !row?.has_test_value) {
			mode = 'test'
			editingTest = true
			return
		}
		save(next, false)
	}

	const labels: Record<Mode, string> = {
		none: 'Not available',
		test: 'Test value',
		live: 'Live value'
	}
	const noun = $derived(kind === 'variable' ? 'secret' : 'resource')
	const hints: Record<Mode, string> = {
		none: 'A step in a fork that takes it as an input stops before it runs, and nothing is sent. A script that asks for it while running stops there.',
		test: 'Jobs in forks get the value below instead. It is never stored in a fork.',
		live: 'Jobs in forks use the same value as live. Anyone who can run code in a fork can read it.'
	}
</script>

{#if live && isAdmin && row}
	<div class="flex flex-col gap-2" data-testid="in-forks-setting">
		<div class="flex flex-col gap-0.5">
			<span class="text-xs font-semibold text-emphasis">In forks</span>
			<span class="text-2xs text-secondary">
				What a job in a fork of this workspace gets when it uses this {noun}.
			</span>
		</div>
		{#if row?.locked}
			<span class="text-xs text-secondary" data-testid="in-forks-locked">
				Not available: this is the repository's access, used only to save forks' changes.
			</span>
		{:else}
			<ToggleButtonGroup
				noWFull
				disabled={saving}
				bind:selected={() => mode, (v) => v && choose(v as Mode)}
			>
				{#snippet children({ item })}
					<ToggleButton value="none" label={labels.none} {item} />
					<ToggleButton value="test" label={labels.test} {item} />
					<ToggleButton value="live" label={labels.live} {item} />
				{/snippet}
			</ToggleButtonGroup>
			<span class="text-2xs text-secondary" data-testid="in-forks-hint">{hints[mode]}</span>
			{#if mode === 'test' && !editingTest}
				<div
					class="flex items-center justify-between gap-4 rounded-md border px-3 py-2 text-xs"
					data-testid="in-forks-test-summary"
				>
					<span class="text-secondary">
						Test value:
						{#if testDatabase}
							database <span class="font-mono text-primary">{testDatabase}</span>
							{#if testHost}on <span class="font-mono text-primary">{testHost}</span>{/if}
						{:else}
							<span class="text-primary">set</span>
						{/if}
					</span>
					<Button
						variant="subtle"
						unifiedSize="xs"
						startIcon={{ icon: Pencil }}
						onclick={() => (editingTest = true)}
						data-testid="in-forks-edit-test-value"
					>
						Edit
					</Button>
				</div>
			{:else if mode === 'test'}
				<div class="flex flex-col gap-2 rounded-md border p-3" data-testid="in-forks-test-value">
					{#if kind === 'variable'}
						<Password bind:password={testText} placeholder="Test value" small />
					{:else if schema}
						<SchemaForm
							onlyMaskPassword
							noDelete
							compact
							{schema}
							bind:args={testArgs}
							bind:isValid={testValid}
							{workspace}
						/>
					{:else}
						<span class="text-xs text-secondary">Loading the resource type…</span>
					{/if}
					<div class="flex justify-end">
						<Button
							variant="default"
							unifiedSize="sm"
							disabled={saving || (kind === 'variable' ? !testText : !testValid || !schema)}
							onclick={() => save('test', true)}
							data-testid="in-forks-save-test-value"
						>
							Save test value
						</Button>
					</div>
				</div>
			{/if}
		{/if}
	</div>
{/if}
