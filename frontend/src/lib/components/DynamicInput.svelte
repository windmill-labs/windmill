<script lang="ts" module>
	function validSelectObject(x): string | undefined {
		if (typeof x != 'object') {
			return JSON.stringify(x) + ' is not an object'
		}
		let keys = Object.keys(x)
		if (!keys.includes('value') || !keys.includes('label')) {
			return JSON.stringify(x) + ' does not contain value or label field'
		}
		if (typeof x['label'] != 'string') {
			return JSON.stringify(x) + ' label is not a string'
		}
		return
	}
</script>

<script lang="ts">
	import { usePromise } from '$lib/svelte5Utils.svelte'
	import JobLoader, { type Callbacks } from './JobLoader.svelte'
	import Select from './select/Select.svelte'
	import MultiSelect from './select/MultiSelect.svelte'
	import { safeSelectItems } from './select/utils.svelte'
	import Tooltip from './Tooltip.svelte'
	import { Loader2 } from 'lucide-svelte'
	import { type DynamicInput } from '$lib/utils'
	import { deepEqual } from 'fast-equals'
	import { untrack } from 'svelte'
	import { getHelperEntrypointArgs } from '$lib/infer'
	import { resource } from 'runed'
	import { JobService } from '$lib/gen'
	import { workspaceStore } from '$lib/stores'
	import { Button } from './common'
	import HighlightCode from './HighlightCode.svelte'
	import {
		approvalEpoch,
		approvalKey as toApprovalKey,
		bumpApprovalEpoch,
		isPrompter,
		readApproval,
		registerPrompter
	} from './dynamicSelectApproval.svelte'
	import { randomUUID } from '$lib/utils/uuid'

	interface Props {
		value?: any
		helperScript?: DynamicInput.HelperScript
		format: string
		otherArgs?: Record<string, any>
		name: string
		/** Workspace the helper script runs in; defaults to the nav workspace. */
		workspace?: string
		/** Reaches the fallback editor too, which is what renders when there is no
		 * `helperScript` — a caller disabling this argument means all of it. */
		disabled?: boolean
	}

	let {
		value = $bindable(),
		helperScript,
		format,
		otherArgs: otherArgs,
		workspace = undefined,
		disabled = false
	}: Props = $props()

	let [inputType, entrypoint] = $derived(format.includes('-') ? format.split('-', 2) : [format, ''])

	let isMultiple = $derived(inputType === 'dynmultiselect')
	let isSelect = $derived(inputType === 'dynselect' || inputType === 'dynmultiselect')

	$effect.pre(() => {
		if (isMultiple && value === undefined) {
			value = []
		}
	})

	let resultJobLoader: JobLoader | undefined = $state()
	// loadInit:false — the $effect below owns the first refresh once
	// resultJobLoader is bound; without this the promise is kicked off twice.
	let _items = usePromise(getItemsFromOptions, { clearValueOnRefresh: false, loadInit: false })
	let items = $derived(_items.value)

	let filterText: string = $state('')
	let open: boolean = $state(false)

	async function getItemsFromOptions() {
		return new Promise<{ label: string; value: any }[]>((resolve, reject) => {
			let cb: Callbacks = {
				doneResult({ result }) {
					if (!result || !Array.isArray(result)) {
						if (result?.error?.message && result?.error?.name) {
							reject(
								`Error in ${inputType} function execution: ` +
									result?.error?.name +
									' - ' +
									result?.error?.message
							)
						} else {
							reject('Result was not an array but ' + JSON.stringify(result, null, 2))
						}
						return
					}
					if (result.length == 0) resolve([])

					if (result.every((x) => typeof x == 'string')) {
						result = result.map((x) => ({ label: x, value: x }))
					} else if (result.find((x) => validSelectObject(x) != undefined)) {
						reject(validSelectObject(result.find((x) => validSelectObject(x) != undefined)))
						return
					}
					resolve(result)
				},
				cancel: () => reject(),
				doneError({ id, error }) {
					reject(error)
				}
			}
			resultJobLoader?.runDynamicInputScript(
				entrypoint,
				helperScript!,
				{ ...otherArgs, filterText, _ENTRYPOINT_OVERRIDE: entrypoint },
				cb
			)
		})
	}

	let neverLoaded = $state(true)

	// Loading the options runs the helper as the viewer, without their admin rights. Inline helper
	// code comes from the editor, whose content can be seeded from a link: it runs only once the
	// viewer opens the dropdown. A deployed helper loads with the form, once the viewer approved its
	// version (or deployed it): the server refuses it otherwise.
	let openedOnce = $state(false)
	$effect(() => {
		if (open) openedOnce = true
	})
	let deployed = $derived(helperScript?.source === 'deployed' ? helperScript : undefined)
	let helperWorkspace = $derived(workspace ?? $workspaceStore!)
	let approvalKey = $derived(
		deployed ? toApprovalKey(helperWorkspace, deployed.runnable_kind, deployed.path) : undefined
	)
	// Keyed on strings: a parent may build a new `helperScript` object on every update.
	const approval = resource(
		() =>
			[
				approvalKey,
				approvalKey ? approvalEpoch(approvalKey) : 0,
				helperWorkspace,
				deployed?.runnable_kind,
				deployed?.path
			] as const,
		async ([key, epoch, workspace, runnableKind, path]) =>
			key && runnableKind && path
				? readApproval(key, epoch, workspace, runnableKind, path)
				: undefined
	)
	const inputId = randomUUID()
	$effect(() => {
		if (approvalKey) return registerPrompter(approvalKey, inputId)
	})
	let prompter = $derived(approvalKey ? isPrompter(approvalKey, inputId) : false)
	let approved = $derived(deployed ? approval.current?.approved === true : true)
	let canLoad = $derived(deployed ? approved : open || openedOnce)

	let showCode = $state(false)
	let approving = $state(false)
	let approveError = $state<string | undefined>(undefined)
	async function approve() {
		const current = approval.current
		const key = approvalKey
		if (!deployed || !current || !key) return
		approving = true
		approveError = undefined
		try {
			await JobService.approveDynamicSelect({
				workspace: helperWorkspace,
				requestBody: {
					path: deployed.path,
					runnable_kind: deployed.runnable_kind,
					version: current.version
				}
			})
		} catch (e: any) {
			approveError = e?.body ?? String(e)
		} finally {
			approving = false
			bumpApprovalEpoch(key)
		}
	}

	$effect(() => {
		if (_items.value && value !== undefined && isSelect) {
			if (isMultiple && Array.isArray(value) && Array.isArray(_items.value)) {
				const availableValues = new Set(_items.value.map((x) => x.value))
				const filteredValue = value.filter((v) => availableValues.has(v))
				if (filteredValue.length !== value.length) {
					value = filteredValue
				}
			} else if (!isMultiple && value !== undefined) {
				if (!_items.value.find((x) => x.value == value)) {
					value = undefined
				}
			}
		}
	})

	let lastArgs = $state.snapshot(untrack(() => otherArgs))

	let timeout: number | undefined = $state()
	let nargs = $state($state.snapshot(untrack(() => otherArgs)))
	$effect(() => {
		otherArgs
		untrack(() => clearTimeout(timeout))
		timeout = setTimeout(() => {
			nargs = $state.snapshot(otherArgs)
		}, 1000)
	})

	// Parameter names declared by the helper function. When known, we restrict
	// the change-detection to only those keys so typing in unrelated form fields
	// no longer retriggers the dynselect job. `undefined` means we couldn't
	// determine the signature → fall back to a full-args comparison.
	let helperParams = $state<Set<string> | undefined>(undefined)

	$effect(() => {
		const script = helperScript
		const ep = entrypoint
		if (!script) {
			helperParams = undefined
			return
		}
		let cancelled = false
		void getHelperEntrypointArgs(script, ep || undefined).then((params) => {
			if (!cancelled) helperParams = params
		})
		return () => {
			cancelled = true
		}
	})

	function filterArgs(args: Record<string, any> | undefined) {
		if (!args || !helperParams) return args
		const filtered: Record<string, any> = {}
		for (const k of helperParams) {
			if (k in args) filtered[k] = args[k]
		}
		return filtered
	}

	$effect(() => {
		;[filterText, entrypoint, helperScript]
		if (
			resultJobLoader &&
			canLoad &&
			(open || neverLoaded || !deepEqual(filterArgs(lastArgs), filterArgs(nargs)))
		) {
			neverLoaded = false
			lastArgs = $state.snapshot(otherArgs)
			_items.refresh()
		}
	})
</script>

{#if helperScript}
	<JobLoader onlyResult workspaceOverride={workspace} bind:this={resultJobLoader} />

	<div class="w-full flex-col flex">
		{#if inputType === 'dynmultiselect'}
			<MultiSelect
				bind:value
				items={safeSelectItems(items || [])}
				placeholder="Select items"
				onOpen={() => (openedOnce = true)}
				noItemsMsg={_items.status === 'loading' ? 'Loading...' : 'No items found'}
				disabled={disabled || !approved || _items.status === 'loading'}
			/>
		{:else if inputType === 'dynselect'}
			<Select
				bind:value
				bind:open
				{items}
				bind:filterText
				loading={!open && _items.status === 'loading'}
				disabled={disabled || !approved}
				clearable
				noItemsMsg={_items.status === 'loading' ? 'Loading...' : 'No items found'}
			/>
		{:else}
			<!-- Future dynamic input types can be added here -->
			<div class="text-red-400 text-sm">
				Unsupported dynamic input type: {inputType}
			</div>
		{/if}
		{#if deployed && approval.current && !approved && !prompter}
			<span class="text-2xs text-secondary mt-1">Loads once the first input above is approved.</span>
		{:else if deployed && approval.current && !approved}
			<div class="flex flex-col gap-1 mt-1">
				<div class="flex flex-wrap items-center gap-2">
					<span class="text-2xs text-secondary">
						The options of this form come from code by {approval.current.author}, which runs as
						you. Approve this version to load them.
					</span>
					<Button variant="subtle" unifiedSize="xs" onclick={() => (showCode = !showCode)}>
						{showCode ? 'Hide code' : 'View code'}
					</Button>
					<Button variant="accent" unifiedSize="xs" loading={approving} onclick={approve}>
						Approve and load
					</Button>
				</div>
				{#if showCode}
					<div class="max-h-80 overflow-auto rounded-md border border-light">
						<HighlightCode
							language={approval.current.language}
							code={approval.current.code}
							className="p-2"
						/>
					</div>
				{/if}
				{#if approveError}
					<div class="text-red-400 text-2xs">{approveError}</div>
				{/if}
			</div>
		{:else if deployed && approval.error}
			<div class="text-red-400 text-2xs">
				error: <Tooltip>{approval.error.message}</Tooltip>
			</div>
		{/if}
		{#if _items.error}
			<div class="text-red-400 text-2xs">
				error: <Tooltip>{_items.error}</Tooltip>
			</div>
		{/if}
	</div>
{:else}
	<div class="flex flex-col gap-1 w-full">
		<div class="text-xs text-primary"
			>Dynamic input ({inputType}) is not available in this mode, write value directly</div
		>
		{#await import('$lib/components/JsonEditor.svelte')}
			<Loader2 class="animate-spin" />
		{:then Module}
			<Module.default code={JSON.stringify(value, null, 2)} {disabled} bind:value />
		{/await}
	</div>
{/if}
