<script lang="ts">
	import Modal2 from '$lib/components/common/modal/Modal2.svelte'
	import { Button } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { Check, Loader2 } from 'lucide-svelte'
	import { GitModelService } from '$lib/gen'
	import { goto } from '$lib/navigation'
	import { sendUserToast } from '$lib/toast'
	import GitBranchLabel from './GitBranchLabel.svelte'
	import { gitModelState } from './gitModel.svelte'
	import { errorText, setGitModelReview } from './gitModelReview.svelte'

	interface Props {
		/** The fork asking for review. */
		workspace: string
	}

	let { workspace }: Props = $props()

	type Candidate = Awaited<ReturnType<typeof GitModelService.listGitModelReviewers>>[number]

	let isOpen = $state(false)
	let title = $state('')
	let description = $state('')
	let reviewer: string | undefined = $state(undefined)
	let candidates: Candidate[] | undefined = $state(undefined)
	let sending = $state(false)

	const model = $derived(gitModelState(workspace))
	const fork = $derived(model?.fork ?? undefined)
	const repository = $derived(model?.repository ?? undefined)

	// What was typed survives closing the dialog and reloading, until the review is asked for.
	const draftKey = $derived(`gitModelReviewDraft:${workspace}`)
	function readDraft(): { title?: string; description?: string } {
		try {
			return JSON.parse(localStorage.getItem(draftKey) ?? '{}') ?? {}
		} catch {
			return {}
		}
	}
	function writeDraft() {
		try {
			localStorage.setItem(draftKey, JSON.stringify({ title, description }))
		} catch {
			// Storage full or blocked: the draft lives as long as the page.
		}
	}
	function clearDraft() {
		try {
			localStorage.removeItem(draftKey)
		} catch {}
	}

	export function open() {
		const draft = readDraft()
		title = draft.title ?? fork?.title ?? ''
		description = draft.description ?? ''
		reviewer = undefined
		sending = false
		candidates = undefined
		isOpen = true
		GitModelService.listGitModelReviewers({ workspace }).then(
			(list) => (candidates = list),
			(e) => {
				candidates = []
				sendUserToast(`Could not list who can review: ${errorText(e)}`, true)
			}
		)
	}

	async function send() {
		if (!reviewer) return
		sending = true
		try {
			const review = await GitModelService.askForGitModelReview({
				workspace,
				requestBody: { title: title.trim(), body: description.trim(), reviewer }
			})
			setGitModelReview(workspace, review)
			clearDraft()
			isOpen = false
			await goto(`/review?workspace=${encodeURIComponent(workspace)}`)
		} catch (e) {
			// GitHub refuses a pull request whose branch has no commit of its own.
			const text = errorText(e)
			sendUserToast(
				/\b422\b/.test(text)
					? 'Nothing to review yet: deploy a change in this fork first.'
					: `Could not ask for review: ${text}`,
				true
			)
		} finally {
			sending = false
		}
	}
</script>

<Modal2
	title="Ask for review"
	fixedWidth="sm"
	fixedHeight="adaptive"
	formStyling
	preventDismiss={sending}
	closeOnOutsideClick={false}
	bind:isOpen
>
	<div class="flex flex-col gap-4 w-full text-xs" data-testid="ask-review-dialog">
		<p class="text-secondary">
			A reviewer reads your changes and approves them. Live does not change until the review is
			merged.
		</p>
		<label class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">Title</span>
			<TextInput
				bind:value={
					() => title,
					(v) => {
						title = v ?? ''
						writeDraft()
					}
				}
				inputProps={{ disabled: sending, 'data-testid': 'ask-review-title' }}
			/>
		</label>
		<label class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">Description</span>
			<TextInput
				bind:value={
					() => description,
					(v) => {
						description = v ?? ''
						writeDraft()
					}
				}
				underlyingInputEl="textarea"
				unifiedHeight={false}
				inputProps={{
					rows: 3,
					placeholder: 'What changes, and why',
					disabled: sending,
					'data-testid': 'ask-review-description'
				}}
			/>
		</label>
		<div class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">Reviewer</span>
			{#if candidates === undefined}
				<Loader2 size={14} class="animate-spin" />
			{:else if candidates.length === 0}
				<span class="text-secondary">Nobody else in live can review this change.</span>
			{:else}
				<div class="flex flex-col rounded-md border divide-y" role="listbox">
					{#each candidates as c (c.username)}
						{@const on = reviewer === c.username}
						<button
							type="button"
							role="option"
							aria-selected={on}
							disabled={sending}
							class="flex items-center gap-2 px-3 py-2 text-left transition-colors {on
								? 'bg-surface-accent-selected text-accent'
								: 'hover:bg-surface-hover'}"
							onclick={() => (reviewer = c.username)}
							data-testid="ask-review-reviewer-{c.username}"
						>
							<span class="text-emphasis font-medium">{c.name}</span>
							<span class="text-2xs text-secondary truncate">{c.email}</span>
							<span class="grow"></span>
							{#if c.is_admin}<span class="text-2xs text-tertiary">Admin</span>{/if}
							<span class="w-4 shrink-0">
								{#if on}<Check size={14} class="text-accent" />{/if}
							</span>
						</button>
					{/each}
				</div>
			{/if}
		</div>

		{#if fork}
			<div
				class="flex items-center gap-1 flex-wrap text-2xs text-secondary"
				data-testid="ask-review-target"
			>
				<span
					>Opens a pull request on <span class="font-mono"
						>{repository ? `${repository.owner}/${repository.repo}` : 'the repository'}</span
					> from</span
				>
				<GitBranchLabel branch={fork.branch} />
			</div>
		{/if}

		<div class="flex justify-end items-center gap-2 pt-1">
			<Button
				variant="default"
				unifiedSize="md"
				disabled={sending}
				onclick={() => (isOpen = false)}
				data-testid="ask-review-cancel"
			>
				Cancel
			</Button>
			<Button
				variant="accent"
				unifiedSize="md"
				loading={sending}
				disabled={sending || title.trim() === '' || !reviewer}
				onclick={send}
				data-testid="ask-review-submit"
			>
				{sending ? 'Opening the review…' : 'Ask for review'}
			</Button>
		</div>
	</div>
</Modal2>
