<script lang="ts">
	import { resource } from 'runed'
	import { Alert } from '$lib/components/common'
	import { listWorkspaceMacrosCached, type WorkspaceMacro } from './workspaceMacros'

	let {
		workspace,
		path,
		content
	}: {
		workspace: string
		path: string
		content: string
	} = $props()

	const macros = resource(
		() => workspace,
		(ws) => listWorkspaceMacrosCached(ws)
	)

	function escapeRegExp(s: string) {
		return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
	}

	// The macros of this library, or the ones this script calls, that DuckDB jobs do not load.
	const notLoaded: WorkspaceMacro[] = $derived(
		(macros.current ?? []).filter(
			(m) =>
				!!m.not_loaded &&
				(m.provider_path === path ||
					// A name refused as a keyword or built-in reads as ordinary SQL, not as a call.
					(!m.not_loaded.startsWith('its name') &&
						new RegExp(`(^|[^.\\w])${escapeRegExp(m.name)}\\s*\\(`, 'i').test(content)))
		)
	)
</script>

{#if notLoaded.length > 0}
	<div class="my-2">
		<Alert type="warning" title="Macros not loaded into DuckDB jobs">
			<ul class="list-disc pl-4">
				{#each notLoaded as m (m.name)}
					<li><code>{m.name}</code> from {m.provider_path}: {m.not_loaded}.</li>
				{/each}
			</ul>
		</Alert>
	</div>
{/if}
