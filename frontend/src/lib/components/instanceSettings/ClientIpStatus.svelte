<script lang="ts">
	import { SettingService, type ClientIpDiagnostics, type ClientIpTrustView } from '$lib/gen'
	import { Alert, Badge } from '$lib/components/common'
	import DataTable from '$lib/components/table/DataTable.svelte'
	import Head from '$lib/components/table/Head.svelte'
	import Cell from '$lib/components/table/Cell.svelte'
	import { displayDate } from '$lib/utils'
	import { resource } from 'runed'
	import { enterpriseLicense } from '$lib/stores'

	const diagnostics = resource(
		() => null,
		(): Promise<ClientIpDiagnostics> => SettingService.getClientIpDiagnostics()
	)
	let status = $derived(diagnostics.current)
	let loadError = $derived.by(() => {
		const e: any = diagnostics.error
		return e ? (e.body ?? e.message ?? String(e)) : undefined
	})

	// The proxy this very request came through, to name in TRUSTED_PROXIES: only a private one,
	// since a public one trusted for attribution is a Cloudflare edge no allowlist may trust.
	const PRIVATE_V4 = /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/
	function isPrivate(ip: string): boolean {
		return PRIVATE_V4.test(ip) || /^f[cd][0-9a-f]{2}:/i.test(ip)
	}
	let ownProxy = $derived(
		status?.peer &&
			status.forwarding_header != undefined &&
			status.client_ip !== status.peer &&
			isPrivate(status.peer)
			? status.peer
			: undefined
	)
	let ownRequestUntrusted = $derived(
		status?.forwarding_header != undefined && status.client_ip === status.peer
	)

	function describe(view: ClientIpTrustView): string {
		const parts = [...view.networks]
		for (const h of view.hosts) {
			parts.push(
				h.addresses.length ? `${h.name} (${h.addresses.join(', ')})` : `${h.name} (unresolved)`
			)
		}
		if (view.cloudflare) parts.push('Cloudflare')
		return parts.length ? parts.join(', ') : 'no proxy'
	}
</script>

{#if loadError}
	<Alert type="error" title="Could not load the client IP status">{loadError}</Alert>
{:else if status}
	<div class="flex flex-col gap-4">
		{#if ownRequestUntrusted}
			<Alert type="warning" title="Your own request came through a proxy Windmill does not trust">
				It arrived from <code>{status.peer}</code> with the forwarding header
				<code>{status.forwarding_header}</code>, so Windmill records <code>{status.peer}</code> as
				the client of every request through it. Add that address (or its network) to the
				<code>TRUSTED_PROXIES</code> environment variable of the server, or set
				<code>TRUST_CLOUDFLARE=true</code> if it is Cloudflare.
			</Alert>
		{/if}

		<div class="flex flex-col gap-1 text-xs text-primary">
			<div>
				<span class="text-secondary">This request:</span>
				{#if status.peer}
					connection from <code>{status.peer}</code>, recorded as
					<code>{status.client_ip}</code>
					{#if status.enforced_client_ip !== status.client_ip}
						(token IP allowlists see <code>{status.enforced_client_ip}</code>)
					{/if}
				{:else}
					the server cannot tell
				{/if}
			</div>
			{#if status.attributed}
				<div>
					<span class="text-secondary">Trusted for audit entries and login rate limits:</span>
					{describe(status.attributed)}
				</div>
				<div>
					<span class="text-secondary">Trusted for token IP allowlists:</span>
					{describe(status.enforced)}
				</div>
			{:else}
				<div>
					<span class="text-secondary">Trusted proxies:</span>
					{describe(status.enforced)}
				</div>
			{/if}
			{#if status.client_ip_header}
				<div>
					<span class="text-secondary">Client IP header:</span>
					<code>{status.client_ip_header}</code>
				</div>
			{/if}
		</div>

		{#if !status.trusted_proxies_set}
			<Alert type="warning" title="Any host on your private network is trusted as a proxy">
				<code>TRUSTED_PROXIES</code> is unset, so Windmill believes the forwarding headers of every
				private address, which is where your ingress or load balancer reaches it from. A host on that
				network, a Windmill job included, can therefore name its own client address in audit logs, for
				the login rate limit{#if $enterpriseLicense}
					and for token IP allowlists: a leaked token stays restricted for an outsider, not for someone
					who can run a job{/if}. Set <code>TRUSTED_PROXIES</code> (Helm:
				<code>windmill.trustedProxies</code>) to your proxies' addresses to trust only them{#if ownProxy}, for example
					<code>{ownProxy}</code>, the proxy this page came through, or its subnet{/if}. Never list
				Cloudflare's ranges there: use <code>TRUST_CLOUDFLARE</code>.
			</Alert>
		{/if}

		{#if status.forwarders.length > 0}
			<DataTable size="xs">
				<Head>
					<tr>
						<Cell head first>Peer sending forwarding headers</Cell>
						<Cell head>Believed by</Cell>
						<Cell head>Requests</Cell>
						<Cell head last>Last seen</Cell>
					</tr>
				</Head>
				<tbody>
					{#each status.forwarders as f (f.peer)}
						<tr>
							<Cell first><span class="font-mono text-xs">{f.peer}</span></Cell>
							<Cell>
								{#if f.attributed_only}
									<Badge color="blue">Audit and rate limits (Cloudflare)</Badge>
								{:else}
									<Badge color="red">Nothing</Badge>
								{/if}
							</Cell>
							<Cell>{f.requests}</Cell>
							<Cell last>{displayDate(f.last_seen)}</Cell>
						</tr>
					{/each}
				</tbody>
			</DataTable>
			<div class="text-2xs text-secondary">
				Seen by the server answering this page since it started. A peer believed by nothing is
				recorded as the client: either a proxy missing from <code>TRUSTED_PROXIES</code>
				or a client sending forwarding headers of its own, which are ignored.
			</div>
		{:else}
			<div class="text-xs text-secondary">
				No request with forwarding headers from an untrusted peer since this server started.
			</div>
		{/if}
	</div>
{/if}
