<script lang="ts">
	import type { Writable } from 'svelte/store'
	import { enterpriseLicense } from '$lib/stores'
	import Toggle from '../Toggle.svelte'
	import TextInput from '../text_input/TextInput.svelte'
	import CriticalAlertChannels from './CriticalAlertChannels.svelte'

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
		defaultThreshold?: number
		thresholdLabel?: string
	}[] = [
		{
			id: 'brute_force',
			label: 'Repeated failed logins',
			description: 'Failed logins for one email or from one address within ten minutes.',
			defaultEnabled: true,
			defaultThreshold: 10,
			thresholdLabel: 'failures'
		},
		{
			id: 'impersonation',
			label: 'Impersonation',
			description: 'A superadmin or admin impersonates a user or a service account.',
			defaultEnabled: true
		},
		{
			id: 'privilege_grant',
			label: 'Privilege grants',
			description:
				'Someone becomes superadmin, devops or workspace admin, however it happened (UI, API, SCIM or the database). Creating a workspace or a fork does not count.',
			defaultEnabled: true
		},
		{
			id: 'risky_token',
			label: 'Risky tokens',
			description: 'A token is created that holds superadmin rights and never expires.',
			defaultEnabled: true
		},
		{
			id: 'config_tamper',
			label: 'Security-relevant setting changes',
			description:
				'Changes to SSO, password and TOTP rules, the IP allowlist, audit retention, alert channels, job isolation, secret storage, AI providers, package registries and worker group configs.',
			defaultEnabled: true
		},
		{
			id: 'login_new_ip_privileged',
			label: 'Admin sign-in from a new address',
			description:
				'A superadmin or workspace admin signs in from an address not seen for them in 30 days.',
			defaultEnabled: false
		},
		{
			id: 'secret_read_burst',
			label: 'Secret read bursts',
			description: 'One user reads many secrets within ten minutes.',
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

	function ruleOverride(id: string): { enabled?: boolean; threshold?: number } {
		return setting.rules?.[id] ?? {}
	}

	function updateRule(id: string, patch: { enabled?: boolean; threshold?: number }) {
		const rule = RULES.find((r) => r.id === id)
		const merged = { ...ruleOverride(id), ...patch }
		// Only what differs from the default is stored, so a later default change still applies.
		if (merged.enabled === rule?.defaultEnabled) delete merged.enabled
		if (merged.threshold === undefined || merged.threshold === rule?.defaultThreshold)
			delete merged.threshold
		const rules = { ...(setting.rules ?? {}) }
		if (Object.keys(merged).length) rules[id] = merged
		else delete rules[id]
		update({ rules })
	}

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
			<div class="flex items-start justify-between gap-4">
				<Toggle
					size="xs"
					{disabled}
					checked={override.enabled ?? rule.defaultEnabled}
					on:change={(e) => updateRule(rule.id, { enabled: e.detail })}
					options={{ right: rule.label, rightTooltip: rule.description }}
				/>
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
</div>
