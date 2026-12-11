<script lang="ts">
	interface Props {
		height?: string
		width?: string
	}

	let { height = '24px', width = '24px' }: Props = $props()
</script>

<!-- Wise "flag" mark (path from simple-icons, CC0). #163300 forest green on light and #9FE870
	bright green on dark, the two brand greens Wise pairs on its own site. -->
<svg
	class="text-[#163300] dark:text-[#9FE870]"
	{width}
	{height}
	viewBox="0 0 24 24"
	xmlns="http://www.w3.org/2000/svg"
>
	<path
		fill="currentColor"
		d="M6.488 7.469 0 15.05h11.585l1.301-3.576H7.922l3.033-3.507.01-.092L8.993 4.48h8.873l-6.878 18.925h4.706L24 .595H2.543l3.945 6.874Z"
	/>
</svg>
