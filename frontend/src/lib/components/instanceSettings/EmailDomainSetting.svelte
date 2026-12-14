<script lang="ts">
	import { onDestroy } from 'svelte'
	import type { Writable } from 'svelte/store'
	import { CheckCircle2, Loader2, Mail, TriangleAlert, XCircle } from 'lucide-svelte'
	import { SettingService, type EmailDomainCheckStep, type EmailDomainTest } from '$lib/gen'
	import { Button } from '../common'
	import ClipboardPanel from '../details/ClipboardPanel.svelte'
	import Tooltip from '../meltComponents/Tooltip.svelte'
	import TextInput from '../text_input/TextInput.svelte'

	interface Props {
		values: Writable<Record<string, any>>
		/** The domain as last loaded or saved: the one the server receives emails for. */
		savedValue?: unknown
		valid: boolean
		placeholder?: string
	}

	let { values, savedValue, valid, placeholder }: Props = $props()

	const POLL_INTERVAL_MS = 2000
	// The server forgets a test after 10 minutes.
	const TEST_DURATION_MS = 10 * 60 * 1000

	let domain = $derived(($values['email_domain'] ?? '') as string)
	let saved = $derived(domain !== '' && domain === savedValue)

	let checking = $state(false)
	let check = $state<{ domain: string; steps: EmailDomainCheckStep[] } | undefined>()
	let starting = $state(false)
	let test = $state<
		(EmailDomainTest & { domain: string; status: 'waiting' | 'received' | 'expired' }) | undefined
	>()
	let error = $state<string | undefined>()
	let timer: ReturnType<typeof setTimeout> | undefined
	onDestroy(() => {
		clearTimeout(timer)
		test = undefined
	})

	function describeError(e: any): string {
		return e?.body || e?.message || String(e)
	}

	async function runCheck() {
		const checked = domain
		checking = true
		error = undefined
		try {
			const steps = await SettingService.checkEmailDomain({ requestBody: { domain: checked } })
			check = { domain: checked, steps }
		} catch (e) {
			error = describeError(e)
		} finally {
			checking = false
		}
	}

	async function startTest() {
		const tested = domain
		clearTimeout(timer)
		starting = true
		error = undefined
		test = undefined
		try {
			const started = await SettingService.startEmailDomainTest()
			test = { ...started, domain: tested, status: 'waiting' }
			poll(started.id, Date.now() + TEST_DURATION_MS)
		} catch (e) {
			error = describeError(e)
		} finally {
			starting = false
		}
	}

	async function poll(id: string, deadline: number) {
		// A failed poll is retried: the server restarts shortly after the domain is saved.
		const received = await SettingService.isEmailDomainTestReceived({ id }).catch(() => false)
		if (test?.id !== id) return
		if (received) {
			test.status = 'received'
		} else if (Date.now() > deadline) {
			test.status = 'expired'
		} else {
			timer = setTimeout(() => poll(id, deadline), POLL_INTERVAL_MS)
		}
	}
</script>

{#snippet statusIcon(status: EmailDomainCheckStep['status'] | 'waiting')}
	{#if status === 'ok'}
		<CheckCircle2 size={14} class="shrink-0 mt-0.5 text-green-600" aria-label="OK" />
	{:else if status === 'warning'}
		<TriangleAlert size={14} class="shrink-0 mt-0.5 text-yellow-500" aria-label="Warning" />
	{:else if status === 'error'}
		<XCircle size={14} class="shrink-0 mt-0.5 text-red-500" aria-label="Error" />
	{:else}
		<Loader2 size={14} class="shrink-0 mt-0.5 animate-spin text-tertiary" aria-label="Waiting" />
	{/if}
{/snippet}

<div class="flex flex-col gap-3">
	<TextInput
		inputProps={{ type: 'text', id: 'email_domain', placeholder }}
		bind:value={$values['email_domain']}
		class="max-w-lg"
	/>

	{#if domain !== '' && valid}
		<div class="flex items-center gap-2">
			<Button variant="default" unifiedSize="sm" onclick={runCheck} loading={checking}>
				Check setup
			</Button>
			<Tooltip disablePopup={saved}>
				<Button
					variant="default"
					unifiedSize="sm"
					onclick={startTest}
					loading={starting}
					disabled={!saved}
					startIcon={{ icon: Mail }}
				>
					Test with an email
				</Button>
				{#snippet text()}
					Save the domain to test it with an email.
				{/snippet}
			</Tooltip>
		</div>
	{/if}

	{#if error}
		<span class="text-xs text-red-600 dark:text-red-400">{error}</span>
	{/if}

	{#if check && check.domain === domain}
		<ul class="flex flex-col gap-2 text-xs">
			{#each check.steps as step (step.label)}
				<li class="flex gap-2">
					{@render statusIcon(step.status)}
					<div class="min-w-0 break-words">
						<span class="font-semibold text-emphasis">{step.label}</span>
						<div class="text-secondary">{step.message}</div>
					</div>
				</li>
			{/each}
		</ul>
	{/if}

	{#if test && saved && test.domain === domain}
		<div class="flex gap-2 text-xs">
			{@render statusIcon(
				test.status === 'received' ? 'ok' : test.status === 'expired' ? 'error' : 'waiting'
			)}
			<div class="min-w-0 flex flex-col gap-1 text-secondary">
				{#if test.status === 'received'}
					<span class="font-semibold text-emphasis">Test email received</span>
					<span>
						Windmill receives emails sent to {domain}.
						{#if test.sent}
							This email came from your instance SMTP server. If that server is on your own network,
							also send one from an outside mailbox.
						{/if}
					</span>
				{:else if test.status === 'expired'}
					<span class="font-semibold text-emphasis">No email received after 10 minutes</span>
					<span>
						Check the sender's mailbox for a bounce message, then see the
						<a
							target="_blank"
							href="https://www.windmill.dev/docs/triggers/email_triggers#troubleshooting"
							>troubleshooting guide</a
						>.
					</span>
				{:else}
					<span class="font-semibold text-emphasis">Waiting for an email</span>
					<span>
						{#if test.sent}
							Windmill sent an email to this address through your instance SMTP server. You can also
							send one from your own mailbox.
						{:else}
							Send any email to this address from your own mailbox. It is valid for 10 minutes.
						{/if}
					</span>
					<ClipboardPanel content={test.address} />
					{#if test.send_error}
						<span class="text-yellow-600 dark:text-yellow-500 break-words">
							Windmill could not send it through your instance SMTP server: {test.send_error}
						</span>
					{/if}
				{/if}
			</div>
		</div>
	{/if}
</div>
