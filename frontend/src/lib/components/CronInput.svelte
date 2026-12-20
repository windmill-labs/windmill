<script lang="ts">
	import { ScheduleService } from '$lib/gen'
	import { emptyString, formatCron, sendUserToast } from '$lib/utils'
	import Badge from './Badge.svelte'
	import { Button } from './common'
	import ToggleButtonGroup from './common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from './common/toggleButton-v2/ToggleButton.svelte'
	import Section from './Section.svelte'
	import { parseWeeklySchedule } from '$lib/utils/describeCron'
	import timezones from './timezones'
	import CronBuilder from './CronBuilder.svelte'
	import Label from './Label.svelte'
	import CronGen from './copilot/CronGen.svelte'
	import Select from './select/Select.svelte'
	import MultiSelect from './select/MultiSelect.svelte'
	import { safeSelectItems } from './select/utils.svelte'
	import { untrack } from 'svelte'
	import TextInput from './text_input/TextInput.svelte'
	import { latestRequest } from '$lib/utils/latestRequest'

	interface Props {
		schedule: string
		// export let offset: number = -60 * Math.floor(new Date().getTimezoneOffset() / 60)
		timezone: string // = Intl.DateTimeFormat().resolvedOptions().timeZone
		disabled?: boolean
		validCRON?: boolean
		cronVersion?: string
		flowEditor?: boolean
	}

	let {
		schedule = $bindable(),
		timezone = $bindable(),
		disabled = false,
		flowEditor = false,
		validCRON = $bindable(true),
		cronVersion = $bindable('v2')
	}: Props = $props()

	let preview: string[] | undefined = $state([])
	let previewCollapsed = $state(true)
	// If the user has already entered a cron string, switching to the basic tab will override it.
	let executeEvery: 'second' | 'minute' | 'hour' | 'day-month' | 'month' | 'day-week' =
		$state('minute')

	let seconds = $state(30)
	let minutes = $state(30)
	let hours = $state(1)
	const daysOfMonthOptions: number[] = Array.from(Array(31).keys()).map((i) => i + 1)
	let daysOfMonth: number[] = $state([])
	// let lastDayOfMonth = false
	const monthsOfYearOptions: string[] = [
		'January',
		'February',
		'March',
		'April',
		'May',
		'June',
		'July',
		'August',
		'September',
		'October',
		'November',
		'December'
	]
	let monthsOfYear: string[] = $state([])
	const daysOfWeekOptions: string[] = [
		'Sunday',
		'Monday',
		'Tuesday',
		'Wednesday',
		'Thursday',
		'Friday',
		'Saturday'
	]
	let daysOfWeek: string[] = $state([])
	let UTCTime: string = $state('')

	const weekly = $derived(
		flowEditor && cronVersion === 'v2' ? parseWeeklySchedule(schedule) : undefined
	)
	const weekdays = [1, 2, 3, 4, 5]
	const allDays = [...weekdays, 6, 0]
	const repeatOptions = [
		{ value: 'daily', label: 'Daily' },
		{ value: 'weekdays', label: 'Weekdays' },
		{ value: 'days', label: 'Pick days' },
		{ value: 'cron', label: 'Cron' }
	]
	// Keep the raw editor open while typing, even when a partial expression fits a preset.
	let editor = $state<'cron' | 'days' | undefined>(untrack(() => (weekly ? undefined : 'cron')))
	const repeat = $derived.by(() => {
		if (!weekly || editor === 'cron') return 'cron'
		if (editor === 'days') return 'days'
		if (weekly.days.length === 7) return 'daily'
		return weekly.days.join() === weekdays.join() ? 'weekdays' : 'days'
	})

	function setWeekly(time: string, selected: number[]) {
		if (weekly?.time === time && weekly.days.join() === [...selected].sort().join()) return
		const [hour, minute] = time.split(':').map(Number)
		const days =
			selected.length === 7
				? '*'
				: selected.map((d) => daysOfWeekOptions[d].slice(0, 3).toLowerCase()).join(',')
		schedule = `0 ${minute} ${hour} * * ${days}`
	}

	function selectRepeat(value: string) {
		editor = value === 'days' || value === 'cron' ? value : undefined
		if (value === 'cron' || (value === 'days' && weekly)) return
		setWeekly(weekly?.time ?? '12:00', value === 'weekdays' ? weekdays : allDays)
	}

	// A slower reply for an earlier cron or timezone must not overwrite the current preview.
	const previewRequests = latestRequest()
	async function handleScheduleInput(input: string, timezone: string): Promise<void> {
		const isLatest = previewRequests.start()
		if (flowEditor) {
			preview = undefined
			if (!input.trim()) {
				validCRON = false
				return
			}
		}
		try {
			const result = await ScheduleService.previewSchedule({
				requestBody: { schedule: formatCron(input), timezone, cron_version: cronVersion }
			})
			if (!isLatest()) return
			preview = result
			validCRON = true
		} catch (err) {
			if (!isLatest()) return
			if (err.status == 400 && err.body.includes('cron')) {
				validCRON = false
			} else {
				sendUserToast(err.body, true)
				validCRON = false
			}
		}
	}

	let nschedule = $state('')

	function formatDate(timezone) {
		try {
			return new Intl.DateTimeFormat('en-GB', {
				weekday: 'short',
				day: '2-digit',
				month: 'short',
				year: 'numeric',
				hour: flowEditor ? '2-digit' : 'numeric',
				minute: 'numeric',
				second: flowEditor && repeat !== 'cron' ? undefined : 'numeric',
				timeZone: timezone,
				timeZoneName: 'short'
			}).format
		} catch (ee) {
			sendUserToast(
				`Invalid timezone: ${timezone}. Update your browser's timezone preference`,
				true
			)
			return new Intl.DateTimeFormat('en-GB', {
				weekday: 'short',
				day: '2-digit',
				month: 'short',
				year: 'numeric',
				hour: 'numeric',
				minute: 'numeric',
				second: 'numeric',
				timeZone: 'Europe/Paris',
				timeZoneName: 'short'
			}).format
		}
	}

	const timezoneItems = Object.keys(timezones)
		.map((key) => {
			return Object.keys(timezones[key])
				.map((subKey) => {
					return {
						value: subKey,
						label: subKey,
						group: timezones[key][subKey][1] as string
					}
				})
				.flat()
		})
		.flat()
	// The list holds no legacy aliases, but browsers report some zones by their old name
	// (Asia/Calcutta, Europe/Kiev) and saved schedules may use one (US/Eastern): keep it selectable.
	const items = $derived(
		!timezone || timezoneItems.some((i) => i.value === timezone)
			? timezoneItems
			: [{ value: timezone, label: timezone, group: 'Current' }, ...timezoneItems]
	)
	$effect(() => {
		// The same text can describe a different weekday after a version switch.
		schedule
		timezone
		cronVersion
		untrack(() => {
			if (flowEditor || !emptyString(schedule)) handleScheduleInput(schedule, timezone)
		})
	})
	$effect(() => {
		// CRON string format
		// sec  min   hour      day of month   month     day of week   year
		// 0    30    9,12,15   1,15           May-Aug   Mon,Wed,Fri   2018/2

		let s_daysOfMonth = ''
		// if (lastDayOfMonth) {
		// 	s_daysOfMonth = 'L'
		// } else
		if (daysOfMonth.length > 0) {
			s_daysOfMonth = daysOfMonth.join(',')
		} else {
			s_daysOfMonth = '*'
		}

		let s_months = ''
		if (monthsOfYear.length > 0) {
			s_months = monthsOfYear.map((m) => m.slice(0, 3).toLowerCase()).join(',')
		} else {
			s_months = '*'
		}

		let s_daysOfWeek = ''
		if (daysOfWeek.length > 0) {
			s_daysOfWeek = daysOfWeek.map((d) => d.slice(0, 3).toLowerCase()).join(',')
		} else {
			s_daysOfWeek = '*'
		}

		const s_AtUTCHours = parseInt(UTCTime.split(':')[0]) || '0'
		const s_AtUTCMinutes = parseInt(UTCTime.split(':')[1]) || '0'

		// If using the basic editor, set the cron string based on the selected options
		if (executeEvery === 'second') {
			if (seconds > 0) {
				nschedule = `*/${seconds} * * * * *`
			} else {
				nschedule = `* * * * * *`
			}
		} else if (executeEvery === 'minute') {
			if (minutes > 0) {
				nschedule = `0 */${minutes} * * * *`
			} else {
				nschedule = `* * * * * *`
			}
		} else if (executeEvery === 'hour') {
			if (hours > 0) {
				nschedule = `0 0 */${hours} * * *`
			} else {
				nschedule = `* * * * * *`
			}
		} else if (executeEvery === 'day-month') {
			nschedule = `0 ${s_AtUTCMinutes} ${s_AtUTCHours} ${s_daysOfMonth} * *`
		} else if (executeEvery === 'month') {
			nschedule = `0 ${s_AtUTCMinutes} ${s_AtUTCHours} ${s_daysOfMonth} ${s_months} *`
		} else if (executeEvery === 'day-week') {
			nschedule = `0 ${s_AtUTCMinutes} ${s_AtUTCHours} * * ${s_daysOfWeek}`
		}
	})
	let dateFormatter = $derived(formatDate(timezone))
</script>

<div class={flowEditor ? 'flex flex-col gap-3' : 'w-full flex space-x-8'}>
	<div class={flowEditor ? 'flex flex-col gap-3' : 'w-full flex flex-col gap-4'}>
		{#if flowEditor && cronVersion === 'v2'}
			<Label label="Repeat">
				<ToggleButtonGroup
					ariaLabel="Repeat"
					selected={repeat}
					{disabled}
					onSelected={selectRepeat}
					tabListClass="w-full [&>span]:grow"
					wrap
				>
					{#snippet children({ item })}
						{#each repeatOptions as option (option.value)}
							<ToggleButton
								{...option}
								{disabled}
								size="sm"
								class="grow whitespace-nowrap"
								{item}
							/>
						{/each}
					{/snippet}
				</ToggleButtonGroup>
			</Label>
			{#if repeat === 'days' && weekly}
				{@const selected = weekly.days}
				<div class="grid grid-cols-7 gap-1" role="group" aria-label="Days of the week">
					{#each allDays as day (day)}
						{@const active = selected.includes(day)}
						<Button
							variant="default"
							unifiedSize="sm"
							btnClasses="w-full px-1"
							aria-label={daysOfWeekOptions[day]}
							aria-pressed={active}
							selected={active}
							disabled={disabled || (active && selected.length === 1)}
							onClick={() => {
								if (weekly)
									setWeekly(
										weekly.time,
										active ? selected.filter((d) => d !== day) : [...selected, day]
									)
							}}
						>
							{daysOfWeekOptions[day].slice(0, 3)}
						</Button>
					{/each}
				</div>
			{/if}
		{/if}
		{#if !flowEditor || repeat === 'cron'}
			<div class="flex flex-col gap-1">
				<label for="cron-schedule" class="text-xs font-semibold text-emphasis">Cron</label>

				<div class="flex flex-row flex-wrap gap-2 items-center">
					<div class="flex-1 min-w-[160px]">
						<TextInput
							inputProps={{
								type: 'text',
								id: 'cron-schedule',
								name: 'cron-schedule',
								placeholder: '0 0 */1 * * *',
								disabled: disabled
							}}
							bind:value={schedule}
							error={!validCRON}
						/>
					</div>
					{#if !disabled}
						<div class="flex flex-row gap-2 shrink-0">
							{@render cronBuilder()}
							<CronGen bind:schedule bind:cronVersion />
						</div>
					{/if}
				</div>
				{#if !validCRON}
					<div class="text-red-600 text-2xs"> Invalid cron syntax </div>
				{/if}
				<div class="flex flex-row-reverse text-2xs text-secondary hover:underline">
					<a
						class="text-primary"
						href="https://www.windmill.dev/docs/core_concepts/scheduling#cron-syntax"
						target="_blank">{flowEditor ? 'Cron syntax' : 'Croner'}</a
					>
				</div>
			</div>
		{/if}
		<div class={flowEditor ? 'flex flex-wrap gap-3' : 'contents'}>
			{#if flowEditor && repeat !== 'cron' && weekly}
				<Label label="Time" for="schedule-time" class="w-28">
					<TextInput
						inputProps={{ type: 'time', id: 'schedule-time', disabled }}
						bind:value={
							() => weekly?.time ?? '',
							(value) => {
								if (weekly && value) setWeekly(String(value), weekly.days)
							}
						}
					/>
				</Label>
			{/if}
			<Label
				label={flowEditor ? 'Time zone' : 'Timezone'}
				for={flowEditor ? 'schedule-zone' : undefined}
				class={flowEditor ? 'min-w-32 flex-1' : undefined}
			>
				{#if disabled}
					<div>
						<Badge><span class="text-primary dark:text-primary-inverse">{timezone}</span></Badge>
					</div>
				{:else}
					<Select
						{items}
						id={flowEditor ? 'schedule-zone' : undefined}
						class="w-full"
						bind:value={timezone}
						groupBy={(item) => item.group}
						sortBy={(a, b) => {
							if (a.group[0] === '+' && b.group[0] === '-') return -1
							if (a.group[0] === '-' && b.group[0] === '+') return 1
							return a.group.localeCompare(b.group)
						}}
					/>
				{/if}
			</Label>
		</div>
	</div>

	{#if flowEditor}
		<div class="text-xs text-secondary min-h-4" aria-live="polite">
			{#if preview?.length}
				{@const next = preview[0]}
				<Section label="Next times" collapsable compact small bind:collapsed={previewCollapsed}>
					{#snippet header()}
						<span class="font-normal text-secondary">{dateFormatter(new Date(next))}</span>
					{/snippet}
					{#each preview.slice(1) as date (date)}
						<div>{dateFormatter(new Date(date))}</div>
					{/each}
				</Section>
			{:else if preview}
				No upcoming times.
			{:else if validCRON}
				Checking schedule…
			{/if}
		</div>
	{:else}
		<div class="w-full flex flex-col space-y-2">
			<div class="text-xs font-semibold text-emphasis leading-none"
				>Estimated upcoming events ({timezone})</div
			>
			<div class="flex flex-col space-y-2">
				<div class="flex flex-col rounded-md p-4 border text-primary gap-0.5">
					{#each preview as date (date)}
						<span class="text-xs">{dateFormatter(new Date(date))}</span>
					{/each}
				</div>
			</div>
		</div>
	{/if}
</div>

{#snippet cronBuilder()}
	<CronBuilder>
		{#snippet children({ close })}
			<div class="w-full flex flex-col gap-6">
				<div class="w-full flex flex-col gap-1">
					<div class="text-emphasis font-semibold text-xs leading-none">Execute schedule every</div>

					<div class="w-full flex gap-4 items-start">
						<Select
							class="flex-1 min-w-0"
							disablePortal
							{disabled}
							id="execute_every"
							bind:value={executeEvery}
							items={[
								{ value: 'second', label: 'Second(s)' },
								{ value: 'minute', label: 'Minute(s)' },
								{ value: 'hour', label: 'Hour(s)' },
								{ value: 'day-month', label: 'Day of the month' },
								{ value: 'month', label: 'Month(s)' },
								{ value: 'day-week', label: 'Day of the week' }
							]}
						/>

						{#if executeEvery == 'second' || executeEvery == 'minute' || executeEvery == 'hour'}
							<div class="flex-1 min-w-0 flex flex-col gap-1">
								{#if executeEvery == 'second'}
									<TextInput
										inputProps={{ type: 'number', min: 0, max: 59, disabled }}
										bind:value={seconds}
									/>
									<small class="text-secondary text-2xs">Valid range 0-59</small>
								{:else if executeEvery == 'minute'}
									<TextInput
										inputProps={{ type: 'number', min: 0, max: 59, disabled }}
										bind:value={minutes}
									/>
									<small class="text-secondary text-2xs">Valid range 0-59</small>
								{:else}
									<TextInput
										inputProps={{ type: 'number', min: 0, max: 23, disabled }}
										bind:value={hours}
									/>
									<small class="text-secondary text-2xs">Valid range 0-23</small>
								{/if}
							</div>
						{/if}
					</div>
				</div>

				{#if executeEvery == 'month'}
					<div class="w-full flex flex-col">
						<MultiSelect
							disablePortal
							{disabled}
							class="w-full"
							bind:value={monthsOfYear}
							items={safeSelectItems(monthsOfYearOptions)}
							placeholder="Every month"
						/>
					</div>
				{/if}

				{#if executeEvery == 'day-week'}
					<div class="w-full flex flex-col">
						<MultiSelect
							disablePortal
							{disabled}
							class="w-full"
							bind:value={daysOfWeek}
							items={safeSelectItems(daysOfWeekOptions)}
							placeholder="Every day"
						/>
					</div>
				{/if}

				{#if executeEvery == 'day-month' || executeEvery == 'month'}
					<div class="w-full flex flex-col gap-1">
						{#if executeEvery == 'month'}
							<small class="text-secondary text-2xs font-normal">On day of the month</small>
						{/if}
						<MultiSelect
							class="w-full"
							disablePortal
							{disabled}
							bind:value={daysOfMonth}
							items={safeSelectItems(daysOfMonthOptions)}
							placeholder="Every day"
						/>
						<small class="text-secondary text-2xs font-normal"
							>Schedule will only execute on valid calendar days</small
						>
					</div>
				{/if}

				{#if executeEvery == 'day-month' || executeEvery == 'month' || executeEvery == 'day-week'}
					<div class="w-full flex flex-col gap-1">
						<small class="font-semibold text-emphasis text-xs">At time</small>
						<TextInput
							inputProps={{ type: 'time', name: 'atUTCTime', id: 'atUTCTime', disabled }}
							bind:value={UTCTime}
						/>
					</div>
				{/if}

				<div class="w-full flex flex-col gap-1">
					<div class="text-emphasis font-semibold text-xs">Preview New Cron</div>

					<div class="flex p-2 px-4 rounded-md bg-surface-secondary text-xs text-primary">
						<span>{nschedule}</span>
					</div>
				</div>
			</div>

			<div class="mt-8">
				<Button
					variant="accent"
					unifiedSize="md"
					on:click={() => {
						schedule = nschedule
						close()
					}}
				>
					Set cron schedule
				</Button>
			</div>
		{/snippet}
	</CronBuilder>
{/snippet}
