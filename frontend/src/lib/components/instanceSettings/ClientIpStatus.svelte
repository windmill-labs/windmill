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

	// Only private peers are worth naming in TRUSTED_PROXIES: an attributed-only public one is a
	// Cloudflare edge, shared with every Cloudflare customer, which no allowlist may trust.
	const PRIVATE_V4 = /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/
	function isPrivate(ip: string): boolean {
		return PRIVATE_V4.test(ip) || /^f[cd][0-9a-f]{2}:/i.test(ip)
	}
	let privateAttributedOnly = $derived(
		status?.forwarders.filter((f) => f.attributed_only && isPrivate(f.peer)) ?? []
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
			{#if status.non_proxies}
				<div>
					<span class="text-secondary">Never trusted, as Windmill workers or debuggers:</span>
					{status.non_proxies.length ? status.non_proxies.join(', ') : 'none registered yet'}
				</div>
			{/if}
			{#if status.client_ip_header}
				<div>
					<span class="text-secondary">Client IP header:</span>
					<code>{status.client_ip_header}</code>
				</div>
			{/if}
		</div>

		{#if $enterpriseLicense && !status.trusted_proxies_set && privateAttributedOnly.length > 0}
			<Alert type="info" title="Token IP allowlists see the proxy's address">
				<code>TRUSTED_PROXIES</code> is unset, so audit entries and the login rate limit believe the
				proxies on private addresses, but token IP allowlists do not: a host on a private network
				could name any address. To restrict tokens by client address, set
				<code>TRUSTED_PROXIES</code> to your proxies' addresses (for example
				<code>{privateAttributedOnly[0].peer}</code>, or the subnet of your load balancer). Never
				list Cloudflare's ranges there: use <code>TRUST_CLOUDFLARE</code>.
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
								{#if f.non_proxy && f.requests >= 100}
									<Badge color="yellow">Nothing (Windmill worker, or a proxy on its host?)</Badge>
								{:else if f.non_proxy}
									<Badge color="gray">Nothing (Windmill worker)</Badge>
								{:else if f.attributed_only}
									<Badge color="blue">Audit and rate limits</Badge>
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
				or a client sending forwarding headers of its own, which are ignored. A Windmill worker or
				debugger there means a job sent them, unless it forwards on many requests: a reverse proxy
				sharing a worker's address is then never trusted, so name it in <code>TRUSTED_PROXIES</code>.
			</div>
		{:else}
			<div class="text-xs text-secondary">
				No request with forwarding headers from an untrusted peer since this server started.
			</div>
		{/if}
	</div>
{/if}
