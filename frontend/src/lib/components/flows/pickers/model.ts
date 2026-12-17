export interface HubItem {
	app: string
	summary: string
	path: string
	version?: string
	ask_id: number
}

export type StepSource = 'quick' | 'hub' | 'inline' | 'workspace'
export type HubView = 'home' | 'integrations' | { app: string }
