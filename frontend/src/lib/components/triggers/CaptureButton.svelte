<script lang="ts">
	import { Button } from '$lib/components/common'
	import { Webhook, Route, Unplug, Mail, Plus, Database } from 'lucide-svelte'
	import KafkaIcon from '$lib/components/icons/triggers/KafkaIcon.svelte'
	import { enterpriseLicense } from '$lib/stores'
	import { type CaptureTriggerKind } from '$lib/gen'
	import { createEventDispatcher } from 'svelte'
	import { captureTriggerKindToTriggerKind } from '../triggers'
	import CaptureIcon from './CaptureIcon.svelte'
	import NatsIcon from '../icons/triggers/NatsIcon.svelte'
	import AwsIcon from '../icons/triggers/AwsIcon.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import MqttIcon from '../icons/triggers/MqttIcon.svelte'
	import AmqpIcon from '../icons/triggers/AmqpIcon.svelte'
	import GoogleCloudIcon from '../icons/triggers/GoogleCloudIcon.svelte'
	import { triggerKindLabels } from './utils'

	interface Props {
		small?: boolean
	}

	let { small = false }: Props = $props()

	const dispatch = createEventDispatcher()

	function handleClick(kind: CaptureTriggerKind) {
		dispatch('openTriggers', {
			kind: captureTriggerKindToTriggerKind(kind),
			config: {}
		})
	}

	let items = $derived([
		{
			icon: Webhook,
			displayName: triggerKindLabels.webhook,
			action: () => handleClick('webhook')
		},
		{
			icon: Route,
			displayName: triggerKindLabels.http,
			action: () => handleClick('http')
		},
		{
			icon: Unplug,
			displayName: triggerKindLabels.websocket,
			action: () => handleClick('websocket')
		},
		{
			icon: AwsIcon,
			displayName: triggerKindLabels.sqs,
			action: () => handleClick('sqs'),
			disabled: !$enterpriseLicense
		},
		{
			icon: GoogleCloudIcon,
			displayName: triggerKindLabels.gcp,
			action: () => handleClick('gcp'),
			disabled: !$enterpriseLicense
		},
		{
			icon: MqttIcon,
			displayName: triggerKindLabels.mqtt,
			action: () => handleClick('mqtt')
		},
		{
			icon: AmqpIcon,
			displayName: triggerKindLabels.amqp,
			action: () => handleClick('amqp')
		},
		{
			icon: Database,
			displayName: triggerKindLabels.postgres,
			action: () => handleClick('postgres')
		},
		{
			icon: Mail,
			displayName: triggerKindLabels.email,
			action: () => handleClick('email')
		},
		{
			icon: KafkaIcon,
			displayName: triggerKindLabels.kafka,
			action: () => handleClick('kafka'),
			disabled: !$enterpriseLicense
		},
		{
			icon: NatsIcon,
			displayName: triggerKindLabels.nats,
			action: () => handleClick('nats'),
			disabled: !$enterpriseLicense
		}
	])
</script>

<DropdownV2 {items} placement="bottom-start" fixedHeight={false}>
	{#snippet buttonReplacement()}
		{#if small}
			<Button
				size="xs"
				variant="default"
				wrapperClasses="h-full"
				nonCaptureEvent
				title="Test trigger"
			>
				<div class="flex flex-row items-center gap-1">
					<CaptureIcon variant="redDot" />
					<Plus size={10} class="text-red" />
				</div>
			</Button>
		{:else}
			<Button
				variant="accent-secondary"
				btnClasses="!rounded-l-none"
				wrapperClasses="h-full"
				nonCaptureEvent
				title="Test trigger"
			>
				<CaptureIcon variant="redDot" />
			</Button>
		{/if}
	{/snippet}
</DropdownV2>
