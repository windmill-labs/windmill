<script lang="ts">
	import { createBubbler } from 'svelte/legacy'

	const bubble = createBubbler()
	import { createEventDispatcher, untrack } from 'svelte'
	import { Button } from './common'
	import { AlertTriangle, Clock, X } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import { createDispatcherIfMounted } from '$lib/createDispatcherIfMounted'
	import TextInput from './text_input/TextInput.svelte'
	import Popover from './meltComponents/Popover.svelte'
	import { formatDateTime, fromDateAndTime, isZoneless, toDateAndTime } from './dateTimeInput'
	// import ToggleButtonGroup from './common/toggleButton-v2/ToggleButtonGroup.svelte'

	interface Props {
		// import ToggleButton from './common/toggleButton-v2/ToggleButton.svelte'
		value?: string | null | undefined
		clearable?: boolean
		autofocus?: boolean | null
		useDropdown?: boolean
		minDate?: string | undefined
		maxDate?: string | undefined
		disabled?: boolean | undefined
		inputClass?: string | undefined
		/**
		 * 'naive' will ignore timezone and return the entered digits as if they were UTC
		 * 'local' will use the local timezone of the user
		 * Either way, a value that has no timezone is shown as is and stays without one when edited
		 */
		timezone?: 'naive' | 'local'
		/** Marks a time that has no timezone, which otherwise reads as local time */
		markNoTimezone?: boolean
	}

	let {
		value = $bindable(undefined),
		clearable = false,
		autofocus = false,
		useDropdown = false,
		minDate = undefined,
		maxDate = undefined,
		disabled = undefined,
		inputClass = undefined,
		timezone = 'local',
		markNoTimezone = false
	}: Props = $props()

	let date: string | undefined = $state(undefined)
	let time: string | undefined = $state(undefined)

	// let format: 'local' | 'utc' = 'local'

	// Outlives an emptied value: typing over a date empties the input before it is complete
	let zoneless = $state(false)

	function parseValue(value: string | null | undefined = undefined) {
		if (value) zoneless = isZoneless(value)
		const shown = value ? toDateAndTime(value, timezone) : undefined
		date = shown?.date
		time = shown?.time ?? '12:00'
	}

	$effect(() => {
		value
		untrack(() => {
			parseValue(value)
		})
	})

	function parseDateAndTime(date: string | undefined, time: string | undefined) {
		// Handle cleared date - if date is empty string (user cleared) but value still has a value
		if (date === '' && value) {
			value = null
			dispatchIfMounted('change', value)
			return
		}

		if (!date || !time) return
		// Only an edit may write: the inputs hold less than the value does (seconds, its offset)
		const shown = value ? toDateAndTime(value, timezone) : undefined
		if (shown?.date === date && shown?.time === time) return

		const newValue = fromDateAndTime(date, time, timezone, zoneless)
		if (newValue === undefined) return
		value = newValue
		dispatchIfMounted('change', value)
	}

	$effect(() => {
		;[date, time]
		untrack(() => {
			parseDateAndTime(date, time)
		})
	})

	const dispatch = createEventDispatcher()
	const dispatchIfMounted = createDispatcherIfMounted(dispatch)

	function setTimeLater(mins: number) {
		let newDate = new Date()
		newDate.setMinutes(newDate.getMinutes() + mins)
		if (timezone === 'naive' || zoneless) {
			// The offset of the target time, which a daylight saving change makes differ from now's
			newDate = new Date(newDate.getTime() - newDate.getTimezoneOffset() * 60_000)
		}
		value = formatDateTime(newDate, zoneless)
		dispatch('change', value)
	}

	let randomId = 'datetarget-' + Math.random().toString(36).substring(7)
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
	class="flex flex-row gap-1 items-center w-full relative"
	id={randomId}
	onpointerdown={bubble('pointerdown')}
	onfocus={bubble('focus')}
>
	<!-- svelte-ignore a11y_autofocus -->
	<TextInput
		inputProps={{ type: 'date', autofocus, disabled, min: minDate, max: maxDate }}
		bind:value={date}
		class={twMerge('!w-3/4 ', inputClass)}
	/>
	<TextInput
		inputProps={{ type: 'time', disabled }}
		bind:value={time}
		class={twMerge('!w-1/4 min-w-[100px] !max-h-full', inputClass)}
	/>
	{#if markNoTimezone && (timezone === 'naive' || zoneless)}
		<!-- Hovering must not take the focus from the input being typed in -->
		<Popover
			openOnHover
			debounceDelay={50}
			disableFocusTrap
			openFocus={null}
			closeFocus={null}
			triggerAttrs={{ 'aria-label': 'No timezone' }}
		>
			{#snippet trigger()}
				<AlertTriangle size={14} class="text-hint" />
			{/snippet}
			{#snippet content()}
				<div class="text-xs p-3 max-w-xs text-primary">
					This time has no timezone. It is used exactly as shown, without being converted from your
					local time ({Intl.DateTimeFormat().resolvedOptions().timeZone}).
				</div>
			{/snippet}
		</Popover>
	{/if}
	<Button
		variant="default"
		startIcon={{
			icon: Clock
		}}
		{disabled}
		size="xs"
		portalTarget={`#${randomId}`}
		dropdownItems={useDropdown
			? [
					{
						label: 'In 15 minutes',
						onClick: () => {
							setTimeLater(15)
						}
					},
					{
						label: 'In 1 hour',
						onClick: () => {
							setTimeLater(60)
						}
					},
					{
						label: 'Tomorrow',
						onClick: () => {
							setTimeLater(60 * 24)
						}
					},
					{
						label: 'In 1 week',
						onClick: () => {
							setTimeLater(7 * 60 * 24)
						}
					}
				]
			: undefined}
		on:click={() => {
			setTimeLater(0)
		}}
	>
		Now
	</Button>
	{#if clearable}
		<Button
			variant="default"
			unifiedSize="md"
			wrapperClasses="h-full"
			{disabled}
			iconOnly
			endIcon={{ icon: X }}
			on:click={() => {
				value = null
				dispatch('clear')
			}}
		></Button>
	{/if}
	<!-- <div>
		<ToggleButtonGroup bind:selected={format} let:item>
			<ToggleButton light small value={'local'} label="local" {item} />
			<ToggleButton light small value={'utc'} label="utc" {item} />
		</ToggleButtonGroup>
	</div> -->
</div>
