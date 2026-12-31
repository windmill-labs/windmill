<script lang="ts">
	import type { Writable } from 'svelte/store'
	import { resource } from 'runed'
	import { SettingService, type ClientIpDiagnostics } from '$lib/gen'
	import { Alert, Button } from '../common'
	import Toggle from '../Toggle.svelte'
	import Label from '../Label.svelte'
	import { Plus } from 'lucide-svelte'
	import { instanceSettingsSaved } from '../instanceSettings'

	interface Props {
		values: Writable<Record<string, any>>
		/** Without a valid license a stored list stays enforced, and may only be turned off. */
		licensed: boolean
	}

	let { values, licensed }: Props = $props()

	const KEY = 'instance_ip_allowlist'

	const CATEGORIES = [
		{
			key: 'webhooks',
			label: 'Webhooks',
			description:
				'Runs of a script or flow by path or hash called with a token (jobs/run, run_wait_result, run_and_stream), native trigger deliveries included, their results, resume and cancel links of approval steps, and webhook captures.'
		},
		{ key: 'http_routes', label: 'HTTP routes', description: 'Every route under /api/r/.' },
		{
			key: 'push_callbacks',
			label: 'Push and chat callbacks',
			description:
				'GitHub and GitLab webhooks, GCP Pub/Sub and Azure Event Grid pushes, Slack and Teams callbacks. Native trigger deliveries are webhooks.'
		},
		{
			key: 'public_apps',
			label: 'Public apps',
			description: 'Public app pages and the runs they start (apps_u, jobs_u, resources_u).'
		},
		{
			key: 'agent_workers',
			label: 'Agent workers',
			description:
				'The agent worker protocol, not the route that creates agent tokens. Their jobs reach the API with their job token, which always passes.'
		}
	] as const

	type Form = { enabled: boolean; allowed: string; exempt: string[]; prefixes: string }

	const diagnostics = resource(
		() => $instanceSettingsSaved,
		(): Promise<ClientIpDiagnostics> => SettingService.getClientIpDiagnostics()
	)
	let status = $derived(diagnostics.current)
	let ownIp = $derived(status?.enforced_client_ip ?? undefined)
	let trustExplicit = $derived(status ? !status.private_ranges_trusted : true)
	let disabled = $derived(!licensed)

	function lines(s: string): string[] {
		return s
			.split(/[\n,]/)
			.map((l) => l.trim())
			.filter((l) => l)
	}

	type ExemptRule = { category?: string; path_prefix?: string; [field: string]: unknown }

	function toForm(v: any): Form {
		const rules: ExemptRule[] = v?.exempt ?? []
		return {
			enabled: v?.enabled ?? false,
			allowed: (v?.allowed ?? []).join('\n'),
			exempt: rules.flatMap((r) => (r.category ? [r.category] : [])),
			prefixes: rules.flatMap((r) => (r.path_prefix ? [r.path_prefix] : [])).join('\n')
		}
	}

	// Each rule is rebuilt from the stored one when it is still selected, so fields this form
	// does not edit survive a save.
	function serialize(f: Form): any | undefined {
		const allowed = lines(f.allowed)
		const prefixes = lines(f.prefixes)
		if (!f.enabled && allowed.length === 0 && f.exempt.length === 0 && prefixes.length === 0) {
			return undefined
		}
		const stored: ExemptRule[] = $values[KEY]?.exempt ?? []
		const exempt: ExemptRule[] = [
			...f.exempt.map((c) => stored.find((r) => r.category === c) ?? { category: c }),
			...prefixes.map((p) => stored.find((r) => r.path_prefix === p) ?? { path_prefix: p })
		]
		// Key order as jsonb stores it (shorter keys first), so an untouched list shows no diff.
		return { exempt, allowed, enabled: f.enabled }
	}

	let form = $state<Form>(toForm(undefined))
	let lastSynced: string | undefined = undefined

	$effect(() => {
		const cur = JSON.stringify($values[KEY] ?? null)
		if (cur === lastSynced) return
		lastSynced = cur
		form = toForm($values[KEY])
	})

	$effect(() => {
		const next = serialize(form)
		if (lastSynced === undefined) return
		const nextStr = JSON.stringify(next ?? null)
		if (nextStr === JSON.stringify(serialize(toForm($values[KEY])) ?? null)) return
		lastSynced = nextStr
		$values[KEY] = next
	})

	let ownIpListed = $derived(
		ownIp != undefined && lines(form.allowed).some((l) => l === ownIp || l === `${ownIp}/32`)
	)

	function toggleCategory(key: string, on: boolean) {
		form.exempt = on ? [...new Set([...form.exempt, key])] : form.exempt.filter((k) => k !== key)
	}
</script>

<div class="flex flex-col gap-4 p-4 rounded-md border">
	{#if !trustExplicit}
		<Alert type="warning" title="Name your trusted proxies first">
			The allowlist needs your reverse proxies named in Trusted proxies above, and saved, none of them
			a whole private range such as 10.0.0.0/8: every host of a trusted network, a Windmill job
			included, could claim an allowlisted address.
		</Alert>
	{/if}
	{#if status?.attributed?.cloudflare}
		<Alert type="info" title="Behind Cloudflare, this list sees the Cloudflare edge">
			Cloudflare's ranges are trusted for audit entries only: anyone can put their own Cloudflare
			zone in front of your origin and send it any <code>CF-Connecting-IP</code>. To restrict who
			reaches an origin behind Cloudflare, use Cloudflare Access or authenticated origin pulls.
		</Alert>
	{/if}

	<Toggle
		bind:checked={form.enabled}
		disabled={!form.enabled && (disabled || !trustExplicit)}
		options={{
			right: 'Only accept API requests from the addresses below',
			rightTooltip:
				"Checked before authentication, against the client IP that token IP allowlists use. Windmill's own traffic always passes: loopback, the trusted proxies, worker processes and requests carrying a job token. So do the health checks and the public signing keys listed below."
		}}
	/>

	<Label label="Allowed IPs and CIDRs">
		<textarea
			rows="4"
			{disabled}
			placeholder={'203.0.113.0/24\n2001:db8::/48'}
			bind:value={form.allowed}
		></textarea>
		<div class="flex items-center gap-2 text-2xs text-secondary">
			{#if ownIp}
				<span>This request comes from <code>{ownIp}</code>.</span>
				{#if !ownIpListed}
					<Button
						unifiedSize="xs"
						variant="subtle"
						startIcon={{ icon: Plus }}
						{disabled}
						onclick={() => (form.allowed = [...lines(form.allowed), ownIp].join('\n'))}
					>
						Add it
					</Button>
				{/if}
			{/if}
			<span
				>A list that leaves out your own address is refused, so saving it cannot lock you out.</span
			>
		</div>
	</Label>

	<div class="flex flex-col gap-2">
		<span class="text-xs font-semibold text-emphasis">Reachable from anywhere</span>
		<span class="text-xs text-secondary">
			What outside systems call. Each still needs its own token or secret. Browser sign-in callbacks
			come from the user's address and need no exemption.
		</span>
		<span class="text-xs text-secondary">
			Always reachable, whatever is selected: the health checks that load balancers and Kubernetes
			probes call (<code>/api/version</code>, <code>/api/health/status</code>,
			<code>/api/min_keep_alive_version</code>) and the public signing keys the editor services
			fetch (<code>/api/debug/jwks</code>). They reveal nothing.
		</span>
		{#each CATEGORIES as c (c.key)}
			<Toggle
				size="xs"
				{disabled}
				checked={form.exempt.includes(c.key)}
				on:change={(e) => toggleCategory(c.key, e.detail)}
				options={{ right: c.label, rightTooltip: c.description }}
			/>
		{/each}
	</div>

	<Label label="Other path prefixes reachable from anywhere">
		<textarea
			rows="2"
			{disabled}
			placeholder="/api/w/main/jobs/run/p/u/admin/webhook"
			bind:value={form.prefixes}
		></textarea>
		<span class="text-2xs text-hint"
			>One per line, under /api/, matched on whole path segments.</span
		>
	</Label>

	<div class="text-2xs text-secondary">
		Locked out? Restart the server with <code>INSTANCE_IP_ALLOWLIST_DISABLED=true</code>, or turn it
		off in the database, which every server picks up within seconds:
		<code
			>UPDATE global_settings SET value = jsonb_set(value, '{'{'}enabled{'}'}', 'false') WHERE name
			= 'instance_ip_allowlist';</code
		>
	</div>
</div>
