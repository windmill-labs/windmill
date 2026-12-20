import { beforeEach, expect, it, vi } from 'vitest'
import { PreviewHistory } from './previewHistory'
import { ListedRuns } from './listedRuns.svelte'

const { listJobs, getJob, scopedKey } = vi.hoisted(() => ({
	listJobs: vi.fn(),
	getJob: vi.fn(),
	scopedKey: vi.fn((key: string) => key + '::alice')
}))
vi.mock('$lib/userScopedStorage', () => ({ scopedKey }))
vi.mock('$lib/gen', () => ({ JobService: { listJobs, getJob } }))
vi.mock('$lib/forLater', () => ({ forLater: () => false }))

beforeEach(() => localStorage.clear())

it('keeps exact previews across tabs and renames without borrowing a destination’s jobs', async () => {
	const origin = 'u/alice/draft_123'
	const target = 'f/team/orders'
	const draft = new PreviewHistory('ws', origin)
	const other = new PreviewHistory('ws', target)
	draft.record('partial', { through: 'check', schemaRevision: 'form' })
	other.record('foreign', { schemaRevision: 'other-form' })
	draft.record('step', { step: 'lookup', schemaRevision: 'step-form' })
	draft.record('item', { step: 'invoices', iteration: { index: 0 } })
	draft.record('inaccessible', {})

	sessionStorage.clear()
	const reloaded = new PreviewHistory('ws', origin)
	expect(reloaded.test('partial')?.through).toBe('check')
	expect(reloaded.flowSchemaRevision('partial')).toBe('form')
	expect(reloaded.flowSchemaRevision('foreign')).toBeUndefined()
	expect(reloaded.flowSchemaRevision('step')).toBeUndefined()
	expect(reloaded.test('item')?.iteration?.index).toBe(0)
	expect(reloaded.ids('lookup')).toEqual(['step'])
	expect(new PreviewHistory('fork', origin).ids()).toEqual([])
	scopedKey.mockImplementationOnce((key) => key + '::bob')
	expect(new PreviewHistory('ws', origin).ids()).toEqual([])

	const deployed = { id: 'deployed', script_path: target, job_kind: 'flow' }
	const partial = { id: 'partial', script_path: target, job_kind: 'flowpreview' }
	const step = { id: 'step', script_path: 'f/team/shared_script', job_kind: 'preview' }
	const item = { ...partial, id: 'item' }
	const foreign = { ...partial, id: 'foreign' }
	listJobs.mockImplementation(({ scriptPathExact }) =>
		scriptPathExact === target ? [deployed, foreign, partial] : []
	)
	getJob.mockImplementation(async ({ id }) => {
		const job = [deployed, foreign, partial, step, item].find((job) => job.id === id)
		if (!job) throw Error('Forbidden')
		return { ...job, type: 'CompletedJob' }
	})
	const runs = new ListedRuns(reloaded)
	const history = await runs.load('', 20, false)
	expect(history.loaded.map(({ job }) => job.id).sort()).toEqual(['item', 'partial', 'step'])
	expect(listJobs.mock.calls.map(([q]) => q.scriptPathExact ?? q.scriptPathStart)).toEqual([
		origin,
		origin + '/'
	])
	expect((await runs.load('', 20, true)).loaded.map(({ job }) => job.id)).toEqual(['partial'])
	const destination = await new ListedRuns(other).load('', 20, false)
	expect(destination.loaded.map(({ job }) => job.id).sort()).toEqual(['deployed', 'foreign'])
})

it('finds other flow and step tests at a proposed path without linking them to this draft', async () => {
	const draft = new PreviewHistory('ws', 'u/alice/draft_123')
	const path = 'f/team/orders'
	draft.record('own', {})
	const flow = { id: 'other', script_path: path, job_kind: 'flowpreview' }
	const step = { id: 'step', script_path: 'f/lib/tax', job_kind: 'preview' }
	listJobs
		.mockClear()
		.mockImplementation(({ scriptPathExact }) =>
			scriptPathExact
				? [flow, { ...flow, id: 'own' }, { ...flow, id: 'deployed', job_kind: 'flow' }]
				: [step]
		)
	const matches = await new ListedRuns(draft).otherTests(path, 20)
	expect(matches.jobs.map((job) => job.id).sort()).toEqual(['other', 'step'])
	expect(listJobs.mock.calls[0][0]).toMatchObject({
		scriptPathExact: path,
		jobKinds: 'flowpreview'
	})
	expect(listJobs.mock.calls[1][0]).toMatchObject({
		scriptPathStart: undefined,
		args: JSON.stringify({ _FLOW_PATH: path })
	})
	expect(draft.ids()).toEqual(['own'])
})

it('includes the exact subflow run in both histories without offering its inputs to the parent', async () => {
	const subflow = 'f/team/check'
	const parent = new PreviewHistory('ws', 'f/team/orders')
	parent.record('child', { step: 'a', subflow })
	parent.record('other', { step: 'a', subflow })
	const child = { id: 'child', script_path: subflow, job_kind: 'flow', type: 'CompletedJob' }
	listJobs.mockImplementation(({ scriptPathExact }) => (scriptPathExact === subflow ? [child] : []))
	getJob.mockImplementation(async ({ id }) =>
		id === 'child' ? child : { ...child, id, script_path: 'f/team/other' }
	)
	const runs = new ListedRuns(parent)
	expect((await runs.load('', 20, false)).loaded.map(({ job }) => job.id)).toEqual(['child'])
	expect((await runs.load('', 20, true)).loaded).toEqual([])
	const deployed = new ListedRuns(new PreviewHistory('ws', subflow))
	expect((await deployed.load('', 20, false)).loaded.map(({ job }) => job.id)).toEqual(['child'])
})

it('moves only the deployed draft’s previews to its confirmed path', () => {
	const draft = new PreviewHistory('ws', 'u/alice/draft_123')
	draft.record('partial', { through: 'check' })
	draft.record('test', { step: 'lookup' })
	new PreviewHistory('ws', 'u/alice/other').record('unrelated', {})
	draft.moveTo('f/team/deployed')
	const deployed = new PreviewHistory('ws', 'f/team/deployed')
	expect(deployed.test('partial')?.through).toBe('check')
	expect(deployed.ids('lookup')).toEqual(['test'])
	expect(deployed.test('unrelated')).toBeUndefined()
	expect(new PreviewHistory('ws', draft.origin).ids()).toEqual([])
})

it('keeps anonymous editors private to their own mount', () => {
	const anonymous = new PreviewHistory('ws', '')
	anonymous.record('preview', {})
	expect(anonymous.ids()).toEqual(['preview'])
	expect(new PreviewHistory('ws', '').ids()).toEqual([])
})
