<!--
@component
Under one input of a step: the value it received in the run on screen and, when a test of the step
alone would send something else, that value too. A value can be typed here for those tests.
-->
<script lang="ts">
	import { untrack } from 'svelte'
	import { Pencil, Play, RotateCcw } from 'lucide-svelte'
	import ArgInput from '$lib/components/ArgInput.svelte'
	import { Button } from '$lib/components/common'
	import { Popover } from '$lib/components/meltComponents'
	import ObjectViewer from '$lib/components/propertyPicker/ObjectViewer.svelte'
	import { getResourceTypes } from '$lib/components/resourceTypesStore'
	import { truncate } from '$lib/utils'
	import { memoryPropertyFor } from '../flowInfers'
	import type { StepInputValues } from './stepInputValues.svelte'

	interface Props {
		/** The values of the open step's inputs. */
		values: StepInputValues
		argName: string
		/** Runs the steps before, for the result this input waits for. */
		testUpTo?: { title: string; onClick: () => void }
	}

	let { values, argName, testUpTo }: Props = $props()

	let view = $derived(values.input(argName))
	let note = $derived(view.now && 'note' in view.now ? view.now : undefined)
	// Marked as the flow inputs mark a field a test cannot start without.
	let blocked = $derived(!!note?.blocks && values.blocked)
	let tag = $derived(values.tag)
	let property = $derived(values.property(argName))

	let fieldOpen = $state(false)
	let typing = $derived(fieldOpen || view.typed)
	let showPreview = $derived(typing || view.now != undefined)

	let resourceTypes: string[] | undefined = $state(undefined)
	function loadResourceTypes() {
		getResourceTypes().then((types) => (resourceTypes = types))
	}
	if (untrack(() => view.typed)) loadResourceTypes()

	function startTyping() {
		values.startTypedValue(argName)
		loadResourceTypes()
		fieldOpen = true
	}

	function removeTyped() {
		values.resetTypedValue(argName)
		fieldOpen = false
	}

	function oneLine(value: unknown): string {
		try {
			return truncate(JSON.stringify(value) ?? String(value), 200)
		} catch {
			return String(value)
		}
	}

	function opensInFull(value: unknown): boolean {
		return (
			(typeof value === 'object' && value !== null) ||
			(typeof value === 'string' && value.length > 60)
		)
	}

	const CARD = 'rounded-md bg-surface-secondary py-1'
</script>

{#snippet valueOf(value: unknown, title: string | undefined, secretTitle: string | undefined)}
	{#if view.secret}
		<span class="font-mono text-2xs text-emphasis" title={secretTitle}>••••••</span>
	{:else if value === undefined && title}
		<span class="min-w-0 truncate text-2xs text-secondary" title="undefined">{title}</span>
	{:else if value === undefined}
		<span class="font-mono text-2xs text-hint" {title}>undefined</span>
	{:else if value === ''}
		<span class="text-2xs italic text-primary" title="Empty string">Empty</span>
	{:else if opensInFull(value)}
		<Popover
			closeOnOtherPopoverOpen
			contentClasses="p-2 max-w-[min(480px,calc(100vw-2rem))] max-h-[360px] overflow-auto"
			class="min-w-0 truncate text-left font-mono text-2xs text-emphasis hover:underline"
			triggerAttrs={{ 'aria-label': `Show the whole value of ${argName}`, title: 'Show in full' }}
		>
			{#snippet trigger()}
				{oneLine(value)}
			{/snippet}
			{#snippet content()}
				{#if typeof value === 'string'}
					<pre class="whitespace-pre-wrap break-words text-2xs text-primary">{value}</pre>
				{:else}
					<ObjectViewer json={value} pureViewer collapseLevel={2} />
				{/if}
			{/snippet}
		</Popover>
	{:else}
		<span class="min-w-0 truncate font-mono text-2xs text-emphasis" {title}>{oneLine(value)}</span>
	{/if}
{/snippet}

{#snippet override()}
	{#if view.canType}
		<Button
			variant="subtle"
			unifiedSize="xs"
			startIcon={{ icon: Pencil }}
			title="Use a different value when testing this step alone. Flow runs keep using the configured input."
			aria-label={`Override ${argName} for step tests`}
			btnClasses="min-h-6"
			wrapperClasses={`ml-auto shrink-0 -my-0.5 ${
				!showPreview &&
				(!view.received || (view.received.value != null && view.received.value !== ''))
					? '[@media(hover:hover)_and_(pointer:fine)]:group-[:not(:hover):not(:focus-within)]/argument:opacity-0'
					: ''
			}`}
			onClick={startTyping}
		>
			<span>Override<span class="detail">&nbsp;for test</span></span>
		</Button>
	{/if}
{/snippet}

{#if view.received || showPreview || view.canType}
	<!-- 4px under the field, which leaves 8px of its own below it. -->
	<div
		class="-mt-1 flex flex-col gap-0.5 step-argument"
		data-input-value={argName}
		{@attach () => values.prepareInput(argName)}
	>
		{#if showPreview}
			<div
				class="flex min-h-5 items-center gap-1.5 px-2 {CARD} {note && !typing
					? 'flex-wrap gap-y-0.5'
					: ''}"
			>
				<span
					class="min-w-[5.75rem] shrink-0 text-2xs text-primary"
					title="What a test of this step alone would send now. It differs from the run when the flow input, the expression, or the result of an earlier step (tested alone or pinned) changed."
				>
					{typing ? 'Step test only' : 'Step test value'}
				</span>
				{#if typing}
					<div class="min-w-0 grow">
						{#if property}
							<ArgInput
								{resourceTypes}
								minW={false}
								label={argName}
								displayHeader={false}
								autofocus={fieldOpen}
								compact
								noMargin
								bind:value={
									() => values.typedValue(argName), (value) => values.setTypedValue(argName, value)
								}
								type={property.type}
								oneOf={values.isAgent && argName === 'memory'
									? memoryPropertyFor(property, values.typedValue(argName))?.oneOf
									: property.oneOf}
								required={values.required(argName)}
								pattern={property.pattern}
								defaultValue={property.default}
								enum_={property.enum}
								format={property.format}
								contentEncoding={property.contentEncoding}
								properties={property.properties}
								nestedRequired={property.required}
								itemsType={property.items}
								extra={property}
								nullable={property.nullable}
								title={property.title}
								placeholder={property.placeholder}
								workspace={values.workspace}
							/>
						{/if}
					</div>
					<Button
						variant="subtle"
						unifiedSize="xs"
						startIcon={{ icon: RotateCcw }}
						title="Use the configured input for step tests again"
						aria-label={`Reset ${argName} override`}
						btnClasses="min-h-6"
						wrapperClasses="shrink-0"
						onClick={removeTyped}
					>
						Reset
					</Button>
				{:else if note}
					{#if blocked}
						<span role="alert" class="min-w-0 text-2xs text-red-600 dark:text-red-400"
							>{note.note}</span
						>
					{:else}
						<span class="min-w-0 text-2xs text-secondary">{note.note}</span>
					{/if}
					{#if testUpTo || view.canType}
						<div class="ml-auto flex shrink-0 items-center gap-1">
							{#if testUpTo}
								<Button
									variant="subtle"
									unifiedSize="xs"
									startIcon={{ icon: Play }}
									title={testUpTo.title}
									btnClasses="min-h-6"
									wrapperClasses="-my-0.5"
									onClick={testUpTo.onClick}
								>
									Test up to this step
								</Button>
							{/if}
							{@render override()}
						</div>
					{/if}
				{:else if view.now && 'value' in view.now}
					<span class="flex min-w-0 font-semibold"
						>{@render valueOf(view.now.value, view.now.title, undefined)}</span
					>
					{@render override()}
				{/if}
			</div>
		{/if}
		{#if view.received}
			<div class="flex min-h-5 items-center gap-1.5 px-2 {showPreview ? '' : CARD}">
				<span class="min-w-[5.75rem] shrink-0 text-2xs text-primary" title={tag?.title}>
					{tag?.kept ? tag.label : 'Received'}
				</span>
				{@render valueOf(view.received.value, undefined, "Hidden here. Read it on the run's page.")}
				{#if !showPreview}
					{@render override()}
				{/if}
			</div>
		{:else if !showPreview}
			<div class="flex items-center">{@render override()}</div>
		{/if}
	</div>
{/if}

<style>
	.step-argument {
		container-type: inline-size;
	}
	@container (max-width: 22rem) {
		.detail {
			display: none;
		}
	}
</style>
