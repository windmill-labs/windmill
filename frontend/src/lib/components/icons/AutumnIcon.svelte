<script lang="ts">
	interface Props {
		height?: string
		width?: string
	}

	let { height = '24px', width = '24px' }: Props = $props()
</script>

<!-- Autumn's leaf mark, path verbatim from app.useautumn.com/autumn-logo.svg (black on a white
	tile there); drawn in black on light and white on dark, without the tile. -->
<svg
	class="text-[#000000] dark:text-[#FFFFFF]"
	{width}
	{height}
	viewBox="4.51 4.35 19.1 19.1"
	fill="currentColor"
	xmlns="http://www.w3.org/2000/svg"
>
	<title>Autumn</title>
	<path
		d="M10.7139 9.06887C9.77726 11.211 8.84052 13.3532 7.90386 15.4953C8.63795 16.4465 9.37205 17.3984 10.1061 18.3496C12.2827 15.537 14.4599 12.7244 16.637 9.91183L9.27077 22.9514C12.9161 20.7518 16.5615 18.5529 20.2069 16.3534V4.85034L10.7139 9.06887Z"
	/>
</svg>
