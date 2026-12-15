import type { ToolsetEntry } from './toolsets.svelte'

export interface McpToolset {
	path: string
	workspace_id: string
	description?: string
	instructions?: string
	scripts: string[]
	flows: string[]
	enabled: boolean
	edited_by: string
	email: string
	edited_at: string
	extra_perms: Record<string, boolean>
}

export interface CreateMcpToolsetRequest {
	path: string
	description?: string
	instructions?: string
	scripts: string[]
	flows: string[]
	enabled?: boolean
}

export interface UpdateMcpToolsetRequest {
	path?: string
	description?: string
	instructions?: string
	scripts: string[]
	flows: string[]
	enabled: boolean
}

async function apiFetch<T>(url: string, init?: RequestInit): Promise<T> {
	const res = await fetch(url, {
		credentials: 'same-origin',
		...init,
		headers: {
			'Content-Type': 'application/json',
			...(init?.headers ?? {})
		}
	})
	if (!res.ok) {
		const text = await res.text().catch(() => res.statusText)
		throw new Error(text || `${res.status} ${res.statusText}`)
	}
	const contentType = res.headers.get('content-type') ?? ''
	if (contentType.includes('application/json')) {
		return (await res.json()) as T
	}
	return (await res.text()) as unknown as T
}

export function toolsetMcpUrl(workspace: string, path: string): string {
	const origin = typeof window !== 'undefined' ? window.location.origin : ''
	return `${origin}/api/mcp/w/${encodeURIComponent(workspace)}/mcp/${path}`
}

export function toolsetScopesToStrings(scripts: string[], flows: string[]): string {
	const parts: string[] = []
	if (scripts.length > 0) parts.push(`mcp:scripts:${scripts.join(',')}`)
	if (flows.length > 0) parts.push(`mcp:flows:${flows.join(',')}`)
	return parts.join(' ')
}

export function parseToolsetScopeString(scope: string): { scripts: string[]; flows: string[] } {
	const scripts: string[] = []
	const flows: string[] = []
	for (const token of scope.split(/\s+/).filter(Boolean)) {
		if (token.startsWith('mcp:scripts:')) {
			scripts.push(
				...token
					.slice('mcp:scripts:'.length)
					.split(',')
					.map((s) => s.trim())
					.filter(Boolean)
			)
		} else if (token.startsWith('mcp:flows:')) {
			flows.push(
				...token
					.slice('mcp:flows:'.length)
					.split(',')
					.map((s) => s.trim())
					.filter(Boolean)
			)
		}
	}
	return { scripts, flows }
}

export async function listMcpToolsets(
	workspace: string,
	opts?: { page?: number; perPage?: number; pathStart?: string }
): Promise<McpToolset[]> {
	const params = new URLSearchParams()
	if (opts?.page) params.set('page', String(opts.page))
	if (opts?.perPage) params.set('per_page', String(opts.perPage))
	if (opts?.pathStart) params.set('path_start', opts.pathStart)
	const qs = params.toString()
	return apiFetch<McpToolset[]>(
		`/api/w/${encodeURIComponent(workspace)}/mcp_toolsets/list${qs ? `?${qs}` : ''}`
	)
}

export async function getMcpToolset(workspace: string, path: string): Promise<McpToolset> {
	return apiFetch<McpToolset>(`/api/w/${encodeURIComponent(workspace)}/mcp_toolsets/get/${path}`)
}

export async function existsMcpToolset(workspace: string, path: string): Promise<boolean> {
	return apiFetch<boolean>(`/api/w/${encodeURIComponent(workspace)}/mcp_toolsets/exists/${path}`)
}

export async function createMcpToolset(
	workspace: string,
	body: CreateMcpToolsetRequest
): Promise<string> {
	return apiFetch<string>(`/api/w/${encodeURIComponent(workspace)}/mcp_toolsets/create`, {
		method: 'POST',
		body: JSON.stringify(body)
	})
}

export async function updateMcpToolset(
	workspace: string,
	path: string,
	body: UpdateMcpToolsetRequest
): Promise<string> {
	return apiFetch<string>(`/api/w/${encodeURIComponent(workspace)}/mcp_toolsets/update/${path}`, {
		method: 'POST',
		body: JSON.stringify(body)
	})
}

export async function setMcpToolsetEnabled(
	workspace: string,
	path: string,
	enabled: boolean
): Promise<string> {
	return apiFetch<string>(
		`/api/w/${encodeURIComponent(workspace)}/mcp_toolsets/set_enabled/${path}`,
		{
			method: 'POST',
			body: JSON.stringify({ enabled })
		}
	)
}

export async function deleteMcpToolset(workspace: string, path: string): Promise<string> {
	return apiFetch<string>(`/api/w/${encodeURIComponent(workspace)}/mcp_toolsets/delete/${path}`, {
		method: 'DELETE'
	})
}

export async function previewMcpToolsetTools(
	workspace: string,
	scripts: string[],
	flows: string[]
): Promise<ToolsetEntry[]> {
	return apiFetch<ToolsetEntry[]>(
		`/api/w/${encodeURIComponent(workspace)}/mcp_toolsets/preview_tools`,
		{
			method: 'POST',
			body: JSON.stringify({ scripts, flows })
		}
	)
}
