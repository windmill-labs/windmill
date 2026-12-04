<script lang="ts">
	import { CirclePlay } from 'lucide-svelte'

	interface Props {
		size?: number
	}

	let { size = 14 }: Props = $props()
</script>

<!-- A running job: only the circle fades, so the play triangle stays legible. A spinner here would
     read as "still loading", which is what it means everywhere else in the app. -->
<CirclePlay {size} class="motion-safe:[&_circle]:animate-ring-fade" />
