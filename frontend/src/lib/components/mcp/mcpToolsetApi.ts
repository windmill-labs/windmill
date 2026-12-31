import {
	McpToolsetService,
	type CreateMcpToolset,
	type McpToolset,
	type UpdateMcpToolset
} from '$lib/gen'
import type { ToolsetEntry } from './toolsets.svelte'

export type { McpToolset, CreateMcpToolset as CreateMcpToolsetRequest, UpdateMcpToolset as UpdateMcpToolsetRequest }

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
	return McpToolsetService.listMcpToolsets({
		workspace,
		page: opts?.page,
		perPage: opts?.perPage,
		pathStart: opts?.pathStart
	})
}

export async function getMcpToolset(workspace: string, path: string): Promise<McpToolset> {
	return McpToolsetService.getMcpToolset({ workspace, path })
}

export async function existsMcpToolset(workspace: string, path: string): Promise<boolean> {
	return McpToolsetService.existsMcpToolset({ workspace, path })
}

export async function createMcpToolset(
	workspace: string,
	requestBody: CreateMcpToolset
): Promise<string> {
	return McpToolsetService.createMcpToolset({ workspace, requestBody })
}

export async function updateMcpToolset(
	workspace: string,
	path: string,
	requestBody: UpdateMcpToolset
): Promise<string> {
	return McpToolsetService.updateMcpToolset({ workspace, path, requestBody })
}

export async function setMcpToolsetEnabled(
	workspace: string,
	path: string,
	enabled: boolean
): Promise<string> {
	return McpToolsetService.setMcpToolsetEnabled({
		workspace,
		path,
		requestBody: { enabled }
	})
}

export async function deleteMcpToolset(workspace: string, path: string): Promise<string> {
	return McpToolsetService.deleteMcpToolset({ workspace, path })
}

export async function previewMcpToolsetTools(
	workspace: string,
	scripts: string[],
	flows: string[]
): Promise<ToolsetEntry[]> {
	return McpToolsetService.previewMcpToolsetTools({
		workspace,
		requestBody: { scripts, flows }
	})
}
