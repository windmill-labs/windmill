<script lang="ts">
	import { SettingService, type ClientIpDiagnostics, type ClientIpTrustView } from '$lib/gen'
	import { Alert, Badge, Skeleton } from '$lib/components/common'
	import DataTable from '$lib/components/table/DataTable.svelte'
	import Head from '$lib/components/table/Head.svelte'
	import Cell from '$lib/components/table/Cell.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import { displayDate } from '$lib/utils'
	import { resource } from 'runed'
	import { enterpriseLicense } from '$lib/stores'
	import { instanceSettingsSaved } from '$lib/components/instanceSettings'
	import { appendTrustedProxy, clientIpHeaderError, trustedProxiesErrors } from '$lib/clientIpTrust'
	import type { Writable } from 'svelte/store'

	interface Props {
		values: Writable<Record<string, any>>
		loading: boolean
	}

	let { values, loading }: Props = $props()

	// Refetched after a save: the server answering applies a change before it responds.
	const diagnostics = resource(
		() => $instanceSettingsSaved,
		(): Promise<ClientIpDiagnostics> => SettingService.getClientIpDiagnostics()
	)
	let status = $derived(diagnostics.current)
	let configuration = $derived(status?.configuration)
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

	let trustedProxiesFromEnv = $derived(configuration?.trusted_proxies.from_env ?? false)
	let proxiesErrors = $derived(trustedProxiesErrors($values?.trusted_proxies))
	let headerError = $derived(clientIpHeaderError($values?.client_ip_header))

	/** The address to offer under "Trust this proxy", unless saving it would be refused. */
	function trustable(ip: string | undefined): string | undefined {
		if (!ip || trustedProxiesFromEnv || trustedProxiesErrors(ip).length > 0) return undefined
		return ip
	}
	/** `keepDefault`: add the proxy to the private ranges trusted by default, rather than narrow
	 * the trust to it alone, which is what the warning about that default asks for. */
	function trustAction(ip: string | undefined, keepDefault: boolean) {
		const t = trustable(ip)
		if (!t) return []
		return [
			{
				label: `Trust ${t}`,
				variant: 'default' as const,
				onClick: () => {
					$values.trusted_proxies = appendTrustedProxy($values.trusted_proxies, t, keepDefault)
				}
			}
		]
	}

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

{#snippet fromEnv(variable: string, value: string, stored: unknown)}
	<div class="text-xs text-primary">
		{#if value}<code>{value}</code>{:else}<span class="text-secondary">empty</span>{/if}
		<div class="text-2xs text-secondary mt-1">
			Set by the <code>{variable}</code> environment variable of the server{#if variable === 'TRUSTED_PROXIES'}{' '}(Helm:
				<code>windmill.trustedProxies</code>){/if}, which takes precedence. Unset it to edit it
			here.
			{#if stored !== undefined && stored !== null && stored !== ''}
				A value is also saved here (<code>{typeof stored === 'boolean'
						? stored
							? 'on'
							: 'off'
						: String(stored)}</code>); it applies once the variable is unset.
			{/if}
		</div>
	</div>
{/snippet}

{#if loadError}
	<Alert type="error" title="Could not load the client IP status">{loadError}</Alert>
{:else if status && configuration}
	<div class="flex flex-col gap-6">
		{#if !$enterpriseLicense}
			<Alert type="info" title="Mostly used by Enterprise features">
				Audit logs and token IP allowlists, which record and check the client IP, are Enterprise
				features. On this edition it only keys the per-IP login rate limit, when
				<code>LOGIN_RATE_LIMIT_PER_IP</code> is set.
			</Alert>
		{/if}
		{#if ownRequestUntrusted}
			<Alert
				type="warning"
				title="Your own request came through a proxy Windmill does not trust"
				actions={trustAction(status.peer ?? undefined, true)}
			>
				It arrived from <code>{status.peer}</code> with the forwarding header
				<code>{status.forwarding_header}</code>, so Windmill records <code>{status.peer}</code> as the
				client of every request through it. Add that address (or its network) to the trusted proxies
				below, or turn on Trust Cloudflare if it is Cloudflare.
			</Alert>
		{/if}

		{#if status.private_ranges_trusted}
			<Alert
				type="warning"
				title="Any host on your private network is trusted as a proxy"
				actions={trustAction(ownProxy, false)}
			>
				{status.trusted_proxies_set
					? 'The trusted proxies include a whole private range'
					: 'No trusted proxies are configured'}, so Windmill believes the forwarding headers of every
				address in it, which is where your ingress or load balancer reaches it from. A host on
				that network, a Windmill job included, can therefore name its own client address in audit
				logs, for the login rate limit{#if $enterpriseLicense}{' '}and for token IP allowlists: a
					leaked token stays restricted for an outsider, not for someone who can run a job{/if}.
				List your proxies' addresses below to trust only them{#if ownProxy}, for example
					<code>{ownProxy}</code>, the proxy this page came through, or its subnet{/if}.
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

		{#if loading || !$values}
			<Skeleton layout={[[2.5], 1, [2.5], 1, [2.5]]} />
		{:else}
			<div class="flex flex-col gap-1">
				<label for="trusted_proxies" class="text-xs font-semibold text-emphasis">
					Trusted proxies
				</label>
				<div class="text-xs text-secondary">
					The proxies whose forwarding headers are believed, comma-separated: IP addresses, CIDRs,
					hostnames (re-resolved every 15 seconds, such as a compose service) and
					<code>private</code> for loopback and the private ranges. <code>none</code> trusts no proxy.
					Empty trusts loopback and the private ranges. Never list Cloudflare's ranges here: turn on
					Trust Cloudflare.
				</div>
				{#if trustedProxiesFromEnv}
					{@render fromEnv(
						'TRUSTED_PROXIES',
						configuration.trusted_proxies.value ?? '',
						$values.trusted_proxies
					)}
				{:else}
					<TextInput
						inputProps={{
							type: 'text',
							id: 'trusted_proxies',
							placeholder: 'private (default)'
						}}
						bind:value={$values.trusted_proxies}
						error={proxiesErrors.length > 0}
						class="max-w-lg"
					/>
					{#each proxiesErrors as e, i (i)}
						<span class="text-red-600 dark:text-red-400 text-2xs">{e}</span>
					{/each}
				{/if}
			</div>

			<div class="flex flex-col gap-1">
				<span class="text-xs font-semibold text-emphasis">Trust Cloudflare</span>
				<div class="text-xs text-secondary">
					Also believe Cloudflare's published ranges, and the <code>CF-Connecting-IP</code> they send,
					for audit entries and login rate limits. Token IP allowlists never trust them: any Cloudflare
					customer's Worker sends from those ranges with headers of its choosing.
				</div>
				{#if configuration.trust_cloudflare.from_env}
					{@render fromEnv(
						'TRUST_CLOUDFLARE',
						String(configuration.trust_cloudflare.value),
						$values.trust_cloudflare
					)}
				{:else}
					<Toggle
						bind:checked={$values.trust_cloudflare}
						id="trust_cloudflare"
						ariaLabel="Trust Cloudflare"
					/>
				{/if}
			</div>

			<div class="flex flex-col gap-1">
				<label for="client_ip_header" class="text-xs font-semibold text-emphasis">
					Client IP header
				</label>
				<div class="text-xs text-secondary">
					A header the edge in front of Windmill overwrites on every request, read instead of
					<code>X-Forwarded-For</code>: <code>CloudFront-Viewer-Address</code>,
					<code>CF-Connecting-IP</code>, or an nginx <code>X-Real-IP</code>. Leave it empty unless
					the edge sets it on every request, or clients can name their own address.
				</div>
				{#if configuration.client_ip_header.from_env}
					{@render fromEnv(
						'CLIENT_IP_HEADER',
						configuration.client_ip_header.value ?? '',
						$values.client_ip_header
					)}
				{:else}
					<TextInput
						inputProps={{ type: 'text', id: 'client_ip_header', placeholder: 'X-Forwarded-For' }}
						bind:value={$values.client_ip_header}
						error={headerError}
						class="max-w-lg"
					/>
					{#if headerError}
						<span class="text-red-600 dark:text-red-400 text-2xs">{headerError}</span>
					{/if}
				{/if}
			</div>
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
				recorded as the client: either a proxy missing from the trusted proxies or a client sending
				forwarding headers of its own, which are ignored.
			</div>
		{:else}
			<div class="text-xs text-secondary">
				No request with forwarding headers from an untrusted peer since this server started.
			</div>
		{/if}
	</div>
{/if}
