<script module>
	const dynamicTemplateRegexPairs = buildPrefixRegex([
		'flow_input',
		'results',
		'resource',
		'variable',
		'flow_env'
	])
</script>

<script lang="ts">
	import type { Schema } from '$lib/common'
	import type { InputCat, DynamicInput as DynamicInputTypes } from '$lib/utils'
	import { createEventDispatcher, getContext, onDestroy, untrack, type Snippet } from 'svelte'
	import { computeShow, quickjsSettled } from '$lib/utils/quickjsEval.svelte'

	import ArgInput from './ArgInput.svelte'
	import FieldHeader from './FieldHeader.svelte'
	import DynamicInputHelpBox from './flows/content/DynamicInputHelpBox.svelte'
	import type { PropPickerWrapperContext } from './flows/propPicker/PropPickerWrapper.svelte'
	import { codeToStaticTemplate, getDefaultExpr } from './flows/utils.svelte'
	import { keepsManagedMemory } from './flows/agentFormFields'
	import SimpleEditor from './SimpleEditor.svelte'
	import { Button, ButtonType } from '$lib/components/common'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import { tick } from 'svelte'
	import { buildPrefixRegex } from './flows/previousResults'
	import type VariableEditor from './VariableEditor.svelte'
	import type ItemPicker from './ItemPicker.svelte'
	import type { InputTransform } from '$lib/gen'
	import TemplateEditor from './TemplateEditor.svelte'
	import { setInputCat as computeInputCat, isCodeInjection } from '$lib/utils'
	import { escapeTemplateBackticks } from '$lib/utils/templateLiteral'
	import { ChevronDown, FunctionSquare, InfoIcon, Plug } from 'lucide-svelte'
	import { getResourceTypes } from './resourceTypesStore'
	import type { FlowCopilotContext } from './copilot/flow'
	import StepInputGen from './copilot/StepInputGen.svelte'
	import type { PickableProperties } from './flows/previousResults'
	import { twMerge } from 'tailwind-merge'
	import FlowPlugConnect from './FlowPlugConnect.svelte'
	import PropPickerDropdown from './flows/propPicker/PropPickerDropdown.svelte'
	import PickList from './flows/propPicker/PickList.svelte'
	import {
		browseToken,
		buildPickList,
		directInputSource,
		folderKey,
		parentFolder,
		tokenAround,
		type PickFolder,
		type PickItem,
		type PickList as PickListResult
	} from './flows/propPicker/pickList'
	import { addFlowInput } from './flows/propPicker/newFlowInput'
	import type { FlowEditorContext } from './flows/types'
	import { deepEqual } from 'fast-equals'
	import S3ArrayHelperButton from './S3ArrayHelperButton.svelte'
	import TextInput, { inputBorderClass } from './text_input/TextInput.svelte'
	import FakeMonacoPlaceHolder from './FakeMonacoPlaceHolder.svelte'
	import { slideDynamic } from '$lib/transitions'
	import InputError from './InputError.svelte'
	import { expressionView } from './flows/expressionView.svelte'

	interface Props {
		schema: Schema | { properties?: Record<string, any>; required?: string[] }
		arg: InputTransform | any
		argName: string
		/** Display name, when the schema key isn't what the user should read. */
		label?: string
		/** Replaces the label header, so a setting's own toggle can name the field. */
		header?: Snippet
		/** Indent the input under the header's label, for a header that starts with a switch. */
		indentUnderHeader?: boolean
		/** Renders after the label: a button to unset the field, a badge. */
		labelExtra?: Snippet
		/** Drop the schema's description paragraph, for a form that carries it in a tooltip. */
		hideDescription?: boolean
		/** Keep the connect and transform controls out of the way until the row is reached, unless
		 *  the field already holds something the controls are needed to read. */
		subtleControls?: boolean
		/** The kind this field always holds, for a value that doesn't carry a `type` of its
		 *  own — a flow predicate is stored as a bare `{ expr }`. */
		argType?: InputTransform['type']
		/** Keep only the header: the setting owning this field is switched off, so there is
		 *  no value yet. Rendering the header here (rather than swapping in a bare toggle
		 *  outside) keeps one persistent row, so the field can slide in and out under it. */
		collapsed?: boolean
		/** Slide the input in and out as `collapsed` flips. */
		animateAppear?: boolean
		/** Message shown under the field, which also turns its border red. */
		error?: string | undefined
		headerTooltip?: string | undefined
		headerTooltipIconClass?: string
		HeaderTooltipIcon?: any
		extraLib?: string
		inputCheck?: boolean
		previousModuleId: string | undefined
		pickForField?: string | undefined
		variableEditor?: VariableEditor | undefined
		itemPicker?: ItemPicker | undefined
		/** Hide the static/expression switch, for a field that only ever holds one kind.
		 *  The connect button and the AI helper stay. */
		noDynamicToggle?: boolean
		/** Hide the connect button, for a surface with nothing to connect to. Distinct from
		 *  `noDynamicToggle`, which a field forced to an expression also sets. */
		noConnect?: boolean
		/** Drop the expression option, and every affordance that writes one: an expression reaching
		 *  such a field is stored and deployed like any other, whichever control put it there. The
		 *  rest of the switch stays, so a field can still be AI-filled or static. A field already
		 *  holding an expression keeps the option, or it could not be switched off it. */
		noJavascript?: boolean
		/** For a field that only holds an expression, with `noDynamicToggle`: show a direct
		 *  reference as its source, with a Source/JavaScript switch, as the step inputs do.
		 *  The value is not touched by the switch, so a calculation stays in code. */
		sourceView?: boolean
		/** A step setting rather than a step input: its picker offers no flow input to add, since
		 *  the setting's key is not a name the flow should ask for. */
		noNewFlowInput?: boolean
		/** Replaces the default StepInputGen, for a field with its own AI helper. That
		 *  helper drives `suggestion` (its ghost text) and `aiOnKeyUp` (Tab to accept),
		 *  which the built-in one reaches through `stepInputGen` instead. */
		aiGen?: Snippet
		suggestion?: string
		focused?: boolean
		aiOnKeyUp?: (e: KeyboardEvent) => void
		argExtra?: Record<string, any>
		pickableProperties?: PickableProperties | undefined
		enableAi?: boolean
		hideHelpButton?: boolean
		/** A footnote under the input, sharing the Help toggle's row when there is one. */
		hint?: string
		class?: string
		editor?: SimpleEditor | undefined
		otherArgs?: Record<string, InputTransform>
		helperScript?: DynamicInputTypes.HelperScript | undefined
		isAgentTool?: boolean
		allowedAiTransforms?: string[] | undefined
		s3StorageConfigured?: boolean
		chatInputEnabled?: boolean
		workspace?: string | undefined
	}

	let {
		schema = $bindable(),
		arg = $bindable(),
		argName = $bindable(),
		label = undefined,
		header = undefined,
		indentUnderHeader = true,
		labelExtra = undefined,
		hideDescription = false,
		subtleControls = false,
		argType = undefined,
		collapsed = false,
		animateAppear = false,
		error = undefined,
		headerTooltip = undefined,
		headerTooltipIconClass = '',
		HeaderTooltipIcon = InfoIcon,
		extraLib = $bindable('missing extraLib'),
		inputCheck = $bindable(true),
		previousModuleId,
		pickForField = $bindable(undefined),
		variableEditor = undefined,
		itemPicker = undefined,
		noDynamicToggle = false,
		noConnect = false,
		noJavascript = false,
		sourceView = false,
		noNewFlowInput = false,
		aiGen = undefined,
		suggestion = $bindable(),
		focused = $bindable(),
		aiOnKeyUp = undefined,
		argExtra = {},
		pickableProperties = undefined,
		enableAi = false,
		hideHelpButton = false,
		hint = undefined,
		class: className = '',
		editor = $bindable(undefined),
		otherArgs = {},
		helperScript = undefined,
		isAgentTool = false,
		allowedAiTransforms = isAgentTool ? undefined : [],
		s3StorageConfigured = true,
		chatInputEnabled = false,
		workspace
	}: Props = $props()

	let monaco: SimpleEditor | undefined = $state(undefined)
	let monacoTemplate: TemplateEditor | undefined = $state(undefined)

	let hidden = $state(false)

	const variableMatch = (value: string): RegExpMatchArray | null =>
		value.match(/^variable\('([^']+)'\)$/)
	const resourceMatch = (value: string): RegExpMatchArray | null =>
		value.match(/^resource\('([^']+)'\)$/)

	const dispatch = createEventDispatcher()

	$effect(() => {
		editor = monaco
	})

	const { shouldUpdatePropertyType, exprsToSet } =
		getContext<FlowCopilotContext | undefined>('FlowCopilotContext') || {}

	const propPickerWrapperContext: PropPickerWrapperContext | undefined =
		getContext<PropPickerWrapperContext>('PropPickerWrapper')
	const pickerMode = $derived(propPickerWrapperContext?.pickerMode?.() ?? 'pane')
	const {
		inputMatches,
		connectProp: focusProp,
		propPickerConfig,
		clearConnect: clearFocus,
		openPicker,
		exprBeingEdited
	} = propPickerWrapperContext ?? {}
	let connecting = $derived($propPickerConfig?.propName == argName)
	const exprSourceMode = $derived(sourceView && noDynamicToggle && !noConnect)
	const inputSource = $derived(
		(pickerMode === 'dropdown' || exprSourceMode) &&
			arg?.type === 'javascript' &&
			typeof arg.expr === 'string'
			? directInputSource(
					arg.expr,
					propPickerWrapperContext?.pickSource?.().summaries,
					pickableProperties?.loopDepth
				)
			: undefined
	)

	let inputCat = $derived(
		computeInputCat(
			schema?.properties?.[argName]?.type,
			schema?.properties?.[argName]?.format,
			schema?.properties?.[argName]?.items?.type,
			schema?.properties?.[argName]?.enum,
			schema?.properties?.[argName]?.contentEncoding
		)
	)

	// Whether this specific field is allowed to use AI transforms
	let fieldAllowsAi = $derived(
		allowedAiTransforms === undefined || allowedAiTransforms.includes(argName)
	)

	// A `${}` field is static text that interpolates JavaScript, so it is only on offer where
	// expressions are. Elsewhere the same field is plain static: labelled `static`, edited in the
	// ordinary input, with no `${...}` hint promising an escape hatch that isn't there.
	let staticTemplateOffered = $derived(isStaticTemplate(inputCat) && !noJavascript)

	// `argType` wins over whatever the value carries: a predicate has no `type` field, so
	// inferring would land it on the static input instead of the expression editor.
	const argKind = $derived(argType ?? arg?.type)
	// A string template can be edited as a value even though its transform is JavaScript.
	let propertyType = $state(untrack(() => argType) ?? getPropertyType(arg))
	const hasSourceMode = $derived(
		pickerMode === 'dropdown' &&
			!noConnect &&
			!noJavascript &&
			!noDynamicToggle &&
			inputCat !== 'dynamic'
	)
	// A direct reference is still JavaScript. Keep the editor mounted if a calculation
	// happens to become a direct reference partway through an edit. Undefined follows the
	// browser's expression preference; a choice made on this field stays on this field.
	let editingExpression = $state<boolean | undefined>(undefined)
	const showCode = $derived(editingExpression ?? expressionView.val === 'javascript')
	const showSource = $derived(
		(hasSourceMode || exprSourceMode) && propertyType === 'javascript' && !!inputSource && !showCode
	)
	// An expression-only field that shows its source picks a new one from the same list.
	const listsSources = $derived(hasSourceMode || (exprSourceMode && pickerMode === 'dropdown'))
	const choosingSource = $derived(listsSources && connecting)
	let sourceSearch = $state('')
	let sourceButton: Button | undefined = $state()
	let searchInput: TextInput | undefined = $state()
	let focusAtEnd = false

	function toggleConnect() {
		if (connecting) {
			clearFocus?.()
			return
		}
		if (hasSourceMode && showCode && inputSource) {
			closeDropdown()
			editingExpression = false
			return
		}
		startConnect((path) => {
			if (pickerMode === 'sidePane') {
				pickIntoArg(path)
			} else {
				editingExpression = false
				if (!inputSource || path !== arg.expr.trim()) connectProperty(path)
				dispatch('change', { argName })
			}
		})
	}

	function startConnect(onPick: (path: string) => void) {
		closeDropdown()
		sourceSearch = ''
		filterActive = false
		pickReturn = undefined
		focusProp?.(
			argName,
			(path) => {
				onPick(path)
				return true
			},
			listsSources ? browseNode : undefined
		)
		if (pickerMode === 'dropdown') {
			propPickerWrapperContext?.loadPickContext?.()
			tick().then(focusField)
		}
	}

	/** A node of the graph clicked while the sources are listed: the list shows what it holds. */
	function browseNode(path: string) {
		const source = propPickerWrapperContext?.pickSource?.()
		if (!choosingSource || !source) return
		pickReturn = undefined
		sourceSearch = browseToken(source, path)
		tick().then(focusField)
	}

	function setExpr() {
		const newArg = $exprsToSet?.[argName]
		if (newArg?.type === 'javascript' && (arg?.type !== 'javascript' || arg.expr !== newArg.expr)) {
			propertyType = 'javascript'
			arg = { type: 'javascript', expr: newArg.expr }
		}
		exprsToSet?.set({
			...$exprsToSet,
			[argName]: undefined
		})
	}

	function updatePropertyType() {
		propertyType = $shouldUpdatePropertyType?.[argName] || 'static'
		shouldUpdatePropertyType?.set({
			...$shouldUpdatePropertyType,
			[argName]: undefined
		})
	}

	function getPropertyType(arg: InputTransform | any): InputTransform['type'] {
		// For agent tools, if static with undefined/empty value, treat as 'ai', meaning the field will be filled by the AI agent dynamically.
		if (
			fieldAllowsAi &&
			((arg?.type === 'static' && arg?.value === undefined) || arg?.type === 'ai')
		) {
			if (arg?.type === 'static') {
				arg.type = 'ai'
			}
			return 'ai'
		}

		let type: InputTransform['type'] = arg?.type ?? 'static'

		if (
			type == 'javascript' &&
			isStaticTemplate(inputCat) &&
			(arg?.expr?.length === 0 || arg?.expr?.[0] === '`')
		) {
			const newValue = codeToStaticTemplate(arg.expr)
			if (newValue) {
				type = 'static'
				arg.value = newValue
			}
		}

		return type
	}

	function setPropertyType(rawValue: string) {
		if (!arg) {
			return
		}

		// `${...}` becomes a JavaScript transform, so it is only read as one where such a transform
		// can be stored — the same condition `staticTemplateOffered` renders under. Elsewhere the
		// text stays what was typed, rather than turning into code the store then drops or, worse,
		// keeps pointing at a flow context this value will never be evaluated in.
		if (isCodeInjection(rawValue) && !noJavascript) {
			arg.expr = getDefaultExpr(
				argName,
				previousModuleId,
				`\`${escapeTemplateBackticks(rawValue.toString())}\``
			)
			arg.type = 'javascript'
			propertyType = 'static'
		} else {
			if (arg.type === 'javascript' && propertyType === 'static') {
				arg.type = 'static'
			}
			if (arg.type) {
				propertyType = arg.type
			}
			if (arg.expr != undefined) {
				arg.expr = undefined
			}
		}
	}

	let codeInjectionDetected = $state(false)

	// A static value is whatever JSON the field holds, so it need not be a string, and the caller
	// runs inside an effect: throwing here would take the whole form down rather than one field.
	function checkCodeInjection(rawValue: unknown): { word: string; value: string }[] | undefined {
		if (typeof rawValue !== 'string') {
			return undefined
		}
		if (!arg || !rawValue || rawValue.length < 3 || !dynamicTemplateRegexPairs) {
			return undefined
		}
		if (rawValue.trim() !== rawValue) {
			return undefined
		}
		const matches = dynamicTemplateRegexPairs.filter(({ regex }) => regex.test(rawValue))
		if (matches.length > 0) {
			return matches.map((m) => ({ word: m.word, value: rawValue }))
		}
		return undefined
	}

	async function setJavaScriptExpr(rawValue: string) {
		arg = {
			type: 'javascript',
			expr: rawValue
		}
		propertyType = 'javascript'
		await tick()
		monaco?.focus()
		await tick()
		monaco?.setCursorToEnd()
	}

	function handleKeyUp(e: KeyboardEvent) {
		if (choosingSource) return
		if (
			e.key === 'Tab' &&
			isStaticTemplate(inputCat) &&
			propertyType == 'static' &&
			!noDynamicToggle &&
			!noJavascript &&
			codeInjectionDetected
		) {
			setJavaScriptExpr(arg.value)
		} else {
			;(aiOnKeyUp ?? stepInputGen?.onKeyUp)?.(e)
		}
	}

	function isStaticTemplate(inputCat: InputCat) {
		return inputCat === 'string' || inputCat === 'sql' || inputCat == 'yaml'
	}

	function appendPathToArrayExpr(currentExpr: string | undefined, path: string) {
		const trimmedExpr = currentExpr?.trim() || ''

		let newExpr = trimmedExpr
		if (trimmedExpr.startsWith('[') && trimmedExpr.endsWith(']')) {
			// Parse existing array and append new item
			const innerContent = trimmedExpr.slice(1, -1).trim()
			if (innerContent) {
				newExpr = `[${innerContent}, ${path}]`
			} else {
				newExpr = `[${path}]`
			}
		} else {
			// Create new array with single item
			newExpr = `[${path}]`
		}
		arg.expr = newExpr
		arg.type = 'javascript'

		dispatch('change', { argName, arg })
	}

	function connectArrayItem() {
		startConnect((path) => {
			const current = arg.type === 'javascript' ? arg.expr : JSON.stringify(arg.value)
			propertyType = 'javascript'
			arg.value = undefined
			appendPathToArrayExpr(current, path)
		})
	}

	/** A predicate is usually half-written when you reach for a property, so insert at the
	 *  cursor and leave the rest of the expression alone. Only a field that isn't an
	 *  expression yet gets replaced outright. */
	function pickIntoArg(path: string) {
		if (propertyType === 'javascript' && monaco) {
			propPickerWrapperContext?.onPick?.(path)
		} else {
			connectProperty(path)
		}
		dispatch('change', { argName })
	}

	function connectProperty(rawValue: string) {
		// Extract path from variable('x') or resource('x') format
		const keepExpression = (hasSourceMode || exprSourceMode) && propertyType === 'javascript'
		const varMatch = !keepExpression && variableMatch(rawValue)
		const resMatch = !keepExpression && resourceMatch(rawValue)

		if (varMatch) {
			arg.type = 'static'
			propertyType = 'static'
			arg.value = '$var:' + varMatch[1]
			monacoTemplate?.setCode(arg.value)
		} else if (resMatch) {
			arg.type = 'static'
			propertyType = 'static'
			arg.value = '$res:' + resMatch[1]
			monacoTemplate?.setCode(arg.value)
		} else {
			if (hasSourceMode) arg.value = undefined
			arg.expr = getDefaultExpr(undefined, previousModuleId, rawValue)
			arg.type = 'javascript'
			propertyType = 'javascript'
		}
	}

	// This only works if every fields are static, as we can't eval javascript
	function handleFieldVisibility(
		schema: Schema | any,
		arg: InputTransform | any,
		otherArgs: Record<string, any>
	) {
		const schemaProperty = schema?.properties?.[argName]

		if (schemaProperty?.hideWhenChatEnabled && chatInputEnabled) {
			if (!hidden) {
				hidden = true
				if (arg) {
					arg.value = undefined
					arg.expr = undefined
				}
				inputCheck = true
			}
			return
		}

		if (schemaProperty?.showExpr) {
			// Build args object with current field value and other context
			const currentValue = propertyType === 'static' ? arg?.value : arg?.expr

			// Convert otherArgs from InputTransform objects to their actual values
			const contextArgs = {
				[argName]: currentValue
			}

			let hasJavascript = false

			// Extract values from InputTransform objects in otherArgs
			Object.keys(otherArgs ?? {}).forEach((key) => {
				if (otherArgs[key].type === 'javascript') {
					hasJavascript = true
				}
				const otherArg = otherArgs[key]
				const otherArgValue = otherArg.type === 'static' ? otherArg.value : otherArg.expr
				contextArgs[key] = otherArgValue
			})

			const shouldShow = hasJavascript || computeShow(schemaProperty.showExpr, contextArgs)
			if (shouldShow === undefined) return
			if (shouldShow) {
				hidden = false
			} else if (!hidden) {
				hidden = true
				// Clear the arg value when hidden (following SchemaForm pattern)
				if (arg) {
					arg.value = undefined
					arg.expr = undefined
				}
				// Make sure validation passes when hidden
				inputCheck = true
			}
		} else {
			// No showExpr, always show
			hidden = false
		}
	}

	function onFocus() {
		focused = true
		openDropdownFromField()
	}

	// Typing in a field filters the list in place. An explicit Source pick can also come from
	// the graph and uses a separate search so browsing never edits the configured value.
	let dropdownOpen = $state(false)
	// Inserting a pick focuses the field again, which must not reopen what the pick closed.
	let reopenBlocked = false
	// As in `Select`, the list opens unfiltered and filters only once something is typed.
	let filterActive = $state(false)
	let exprToken = $state('')
	// The folder of variables or resources listed while nothing is typed. It is not written in the
	// field, unlike browsing a value: a field holding a plain value can open one too.
	let pickFolder: PickFolder | undefined = $state(undefined)
	function openDropdownFromField() {
		if (pickerMode !== 'dropdown' || connecting || dropdownOpen || reopenBlocked) return
		if (!propPickerWrapperContext?.pickSource) return
		dropdownOpen = true
		filterActive = false
		pickFolder = undefined
		propPickerWrapperContext.loadPickContext?.()
	}
	function closeDropdown() {
		dropdownOpen = false
		pickFolder = undefined
	}

	const flowEditor = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	// The flow input the list offers to add for this step input. An agent's editor builds a flow
	// around the agent and saves the agent alone, and a dynamic select reads its options from code
	// the flow does not have. Only the flow builder can disable flow inputs, and only it sets `start`.
	const newFlowInput = $derived(
		flowEditor &&
			!noConnect &&
			!noNewFlowInput &&
			!flowEditor.agentEditorHost?.() &&
			!flowEditor.flowStore.val.value?.chat_input_enabled &&
			(flowEditor.start?.canAddInput() ?? true) &&
			inputCat !== 'dynamic' &&
			schema?.properties?.[argName]
			? argName
			: undefined
	)

	const pickFilter = $derived.by(() => {
		if (choosingSource) return sourceSearch
		if (!filterActive) return ''
		if (propertyType === 'javascript') return exprToken
		const v = arg?.value
		return typeof v === 'string' || typeof v === 'number' ? String(v) : ''
	})
	const pickResult: PickListResult = $derived(
		pickerMode === 'dropdown' &&
			(connecting || dropdownOpen) &&
			propPickerWrapperContext?.pickSource
			? buildPickList(
					{ ...propPickerWrapperContext.pickSource(), newFlowInput },
					pickFilter,
					pickFolder
				)
			: { items: [] }
	)
	const picks = $derived(pickResult.items)
	// Hidden while the typed text matches nothing, so writing a plain value is not shadowed by an
	// empty list.
	const pickListShown = $derived(
		pickerMode === 'dropdown' &&
			(connecting || dropdownOpen) &&
			(choosingSource || picks.length > 0 || !pickFilter)
	)
	// Going up a level highlights the value it left, for as long as the filter is the one going up
	// wrote: the editor reports its own edits as input too.
	let pickReturn: { filter: string; path: string } | undefined = $state(undefined)
	// Reset to the first row each time the filter changes, as `SelectDropdown` does.
	let pickHighlight: number | undefined = $derived.by(() => {
		if (!picks.length) return undefined
		const back =
			pickReturn?.filter === pickFilter ? picks.findIndex((p) => p.path === pickReturn?.path) : -1
		return back >= 0 ? back : pickFilter || pickFolder ? 0 : undefined
	})
	const canBrowsePicks = $derived(choosingSource || (propertyType === 'javascript' && !!monaco))

	function readExprToken() {
		const line = monaco?.getCursorLine?.()
		exprToken = line ? tokenAround(line.text, line.offset).token : ''
	}

	/** Whether the path at the cursor ends at the cursor: an arrow key then has no text to move
	 *  over within it. */
	function cursorEndsToken(e: KeyboardEvent) {
		if (choosingSource && e.target instanceof HTMLInputElement) {
			return e.target.selectionStart === sourceSearch.length
		}
		const line = monaco?.getCursorLine?.()
		if (line) return tokenAround(line.text, line.offset).end === line.offset
		// A field holding a plain value, which browses only folders. A number input has no caret
		// position to read.
		const field = e.target
		if (!(field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement)) return false
		return (
			field.value === '' ||
			(field.selectionStart === field.value.length && field.selectionEnd === field.value.length)
		)
	}

	function openFolder(folder: PickFolder) {
		pickReturn = undefined
		pickFolder = folder
	}

	function openPick(drill: string) {
		if (choosingSource) {
			sourceSearch = drill
			return
		}
		replaceExprToken(drill)
		readExprToken()
	}

	function pickUp() {
		const browsing = pickResult.browsing
		if (!browsing) return
		if (browsing.folder) {
			pickReturn = { filter: pickFilter, path: folderKey(browsing.folder) }
			pickFolder = parentFolder(browsing.folder)
			return
		}
		pickReturn = { filter: browsing.up, path: browsing.path }
		openPick(browsing.up)
	}

	function onFieldInput() {
		if (pickerMode !== 'dropdown' || choosingSource) return
		if (!dropdownOpen && !connecting && focused) openDropdownFromField()
		filterActive = true
		// Monaco moves the cursor after it reports the edit.
		if (propertyType === 'javascript') setTimeout(readExprToken, 0)
	}

	function onFieldKeydown(e: KeyboardEvent) {
		if (showSource && !choosingSource && e.key === 'ArrowDown') {
			e.preventDefault()
			e.stopPropagation()
			toggleConnect()
			return
		}
		if (!pickListShown) return
		const current = pickHighlight !== undefined ? picks[pickHighlight] : undefined
		if (e.key === 'ArrowDown' && picks.length) {
			pickHighlight =
				pickHighlight === undefined ? 0 : Math.min(picks.length - 1, pickHighlight + 1)
		} else if (e.key === 'ArrowUp' && pickHighlight !== undefined) {
			pickHighlight = pickHighlight <= 0 ? undefined : pickHighlight - 1
		} else if (current?.folder && e.key === 'ArrowRight' && cursorEndsToken(e)) {
			openFolder(current.folder)
		} else if (
			canBrowsePicks &&
			current?.drill &&
			((e.key === 'Tab' && !suggestion && !e.shiftKey) ||
				(e.key === 'ArrowRight' && cursorEndsToken(e)))
		) {
			openPick(current.drill)
		} else if (
			e.key === 'ArrowLeft' &&
			(canBrowsePicks || pickResult.browsing?.folder) &&
			pickResult.browsing?.atSeparator &&
			cursorEndsToken(e)
		) {
			pickUp()
		} else if ((e.key === 'Enter' || (e.key === 'Tab' && !e.shiftKey && !suggestion)) && current) {
			pickFromDropdown(current)
		} else if (e.key === 'Escape') {
			if (choosingSource) returnToField()
			if (connecting) clearFocus?.()
			closeDropdown()
		} else if (e.key === 'Tab' && choosingSource) {
			clearFocus?.()
			return
		} else {
			return
		}
		e.preventDefault()
		e.stopPropagation()
	}

	function replaceExprToken(path: string) {
		const line = monaco?.getCursorLine?.()
		if (!monaco || !line) {
			monaco?.insertAtCursor(path)
			return
		}
		const { start, end } = tokenAround(line.text, line.offset)
		monaco.replaceInCursorLine(start, end, path)
		monaco.flushPendingChanges()
	}

	function addAsFlowInput(name: string) {
		const field = schema?.properties?.[name]
		if (!flowEditor || !field) return
		addFlowInput(flowEditor, name, $state.snapshot(field), !!schema.required?.includes(name))
	}

	function pickFromDropdown({ path, addsFlowInput, folder }: PickItem) {
		if (folder) {
			openFolder(folder)
			return
		}
		if (addsFlowInput !== undefined) addAsFlowInput(addsFlowInput)
		if (choosingSource) {
			$propPickerConfig?.onSelect(path)
			returnToField()
			return
		}
		reopenBlocked = true
		if (propertyType === 'javascript' && monaco) {
			replaceExprToken(path)
		} else {
			connectProperty(path)
		}
		dispatch('change', { argName })
		if (connecting) clearFocus?.()
		closeDropdown()
		setTimeout(() => (reopenBlocked = false), 0)
	}

	let pickerFieldEl: HTMLDivElement | undefined = $state(undefined)
	async function returnToField() {
		reopenBlocked = true
		await tick()
		focusField()
		reopenBlocked = false
	}

	function focusField() {
		if (choosingSource) {
			searchInput?.focus()
		} else if (showSource) {
			sourceButton?.focus()
		} else if (propertyType === 'javascript' && monaco) {
			monaco.focus()
		} else {
			pickerFieldEl
				?.querySelector<HTMLElement>('textarea, input, [contenteditable="true"]')
				?.focus()
		}
	}

	function onFieldBlur() {
		// An armed connect waits for a click on the graph, which takes the focus away.
		if (!connecting) closeDropdown()
	}

	function onExpressionBlur() {
		focused = false
		updatePropsBeingEdited(false)
		onFieldBlur()
	}

	function updatePropsBeingEdited(focused: boolean) {
		if (!exprBeingEdited) return
		let newPropsBeingEdited = [...$exprBeingEdited]
		if (focused) {
			newPropsBeingEdited.push(argName)
		} else {
			newPropsBeingEdited = newPropsBeingEdited.filter((p) => p !== argName)
		}
		if (!deepEqual(newPropsBeingEdited, $exprBeingEdited)) {
			exprBeingEdited.set(newPropsBeingEdited)
		}
	}

	// The column beside a settings row delivers here rather than through the host's `select`
	// handler, which can only reach a mounted expression editor. A collapsed setting has no
	// field at all, so it gives the target up and the column closes with it.
	$effect(() => {
		if (pickerMode !== 'sidePane') return
		propPickerWrapperContext?.setPickTarget?.(
			collapsed ? undefined : { id: argName, onSelect: pickIntoArg }
		)
	})

	onDestroy(() => {
		updatePropsBeingEdited(false)
		if (pickerMode === 'sidePane') {
			propPickerWrapperContext?.setPickTarget?.(undefined)
		}
	})

	let prevArg: any = undefined
	function onArgChange() {
		const editingTemplate =
			propertyType === 'static' &&
			arg.type === 'javascript' &&
			isStaticTemplate(inputCat) &&
			arg.expr?.[0] === '`' &&
			arg.value != null
		if (!argType && arg.type && arg.type !== propertyType && !editingTemplate) {
			propertyType = getPropertyType(arg)
			editingExpression = undefined
			onExpressionBlur()
		}
		const newArg = { arg, propertyType, inputCat }
		if (deepEqual(newArg, prevArg)) return

		// Monaco buffers keystrokes until blur or debounce. Only replace a mounted buffer
		// when its source changed. Echoing the editor's own change would reset its cursor.
		if (prevArg?.propertyType === propertyType) {
			const field = propertyType === 'javascript' ? 'expr' : 'value'
			const activeEditor = propertyType === 'javascript' ? monaco : monacoTemplate
			const text = arg[field]
			if (
				activeEditor &&
				typeof text === 'string' &&
				prevArg.arg[field] !== text &&
				activeEditor.getCode() !== text
			) {
				activeEditor.setCode(text)
				closeDropdown()
			}
		}
		prevArg = structuredClone($state.snapshot(newArg))
		updateStaticInput(inputCat, propertyType, arg)
	}

	function updateStaticInput(
		inputCat: InputCat,
		propertyType: InputTransform['type'],
		arg: InputTransform | any
	) {
		if (!isStaticTemplate(inputCat)) {
			return
		}
		if (propertyType == 'static') {
			setPropertyType(arg?.value)
			codeInjectionDetected = checkCodeInjection(arg?.value) != undefined
		} else if (propertyType == 'javascript' && focused && inputMatches) {
			// setPropertyType(arg?.expr)
			$inputMatches = checkCodeInjection(arg?.expr)
		}
	}

	function setDefaultCode() {
		if (!arg?.value) {
			monacoTemplate?.setCode(schema.properties?.[argName]?.default)
		}
	}

	let resourceTypes: string[] | undefined = $state(undefined)

	async function loadResourceTypes() {
		resourceTypes = await getResourceTypes()
	}

	let stepInputGen: StepInputGen | undefined = $state(undefined)

	loadResourceTypes()

	$effect(() => {
		$exprsToSet?.[argName] && untrack(() => setExpr())
	})
	$effect(() => {
		$shouldUpdatePropertyType?.[argName] &&
			arg?.type === $shouldUpdatePropertyType?.[argName] &&
			untrack(() => updatePropertyType())
	})
	$effect(() => {
		arg?.value
		arg?.expr
		arg?.type
		inputCat && propertyType && arg && untrack(() => onArgChange())
	})

	$effect(() => {
		schema?.properties?.[argName]?.default && untrack(() => setDefaultCode())
	})
	$effect.pre(() => {
		// Monitor changes that affect field visibility
		JSON.stringify(schema)
		JSON.stringify(arg)
		JSON.stringify(otherArgs)
		quickjsSettled()

		untrack(() => handleFieldVisibility(schema, arg, otherArgs))
	})
	let fieldDescription = $derived(
		hideDescription ? undefined : schema?.properties?.[argName]?.description
	)
	// Fading the controls away is only safe while the row itself says what it holds. An expression
	// or an AI-filled value is only legible from the toggle, so those keep it on screen.
	let controlsPinned = $derived(connecting || propertyType !== 'static' || Boolean(suggestion))
	// Its picker builds an expression, so it goes with the expression option.
	let shouldShowS3ArrayHelper = $derived(
		inputCat === 'list' &&
			!noJavascript &&
			['s3object', 's3_object'].includes(schema?.properties?.[argName]?.items?.resourceType)
	)

	const selectedMode = $derived(
		suggestion ? 'javascript' : showSource || choosingSource ? 'source' : propertyType
	)

	function selectMode(next: string | string[] | null | undefined) {
		if (
			!arg ||
			typeof next !== 'string' ||
			suggestion ||
			next === 'source' ||
			next === selectedMode
		)
			return
		if (hasSourceMode) {
			if (connecting) clearFocus?.()
			focusAtEnd = showSource && next === 'javascript'
			editingExpression = next === 'javascript'
		}
		if (next == propertyType) return
		const staticTemplate = isStaticTemplate(inputCat)

		if (next === 'ai') {
			arg.type = propertyType = 'ai'
			arg.value = undefined
			arg.expr = undefined
		} else if (next === 'javascript') {
			if (arg.expr == undefined) {
				arg.expr = getDefaultExpr(
					argName,
					previousModuleId,
					staticTemplate
						? `\`${escapeTemplateBackticks(arg?.value?.toString() ?? '')}\``
						: arg.value != null
							? '(' + JSON.stringify(arg?.value, null, 4) + ')'
							: ''
				)
			}
			arg.value = undefined
			arg.type = propertyType = 'javascript'
		} else {
			let value: unknown
			if (staticTemplate) {
				value = codeToStaticTemplate(arg.expr)
			} else if (inputCat === 'list' || inputCat === 'object') {
				try {
					const expr = arg.expr
					value = JSON.parse(expr.startsWith('(') && expr.endsWith(')') ? expr.slice(1, -1) : expr)
				} catch {
					value = undefined
				}
			}
			// An unset value on an agent tool means the agent should fill it. An explicit
			// empty value keeps the manual field editable.
			if (fieldAllowsAi && value === undefined) value = staticTemplate ? '' : null
			arg.type = propertyType = 'static'
			arg.expr = undefined
			arg.value = value
			if (staticTemplate) setPropertyType(arg.value)
		}
	}
</script>

{#if (arg != undefined || collapsed) && !hidden}
	<div class={twMerge('relative group peer/transform flex flex-col gap-1', className)}>
		<!-- `relative` so the absolute button cluster below anchors to this row rather than
		     to the whole field, letting it share the label's baseline. `w-full` so an
		     `align-items` on the caller's class can't shrink the row to its label and pull
		     `right-0` onto it. -->
		<div class="relative w-full flex flex-row flex-wrap justify-between gap-1">
			<!-- min-h-7 reserves room for the button cluster beside a plain label; a custom
			     header is a control of its own and sets the row's height itself. -->
			<div class="flex grow items-end {header ? '' : 'min-h-7'}">
				{#if header}
					{@render header()}
				{:else}
					{@const field = schema.properties?.[argName]}
					<FieldHeader
						label={label ?? argName}
						simpleTooltip={headerTooltip}
						simpleTooltipIconClass={headerTooltipIconClass}
						SimpleTooltipIcon={HeaderTooltipIcon}
						format={field?.format}
						contentEncoding={field?.contentEncoding}
						required={schema.required?.includes(argName)}
						type={field?.type}
						displayType={!showSource ||
							field?.type !== 'string' ||
							!!field.format ||
							!!field.contentEncoding}
					/>

					{@render labelExtra?.()}

					{#if staticTemplateOffered && (!hasSourceMode || (propertyType === 'static' && arg?.type === 'javascript'))}
						<div>
							<span
								class="border text-gray-400 dark:text-gray-500 text-2xs font-medium mr-2 px-1 !py-[1px] rounded ml-2.5 {propertyType ==
									'static' && arg?.type === 'javascript'
									? 'visible'
									: 'invisible'}"
							>
								{'${...}'}
							</span>
						</div>
					{/if}
				{/if}
			</div>
			<!-- Nothing to connect to or switch while collapsed: there is no value yet. -->
			<div
				class={twMerge(
					'flex flex-row items-end gap-x-2 z-10 group-hover:bg-surface transition-colors',
					pickerMode === 'dropdown' || exprSourceMode ? 'ml-auto' : 'absolute right-0 bottom-0',
					collapsed ? 'hidden' : '',
					subtleControls && !controlsPinned
						? 'opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 transition-opacity'
						: ''
				)}
			>
				{#if aiGen}
					{@render aiGen()}
				{:else if enableAi && !noJavascript}
					<StepInputGen
						bind:this={stepInputGen}
						{focused}
						schemaProperty={schema?.properties?.[argName]}
						on:showExpr={(e) => (suggestion = e.detail || undefined)}
						on:setExpr={(e) => setJavaScriptExpr(e.detail)}
						{pickableProperties}
						{argName}
					/>
				{/if}

				{#if propPickerWrapperContext && !noConnect && !hasSourceMode && !showSource}
					<FlowPlugConnect
						wrapperClasses={twMerge(
							'group-hover:opacity-100 transition-opacity',
							// The only way to the picker once there is no pane, so it stays in sight.
							!connecting && pickerMode !== 'dropdown' ? 'opacity-0' : ''
						)}
						label={pickerMode === 'dropdown' ? (inputSource ?? 'Pick source') : undefined}
						title={pickerMode === 'dropdown'
							? inputSource
								? `Change source for ${argName} · ${inputSource}`
								: `Pick a source for ${argName}`
							: undefined}
						id="flow-editor-plug"
						{connecting}
						on:click={toggleConnect}
					/>
				{/if}

				{#if !noDynamicToggle}
					<div
						class={[
							'relative',
							hasSourceMode ? 'h-6' : ButtonType.UnifiedHeightClasses.xs,
							showSource &&
								!connecting &&
								!suggestion &&
								expressionView.val === 'guided' &&
								'[@media(hover:hover)_and_(pointer:fine)]:group-[:not(:hover):not(:focus-within)]/argument:opacity-0'
						]}
					>
						<ToggleButtonGroup
							ariaLabel={`How to set ${label ?? argName}`}
							class="h-full"
							bind:selected={() => selectedMode, selectMode}
						>
							{#snippet children({ item })}
								{#if fieldAllowsAi}
									<!-- `h-full`, as its siblings have: the group is a row shorter than a `sm`
									     button, and without it this one stands proud of the others. -->
									<ToggleButton
										size="sm"
										label="AI"
										value="ai"
										tooltip="Let the AI agent fill this field dynamically"
										{item}
										class="h-full text-xs"
									/>
								{/if}

								{#if hasSourceMode}
									<ToggleButton
										size="sm"
										label={staticTemplateOffered ? 'Text' : 'Fixed'}
										value="static"
										tooltip={staticTemplateOffered
											? 'Enter text or use ${…} to insert an expression'
											: 'Set a fixed value for this input'}
										{item}
										class="h-full"
									/>
									<div data-plug-connect class="flex">
										<ToggleButton
											size="sm"
											label="Source"
											value="source"
											tooltip="Choose a flow input, step result, variable or resource"
											disabled={!!suggestion}
											onActivate={toggleConnect}
											{item}
											class="h-full"
										/>
									</div>
								{:else if staticTemplateOffered}
									<ToggleButton
										size="sm"
										tooltip={`Write text or surround javascript with \`\$\{\` and \`\}\`. Use \`results\` to connect to another node\'s output.`}
										value="static"
										label={'${}'}
										{item}
										class="h-full text-xs"
									/>
								{:else}
									<ToggleButton
										size="sm"
										label="static"
										value="static"
										{item}
										class="h-full text-xs"
									/>
								{/if}

								{#if noJavascript && propertyType !== 'javascript'}
									<!-- nothing: the expression option is not offered here -->
								{:else if codeInjectionDetected && propertyType == 'static'}
									<Button
										size="xs2"
										color="light"
										btnClasses="font-normal text-xs w-fit bg-green-100 text-green-800 hover:bg-green-100 dark:text-green-300 dark:bg-green-700 dark:hover:bg-green-600"
										on:click={() => setJavaScriptExpr(arg.value)}
									>
										<span class="font-normal whitespace-nowrap flex gap-2 items-center"
											><FunctionSquare size={14} /> detected -
											<span class="font-bold">TAB</span>
										</span>
									</Button>
								{:else}
									<ToggleButton
										disabled={inputCat === 'dynamic'}
										small
										tooltip="Edit a JavaScript expression"
										value="javascript"
										label={hasSourceMode ? 'JavaScript' : undefined}
										icon={hasSourceMode ? undefined : FunctionSquare}
										{item}
										class="h-full"
									/>
								{/if}
							{/snippet}
						</ToggleButtonGroup>
					</div>
				{:else if exprSourceMode && inputSource && !suggestion}
					<div class="{ButtonType.UnifiedHeightClasses.xs} relative">
						<ToggleButtonGroup
							ariaLabel={`How to show ${label ?? argName}`}
							class="h-full"
							bind:selected={
								() => (showCode ? 'javascript' : 'source'),
								(next) => {
									if (next !== 'source' && next !== 'javascript') return
									if (connecting) clearFocus?.()
									focusAtEnd = next === 'javascript'
									editingExpression = next === 'javascript'
								}
							}
						>
							{#snippet children({ item })}
								<ToggleButton
									size="sm"
									label="Source"
									value="source"
									tooltip="Show the flow input or step result this reads"
									{item}
									class="h-full"
								/>
								<ToggleButton
									size="sm"
									label="JavaScript"
									value="javascript"
									tooltip="Edit it as a JavaScript expression"
									{item}
									class="h-full"
								/>
							{/snippet}
						</ToggleButtonGroup>
					</div>
				{/if}
			</div>
		</div>

		{#if !collapsed}
			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<!-- A custom header means a setting's toggle owns this field, so the input is
			     indented under the toggle's label: `xs` switch (w-7) plus its ml-2. -->
			<div
				class="relative w-full {header && indentUnderHeader ? 'pl-9' : ''}"
				onkeyup={handleKeyUp}
				transition:slideDynamic|global={{ duration: animateAppear ? 150 : 0 }}
			>
				<!-- {inputCat}
			{propertyType} -->
				<div class="relative flex flex-row items-top gap-1 justify-between">
					<!-- Capture phase: while the list is open, its keys must not reach Monaco. -->
					<div
						class="min-w-0 grow"
						data-picker-field={argName}
						bind:this={pickerFieldEl}
						onkeydowncapture={onFieldKeydown}
						oninput={onFieldInput}
						onkeyup={() => pickListShown && propertyType === 'javascript' && readExprToken()}
						onpointerup={() => pickListShown && propertyType === 'javascript' && readExprToken()}
					>
						<!-- The ghost text covers the input and only the input: it has to stay mounted
						     (Monaco, focus, Tab) and keep its height, or what follows slides up
						     underneath it — and the overlay must not reach the rows below, which is
						     what would bury the Help dropdown. -->
						<div class="relative">
							{#if suggestion}
								<div
									class={`absolute inset-0 z-10 bg-surface-input rounded-md pl-2 overflow-auto ${inputBorderClass({ forceFocus: true })}`}
								>
									<FakeMonacoPlaceHolder autoheight code={suggestion} fontSize={12} />
								</div>
							{/if}
							{#if choosingSource}
								<TextInput
									bind:this={searchInput}
									bind:value={sourceSearch}
									inputProps={{
										'aria-label': `Search sources for ${argName}`,
										placeholder: 'Search flow inputs, steps, variables or resources',
										autocomplete: 'off'
									}}
								/>
							{/if}
							<div
								class={choosingSource ? 'hidden' : suggestion ? 'opacity-0' : ''}
								onkeydowncapture={(e) => {
									if (e.key === 'Tab' && suggestion) {
										e.preventDefault()
									}
								}}
							>
								{@render innerInput()}
							</div>
							<!-- Inside the field's box: what the field renders under its editor would leave a gap. -->
							{#if pickListShown}
								<PropPickerDropdown
									body={pickList}
									closeOnOutsideClick={!connecting}
									ownField="[data-picker-field='{argName}']"
									onClose={() => (connecting ? clearFocus?.() : closeDropdown())}
								/>
							{/if}
						</div>

						{#snippet pickList()}
							<PickList
								items={picks}
								summaries={propPickerWrapperContext?.pickSource?.().summaries}
								loopDepth={pickableProperties?.loopDepth}
								currentPath={inputSource ? arg.expr.trim() : undefined}
								browsing={pickResult.browsing}
								note={pickResult.note}
								highlight={pickHighlight}
								onHighlight={(i) => (pickHighlight = i)}
								onPick={pickFromDropdown}
								onOpen={canBrowsePicks ? (item) => item.drill && openPick(item.drill) : undefined}
								onOpenFolder={openFolder}
								onUp={canBrowsePicks || pickResult.browsing?.folder ? pickUp : undefined}
								{choosingSource}
								withHelp
							/>
						{/snippet}

						<InputError {error} />

						<!-- Rendered outside the `suggestion ? opacity-0` wrapper so the AI
					     step-input autocompletion (ghost text, accepted with Tab) doesn't
					     hide the Help dropdown — the two stay independent. In dropdown mode the
					     help lives in the picker instead. -->
						{#if pickerMode !== 'dropdown' && !showSource && !hideHelpButton && propertyType === 'javascript' && argKind === 'javascript' && arg.expr != undefined}
							<DynamicInputHelpBox {hint} />
						{:else if hint}
							<p class="mt-1 text-2xs text-hint">{hint}</p>
						{/if}

						{#snippet innerInput()}
							{#if propertyType === 'ai'}
								<div
									class="text-sm text-tertiary italic p-3 bg-surface-secondary rounded-md border border-gray-200"
								>
									<span class="flex items-center gap-2 text-xs">
										<InfoIcon size={13} />
										This field will be filled by the AI agent dynamically
									</span>
								</div>
								{#if fieldDescription}
									<div class="text-xs italic py-1 text-hint">
										<pre class="font-main whitespace-normal">
										{fieldDescription}
									</pre>
									</div>
								{/if}
							{:else if staticTemplateOffered && propertyType == 'static' && !noDynamicToggle}
								<div class="flex flex-col gap-1">
									{#if fieldDescription}
										<div class="text-xs text-secondary">
											<pre class="font-main whitespace-normal">
										{fieldDescription}
										</pre>
										</div>
									{/if}

									{#if arg}
										<TemplateEditor
											bind:this={monacoTemplate}
											{extraLib}
											minRows={schema?.properties?.[argName]?.minRows}
											placeholder={schema?.properties?.[argName]?.placeholder}
											on:focus={onFocus}
											on:blur={() => {
												focused = false
												onFieldBlur()
											}}
											bind:code={
												() => arg.value,
												(value) => {
													// Disposing the template can blur it after a switch to an expression.
													if (propertyType === 'static') arg.value = value
												}
											}
											fontSize={12}
											on:change={() => {
												dispatch('change', { argName, arg })
											}}
											loadAsync
											class="bg-surface-input"
										/>
									{/if}
								</div>
							{:else if (propertyType === undefined || propertyType == 'static') && schema?.properties?.[argName]}
								<ArgInput
									{resourceTypes}
									{workspace}
									noMargin
									compact
									on:focus={onFocus}
									on:blur={() => {
										focused = false
										onFieldBlur()
									}}
									shouldDispatchChanges
									on:change={() => {
										dispatch('change', { argName, arg })
									}}
									label={argName}
									bind:editor={monaco}
									bind:description={
										() => fieldDescription,
										(v) => {
											const property = schema.properties?.[argName]
											if (!hideDescription && property) property.description = v
										}
									}
									bind:value={arg.value}
									type={schema.properties[argName].type}
									oneOf={schema.properties[argName].oneOf}
									required={schema.required?.includes(argName)}
									bind:pattern={schema.properties[argName].pattern}
									bind:valid={inputCheck}
									defaultValue={schema.properties[argName].default}
									bind:enum_={schema.properties[argName].enum}
									bind:format={schema.properties[argName].format}
									contentEncoding={schema.properties[argName].contentEncoding}
									bind:itemsType={schema.properties[argName].items}
									properties={schema.properties[argName].properties}
									nestedRequired={schema.properties[argName].required}
									displayHeader={false}
									extra={argExtra}
									{variableEditor}
									{itemPicker}
									bind:pickForField
									showSchemaExplorer
									nullable={schema.properties[argName].nullable}
									bind:title={schema.properties[argName].title}
									bind:placeholder={schema.properties[argName].placeholder}
									{helperScript}
									{s3StorageConfigured}
									{chatInputEnabled}
									oneOfLockedReason={chatInputEnabled &&
									arg?.type === 'static' &&
									keepsManagedMemory(arg.value)
										? schema.properties[argName]?.lockOneOfWhenChatEnabled
										: undefined}
									otherArgs={Object.fromEntries(
										Object.entries(otherArgs).map(([key, transform]) => [
											key,
											transform?.type === 'static'
												? transform.value
												: transform?.type === 'javascript'
													? transform.expr
													: undefined
										])
									)}
								>
									{#snippet innerBottomSnippet()}
										{#if shouldShowS3ArrayHelper}
											<S3ArrayHelperButton {connecting} onClick={connectArrayItem} />
										{/if}
									{/snippet}
								</ArgInput>
							{:else if argKind === 'javascript' && arg.expr != undefined}
								{#if showSource}
									<Button
										bind:this={sourceButton}
										variant="default"
										unifiedSize="md"
										startIcon={{ icon: Plug }}
										endIcon={{ icon: ChevronDown }}
										title={arg.expr}
										aria-label={`Change source for ${argName} · ${inputSource}`}
										aria-expanded={choosingSource}
										onClick={toggleConnect}
									>
										<span class="flex-1 truncate text-left">{inputSource}</span>
									</Button>
								{:else}
									<!-- svelte-ignore a11y_no_static_element_interactions -->
									<!-- A dismissed side pane can leave the editor focused. Pointerdown
									     brings the pane back even when there is no new focus event. -->
									<div
										onpointerdown={() => openPicker?.()}
										class={`bg-surface-input rounded-md flex flex-col pl-2 overflow-auto ${inputBorderClass({ forceFocus: focused, error: !!error })}`}
									>
										<SimpleEditor
											small
											bind:this={monaco}
											bind:code={arg.expr}
											autofocus={editingExpression === true}
											{extraLib}
											lang="javascript"
											shouldBindKey={false}
											renderLineHighlight="none"
											hideLineNumbers
											disableSuggestions={pickerMode === 'dropdown'}
											on:focus={() => {
												focused = true
												if (hasSourceMode || exprSourceMode) editingExpression = true
												if (focusAtEnd) {
													focusAtEnd = false
													monaco?.setCursorToEnd()
												}
												updatePropsBeingEdited(true)
												openPicker?.()
												openDropdownFromField()
											}}
											on:input={onFieldInput}
											on:blur={onExpressionBlur}
											on:change={() => {
												// Review can flush a keystroke and replace it in the same tick.
												if (arg) onArgChange()
												dispatch('change', { argName, arg })
											}}
											autoHeight
											loadAsync
										/>
									</div>
								{/if}

								{#if shouldShowS3ArrayHelper}
									<S3ArrayHelperButton class="mt-2" {connecting} onClick={connectArrayItem} />
								{/if}

								{#if fieldDescription}
									<div class="text-xs italic py-1 text-secondary">
										<pre class="font-main whitespace-normal">{fieldDescription}</pre>
									</div>
								{/if}

								<div class="mb-2"></div>
							{:else}
								<span class="text-xs text-red-500">
									Not recognized input type {argName} ({arg.expr}, {propertyType})
								</span>
								<div class="flex mt-2">
									<Button
										variant="default"
										size="xs"
										on:click={() => {
											arg.expr = ''
										}}>Set expr to empty string</Button
									></div
								>
							{/if}
						{/snippet}
					</div>
				</div>
			</div>
		{/if}
	</div>
{/if}
