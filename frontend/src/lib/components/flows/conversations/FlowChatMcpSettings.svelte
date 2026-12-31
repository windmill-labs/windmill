<script lang="ts">
	import type { Component } from 'svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import { Button } from '$lib/components/common'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import McpConnect from '$lib/components/mcp/McpConnect.svelte'
	import McpServerIcon from '$lib/components/mcp/McpServerIcon.svelte'
	import { listVisibleMcpServers, serverProviderKey } from '$lib/components/mcp/ownServers'
	import { loadProviderIcon } from '$lib/components/mcp/providerIcon'
	import { cachedProviderKey } from '$lib/components/mcp/iconCache'
	import { userStore } from '$lib/stores'
	import { ApiError, ResourceService } from '$lib/gen'
	import type { Item } from '$lib/utils'
	import { Plug, Plus, Check, ChevronDown } from 'lucide-svelte'
	import { resource } from 'runed'
	import { preferredMcpResource } from '../mcpPassedInputs'
	import {
		agentMcpConsentHolds,
		mcpConnectionFingerprint,
		recordAgentMcpConsent
	} from '$lib/components/mcp/enabledServers'
	import { sendUserToast } from '$lib/toast'

	interface Props {
		/** The flow inputs a person passes their own MCP server in. */
		inputs: string[]
		/** What to call each input's server, such as the tool's name. */
		labels: Record<string, string>
		/** Who serves the author's server for each input, when the tool records it. */
		providers: Record<string, string | undefined>
		values: Record<string, any>
		setValue: (name: string, value: any) => void
		workspace?: string
		subject?: 'flow' | 'agent'
		/** True while a picked server's connection is still being checked against the one it was
		 *  picked with: a send waits, as the run would act through it. */
		onConsentPending?: (pending: boolean) => void
	}

	let {
		inputs,
		labels,
		providers,
		values,
		setValue,
		workspace,
		subject = 'agent',
		onConsentPending
	}: Props = $props()

	const servers = resource(
		() => workspace,
		async (workspace) =>
			workspace
				? (await listVisibleMcpServers(workspace)).sort((a, b) => a.path.localeCompare(b.path))
				: []
	)
	const paths = $derived((servers.current ?? []).map((s) => s.path))

	// Each server's provider, cached across visits like the session chat's icons, and read for
	// at most MAX_COLD_READS uncached servers per load, as that menu caps it. A server whose
	// provider is unknown (left unread, self-hosted, or a url held in a variable) stays in every
	// tool's list: only a known different provider hides it.
	const MAX_COLD_READS = 20
	const keys = resource(
		() => [workspace, servers.current] as const,
		async ([ws, list]): Promise<Record<string, string | null | undefined> | undefined> => {
			if (!ws || !list) return undefined
			let cold = 0
			const readable = list.filter(
				(s) => cachedProviderKey(ws, s.path, s.editedAt) !== undefined || cold++ < MAX_COLD_READS
			)
			return Object.fromEntries(
				await Promise.all(
					readable.map(async (s) => [s.path, await serverProviderKey(ws, s.path, s.editedAt)])
				)
			)
		}
	)

	let icons = $state<Record<string, Component<any> | undefined>>({})
	$effect(() => {
		for (const [path, key] of Object.entries(keys.current ?? {})) {
			void loadProviderIcon(key).then((icon) => {
				if (icon) icons[path] = icon
			})
		}
	})

	function serversFor(name: string): string[] {
		const provider = providers[name]
		if (!provider) return paths
		return paths.filter((p) => {
			const key = keys.current?.[p]
			return key === provider || !key
		})
	}

	function pathOf(value: unknown): string | undefined {
		return typeof value === 'string' && value ? value.replace(/^\$res:/, '') : undefined
	}

	// A stored server that was deleted, or is no longer shared with the reader, counts as not
	// picked, so the window asks again instead of every run failing on it. Checked one by one:
	// the list is capped, so a server missing from it may still be readable.
	const checked = new Set<string>()
	$effect(() => {
		const list = servers.current
		const ws = workspace
		if (!list || !ws) return
		for (const name of inputs) {
			const path = pathOf(values[name])
			if (!path || list.some((s) => s.path === path) || checked.has(`${ws}:${path}`)) continue
			checked.add(`${ws}:${path}`)
			ResourceService.getResource({ workspace: ws, path }).catch((e: unknown) => {
				if (!(e instanceof ApiError && (e.status === 404 || e.status === 403))) return
				for (const other of inputs) {
					if (pathOf(values[other]) === path) setValue(other, undefined)
				}
			})
		}
	})

	// A pick is consent to the server's connection as it was then. One whose address, token or
	// headers changed since counts as not picked, so the window asks again; a pick made before
	// picks were recorded is recorded as it is now.
	let verified = $state<Record<string, string>>({})
	$effect(() => {
		const list = servers.current
		const ws = workspace
		if (!list || !ws) return
		for (const name of inputs) {
			const path = pathOf(values[name])
			const server = path ? list.find((s) => s.path === path) : undefined
			if (!path || !server || verified[name] === `${ws}:${path}`) continue
			void mcpConnectionFingerprint(server.value).then((fingerprint) => {
				if (pathOf(values[name]) !== path) return
				const holds = agentMcpConsentHolds(ws, path, fingerprint)
				if (holds === false) {
					setValue(name, undefined)
					sendUserToast(
						`The MCP connection ${path} changed its address or credentials since you picked it. Pick it again to use it.`,
						true
					)
					return
				}
				if (holds === undefined) recordAgentMcpConsent(ws, path, fingerprint)
				verified[name] = `${ws}:${path}`
			})
		}
	})
	const consentPending = $derived(
		inputs.some((name) => {
			const path = pathOf(values[name])
			return (
				!!path &&
				!!servers.current?.some((s) => s.path === path) &&
				verified[name] !== `${workspace}:${path}`
			)
		})
	)
	$effect(() => onConsentPending?.(consentPending))

	async function pick(name: string, path: string) {
		const server = servers.current?.find((s) => s.path === path)
		if (workspace && server) {
			const fingerprint = await mcpConnectionFingerprint(server.value)
			recordAgentMcpConsent(workspace, path, fingerprint)
			verified[name] = `${workspace}:${path}`
		}
		setValue(name, `$res:${path}`)
	}

	const missing = $derived(inputs.filter((name) => !pathOf(values[name])))

	let open = $state(false)
	let draft = $state<Record<string, string | undefined>>({})
	/** The input a server is being connected for, while the connect form shows in the modal. */
	let connectingFor = $state<string | undefined>(undefined)

	function openModal(connectFor?: string) {
		draft = Object.fromEntries(
			inputs.map((name) => [
				name,
				pathOf(values[name]) ??
					preferredMcpResource(
						paths.map((path) => ({ path, provider: keys.current?.[path] })),
						$userStore?.username,
						providers[name]
					)
			])
		)
		connectingFor = connectFor
		open = true
	}

	// Shown once per visit while a server is not stored yet, suggestions included: the reader
	// sees which server the agent will act through before it does.
	let asked = false
	$effect(() => {
		if (asked || !keys.current || missing.length === 0) return
		asked = true
		openModal()
	})

	async function save() {
		for (const name of inputs) {
			const path = draft[name]
			if (path) await pick(name, path)
		}
		open = false
	}

	async function onConnected(connectedWorkspace: string, path: string) {
		const name = connectingFor
		connectingFor = undefined
		if (connectedWorkspace !== workspace) return
		await servers.refetch()
		if (name) draft[name] = path
	}

	function serverItems(name: string): Item[] {
		const current = pathOf(values[name])
		return [
			...serversFor(name).map((path) => ({
				displayName: path,
				icon: McpServerIcon,
				iconProps: { icon: icons[path], size: 14 },
				extra: path === current ? checkMark : undefined,
				action: () => void pick(name, path)
			})),
			{
				displayName: 'Connect a server',
				icon: Plus,
				separatorTop: serversFor(name).length > 0,
				action: () => openModal(name)
			}
		]
	}

	// Re-listed on each open: a server can be connected elsewhere in the meantime.
	async function items(): Promise<Item[]> {
		await servers.refetch()
		return inputs.length === 1
			? serverItems(inputs[0]).map((item, i) =>
					i === 0 ? { ...item, sectionTitle: `${labels[inputs[0]]} server` } : item
				)
			: inputs.map((name) => ({
					displayName: `${labels[name]}: ${pathOf(values[name]) ?? 'pick your server'}`,
					icon: McpServerIcon,
					iconProps: { icon: icons[pathOf(values[name]) ?? ''], size: 14 },
					submenuItems: serverItems(name)
				}))
	}

	const label = $derived(
		`${missing.length > 0 ? 'Pick ' : ''}${inputs.length === 1 ? 'MCP' : 'MCPs'}`
	)
	const title = $derived(
		inputs.map((name) => `${labels[name]}: ${pathOf(values[name]) ?? 'not picked'}`).join('\n')
	)
</script>

{#snippet checkMark()}
	<Check size={14} class="ml-auto shrink-0 text-secondary" />
{/snippet}

<DropdownV2
	{items}
	placement="top-start"
	fixedHeight={false}
	customWidth={300}
	triggerLabel="MCP connections"
	class="min-w-0 max-w-full"
>
	{#snippet buttonReplacement()}
		<Button
			nonCaptureEvent
			unifiedSize="2xs"
			variant="subtle"
			{title}
			wrapperClasses="min-w-0 shrink"
			btnClasses={missing.length === 0
				? 'min-w-0 font-normal text-secondary'
				: 'min-w-0 bg-yellow-50 dark:bg-yellow-900/30 text-yellow-800 dark:text-yellow-300'}
			startIcon={{ icon: Plug }}
			endIcon={{ icon: ChevronDown }}
		>
			{label}
		</Button>
	{/snippet}
</DropdownV2>

<Modal
	title="MCP connections"
	trail={connectingFor
		? [
				{ label: 'MCP connections', onclick: () => (connectingFor = undefined) },
				{ label: `${labels[connectingFor]} connection` }
			]
		: undefined}
	description={connectingFor
		? undefined
		: `This ${subject} reaches these services as you, through the MCP connections below. Change any of them if needed, now or later from the MCP button below the message box.`}
	bind:open
	enterConfirms={false}
>
	{#if connectingFor && workspace}
		<!-- The form takes the window over, as in the session chat's MCP settings: a card inside
		     the window would leave two surfaces, each with its own way out. -->
		<McpConnect bordered={false} {workspace} {onConnected} />
	{:else}
		<div class="flex flex-col gap-4">
			{#each inputs as name (name)}
				<div class="flex flex-col gap-1">
					<span class="flex items-center gap-2 text-emphasis text-xs font-semibold">
						<McpServerIcon icon={draft[name] ? icons[draft[name]] : undefined} size={16} />
						{labels[name]}
					</span>
					<Select
						items={serversFor(name).map((path) => ({ label: path, value: path }))}
						bind:value={() => draft[name], (v) => (draft[name] = v)}
						placeholder={serversFor(name).length > 0 ? 'Pick your server' : 'No server yet'}
						noItemsMsg="No {labels[name]} server you can use yet"
					>
						{#snippet bottomSnippet({ close })}
							<!-- As FolderPicker's "Create folder": the way to add one ends the list. -->
							<button
								class="sticky py-2 px-4 w-full text-xs font-medium hover:bg-surface-hover flex items-center justify-center gap-2 border-t border-border-light"
								onclick={() => {
									close()
									connectingFor = name
								}}
							>
								<Plus size={16} />
								Connect a server
							</button>
						{/snippet}
					</Select>
				</div>
			{/each}
		</div>
	{/if}
	{#snippet actions()}
		{#if !connectingFor}
			<Button variant="accent" disabled={inputs.some((name) => !draft[name])} onClick={save}>
				Use these servers
			</Button>
		{/if}
	{/snippet}
</Modal>
