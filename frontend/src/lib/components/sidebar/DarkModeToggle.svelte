<script lang="ts">
	import { Moon, Sun } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'

	import DarkModeObserver from '../DarkModeObserver.svelte'

	interface Props {
		darkMode?: boolean
		forcedDarkMode?: boolean
	}

	let {
		darkMode = $bindable(document.documentElement.classList.contains('dark')),
		forcedDarkMode = true
	}: Props = $props()

	export function toggle() {
		if (!document.documentElement.classList.contains('dark')) {
			document.documentElement.classList.add('dark')
			window.localStorage.setItem('dark-mode', 'dark')
		} else {
			document.documentElement.classList.remove('dark')
			window.localStorage.setItem('dark-mode', 'light')
		}
	}
</script>

<button
	class={twMerge(
		'text-2xs m-1 p-2 rounded-lg flex flex-row gap-2 justify-center',
		forcedDarkMode ? 'text-white hover:bg-gray-600' : 'text-secondary hover:bg-surface-hover'
	)}
	onclick={toggle}
	aria-label={darkMode ? 'Switch to light mode' : 'Switch to dark mode'}
	title={darkMode ? 'Switch to light mode' : 'Switch to dark mode'}
>
	{#if darkMode}
		<Sun class="w-4 h-4" />
	{:else}
		<Moon class="w-4 h-4" />
	{/if}
</button>

<DarkModeObserver bind:darkMode />
