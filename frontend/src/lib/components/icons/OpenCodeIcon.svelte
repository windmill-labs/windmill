<script lang="ts">
	interface Props {
		height?: string
		width?: string
	}

	let { height = '24px', width = '24px' }: Props = $props()
</script>

<svg {width} {height} viewBox="96 64 320 384" fill="none" xmlns="http://www.w3.org/2000/svg">
	<path d="M320 224V352H192V224H320Z" fill="currentColor" opacity="0.4" />
	<path
		fill-rule="evenodd"
		clip-rule="evenodd"
		d="M384 416H128V96H384V416ZM320 160H192V352H320V160Z"
		fill="currentColor"
	/>
</svg>
