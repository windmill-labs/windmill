<script lang="ts">
	import TextInput from './text_input/TextInput.svelte'

	// Unset means Windmill's sign-out ends only its own session. The getter/setter
	// binding writes only on input, so opening the settings does not mark the form changed.
	let { logoutUrl = $bindable(), placeholder }: { logoutUrl?: string; placeholder?: string } =
		$props()
</script>

<label class="flex flex-col gap-1">
	<span class="text-emphasis font-semibold text-xs">Provider sign-out URL (optional)</span>
	<span class="text-secondary font-normal text-xs">
		The provider's <code>end_session_endpoint</code>, listed in its OpenID configuration. When set,
		signing out of Windmill also signs users who logged in through this provider out of it. Add
		<code>&lt;your Windmill URL&gt;/user/login</code> to the provider's allowed post-logout redirect
		URIs.
	</span>
	<TextInput
		inputProps={{ type: 'text', placeholder: placeholder ?? 'https://idp.example.com/logout' }}
		bind:value={() => logoutUrl ?? '', (v) => (logoutUrl = v?.trim() || undefined)}
	/>
</label>
