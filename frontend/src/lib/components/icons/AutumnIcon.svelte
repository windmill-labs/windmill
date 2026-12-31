<script lang="ts">
	interface Props {
		height?: string
		width?: string
	}

	let { height = '24px', width = '24px' }: Props = $props()
</script>

<!-- Autumn's leaf mark, as its app icon draws it (useautumn.com/icon-192.png); the header logo cuts
	the same leaf out of a square. #000000 on light and #FFFFFF on dark, the same convention as the
	other black marks. -->
<svg
	class="text-[#000000] dark:text-[#FFFFFF]"
	{width}
	{height}
	viewBox="4.18 4.03 19.75 19.75"
	xmlns="http://www.w3.org/2000/svg"
>
	<path
		fill="currentColor"
		d="M10.714 9.069C9.777 11.211 8.841 13.353 7.904 15.495C8.638 16.447 9.372 17.398 10.106 18.35C12.283 15.537 14.46 12.724 16.637 9.912L9.271 22.951C12.916 20.752 16.561 18.553 20.207 16.353V4.85L10.714 9.069Z"
	/>
</svg>
