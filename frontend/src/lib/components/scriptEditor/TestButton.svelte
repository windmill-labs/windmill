<script lang="ts">
	import { CornerDownLeft, Play } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import WindmillIcon from '../icons/WindmillIcon.svelte'

	interface Props {
		isLoading: boolean
		onTest: () => void
		onCancel: () => void
		size?: 'sm' | 'md'
		btnClasses?: string
	}

	let { isLoading, onTest, onCancel, size = 'md', btnClasses = 'w-full' }: Props = $props()
</script>

{#if isLoading}
	<Button onClick={onCancel} unifiedSize={size} {btnClasses}>
		<WindmillIcon
			white={true}
			class="mr-2 text-white"
			height={size === 'md' ? '16px' : '14px'}
			width={size === 'md' ? '20px' : '16px'}
			spin="fast"
		/>
		Cancel
	</Button>
{:else}
	<Button
		onClick={onTest}
		unifiedSize={size}
		{btnClasses}
		variant="accent-secondary"
		startIcon={{ icon: Play, classes: 'animate-none' }}
		shortCut={{ Icon: CornerDownLeft }}
	>
		Test
	</Button>
{/if}
