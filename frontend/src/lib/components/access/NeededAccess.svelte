<!--
@component
What is missing after a grant on a script, flow or app: what it reads that the grantee can't open,
and what the account it runs as can't open, each with its two fixes.
-->
<script lang="ts">
	import { Alert, Badge, Button } from '$lib/components/common'
	import RowIcon from '$lib/components/common/table/RowIcon.svelte'
	import { Tooltip } from '$lib/components/meltComponents'
	import { pluralize } from '$lib/utils'
	import { AlertCircle, AlertTriangle, ExternalLink, Info } from 'lucide-svelte'
	import { opensItem, runAsHref, type GapRow, type GrantCheck } from './neededAccess'

	let {
		check,
		principal,
		href,
		grant,
		onGranted,
		onClose
	}: {
		check: GrantCheck
		/** Who was just granted read on the item. */
		principal: string
		/** Turns an app route into a link to it in the workspace the drawer reports on. */
		href: (route: string) => string
		/** Grants `row` to `to`; a rejection's `body`, or its text, is shown as the refusal. */
		grant: (row: GapRow, to: string) => Promise<void>
		/** After a Grant, for the host to reload what the principal reaches; `fixed` once nothing
		 * listed is left to grant. */
		onGranted: (fixed: boolean) => void
		onClose: () => void
	} = $props()

	const item = $derived(check.item)
	const opens = $derived(opensItem(item.kind))
	const noun = $derived(item.kind === 'flow' ? 'flow' : item.kind === 'script' ? 'script' : 'app')
	const fixHref = $derived(href(runAsHref(item)))

	/** By `<to>|<row key>`: true once granted, the refusal when refused. */
	let results: Record<string, true | string> = $state({})
	/** The principal whose rows are being granted. */
	let running: string | undefined = $state()

	function left(rows: GapRow[], to: string): GapRow[] {
		return rows.filter((row) => results[`${to}|${row.key}`] !== true)
	}

	async function grantAll(rows: GapRow[], to: string) {
		running = to
		for (const row of left(rows, to)) {
			const key = `${to}|${row.key}`
			delete results[key]
			try {
				await grant(row, to)
				results[key] = true
			} catch (e) {
				results[key] = `${e?.body ?? e}`
			}
		}
		running = undefined
		onGranted(done)
	}

	function grantLabel(rows: GapRow[]): string {
		return rows.every((row) => row.level === 'read')
			? `Grant read on ${rows.length}`
			: `Grant ${rows.length}`
	}

	const done = $derived(
		left(check.grantee, principal).length === 0 &&
			(!check.account || left(check.account.rows, check.account.principal).length === 0)
	)
</script>

{#snippet gapList(rows: GapRow[], to: string)}
	<section class="flex flex-col gap-2">
		<h3 class="text-xs font-semibold text-emphasis">{to} can't open ({rows.length})</h3>
		<div class="border rounded-md divide-y">
			{#each rows as row (row.key)}
				{@const result = results[`${to}|${row.key}`]}
				<div class="flex items-center gap-3 px-3 py-2.5">
					<RowIcon kind={row.kind as 'script'} />
					<span class="flex flex-col gap-0.5 min-w-0 grow">
						<span class="text-xs font-semibold text-emphasis truncate" title={row.path}>
							{row.path}
						</span>
						<!-- Spaces inside a block are trimmed, so the separator is written as text. -->
						<span class="text-3xs text-hint truncate" title={row.use}>
							{row.use}{#if result === true}{' · '}<span
									class="text-green-700 dark:text-green-400 font-medium">granted just now</span
								>{/if}
						</span>
						{#if typeof result === 'string'}
							<span class="text-3xs text-red-700 dark:text-red-400">Refused: {result}</span>
						{/if}
					</span>
					<Badge color={row.level === 'write' ? 'blue' : 'gray'}>
						{row.level === 'write' ? 'Write' : 'Read'}
					</Badge>
				</div>
			{/each}
		</div>
	</section>
{/snippet}

{#snippet fixes(
	rows: GapRow[],
	to: string,
	grantTitle: string,
	grantText: string,
	otherTitle: string,
	otherText: string,
	otherLink: string
)}
	{@const remaining = left(rows, to)}
	<section class="flex flex-col gap-2">
		<h3 class="text-xs font-semibold text-emphasis">Fix it one of two ways</h3>
		<div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
			<div class="flex flex-col gap-2 p-3 border rounded-md">
				<p class="text-xs font-semibold text-emphasis">{grantTitle}</p>
				<p class="text-xs text-secondary grow">{grantText}</p>
				<div>
					<Button
						variant="accent"
						unifiedSize="sm"
						disabled={!remaining.length || (running !== undefined && running !== to)}
						loading={running === to}
						onClick={() => grantAll(rows, to)}
					>
						{remaining.length ? grantLabel(remaining) : 'Granted'}
					</Button>
				</div>
			</div>
			<div class="flex flex-col gap-2 p-3 border rounded-md">
				<p class="text-xs font-semibold text-emphasis">{otherTitle}</p>
				<p class="text-xs text-secondary grow">{otherText}</p>
				<div>
					<Button
						variant="default"
						unifiedSize="sm"
						href={otherLink}
						target="_blank"
						endIcon={{ icon: ExternalLink }}
					>
						{opens ? 'Edit the app' : 'Open run-as setting'}
					</Button>
				</div>
			</div>
		</div>
	</section>
{/snippet}

<div class="flex flex-col gap-5">
	{#if check.grantee.length}
		{@const rows = check.grantee}
		{@const what = rows.length === 1 ? 'thing it reads is' : 'things it reads are'}
		{@const listed = rows.map((r) => r.path).join(', ')}
		{@const values = rows.length === 1 ? 'its value' : 'their values'}
		{@const readers = principal.startsWith('g/') ? 'Its members' : 'They'}
		<div class="flex flex-col gap-4">
			<div class="flex items-start gap-2">
				<AlertCircle size={16} class="text-yellow-600 shrink-0 mt-0.5" />
				<div class="flex flex-col gap-0.5">
					<p class="text-sm font-semibold text-emphasis">
						Read on the {noun} was granted. {rows.length}
						{what} missing.
					</p>
					<p class="text-xs text-secondary">
						{#if opens && check.callerRuns}
							It runs in viewer mode: its runnables and its frontend read with the access of whoever
							opens it.
						{:else if opens}
							Its frontend reads with the viewer's own access{check.account
								? `, while its runnables run as ${check.account.principal}`
								: ''}.
						{:else}
							It runs as whoever starts it, so {principal} also needs access to what it reads.
						{/if}
					</p>
				</div>
			</div>
			{@render gapList(rows, principal)}
			{#if opens && check.callerRuns}
				{@render fixes(
					rows,
					principal,
					'Grant these',
					`${principal} gets access to ${listed}. ${readers} can then read ${values} directly, outside the app.`,
					'Run it as an account instead',
					`Deploy it in publisher mode and read ${rows.length === 1 ? 'it' : 'them'} in its runnables, which then use the publisher's access. ${principal} uses the app without seeing ${values}.`,
					fixHref
				)}
			{:else if opens}
				{@render fixes(
					rows,
					principal,
					'Grant these',
					`${principal} gets access to ${listed}. ${readers} can then read ${values} directly, outside the app.`,
					'Read it in a runnable instead',
					`Runnables run as the app's account, so the app works for ${principal} without seeing ${values}.`,
					fixHref
				)}
			{:else}
				{@render fixes(
					rows,
					principal,
					'Grant these',
					`${principal} gets access to ${listed}. ${readers} can then read ${values} directly, outside the ${noun}.`,
					'Run it as an account instead',
					`The ${noun} reads ${rows.length === 1 ? 'it' : 'them'} with that account's access. ${principal} runs it without seeing ${values}.`,
					fixHref
				)}
			{/if}
		</div>
	{/if}

	{#if check.account?.rows.length}
		{@const account = check.account}
		{@const listed = account.rows.map((r) => r.path).join(', ')}
		<div class="flex flex-col gap-4">
			<div class="flex items-start gap-2">
				<AlertTriangle size={16} class="text-red-600 shrink-0 mt-0.5" />
				<div class="flex flex-col gap-0.5">
					<p class="text-sm font-semibold text-emphasis">
						{check.grantee.length
							? `The account it runs as can't open something either.`
							: `${principal} needs nothing more, but the account it runs as does.`}
					</p>
					<p class="text-xs text-secondary">
						It runs as {account.principal}, who can't open {pluralize(account.rows.length, 'thing')}
						it reads. Every run fails, whoever starts it.
					</p>
				</div>
			</div>
			{@render gapList(account.rows, account.principal)}
			{@render fixes(
				account.rows,
				account.principal,
				`Grant ${account.principal}`,
				`${account.principal} gets access to ${listed}, and the ${noun} works for everyone again.`,
				opens ? 'Deploy it with another account' : 'Run it as another account',
				`Pick an account that can already open ${listed}.`,
				fixHref
			)}
		</div>
	{/if}

	{#if check.noAccount}
		<Alert type="warning" size="xs" title="Its runnables have no account to run as">
			They fail for everyone until the app is redeployed with one. Granting {principal} access won't
			fix that.
		</Alert>
	{/if}

	<p class="flex items-center gap-1.5 text-2xs text-secondary">
		<Info size={12} class="shrink-0" />
		Only paths written in its code and inputs are found.
		<Tooltip>
			<span class="text-accent cursor-help">What isn't found</span>
			{#snippet text()}
				A path built while it runs, passed through a helper, or read in a script it imports isn't
				found. To grant one of those, pick it in the Grant list.
			{/snippet}
		</Tooltip>
	</p>

	<div class="flex justify-end gap-2 border-t pt-4">
		<Button
			variant={done ? 'accent' : 'default'}
			unifiedSize="md"
			disabled={running !== undefined}
			onClick={onClose}
		>
			{done ? 'Done' : 'Not now'}
		</Button>
	</div>
</div>
