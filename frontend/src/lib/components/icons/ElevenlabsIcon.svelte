<script lang="ts">
	interface Props {
		height?: string
		width?: string
	}

	let { height = '24px', width = '24px' }: Props = $props()
</script>

<!-- ElevenLabs' "II" mark: two #FFFFFF bars on the #000000 plate of its app icon.
	The plate is fixed, not theme-swapped, so the mark reads on light and dark backgrounds alike. -->
<svg {width} {height} viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg">
	<title>ElevenLabs</title>
	<rect width="24" height="24" rx="5" fill="#000000" />
	<rect x="7.5" y="5" width="3" height="14" fill="#FFFFFF" />
	<rect x="13.5" y="5" width="3" height="14" fill="#FFFFFF" />
</svg>
