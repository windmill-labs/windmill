<script lang="ts">
	const names: { name: string; meaning: string; example: string }[] = [
		{
			name: 'results.<id>',
			meaning:
				'The result of the step with that id. Use optional chaining when the step may not have run, for example on a branch that was not chosen.',
			example: 'results.a?.[0]'
		},
		{
			name: 'flow_input',
			meaning: 'The object holding the flow input arguments.',
			example: 'flow_input.email'
		},
		{
			name: 'previous_result',
			meaning: 'The result of the previous step.',
			example: 'previous_result.count'
		},
		{
			name: 'params',
			meaning: "The object holding this step's static values.",
			example: 'params.limit'
		},
		{
			name: 'variable(path)',
			meaning: 'The variable at that path, secrets included, as a string.',
			example: "variable('u/admin/api_key')"
		},
		{
			name: 'resource(path)',
			meaning: 'The resource at that path, as an object.',
			example: "resource('u/admin/my_postgres')"
		}
	]
</script>

<div class="flex flex-col gap-4 text-xs text-secondary">
	<p>
		An expression is JavaScript evaluated when the step runs. Its value becomes the input. It can
		read the following.
	</p>
	<dl class="flex flex-col gap-3">
		{#each names as { name, meaning, example } (name)}
			<div class="flex flex-col gap-1">
				<dt><code class="font-mono font-semibold text-emphasis">{name}</code></dt>
				<dd>{meaning}</dd>
				<dd><code class="font-mono text-2xs text-hint">{example}</code></dd>
			</div>
		{/each}
	</dl>
	<p>
		With several statements, the last one must return the value, for example
		<code class="font-mono text-2xs">const n = results.a.length; return n * 2</code>.
	</p>
</div>
