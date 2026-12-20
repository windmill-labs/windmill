<script lang="ts" module>
	import BarsStaggered from '$lib/components/icons/BarsStaggered.svelte'
	import {
		Bot,
		CheckCircle2,
		ChevronRight,
		Code,
		GitBranch,
		Globe,
		MessageCircleQuestion,
		Plug,
		Repeat,
		Scale,
		Split,
		Square,
		Zap
	} from 'lucide-svelte'

	// Keep the editor's existing element IDs and earlier terms searchable when labels change.
	const choices = {
		Action: { label: 'Run a script', icon: Code, terms: ['code', 'integration'] },
		Trigger: { label: 'Trigger script', icon: Zap, terms: ['poll'] },
		'Approval/Prompt': {
			label: 'Request approval',
			icon: CheckCircle2,
			terms: ['prompt', 'approve', 'manual approval', 'approval step']
		},
		Flow: { label: 'Use a flow', icon: BarsStaggered, terms: ['subflow', 'run a flow'] },
		'End flow': { label: 'End flow', icon: Square },
		'For loop': { label: 'For each item', icon: Repeat, terms: ['loop', 'repeat'] },
		'While loop': { label: 'While loop', icon: Repeat, terms: ['loop', 'repeat'] },
		'Branch to one': {
			label: 'Choose a path',
			icon: GitBranch,
			terms: ['conditional', 'if', 'if / else', 'else', 'run one branch', 'branch one']
		},
		'Branch to all': {
			label: 'Run all branches',
			icon: Split,
			terms: ['parallel branches', 'branch all']
		},
		'AI Agent': { label: 'AI agent', icon: Bot, terms: ['agent'] },
		'AI Decision': { label: 'AI decision', icon: Scale, terms: ['decision'] },
		'AI Sandbox': { label: 'AI sandbox', icon: Bot, terms: ['sandbox'] },
		'Claude Code': { label: 'Claude Code', icon: Bot },
		Pi: { label: 'Pi', icon: Bot },
		MCP: { label: 'MCP', icon: Plug },
		'Web search': { label: 'Web search', icon: Globe },
		'Ask a question': { label: 'Ask a question', icon: MessageCircleQuestion }
	}

	export type PickerChoice = {
		label: keyof typeof choices
		onSelect: () => void
		selected?: boolean
	}

	function normalizeChoice(text: string) {
		return text.toLowerCase().replace(/[\s/_-]+/g, '')
	}

	export function matchesChoice({ label }: PickerChoice, query: string) {
		const choice = choices[label]
		const prefix = normalizeChoice(query)
		if (!prefix) return false
		return [label, choice.label, ...('terms' in choice ? choice.terms : [])].some((term) =>
			normalizeChoice(term).startsWith(prefix)
		)
	}
</script>

<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'

	interface Props extends PickerChoice {
		returnIcon?: boolean
		grid?: boolean
		chevron?: boolean
		onHover?: () => void
	}

	let {
		label,
		selected,
		returnIcon,
		grid,
		chevron = selected != null,
		onSelect,
		onHover
	}: Props = $props()
	const choice = $derived(choices[label])
</script>

<Button
	id={returnIcon ? undefined : `flow-editor-flow-kind-${label.replaceAll(' ', '-').toLowerCase()}`}
	selected={!returnIcon && selected}
	onClick={onSelect}
	onmousemove={() => onHover?.()}
	data-step-result={returnIcon || grid || undefined}
	aria-current={(returnIcon || grid) && selected}
	aria-label={choice.label}
	variant="subtle"
	unifiedSize="sm"
	startIcon={{ icon: choice.icon }}
	btnClasses={grid
		? 'h-auto min-h-7 gap-1 py-1 px-2'
		: returnIcon
			? selected
				? 'bg-surface-hover'
				: 'hover:bg-transparent'
			: ''}
>
	<span class="grow text-left" class:whitespace-normal={grid}>{choice.label}</span>
	{#if returnIcon && selected}
		<kbd class="!text-xs text-right">&crarr;</kbd>
	{:else if chevron}
		<ChevronRight size={12} class="shrink-0 text-secondary" />
	{/if}
</Button>
