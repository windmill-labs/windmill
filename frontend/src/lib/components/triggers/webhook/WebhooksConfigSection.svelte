<script lang="ts">
	import { encodePathParam } from '$lib/apiPathParams'
	import Label from '../../Label.svelte'
	import Tooltip from '$lib/components/Tooltip.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import {
		DEFAULT_WEBHOOK_TYPE,
		SCRIPT_VIEW_SHOW_EXAMPLE_CURL,
		SCRIPT_VIEW_SHOW_CREATE_TOKEN_BUTTON
	} from '$lib/consts'
	import bash from 'svelte-highlight/languages/bash'
	import { Tabs, Tab, TabContent, Button, Section, Url } from '$lib/components/common'
	import { ArrowDownRight, ArrowUpRight, Copy } from 'lucide-svelte'
	import { typescript } from 'svelte-highlight/languages'
	import ClipboardPanel from '../../details/ClipboardPanel.svelte'
	import { copyToClipboard, isObject, readFieldsRecursively } from '$lib/utils'
	// import { page } from '$app/state'
	import { apiBaseUrl } from '$lib/apiBaseUrl.svelte'
	import TriggerTokens from '../TriggerTokens.svelte'
	import { userStore } from '$lib/stores'
	import TokensDrawer from '$lib/components/account/TokensDrawer.svelte'
	import { generateRandomString } from '$lib/utils'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import CollapseLink from '$lib/components/CollapseLink.svelte'
	import TokenInspector from '$lib/components/settings/TokenInspector.svelte'
	import CopyableCodeBlock from '$lib/components/details/CopyableCodeBlock.svelte'
	import { markdown } from 'svelte-highlight/languages'
	import {
		curlExample,
		fetchExample,
		integrationPrompt,
		sdkExample,
		sdkReactExample,
		type WebhookTarget
	} from './webhookExamples'

	interface Props {
		isFlow?: boolean
		path?: string
		runnableVersion?: string | undefined
		token?: string
		runnableArgs: any
		triggerTokens?: TriggerTokens | undefined
		scopes?: string[]
		/** An AI agent rather than a script or a flow: it is run at its own endpoint, asynchronously. */
		agent?: boolean
		/** It keeps the conversation (a chat-mode flow, an agent with managed memory): the examples
		 *  then name one with `memory_id`, and the chat SDK is offered. */
		chat?: boolean
	}

	let {
		isFlow = false,
		path = '',
		runnableVersion = undefined,
		token = $bindable(''),
		runnableArgs,
		triggerTokens = $bindable(undefined),
		scopes = [],
		agent = false,
		chat = false
	}: Props = $props()
	const tokenInputId = $props.id()
	const kind: WebhookTarget['kind'] = $derived(agent ? 'agent' : isFlow ? 'flow' : 'script')
	const operatingWorkspace = useOperatingWorkspace()
	const wsId = $derived($operatingWorkspace)

	const WEBHOOK_BASE_URL = $derived(
		`${apiBaseUrl('webhooks')}/api/w/${encodePathParam('workspace', wsId ?? '')}/jobs`
	)

	let baseWebhookUrl = $derived.by(() => {
		let webhookUrlPath: string

		if (agent) {
			return `${WEBHOOK_BASE_URL}/run/agent/${path}`
		} else if (isFlow) {
			webhookUrlPath = runnableId == 'path' ? `f/${path}` : `fv/${runnableVersion}`
		} else {
			webhookUrlPath = runnableId == 'path' ? `p/${path}` : `h/${runnableVersion}`
		}

		if (requestType == 'async') {
			return `${WEBHOOK_BASE_URL}/run/${webhookUrlPath}`
		} else if (requestType == 'sync') {
			return `${WEBHOOK_BASE_URL}/run_wait_result/${webhookUrlPath}`
		} else {
			return `${WEBHOOK_BASE_URL}/run_and_stream/${webhookUrlPath}`
		}
	})

	/** The route the token test checks: the by-path form of the one the examples call. A by-hash
	 * or by-version route is gated by the same runnable scope, which the check only resolves
	 * from a path. */
	const webhookRoutePath = $derived.by(() => {
		const base = `/api/w/${encodePathParam('workspace', wsId ?? '')}/jobs`
		if (agent) return `${base}/run/agent/${path}`
		const endpoint =
			requestType == 'async' ? 'run' : requestType == 'sync' ? 'run_wait_result' : 'run_and_stream'
		return `${base}/${endpoint}/${isFlow ? 'f' : 'p'}/${path}`
	})
	let tokenTestOpen = $state(false)

	let surface = $state('http') as 'http' | 'sdk'
	let example = $state('rest') as 'rest' | 'curl' | 'fetch'
	let promptOpen = $state(false)
	let userSettings: TokensDrawer | undefined = $state()
	let requestType = $state(DEFAULT_WEBHOOK_TYPE) as 'async' | 'sync' | 'sync_sse'
	let callMethod = $state('post') as 'get' | 'post'
	let runnableId = $state('path') as 'runnableVersion' | 'path'
	let tokenType = $state('headers') as 'query' | 'headers'
	const optionsSummary = $derived(
		[
			{ async: 'Async', sync: 'Sync', sync_sse: 'Sync SSE' }[requestType],
			callMethod.toUpperCase(),
			runnableId === 'path' ? 'By path' : isFlow ? 'By flow version' : 'By hash',
			tokenType === 'headers' ? 'Token in headers' : 'Token in query'
		].join(' · ')
	)

	const sdkOffered = $derived(chat && kind !== 'script')
	$effect(() => {
		if (surface === 'sdk' && !sdkOffered) surface = 'http'
	})
	$effect(() => {
		if (requestType === 'async' && callMethod === 'get') {
			callMethod = 'post'
		}
	})

	let cleanedRunnableArgs = $derived.by(() => {
		readFieldsRecursively(runnableArgs)
		const args =
			isObject(runnableArgs) && 'wm_trigger' in runnableArgs
				? Object.fromEntries(Object.entries(runnableArgs).filter(([key]) => key !== 'wm_trigger'))
				: runnableArgs
		// A chat page fills no form, and each turn is a message.
		return chat ? { ...args, user_message: args?.user_message || 'Hello' } : args
	})
	/** The url, naming the conversation as `memory` writes it in each example. */
	function urlWith(memory: string): string {
		const params: string[] = []
		if (tokenType === 'query') params.push(`token=${token}`)
		if (chat) params.push(`memory_id=${memory}`)
		if (callMethod === 'get' || (tokenType === 'query' && requestType === 'sync_sse')) {
			// The server decodes the payload as UTF-8, and btoa only takes Latin-1 characters.
			const bytes = new TextEncoder().encode(JSON.stringify(cleanedRunnableArgs ?? {}))
			const binary = Array.from(bytes, (b) => String.fromCharCode(b)).join('')
			params.push(`payload=${encodeURIComponent(btoa(binary))}`)
		}
		return baseWebhookUrl + (params.length ? `?${params.join('&')}` : '')
	}
	let url: string = $derived(urlWith('<conversation id>'))
	let target: WebhookTarget = $derived({
		api: `${apiBaseUrl('webhooks')}/api/w/${encodePathParam('workspace', wsId ?? '')}`,
		kind,
		path,
		chat,
		token,
		inputs: cleanedRunnableArgs
	})
	let sdkFlavor = $state('react')

	function headers() {
		const headers = {}
		if (callMethod === 'post') {
			headers['Content-Type'] = 'application/json'
		}

		if (tokenType === 'headers') {
			headers['Authorization'] = `Bearer ${token}`
		}
		return headers
	}

	function fetchCode() {
		if (agent) return fetchExample(target)
		const fetchUrl = urlWith('${conversation}')
		const conversation = chat
			? '// Any string names a conversation: reuse it for follow-ups, pick a new one to start over.\nconst conversation = crypto.randomUUID();\n\n'
			: ''
		return conversation + fetchBody(fetchUrl)
	}

	function fetchBody(fetchUrl: string) {
		if (requestType === 'sync_sse') {
			return `import { EventSource } from "eventsource";

export async function main() {
  const response = await fetch(\`${fetchUrl}\`, {
    method: '${callMethod === 'get' ? 'GET' : 'POST'}',
    headers: ${JSON.stringify(headers(), null, 2).replaceAll('\n', '\n    ')},
    body: ${callMethod === 'get' ? 'undefined' : `JSON.stringify(${JSON.stringify(cleanedRunnableArgs ?? {}, null, 2).replaceAll('\n', '\n    ')})`}
  });
  
  if (!response.ok) {
	const text = await response.text()
	throw new Error(\`\${response.status} \${text}\`)
  }

  if (!response.body) {
    throw new Error("Response body is empty");
  }

  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";

  try {
    while (true) {
      const { done, value } = await reader.read();

      if (done) break;

      buffer += decoder.decode(value, { stream: true });
      const lines = buffer.split("\\n");

      // Keep the last incomplete line in buffer
      buffer = lines.pop() || "";

      for (const line of lines) {
        if (line.startsWith("data: ")) {
          const jsonData = line.slice(6); // Remove 'data: ' prefix
          const data = JSON.parse(jsonData);
          console.log(data);

          if (data.completed) {
            reader.cancel();
            return;
          }
        }
      }
    }
  } catch (error) {
    console.error("Stream error:", error);
    throw error;
  }
}`
		}
		if (requestType === 'sync') {
			return `export async function main() {
  const jobTriggerResponse = await triggerJob();
  const data = await jobTriggerResponse.json();
  return data;
}

async function triggerJob() {
  ${
		callMethod === 'get'
			? '// Payload is a base64 encoded string of the arguments'
			: `const body = JSON.stringify(${JSON.stringify(
					cleanedRunnableArgs ?? {},
					null,
					2
				).replaceAll('\n', '\n\t')});`
	}
  const endpoint = \`${fetchUrl}\`;

  return await fetch(endpoint, {
    method: '${callMethod === 'get' ? 'GET' : 'POST'}',
    headers: ${JSON.stringify(headers(), null, 2).replaceAll('\n', '\n\t\t')}${
			callMethod === 'get' ? '' : `,\n\t\tbody`
		}
  });
}`
		} else {
			// Main function
			let mainFunction = `export async function main() {
  const jobTriggerResponse = await triggerJob();
  const UUID = await jobTriggerResponse.text();
  const jobCompletionData = await waitForJobCompletion(UUID);
  return jobCompletionData;
}`

			// triggerJob function
			let triggerJobFunction = `
async function triggerJob() {
  const body = JSON.stringify(${JSON.stringify(cleanedRunnableArgs ?? {}, null, 2).replaceAll(
		'\n',
		'\n\t'
	)});
  const endpoint = \`${fetchUrl}\`;

  return await fetch(endpoint, {
    method: '${callMethod === 'get' ? 'GET' : 'POST'}',
    headers: ${JSON.stringify(headers(), null, 2).replaceAll('\n', '\n\t\t')},
    body
  });
}`

			// waitForJobCompletion function
			let waitForJobCompletionFunction = `
function waitForJobCompletion(UUID) {
  return new Promise(async (resolve, reject) => {
    try {
      const endpoint = \`${apiBaseUrl('webhooks')}/api/w/${encodePathParam('workspace', wsId ?? '')}/jobs_u/completed/get_result_maybe/\${UUID}\`;
      const checkResponse = await fetch(endpoint, {
        method: 'GET',
        headers: ${JSON.stringify(headers(), null, 2).replaceAll('\n', '\n\t\t\t\t')}
      });

      const checkData = await checkResponse.json();

      if (checkData.completed) {
        resolve(checkData);
      } else {
        // If not completed, wait for a second then try again
        setTimeout(async () => {
          const result = await waitForJobCompletion(UUID);
          resolve(result);
        }, 1000);
      }
    } catch (error) {
      reject(error);
    }
  });
}`

			// Combine and return
			return `${mainFunction}\n\n${triggerJobFunction}\n\n${waitForJobCompletionFunction}`
		}
	}

	function curlCode() {
		if (agent) return curlExample(target)
		const conversation = chat
			? '# Any string names a conversation: reuse it for follow-ups, pick a new one to start over.\nCONVERSATION=$(uuidgen)\n'
			: ''
		// A `'` in an argument would end the single-quoted BODY, so close, escape and reopen it.
		const body = JSON.stringify(cleanedRunnableArgs ?? {}).replaceAll("'", "'\\''")
		return `${conversation}TOKEN='${token}'
${callMethod !== 'get' ? `BODY='${body}'` : ''}
${chat ? `URL="${urlWith('$CONVERSATION')}"` : `URL='${url}'`}
${requestType === 'sync' ? 'RESULT=$(' : requestType === 'async' ? 'UUID=$(' : ''}curl -s ${
			callMethod != 'get' ? "-H 'Content-Type: application/json'" : ''
		} ${tokenType === 'headers' ? `-H "Authorization: Bearer $TOKEN"` : ''} -X ${
			callMethod === 'get' ? 'GET' : 'POST'
		} ${callMethod !== 'get' ? `-d "$BODY" ` : ''}$URL${requestType === 'sync' || requestType === 'async' ? ')' : ''}

${
	requestType === 'sync'
		? 'echo -E $RESULT | jq'
		: requestType === 'async'
			? `
URL="${apiBaseUrl('webhooks')}/api/w/${encodePathParam('workspace', wsId ?? '')}/jobs_u/completed/get_result_maybe/$UUID"
while true; do
  curl -s -H "Authorization: Bearer $TOKEN" $URL -o res.json
  COMPLETED=$(cat res.json | jq .completed)
  if [ "$COMPLETED" = "true" ]; then
    cat res.json | jq .result
    break
  else
    sleep 1
  fi
done`
			: ''
}`
	}
</script>

<TokensDrawer
	bind:this={userSettings}
	onTokenCreated={(newToken) => {
		token = newToken
		triggerTokens?.listTokens()
	}}
	newTokenWorkspace={wsId}
	newTokenLabel={`webhook-${$userStore?.username ?? 'superadmin'}-${generateRandomString(4)}`}
	{scopes}
/>

<div class="flex flex-col gap-6">
	<!-- Where to call it comes first; how to call it from code is folded under the example. -->
	<div class="flex flex-col gap-2">
		<Url {url} label={callMethod.toUpperCase()} />
		<!-- An agent has one endpoint: it starts a run, by path, and answers with its job id. -->
		{#if !agent}
			<Section label="Request options" collapsable small>
				{#snippet badge()}
					<span class="truncate pl-2 text-xs text-secondary">{optionsSummary}</span>
				{/snippet}
				<div class="flex flex-col gap-6">
					{@render requestOptions()}
				</div>
			</Section>
		{/if}
	</div>

	{#if SCRIPT_VIEW_SHOW_CREATE_TOKEN_BUTTON || !agent}
		<div class="flex flex-col gap-2">
			{#if SCRIPT_VIEW_SHOW_CREATE_TOKEN_BUTTON}
				<div class="flex">
					<Button unifiedSize="sm" variant="default" onClick={() => userSettings?.openDrawer()}>
						Create a webhook-specific token
						<Tooltip light>
							The token will have a scope such that it can only be used to trigger this {kind}. It
							is safe to share as it cannot be used to impersonate you.
						</Tooltip>
					</Button>
				</div>
			{/if}
			{#if !agent}
				<TriggerTokens bind:this={triggerTokens} {isFlow} {path} labelPrefix="webhook" />
			{/if}
		</div>
	{/if}

	{#snippet requestOptions()}
		<Label label="Request type">
			<ToggleButtonGroup bind:selected={requestType}>
				{#snippet children({ item })}
					<ToggleButton
						label="Async"
						value="async"
						tooltip="The returning value is the uuid of the job assigned to execute the job."
						{item}
					/>
					<ToggleButton
						label="Sync"
						value="sync"
						tooltip="Triggers the execution, wait for the job to complete and return it as a response."
						{item}
					/>
					<ToggleButton
						label="Sync SSE"
						value="sync_sse"
						tooltip={'Triggers the execution and returns an SSE stream. ' +
							(isFlow
								? 'Only useful if the last step of the flow returns a stream.'
								: 'Only useful if the script returns a stream.')}
						{item}
					/>
				{/snippet}
			</ToggleButtonGroup>
		</Label>
		<Label label="Call method">
			<ToggleButtonGroup bind:selected={callMethod}>
				{#snippet children({ item })}
					<ToggleButton
						label="POST"
						icon={ArrowDownRight}
						selectedColor="#14b8a6"
						value="post"
						{item}
					/>
					<ToggleButton
						label="GET"
						icon={ArrowUpRight}
						selectedColor="#fb923c"
						value="get"
						{item}
						disabled={requestType !== 'sync' && requestType !== 'sync_sse'}
					/>
				{/snippet}
			</ToggleButtonGroup>
		</Label>
		<Label label="Reference type">
			<ToggleButtonGroup bind:selected={runnableId}>
				{#snippet children({ item })}
					<ToggleButton label="Path" value="path" {item} />
					<ToggleButton
						label={isFlow ? 'Flow version' : 'Hash'}
						value="runnableVersion"
						disabled={!runnableVersion}
						{item}
					/>
				{/snippet}
			</ToggleButtonGroup>
		</Label>
		<Label label="Token configuration">
			<ToggleButtonGroup bind:selected={tokenType}>
				{#snippet children({ item })}
					<ToggleButton label="Token in headers" value="headers" {item} />
					<ToggleButton label="Token in query" value="query" {item} />
				{/snippet}
			</ToggleButtonGroup>
		</Label>
	{/snippet}

	{#snippet requestBox()}
		<div class="rounded-md border border-light bg-surface-tertiary">
			<div class="flex items-center justify-between gap-2 px-3 pt-3">
				<span class="text-sm font-semibold text-emphasis">Request</span>
				<ToggleButtonGroup bind:selected={example} noWFull>
					{#snippet children({ item })}
						<ToggleButton label="REST" value="rest" {item} small />
						{#if SCRIPT_VIEW_SHOW_EXAMPLE_CURL}
							<ToggleButton label="Curl" value="curl" {item} small />
						{/if}
						<ToggleButton label="Fetch" value="fetch" {item} small />
					{/snippet}
				</ToggleButtonGroup>
			</div>
			<div class="p-3">
				{#key token}
					{#if example === 'rest'}
						<div class="flex flex-col gap-6">
							{#if callMethod !== 'get'}
								<Label label="Body">
									<ClipboardPanel content={JSON.stringify(cleanedRunnableArgs ?? {}, null, 2)} />
								</Label>
							{/if}
							{#key callMethod}
								{#key tokenType}
									<Label label="Headers">
										<ClipboardPanel content={JSON.stringify(headers(), null, 2)} />
									</Label>
								{/key}
							{/key}
						</div>
					{:else if example === 'curl'}
						<CopyableCodeBlock code={curlCode()} language={bash} />
					{:else}
						<CopyableCodeBlock code={fetchCode()} language={typescript} />
					{/if}
				{/key}
			</div>
		</div>
	{/snippet}

	<Section label="Example request" collapsable small>
		<div class="flex flex-col gap-6">
			{#if SCRIPT_VIEW_SHOW_CREATE_TOKEN_BUTTON}
				<Label label="Token" for={tokenInputId}>
					<TextInput
						bind:value={token}
						inputProps={{
							id: tokenInputId,
							placeholder: 'Paste a token to use it in the examples'
						}}
						class="!text-xs !font-normal"
					/>
					<div class="mt-2">
						<CollapseLink text="Test this token" bind:open={tokenTestOpen}>
							{#key `${callMethod} ${webhookRoutePath}`}
								<TokenInspector
									{token}
									workspace={wsId}
									defaultPath={webhookRoutePath}
									defaultMethod={callMethod.toUpperCase()}
								/>
							{/key}
						</CollapseLink>
					</div>
				</Label>
			{/if}
			<!-- The chat SDK names every endpoint itself, so only the HTTP tab follows the request options. -->
			{#if sdkOffered}
				<div>
					<Tabs bind:selected={surface}>
						<Tab value="http" label="HTTP" />
						<Tab value="sdk" label="Chat SDK" />
						{#snippet content()}
							<TabContent value="http" class="mt-4">
								{@render requestBox()}
							</TabContent>
							<TabContent value="sdk" class="flex flex-col gap-2 mt-4">
								<span class="text-xs text-secondary">
									Streams each answer and keeps the conversations, with any framework.
								</span>
								<div
									class="flex flex-col gap-3 rounded-md border border-light bg-surface-tertiary p-3"
								>
									<div class="flex items-center justify-between gap-2">
										<span class="text-sm font-semibold text-emphasis">Usage</span>
										<ToggleButtonGroup bind:selected={sdkFlavor} noWFull>
											{#snippet children({ item })}
												<ToggleButton value="react" label="React" {item} small />
												<ToggleButton value="any" label="Any framework" {item} small />
											{/snippet}
										</ToggleButtonGroup>
									</div>
									<CopyableCodeBlock
										code={sdkFlavor === 'react' ? sdkReactExample(target) : sdkExample(target)}
										language={typescript}
									/>
								</div>
							</TabContent>
						{/snippet}
					</Tabs>
				</div>
			{:else}
				{@render requestBox()}
			{/if}
			<Label label="AI prompt">
				<div class="flex flex-col gap-2">
					<div class="flex items-center gap-4">
						<Button
							variant="default"
							unifiedSize="sm"
							startIcon={{ icon: Copy }}
							onClick={() => copyToClipboard(integrationPrompt(target))}
						>
							Copy prompt for AI
						</Button>
						<CollapseLink text="Show prompt" class="mb-0" bind:open={promptOpen} />
					</div>
					<span class="text-2xs text-hint">
						Share it with your coding assistant, after setting the token above as <code
							>WINDMILL_TOKEN</code
						> in your project's environment.
					</span>
					{#if promptOpen}
						<CopyableCodeBlock code={integrationPrompt(target)} language={markdown} wrap />
					{/if}
				</div>
			</Label>
		</div>
	</Section>
</div>
