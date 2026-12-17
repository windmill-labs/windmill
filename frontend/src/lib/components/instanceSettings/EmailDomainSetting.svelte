<script lang="ts">
	import { onDestroy } from 'svelte'
	import type { Writable } from 'svelte/store'
	import { CheckCircle2, CircleStop, Loader2, Mail, TriangleAlert, XCircle } from 'lucide-svelte'
	import {
		SettingService,
		type EmailDomainCheckStep,
		type EmailDomainTest,
		type GetEmailDomainTestEmailResponse
	} from '$lib/gen'
	import { displayDate } from '$lib/utils'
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
	const TEST_DURATION_MS = 10 * 60 * 1000

	let domain = $derived(($values['email_domain'] ?? '') as string)
	let saved = $derived(domain !== '' && domain === savedValue)

	let checking = $state(false)
	let check = $state<{ domain: string; steps: EmailDomainCheckStep[] } | undefined>()
	let starting = $state(false)
	let test = $state<
		| (EmailDomainTest & {
				domain: string
				status: 'waiting' | 'received' | 'expired'
				email?: GetEmailDomainTestEmailResponse
		  })
		| undefined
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

	function stopTest() {
		clearTimeout(timer)
		test = undefined
	}

	async function poll(id: string, deadline: number) {
		// A failed poll is retried: the server restarts shortly after the domain is saved.
		const email = await SettingService.getEmailDomainTestEmail({ id }).catch(() => null)
		if (test?.id !== id || test.status !== 'waiting') return
		if (email) {
			test.email = email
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
		<CheckCircle2 size={16} class="shrink-0 text-green-500" aria-label="OK" />
	{:else if status === 'warning'}
		<TriangleAlert size={16} class="shrink-0 text-yellow-500" aria-label="Warning" />
	{:else if status === 'error'}
		<XCircle size={16} class="shrink-0 text-red-500" aria-label="Error" />
	{:else}
		<Loader2 size={16} class="shrink-0 animate-spin text-tertiary" aria-label="Waiting" />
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
						From {test.email?.from} at {displayDate(test.email?.received_at, true, false)}. Windmill
						receives emails sent to {domain}.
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
					<div class="flex items-center gap-1">
						<span class="font-semibold text-emphasis">Waiting for an email</span>
						<Tooltip>
							<Button
								variant="subtle"
								unifiedSize="2xs"
								iconOnly
								startIcon={{ icon: CircleStop }}
								onclick={stopTest}
								aria-label="Stop waiting"
							/>
							{#snippet text()}Stop waiting{/snippet}
						</Tooltip>
					</div>
					<span>
						Send any email to this address from your own mailbox. This page waits for it for 10
						minutes.
					</span>
					<ClipboardPanel content={test.address} />
				{/if}
			</div>
		</div>
	{/if}
</div>
