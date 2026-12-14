<script lang="ts">
	import type { Writable } from 'svelte/store'
	import { enterpriseLicense } from '$lib/stores'
	import Toggle from '../Toggle.svelte'
	import TextInput from '../text_input/TextInput.svelte'
	import CriticalAlertChannels from './CriticalAlertChannels.svelte'
	import Select from '../select/Select.svelte'
	import MultiSelect from '../select/MultiSelect.svelte'
	import { Badge } from '../common'
	import { AiService, SettingService, UserService, type AIConfig } from '$lib/gen'
	import {
		estimateCost,
		formatUsd,
		priceSpend,
		resolveModelPrice
	} from '../copilot/modelPricing'
	import { resource } from 'runed'

	interface Props {
		values: Writable<Record<string, any>>
		openSmtpSettings?: () => void
		oauths?: Record<string, any>
	}

	let { values, openSmtpSettings, oauths }: Props = $props()

	const KEY = 'security_monitor'

	// Mirrors `RULES` in backend/windmill-common/src/security_monitor_oss.rs.
	const RULES: {
		id: string
		label: string
		description: string
		defaultEnabled: boolean
		severity: 'high' | 'medium'
		defaultThreshold?: number
		thresholdLabel?: string
		/** Whose actions an exemption skips. Absent where the subject is chosen by an attacker. */
		exemptLabel?: string
	}[] = [
		{
			id: 'brute_force',
			label: 'Repeated failed logins',
			description: 'Failed logins for one email or from one address within ten minutes.',
			severity: 'high',
			defaultEnabled: true,
			defaultThreshold: 10,
			thresholdLabel: 'failures'
		},
		{
			id: 'impersonation',
			label: 'Impersonation',
			description: 'A superadmin or admin impersonates a user or a service account.',
			severity: 'high',
			exemptLabel: 'Users who may impersonate',
			defaultEnabled: true
		},
		{
			id: 'privilege_grant',
			label: 'Privilege grants',
			description:
				'Someone becomes superadmin, devops or workspace admin, however it happened (UI, API, SCIM or the database). Creating a workspace or a fork does not count.',
			severity: 'high',
			exemptLabel: 'Users who may grant these roles',
			defaultEnabled: true
		},
		{
			id: 'risky_token',
			label: 'Risky tokens',
			description: 'A token is created that holds superadmin rights and never expires.',
			severity: 'medium',
			exemptLabel: 'Users who may create such tokens',
			defaultEnabled: true
		},
		{
			id: 'config_tamper',
			label: 'Security-relevant setting changes',
			description:
				'Changes to SSO, password and TOTP rules, the IP allowlist, audit retention, alert channels, job isolation, secret storage, AI providers, package registries and worker group configs.',
			severity: 'high',
			exemptLabel: 'Users who may change these settings',
			defaultEnabled: true
		},
		{
			id: 'login_new_ip_privileged',
			label: 'Admin sign-in from a new address',
			description:
				'A superadmin or workspace admin signs in from an address not seen for them in 30 days.',
			severity: 'medium',
			exemptLabel: 'Users not checked',
			defaultEnabled: false
		},
		{
			id: 'secret_read_burst',
			label: 'Secret read bursts',
			description: 'One user reads many secrets within ten minutes.',
			severity: 'medium',
			exemptLabel: 'Users not checked',
			defaultEnabled: false,
			defaultThreshold: 50,
			thresholdLabel: 'reads'
		}
	]

	let disabled = $derived(!$enterpriseLicense)
	let setting = $derived($values[KEY] ?? {})

	function update(patch: Record<string, any>) {
		$values[KEY] = { notify_superadmins: true, ...($values[KEY] ?? {}), ...patch }
	}

	type RuleOverride = { enabled?: boolean; threshold?: number; exempt_users?: string[] }

	function ruleOverride(id: string): RuleOverride {
		return setting.rules?.[id] ?? {}
	}

	function updateRule(id: string, patch: RuleOverride) {
		const rule = RULES.find((r) => r.id === id)
		const merged = { ...ruleOverride(id), ...patch }
		// Only what differs from the default is stored, so a later default change still applies.
		if (merged.enabled === rule?.defaultEnabled) delete merged.enabled
		if (merged.threshold === undefined || merged.threshold === rule?.defaultThreshold)
			delete merged.threshold
		if (!merged.exempt_users?.length) delete merged.exempt_users
		const rules = { ...(setting.rules ?? {}) }
		if (Object.keys(merged).length) rules[id] = merged
		else delete rules[id]
		update({ rules })
	}

	let userEmails = resource(
		() => !disabled && !!setting.enabled,
		async (on) => {
			if (!on) return []
			const users = await UserService.listUsersAsSuperAdmin({ perPage: 100000, activeOnly: true })
			return users.map((u) => u.email)
		}
	)

	function addExempt(id: string, email: string) {
		const value = email.trim().toLowerCase()
		const current = ruleOverride(id).exempt_users ?? []
		if (value && !current.includes(value)) updateRule(id, { exempt_users: [...current, value] })
	}

	// Before the first triage call there is nothing measured: a scan's findings and the prompt
	// come to about this much.
	const ASSUMED_TOKENS_PER_CALL = { input: 1000, output: 700 }

	let aiConfig = $derived(($values['ai_config'] ?? {}) as AIConfig)
	let modelItems = $derived(
		Object.entries(aiConfig.providers ?? {}).flatMap(([provider, config]) =>
			(config.models ?? []).map((model) => ({
				label: `${model} (${provider})`,
				value: `${provider}:${model}`
			}))
		)
	)
	let ai = $derived(setting.ai as
		| { provider: string; model: string; monthly_token_budget?: number }
		| undefined)

	function selectModel(value: string | undefined) {
		if (!value) return
		const cut = value.indexOf(':')
		update({
			ai: { ...(ai ?? {}), provider: value.slice(0, cut), model: value.slice(cut + 1) }
		})
	}

	let spend = resource(
		() => !!ai,
		async (on) => {
			if (!on) return undefined
			const [usage, activity] = await Promise.all([
				AiService.listAiUsage({
					workspace: 'admins',
					days: 30,
					groupBy: 'model',
					scope: 'workspace',
					source: 'security_monitor'
				}),
				SettingService.getSecurityMonitorActivity()
			])
			return { usage, activity }
		}
	)

	let price = $derived(ai ? resolveModelPrice(ai.provider, ai.model, aiConfig.model_pricing) : undefined)
	let measured = $derived.by(() => {
		const buckets = spend.current?.usage.buckets ?? []
		if (!buckets.length) return undefined
		const priced = priceSpend(
			buckets.map((b) => ({
				provider: b.provider,
				model: b.model,
				tokens: {
					input: b.input_tokens,
					cacheRead: b.cache_read_tokens,
					cacheWrite: b.cache_write_tokens,
					output: b.output_tokens
				},
				reportedCostUsd:
					b.reported_cost_nano_usd != undefined ? b.reported_cost_nano_usd / 1e9 : undefined
			})),
			aiConfig.model_pricing
		)
		const requests = buckets.reduce((n, b) => n + b.requests, 0)
		const input = buckets.reduce(
			(n, b) => n + b.input_tokens + b.cache_read_tokens + b.cache_write_tokens,
			0
		)
		const output = buckets.reduce((n, b) => n + b.output_tokens, 0)
		return {
			requests,
			tokens: input + output,
			cost: priced.hasUnpriced ? undefined : priced.total,
			perCall: { input: input / Math.max(requests, 1), output: output / Math.max(requests, 1) }
		}
	})
	let estimate = $derived.by(() => {
		const calls = spend.current?.activity.scans_with_alerts
		if (calls === undefined || !price) return undefined
		const perCall = measured?.perCall ?? ASSUMED_TOKENS_PER_CALL
		const cost = estimateCost(
			{ input: perCall.input * calls, output: perCall.output * calls, cacheRead: 0, cacheWrite: 0 },
			price.price
		)
		return { calls, cost, measuredRate: !!measured }
	})
	let budgetCost = $derived.by(() => {
		if (!price || !ai?.monthly_token_budget) return undefined
		// Split as a call is: about five input tokens per output token.
		const tokens = ai.monthly_token_budget
		return estimateCost(
			{ input: (tokens * 5) / 6, output: tokens / 6, cacheRead: 0, cacheWrite: 0 },
			price.price
		)
	})

	function parseThreshold(value: string | number | undefined): number | undefined {
		const n = typeof value === 'number' ? value : parseInt(value ?? '', 10)
		return Number.isFinite(n) && n >= 1 ? Math.floor(n) : undefined
	}
</script>

<div class="flex flex-col gap-6 p-4 rounded-md border">
	<div class="flex flex-col gap-2">
		<Toggle
			{disabled}
			checked={!!setting.enabled}
			on:change={(e) => update({ enabled: e.detail })}
			options={{ right: 'Enable the security monitor' }}
		/>
		<Toggle
			{disabled}
			checked={setting.notify_superadmins ?? true}
			on:change={(e) => update({ notify_superadmins: e.detail })}
			options={{
				right: 'Email every superadmin',
				rightTooltip: 'Sent through the instance SMTP settings.'
			}}
		/>
		<Toggle
			{disabled}
			checked={setting.digest_medium ?? true}
			on:change={(e) => update({ digest_medium: e.detail })}
			options={{
				right: 'Send medium-severity alerts as an hourly digest',
				rightTooltip:
					'High-severity alerts are always sent at once. After a quiet hour, the first medium alert is sent at once too. The critical alerts list shows every finding as it happens.'
			}}
		/>
		<a
			class="text-xs"
			href="https://www.windmill.dev/docs/advanced/security_monitor"
			target="_blank"
			rel="noopener noreferrer">How the security monitor works</a
		>
	</div>

	<div class="flex flex-col gap-1">
		<span class="text-xs font-semibold text-emphasis">Security contacts</span>
		<span class="text-xs text-secondary">
			Where alerts go besides the superadmins. Contacts need not be Windmill users.
		</span>
		<CriticalAlertChannels
			{values}
			{openSmtpSettings}
			{oauths}
			getChannels={() => setting.recipients}
			setChannels={(recipients) => update({ recipients })}
		/>
	</div>

	<div class="flex flex-col gap-3">
		<div class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">Rules</span>
			<span class="text-xs text-secondary">
				Changes to the monitor itself always raise an alert, sent to the contacts from before and
				after the change.
			</span>
		</div>
		{#each RULES as rule (rule.id)}
			{@const override = ruleOverride(rule.id)}
			{@const enabled = override.enabled ?? rule.defaultEnabled}
			<div class="flex items-start justify-between gap-4">
				<div class="flex flex-col gap-1 min-w-0">
					<div class="flex items-center gap-2">
						<Toggle
							size="xs"
							{disabled}
							checked={enabled}
							on:change={(e) => updateRule(rule.id, { enabled: e.detail })}
							options={{ right: rule.label }}
						/>
						<Badge small color={rule.severity === 'high' ? 'red' : 'yellow'}>{rule.severity}</Badge>
					</div>
					<span class="text-2xs text-secondary">{rule.description}</span>
					{#if rule.exemptLabel && enabled}
						<MultiSelect
							size="sm"
							{disabled}
							items={(userEmails.current ?? []).map((email) => ({ label: email, value: email }))}
							bind:value={
								() => override.exempt_users ?? [],
								(exempt_users) => updateRule(rule.id, { exempt_users })
							}
							onCreateItem={(email) => addExempt(rule.id, email)}
							createText="Press Enter to add this email"
							placeholder={`${rule.exemptLabel} (none)`}
						/>
					{/if}
				</div>
				{#if rule.defaultThreshold !== undefined}
					<div class="flex items-center gap-2 shrink-0">
						<TextInput
							size="sm"
							class="w-20"
							inputProps={{
								type: 'number',
								min: 1,
								disabled,
								'aria-label': `${rule.label}: ${rule.thresholdLabel}`,
								// A cleared field mid-edit keeps the stored value: dropping it would
								// swap the input to the default while the user is typing.
								oninput: (e) => {
									const threshold = parseThreshold(e.currentTarget.value)
									if (threshold !== undefined) updateRule(rule.id, { threshold })
								}
							}}
							value={override.threshold ?? rule.defaultThreshold}
						/>
						<span class="text-xs text-secondary">{rule.thresholdLabel}</span>
					</div>
				{/if}
			</div>
		{/each}
	</div>

	<div class="flex flex-col gap-3">
		<div class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">AI triage</span>
			<span class="text-xs text-secondary">
				Groups each scan's alerts into incidents and adds an explanation and a next step, using a
				model from the instance AI settings. Rule alerts are still sent in full: the model cannot
				drop or downgrade one. Secret values, job arguments and results are never sent.
			</span>
		</div>
		<Toggle
			disabled={disabled || (!ai && modelItems.length === 0)}
			checked={!!ai}
			on:change={(e) =>
				update({
					ai: e.detail
						? {
								provider: modelItems[0].value.split(':')[0],
								model: modelItems[0].value.slice(modelItems[0].value.indexOf(':') + 1)
							}
						: undefined
				})}
			options={{
				right: 'Triage alerts with AI',
				rightTooltip:
					modelItems.length === 0
						? 'Configure a provider in the instance AI settings first.'
						: undefined
			}}
		/>
		{#if ai}
			<div class="flex flex-row flex-wrap items-center gap-4">
				<div class="w-72">
					<Select
						{disabled}
						items={modelItems}
						bind:value={() => `${ai.provider}:${ai.model}`, selectModel}
					/>
				</div>
				<div class="flex items-center gap-2">
					<TextInput
						size="sm"
						class="w-32"
						inputProps={{
							type: 'number',
							min: 1,
							disabled,
							placeholder: 'No limit',
							'aria-label': 'Monthly token budget',
							oninput: (e) => {
								const raw = e.currentTarget.value
								if (raw === '') update({ ai: { ...ai, monthly_token_budget: undefined } })
								const budget = parseThreshold(raw)
								if (budget !== undefined) update({ ai: { ...ai, monthly_token_budget: budget } })
							}
						}}
						value={ai.monthly_token_budget}
					/>
					<span class="text-xs text-secondary">
						tokens per month{budgetCost !== undefined ? ` (about ${formatUsd(budgetCost)})` : ''}
					</span>
				</div>
			</div>
			<div class="flex flex-col gap-1 text-xs text-secondary">
				{#if spend.loading}
					<span>Loading spend…</span>
				{:else if spend.error}
					<span>Could not load the triage spend.</span>
				{:else}
					<span>
						Last 30 days:
						{#if measured}
							{measured.requests} {measured.requests === 1 ? 'call' : 'calls'}, {measured.tokens.toLocaleString()} tokens{measured.cost !==
							undefined
								? `, ${formatUsd(measured.cost)}`
								: ', no price set for this model'}
						{:else}
							no triage calls yet
						{/if}
					</span>
					{#if estimate}
						<span>
							Estimated: at least {estimate.calls} calls and {formatUsd(estimate.cost)} a month at {ai.model},
							from the alerts of the last 30 days{estimate.measuredRate
								? ' and the measured tokens per call'
								: ` and about ${ASSUMED_TOKENS_PER_CALL.input + ASSUMED_TOKENS_PER_CALL.output} tokens per call`}.
						</span>
					{:else if !price}
						<span>No price is known for {ai.model}: set one in the AI settings to see costs.</span>
					{/if}
					<span>
						Every call is also listed under Security monitor in the admins workspace's AI usage.
					</span>
				{/if}
			</div>
		{/if}
	</div>
</div>
