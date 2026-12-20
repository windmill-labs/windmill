<script lang="ts">
	interface Props {
		/** What the node holds, as the input's list names it: `flow_input`, `results.a`. */
		path: string
		title: string
		onBrowse: (path: string) => void
	}

	let { path, title, onBrowse }: Props = $props()
</script>

<!-- Covers its node while an input's sources are listed. A press here must not select the node,
     which would close that input, nor take the focus from the list's search. `data-prop-picker`
     keeps the list from reading it as a click outside; `nokey` keeps XYFlow from selecting the
     node on Enter. -->
<button
	type="button"
	class="nokey absolute inset-0 z-20 cursor-pointer rounded-md hover:outline hover:outline-1 hover:outline-border-selected focus-visible:outline focus-visible:outline-2 focus-visible:outline-border-selected"
	data-prop-picker
	{title}
	aria-label={title}
	onpointerdown={(e) => {
		e.preventDefault()
		e.stopPropagation()
	}}
	onclick={(e) => {
		e.stopPropagation()
		onBrowse(path)
	}}
></button>
