<script lang="ts">
	import { GitBranch } from 'lucide-svelte'

	interface Props {
		branch: string
		class?: string
	}

	let { branch, class: classes = '' }: Props = $props()
</script>

<span
	class="inline-flex items-center gap-1 font-mono text-2xs text-secondary whitespace-nowrap align-middle {classes}"
	title="Branch {branch}"
	data-testid="git-branch-label"
>
	<GitBranch size={12} class="shrink-0" />
	<span class="truncate">{branch}</span>
</span>
