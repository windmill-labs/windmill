// Backend runnable types
export type BackendRunnableType = 'script' | 'flow' | 'hubscript' | 'agent' | 'inline'

export interface InlineScript {
	language: 'bun' | 'python3'
	content: string
}

export interface BackendRunnable {
	name: string
	type: BackendRunnableType
	staticInputs?: Record<string, any>
	// For inline scripts
	inlineScript?: InlineScript
	// For workspace scripts/flows and hub scripts
	path?: string
	// Inline only: data table connections naming no role hold the viewer's roles
	viewerDataAccess?: boolean
}

/** Information about an element selected via the inspector tool */
export interface InspectorElementInfo {
	/** CSS selector path to the element */
	path: string
	/** Tag name of the element (e.g., 'div', 'button') */
	tagName: string
	/** Element's id attribute, if any */
	id?: string
	/** Element's class names, if any */
	className?: string
	/** Bounding rectangle of the element */
	rect: { top: number; left: number; width: number; height: number }
	/** Outer HTML of the element (may be truncated) */
	html: string
	/** Text content of the element (may be truncated) */
	textContent?: string
	/** Computed styles of the element */
	styles: Record<string, string>
}
