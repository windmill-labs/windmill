<script lang="ts">
	import LabelList from './common/badge/LabelList.svelte'
	import type { BadgeColor } from './common/badge/model'
	import { Folder } from 'lucide-svelte'

	interface Props {
		labels: string[] | undefined
		/** The workspace the labels belong to — not necessarily the one being navigated. */
		workspace: string | undefined
		max?: number
		color?: BadgeColor
	}

	let { labels, workspace, max, color }: Props = $props()
</script>

<LabelList
	{labels}
	{workspace}
	icon={Folder}
	titlePrefix="Label inherited from folder"
	{max}
	{color}
/>
