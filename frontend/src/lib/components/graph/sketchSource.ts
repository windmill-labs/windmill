import { createSubscriber } from 'svelte/reactivity'
import { FlowService, JobService, type OpenFlow } from '$lib/gen'
import { flowSketch, type FlowSketch } from './flowSketch'

export type SketchSource = () => Promise<FlowSketch | undefined>

// Keep only the diagram on its mounted card. A hover after the card becomes
// visible can share its request, without retaining code, inputs or outputs.
function onDemand(read: SketchSource, lifetimeMs: number): SketchSource {
	let snapshot: ReturnType<SketchSource> | undefined
	let until = 0
	let refresh: (() => void) | undefined
	const subscribe = createSubscriber((update) => {
		refresh = update
		return () => {
			refresh = undefined
		}
	})
	return () => {
		subscribe()
		if (!snapshot || Date.now() >= until) {
			const replacing = !!snapshot
			until = Infinity
			snapshot = read()
				.catch(() => undefined)
				.finally(() => {
					until = Date.now() + lifetimeMs
					// A hover can refresh a tile that has stayed on screen since the last deployment.
					if (replacing) refresh?.()
				})
		}
		return snapshot
	}
}

export function previewFlow(workspace: string, path: string, draft = false): SketchSource {
	return onDemand(async () => {
		if (!path || !workspace) return
		const flow = await FlowService.getFlowByPath({ workspace, path, getDraft: draft })
		const definition = draft
			? ((flow.draft as OpenFlow | undefined)?.value ?? flow.value)
			: flow.value
		const modules = definition?.modules
		if (Array.isArray(modules)) return flowSketch(modules)
	}, 30_000)
}

export function previewRun(workspace: string, id: string): SketchSource {
	return onDemand(async () => {
		if (!id || !workspace) return
		const job = await JobService.getJob({ workspace, id, noLogs: true, noCode: true })
		if (job.raw_flow?.modules) return flowSketch(job.raw_flow.modules, job)
	}, 5_000)
}
