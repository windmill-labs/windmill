<script lang="ts">
	import Label from '$lib/components/Label.svelte'
	import Description from '$lib/components/Description.svelte'
</script>

<div class="flex w-full flex-col gap-4">
	<Description link="https://www.windmill.dev/docs/flows/flow_trigger">
		A scheduled poll runs a trigger script on a schedule. The script checks a service for new items,
		and the flow then handles each one.
	</Description>

	<Label label="Setting a scheduled poll">
		<ol class="flex list-inside list-decimal flex-col gap-2 pt-1 text-xs text-primary">
			<li>In the graph, choose + before the first step, then Trigger script.</li>
			<li>
				Windmill adds a schedule and a loop over the new items. Add the steps that handle an item
				inside the loop.
			</li>
		</ol>
	</Label>
</div>
