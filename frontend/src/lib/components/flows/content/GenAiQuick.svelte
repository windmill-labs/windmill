<script lang="ts">
	import { Wand2 } from 'lucide-svelte'
	import { Button } from '$lib/components/common'

	let { onGenerate }: { onGenerate: (language: 'bun' | 'python3') => void } = $props()
</script>

<div
	class="flex flex-wrap gap-1 items-center px-2 py-1 border-t"
	role="group"
	aria-label="Generate a script with AI"
>
	<Wand2 size={16} class="text-ai max-sm:hidden" />
	<span class="text-xs text-primary mr-auto">Generate with AI</span>
	<div class="flex gap-1">
		<Button
			unifiedSize="sm"
			aria-label="Generate TypeScript with AI"
			onClick={() => onGenerate('bun')}>TypeScript</Button
		>
		<Button
			unifiedSize="sm"
			aria-label="Generate Python with AI"
			onClick={() => onGenerate('python3')}>Python</Button
		>
	</div>
</div>
