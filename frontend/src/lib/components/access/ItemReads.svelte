<script lang="ts">
	import { Button } from '$lib/components/common'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import Cell from '$lib/components/table/Cell.svelte'
	import DataTable from '$lib/components/table/DataTable.svelte'
	import Head from '$lib/components/table/Head.svelte'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import { GranularAclService } from '$lib/gen'
	import { AlertTriangle, Check } from 'lucide-svelte'
	import { resource } from 'runed'
	import { setGrant } from './access'
	import {
		covers,
		detectNeeds,
		neededByCaller,
		neededByRunAs,
		type NeededAccess,
		type NeededItem,
		type NeedsSource,
		type RunnableKind
	} from './detectNeeds'
	import { getPendingServiceAccount, type PendingServiceAccount } from './serviceAccounts.svelte'

	let {
		workspace,
		kind,
		itemPath,
		needsSource,
		account,
		onConfirmingChange
	}: {
		workspace: string
		kind: RunnableKind
		itemPath?: string
		/** Read when the identity changes or the section mounts, so unsaved edits count. */
		needsSource?: () => NeedsSource | undefined
		/** `u/<username>` the item runs as; unset when it runs as whoever runs it. */
		account: string | undefined
		/** Whether the grant confirmation is open. */
		onConfirmingChange?: (open: boolean) => void
	} = $props()

	type Report = {
		key: string
		needs: NeededAccess
		errors: string[]
		/** By `kind:path`, whether the account can write it. */
		access?: Map<string, boolean> | 'all'
		accessError?: string
		/** The item itself could not be read, so nothing it reads is known. */
		scanError?: string
	}

	const operatingUser = useOperatingUser()
	const me = $derived(
		operatingUser.current?.username ? `u/${operatingUser.current.username}` : undefined
	)
	const isAdmin = $derived(!!operatingUser.current?.is_admin)
	const pending = $derived(getPendingServiceAccount(workspace, account))
	// Reading another principal's access is admin-only; anyone may read their own. A pending
	// account is marked from the grants planned for it, as it has no access yet.
	const mode = $derived(
		!account ? 'caller' : pending ? 'pending' : account === me || isAdmin ? 'checked' : 'unmarked'
	)
	const key = $derived(
		itemPath || needsSource ? `${workspace}:${mode}:${account ?? ''}` : undefined
	)

	let report: Report | undefined = $state()
	let grantErrors: Record<string, string> = $state({})
	let granting: string | undefined = $state()
	let confirming: NeededItem | undefined = $state()
	function setConfirming(item: NeededItem | undefined) {
		confirming = item
		onConfirmingChange?.(!!item)
	}
	// Responses are not ordered: a slow answer for the previous identity must not land.
	let requestId = 0

	/** The source as run by `account`. A new app's policy names no account until its deploy
	 * dialog resolves, and the server reports such an app as having none. */
	function runningAs(source: NeedsSource): NeedsSource {
		if (kind !== 'app') return { ...source, on_behalf_of: account }
		const policy = (source.policy ?? {}) as Record<string, unknown>
		return {
			...source,
			policy: account
				? { ...policy, execution_mode: 'publisher', on_behalf_of: account }
				: { ...policy, execution_mode: 'viewer' }
		}
	}

	async function check(): Promise<void> {
		const id = ++requestId
		const forKey = key
		if (!forKey) return
		const principal = mode === 'checked' ? account : undefined
		// A saved run-as user that is disabled or deleted fails the access check; the list still
		// matters most then, so only the scan failing hides the section.
		const access = principal
			? GranularAclService.getPrincipalAccess({ workspace, principal }).then(
					(a) => ({
						access: a.is_admin
							? ('all' as const)
							: new Map(a.items.map((i) => [`${i.kind}:${i.path}`, i.write]))
					}),
					(e: any) => ({ accessError: `${e?.body ?? e}` })
				)
			: Promise.resolve({})
		const source = needsSource?.()
		try {
			const [found, result] = await Promise.all([
				detectNeeds(workspace, kind, itemPath ?? '', source && runningAs(source)),
				access
			])
			if (id === requestId) {
				report = {
					key: forKey,
					needs: mode === 'caller' ? neededByCaller(found) : neededByRunAs(found, account),
					errors: found.errors,
					...result
				}
			}
		} catch (e) {
			if (id === requestId) {
				report = {
					key: forKey,
					needs: { items: [], others: [] },
					errors: [],
					scanError: `${e?.body ?? e}`
				}
			}
		}
	}

	resource(
		() => key,
		() => {
			grantErrors = {}
			return check()
		}
	)

	// A folder is shared read-only, so it covers no write.
	function planned(account: PendingServiceAccount, item: NeededItem): boolean {
		return account.grants.some((g) =>
			g.kind === 'folder'
				? item.level === 'read' && item.path.startsWith(`f/${g.path}/`)
				: g.kind === item.kind &&
					g.path === item.path &&
					(item.level === 'read' || g.level === 'write')
		)
	}

	const shown = $derived(report && report.key === key ? report : undefined)
	const items = $derived(shown?.needs.items ?? [])
	const covered = $derived.by((): ((item: NeededItem) => boolean) | undefined => {
		const access = shown?.access
		if (mode === 'pending' && pending) return (i) => planned(pending, i)
		if (mode === 'checked' && access) {
			return (i) => access === 'all' || covers(access, i)
		}
		return undefined
	})

	async function grant(item: NeededItem): Promise<void> {
		if (!account) return
		const itemKey = `${item.kind}:${item.path}`
		granting = itemKey
		try {
			await setGrant(workspace, item.kind, item.path, account, item.level)
			delete grantErrors[itemKey]
		} catch (e) {
			grantErrors[itemKey] = `${e?.body ?? e}`
		}
		await check()
		granting = undefined
		setConfirming(undefined)
	}
</script>

<!-- Portalled and raised: this section also renders inside the deploy drawer and its run-as
     confirmation dialog. -->
<ConfirmationModal
	open={!!confirming}
	title="Grant {confirming?.level ?? 'read'} access"
	confirmationText="Grant {confirming?.level ?? 'read'} to {account}"
	type="info"
	loading={!!granting}
	alwaysPortal
	zIndexClass="z-[10000]"
	onConfirmed={() => confirming && grant(confirming)}
	onCanceled={() => setConfirming(undefined)}
>
	{#if confirming}
		<p class="text-xs text-primary">
			{account} gets {confirming.level} access to the {confirming.kind}
			<span class="font-mono">{confirming.path}</span>. The grant applies now, before you deploy.
		</p>
	{/if}
</ConfirmationModal>

{#if shown?.scanError}
	<span class="text-2xs text-secondary">Couldn't read {itemPath}: {shown.scanError}</span>
{:else if items.length}
	<div class="flex flex-col gap-1.5 text-2xs">
		<span class="text-secondary">This {kind} needs access to:</span>
		<DataTable size="xs">
			<Head>
				<tr>
					<Cell head first>Path</Cell>
					<Cell head>Kind</Cell>
					<Cell head last={!covered}>Access</Cell>
					{#if covered}
						<Cell head>{account}</Cell>
						<Cell head last actions />
					{/if}
				</tr>
			</Head>
			<tbody class="divide-y">
				{#each items as item (item.kind + ':' + item.path)}
					{@const itemKey = `${item.kind}:${item.path}`}
					{@const ok = covered?.(item)}
					<tr>
						<Cell first><span class="font-mono text-2xs">{item.path}</span></Cell>
						<Cell>{item.kind}</Cell>
						<Cell last={!covered}>{item.level}</Cell>
						{#if covered}
							<Cell>
								{#if grantErrors[itemKey]}
									<span class="text-red-600 dark:text-red-400">{grantErrors[itemKey]}</span>
								{:else if ok}
									<span class="flex items-center gap-1.5">
										<Check size={12} class="text-green-600 dark:text-green-400" />
										Can {item.level}
									</span>
								{:else}
									<span class="flex items-center gap-1.5 text-yellow-600 dark:text-yellow-400">
										<AlertTriangle size={12} class="text-yellow-500" />
										{mode === 'pending' ? `Won't be able to ${item.level}` : `Can't ${item.level}`}
									</span>
								{/if}
							</Cell>
							<Cell last actions>
								{#if !ok && mode === 'checked' && isAdmin}
									<Button
										variant="default"
										unifiedSize="xs"
										disabled={!!granting}
										onClick={() => setConfirming(item)}
									>
										Grant {item.level}
									</Button>
								{/if}
							</Cell>
						{/if}
					</tr>
				{/each}
			</tbody>
		</DataTable>
		{#if shown?.accessError}
			<span class="text-secondary">Couldn't check {account}'s access: {shown.accessError}</span>
		{/if}
		{#if mode === 'caller'}
			<span class="text-secondary">
				It runs as whoever {kind === 'app' ? 'opens' : 'runs'} it, so each of them needs this access.
			</span>
		{/if}
		{#if shown?.needs.others.length}
			<span class="text-secondary">
				Also uses {shown.needs.others.map((o) => `${o.kind} ${o.path}`).join(', ')}; access to these
				is set on the storage or data table itself.
			</span>
		{/if}
		{#if shown?.errors.length}
			<span class="text-secondary">
				Some of it could not be read, so this list may be incomplete: {shown.errors.join('; ')}.
			</span>
		{/if}
		<span class="text-secondary">
			Only paths written out in the code are found; a path the code builds while it runs isn't.
		</span>
	</div>
{/if}
