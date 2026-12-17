import {
	createAppDomSelectorElement,
	isCodeSelection,
	isMentionContext,
	isPickContext,
	isSameCodeRange,
	isSameContextElement,
	type CodeSelection,
	type ContextElement,
	type PickContext
} from './context'

export default class ContextManager {
	private selectedContext: ContextElement[] = $state([])

	private workspace: string | undefined = undefined

	updateAvailableContextForGlobal(workspace: string, currentlySelectedContext: ContextElement[]) {
		if (!workspace || (this.workspace !== undefined && this.workspace !== workspace)) {
			this.workspace = workspace
			// Code selections are of the session's own items, not of the workspace browsed.
			this.selectedContext = currentlySelectedContext.filter(isCodeSelection)
			return
		}
		this.workspace = workspace
		this.selectedContext = currentlySelectedContext.filter(
			(context) => isMentionContext(context) || isCodeSelection(context)
		)
	}

	getSelectedContext() {
		return this.selectedContext
	}

	setSelectedContext(newSelectedContext: ContextElement[]) {
		this.selectedContext = newSelectedContext
	}

	/** Callers must gate on mode: only a GLOBAL send owns its mentions. Outside
	 * GLOBAL these are chips the user removes by hand, and dropping them here
	 * would delete a selection they still expect to see. */
	consumeMentionContext() {
		this.selectedContext = this.selectedContext.filter((c) => !isMentionContext(c))
	}

	consumePickContext() {
		this.selectedContext = this.selectedContext.filter((c) => !isPickContext(c))
	}

	/** Put picks back with their message, beside those already selected or in place of them.
	 * Selected code always stays: it names its own lines, so it retargets no other message. */
	restorePickContext(picks: PickContext[], keepExisting: boolean) {
		const rest = this.selectedContext.filter((c) => !isPickContext(c))
		const existing = this.selectedContext.filter(
			(c) => isCodeSelection(c) || (keepExisting && isPickContext(c))
		)
		this.selectedContext = [
			...rest,
			...picks,
			...existing.filter((c) => !picks.some((p) => isSameContextElement(p, c)))
		]
	}

	/** Attach selected code. Lines already attached are replaced, as their code may have changed. */
	addCodeSelection(selection: CodeSelection) {
		this.selectedContext = [
			...this.selectedContext.filter((c) => !isCodeSelection(c) || !isSameCodeRange(c, selection)),
			selection
		]
	}

	/**
	 * Attach a raw-app preview element (picked via the inspector) as a selector chip.
	 * Deduped by selector; the model reads the element live via search_dom / read_dom.
	 */
	addSelectedDomElement(info: {
		selector: string
		appPath: string
		tagName: string
		id?: string
		className?: string
	}) {
		if (
			this.selectedContext.find(
				(c) =>
					c.type === 'app_dom_selector' &&
					c.selector === info.selector &&
					c.appPath === info.appPath
			)
		) {
			return
		}
		this.selectedContext = [...this.selectedContext, createAppDomSelectorElement(info)]
	}

	/** Replace all DOM selector chips with this single element (plain inspector pick). */
	setSelectedDomElement(info: {
		selector: string
		appPath: string
		tagName: string
		id?: string
		className?: string
	}) {
		this.selectedContext = [
			...this.selectedContext.filter((c) => c.type !== 'app_dom_selector'),
			createAppDomSelectorElement(info)
		]
	}

	/** Remove one DOM selector chip (× on the chip or on the preview overlay).
	 * Scope by appPath when known: two apps can generate the same selector, so a
	 * selector-only match would drop another app's chip. */
	removeSelectedDomElement(selector: string, appPath?: string) {
		this.selectedContext = this.selectedContext.filter(
			(c) =>
				!(
					c.type === 'app_dom_selector' &&
					c.selector === selector &&
					(appPath === undefined || c.appPath === appPath)
				)
		)
	}

	/** Drop DOM selector chips (one-shot per message — cleared after send). Pass
	 * appPath to drop only one app's chips: a preview rebuild clears its own app,
	 * and must not wipe a selection the user made in another still-mounted app. */
	clearSelectedDomElements(appPath?: string) {
		this.selectedContext = this.selectedContext.filter(
			(c) => c.type !== 'app_dom_selector' || (appPath !== undefined && c.appPath !== appPath)
		)
	}

	clearContext() {
		this.selectedContext = []
	}
}
