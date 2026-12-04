<script lang="ts">
	import Alert from '$lib/components/common/alert/Alert.svelte'
	import { isCloudHosted } from '$lib/cloud'
	import { enterpriseLicense } from '$lib/stores'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import SettingToggle from './SettingToggle.svelte'
	import DedicatedImportsWarning from './DedicatedImportsWarning.svelte'
	import { resource } from 'runed'

	interface Props {
		kind: 'flow' | 'script'
		dedicatedWorker: boolean | undefined
		/** Why this item cannot run on dedicated workers, e.g. its language. */
		unsupportedReason?: string
		/** Whether its code uses other workspace scripts, which run in the same process. */
		usesWorkspaceScripts?: Promise<boolean>
	}

	let {
		kind,
		dedicatedWorker = $bindable(),
		unsupportedReason,
		usesWorkspaceScripts
	}: Props = $props()

	const operatingUser = useOperatingUser()
	const isAdmin = $derived(
		!!operatingUser.current?.is_admin || !!operatingUser.current?.is_super_admin
	)

	// Keeps the last answer while the next one is computed, so the warning does not flicker on edits.
	const uses = resource(
		() => usesWorkspaceScripts,
		async (pending) => (await pending) ?? false
	)
</script>

{#snippet reason()}
	{unsupportedReason}
{/snippet}

{#snippet adminOnly()}
	Only workspace admins can deploy a {kind} that runs on dedicated workers.
{/snippet}

<!-- Not available on the cloud, where the toggle could only ever be disabled. -->
{#if !isCloudHosted()}
	<SettingToggle
		setting="dedicated-worker"
		label="Dedicated workers"
		tooltip={(kind === 'flow'
			? 'The steps of the flow run on workers dedicated to it, which keep them warm so there is no cold start.'
			: 'The script runs on workers dedicated to it, which keep it warm so there is no cold start. A dedicated worker can reach more than 1500 runs per second.') +
			' Only workspace admins can enable it.'}
		documentationLink="https://www.windmill.dev/docs/core_concepts/dedicated_workers"
		eeOnly={!$enterpriseLicense}
		disabled={!$enterpriseLicense || !isAdmin || (!!unsupportedReason && !dedicatedWorker)}
		checked={!!dedicatedWorker}
		onchange={(on) => (dedicatedWorker = on || undefined)}
		hint={unsupportedReason
			? reason
			: $enterpriseLicense && !isAdmin && dedicatedWorker
				? adminOnly
				: undefined}
	>
		<Alert type="info" title="Requires a dedicated worker group" size="xs">
			A worker group must listen to this {kind}. Select it in the dedicated workers section of the
			worker group configuration.
		</Alert>
		{#if uses.current && usesWorkspaceScripts}
			<DedicatedImportsWarning {kind} />
		{/if}
	</SettingToggle>
{/if}
