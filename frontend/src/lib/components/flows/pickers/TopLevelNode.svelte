<script lang="ts">
	import StepPickerRow from './StepPickerRow.svelte'
	import BarsStaggered from '$lib/components/icons/BarsStaggered.svelte'
	import {
		BotIcon,
		Building,
		Code,
		GitBranch,
		GitFork,
		Globe,
		Hand,
		MessageCircleQuestion,
		Plug,
		Puzzle,
		Repeat,
		Scale,
		Sparkles,
		Square,
		Zap
	} from 'lucide-svelte'
	import type { ComponentType, Snippet } from 'svelte'

	interface Props {
		label: string
		selected?: boolean
		hint?: string | Snippet
		chevron?: boolean
		onSelect: () => void
	}

	let { label, selected, hint, chevron, onSelect }: Props = $props()

	interface IconConfig {
		icon: ComponentType
		description: string
		iconClass?: string
	}

	const iconMap: Record<string, IconConfig> = {
		Integrations: {
			icon: Puzzle,
			description: 'Browse integrations to send a message, upload a file or call an API.'
		},
		'New script': {
			icon: Code,
			description: 'Choose a language and write an inline script.'
		},
		'Hub flows': {
			icon: Globe,
			description: 'Browse flows from the Hub.'
		},
		'Fork script': {
			icon: GitFork,
			description: 'Copy a script into this app to edit it independently.'
		},
		Workspace: {
			icon: Building,
			description: 'Reuse an item from this workspace.'
		},
		'Workspace scripts': {
			icon: Code,
			description: 'Reuse a script from this workspace and pass it inputs from earlier steps.'
		},
		Loops: {
			icon: Repeat,
			description: 'Repeat steps for each item in a list or until a stop condition is met.'
		},
		Branches: {
			icon: GitBranch,
			description: 'Choose one branch based on a condition or run all branches.'
		},
		Triggers: {
			icon: Zap,
			description:
				'Runs first, right after Input. Checks for new items on a schedule and skips the flow if there are none.'
		},
		'Ask for approval': {
			icon: Hand,
			description: 'Pause the flow until someone approves, rejects or submits a response.'
		},
		Flow: {
			icon: BarsStaggered as unknown as ComponentType,
			description: 'Run another flow from this workspace and use its result in later steps.'
		},
		'End flow': { icon: Square, description: 'Stop the flow here and skip the remaining steps.' },
		'For loop': {
			icon: Repeat,
			description: 'Run the same steps for each item in a list, in order or in parallel.'
		},
		'While loop': {
			icon: Repeat,
			description: 'Repeat a group of steps until a stop condition is met.'
		},
		'Branch to one': {
			icon: GitBranch,
			description: 'Run the first matching branch, or the default branch if none match.'
		},
		'Branch to all': {
			icon: GitBranch,
			description: 'Run every branch in sequence or in parallel and collect their results.'
		},
		'AI steps': {
			icon: Sparkles,
			iconClass: 'text-ai',
			description: 'Run an agent, classify inputs or let a coding agent work in a sandbox.'
		},
		'AI Agent': {
			icon: BotIcon,
			iconClass: 'text-ai',
			description: 'Give an AI agent instructions and tools it can use to complete a task.'
		},
		'AI Decision': {
			icon: Scale,
			iconClass: 'text-ai',
			description:
				'Ask a model to classify or score an input. You can use its answer in a branch condition.'
		},
		'AI Sandbox': {
			icon: BotIcon,
			iconClass: 'text-ai',
			description: 'Run a coding agent in a sandbox where it can edit files and execute commands.'
		},
		'Claude Code': {
			icon: BotIcon,
			iconClass: 'text-ai',
			description: 'Run Claude Code in a sandbox with your own instructions and skills.'
		},
		Pi: {
			icon: BotIcon,
			iconClass: 'text-ai',
			description: 'Run the Pi coding agent in a sandbox and resume its conversation across runs.'
		},
		MCP: { icon: Plug, description: 'Let the agent call a tool from an MCP server.' },
		'Web search': {
			icon: Globe,
			description: 'Let the agent search the web for current information.'
		},
		'Ask a question': {
			icon: MessageCircleQuestion,
			description: 'Let the agent pause to ask a person for more information before continuing.'
		}
	}

	const config = $derived(iconMap[label])
</script>

<StepPickerRow
	id={`flow-editor-flow-kind-${label.replaceAll(' ', '-').toLowerCase()}`}
	{label}
	{hint}
	{selected}
	{onSelect}
	page={chevron}
	description={config?.description}
	icon={{ icon: config?.icon, classes: config?.iconClass }}
/>
