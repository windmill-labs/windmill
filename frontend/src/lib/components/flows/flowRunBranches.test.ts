import type { Job } from '$lib/gen'
import { describe, expect, it } from 'vitest'
import {
	branchExplanation,
	branchRule,
	draftBranchMatch,
	otherwiseItemReason
} from './flowRunBranches'

it('explains a direct boolean fallback without treating a missing value as a negative answer', () => {
	const flag = 'flow_input.iter.value.paid'
	expect(otherwiseItemReason(flag, { paid: false })).toBe('Paid · No')
	expect(otherwiseItemReason(flag, {})).toBeUndefined()
	expect(otherwiseItemReason(flag, { paid: 0 })).toBeUndefined()
	expect(otherwiseItemReason(flag + ' || retry', { paid: false })).toBeUndefined()
	expect(otherwiseItemReason('flow_input.iter.value.token', { token: false })).toBeUndefined()
})
import type { FlowValue } from '$lib/gen'

describe('branchExplanation', () => {
	const job = {
		args: { amount: 1000 },
		raw_flow: {
			modules: [
				{
					id: 'check',
					value: { type: 'branchone', branches: [{ expr: 'flow_input.amount > 1000' }] }
				}
			]
		},
		flow_status: { modules: [{ id: 'check', branch_chosen: { type: 'default' } }] }
	} as Job
	const schema = { properties: { amount: { type: 'number' as const } } }

	it('explains the actual fallback at the boundary, but never invents a reason for a conflicting input', () => {
		expect(branchExplanation(job, 'check', schema)).toBe('1000 is at most 1000')
		expect(branchExplanation({ ...job, args: { amount: 1250 } }, 'check', schema)).toBeUndefined()
	})

	it('only describes a later match if earlier checks on the same field failed', () => {
		const route = {
			...job,
			args: { amount: 550 },
			raw_flow: {
				modules: [
					{
						id: 'check',
						value: {
							type: 'branchone',
							branches: [{ expr: 'flow_input.amount > 1000' }, { expr: 'flow_input.amount > 500' }]
						}
					}
				]
			},
			flow_status: { modules: [{ id: 'check', branch_chosen: { type: 'branch', branch: 1 } }] }
		} as Job
		expect(branchExplanation(route, 'check', schema)).toBe('550 is greater than 500')
		expect(branchExplanation({ ...route, args: { amount: 1500 } }, 'check', schema)).toBeUndefined()
	})

	it('describes literal item comparisons without echoing private fields or expressions', () => {
		expect(branchRule('flow_input.iter.value.country === "US"')).toBe('Country is US')
		expect(branchRule('flow_input.iter.value.postal_code.includes("FR")')).toBeUndefined()
		expect(branchRule('flow_input.iter.value.api_key !== "hidden"')).toBeUndefined()
		expect(branchRule('flow_input.iter.value.country === "$var:path"')).toBeUndefined()
	})

	it('uses the field title and never puts protected numeric comparisons on a path', () => {
		expect(
			branchRule('flow_input.amount > 500', {
				properties: { amount: { type: 'integer', title: 'Order total' } }
			})
		).toBe('Order total is greater than 500')
		expect(
			branchRule('flow_input.pin === 1234', { properties: { pin: { type: 'number' } } })
		).toBeUndefined()
		expect(branchRule('flow_input.amount + 10 > 500', schema)).toBeUndefined()
	})

	it('leaves protected or unknown inputs out of the timeline', () => {
		expect(
			branchExplanation(job, 'check', {
				properties: { amount: { type: 'number', password: true } }
			})
		).toBeUndefined()
		expect(branchExplanation(job, 'check')).toBeUndefined()
	})
})

describe('draftBranchMatch', () => {
	const schema = {
		properties: { amount: { type: 'number' as const }, name: { type: 'string' as const } }
	}
	const flow = (...exprs: string[]) =>
		({
			modules: [
				{
					id: 'a',
					value: {
						type: 'branchone',
						branches: exprs.map((expr) => ({ expr, modules: [] })),
						default: []
					}
				}
			]
		}) as unknown as FlowValue

	it('takes the first matching condition and explains the default only when every condition was checked', () => {
		const route = flow('flow_input.amount > 1000', 'flow_input.amount > 500')
		expect(draftBranchMatch(route, schema, { amount: 1250 })).toEqual({
			id: 'a',
			branch: 1,
			reason: '1250 is greater than 1000'
		})
		expect(draftBranchMatch(route, schema, { amount: 600 })?.branch).toBe(2)
		expect(draftBranchMatch(route, schema, { amount: 100 })).toEqual({
			id: 'a',
			branch: 0,
			reason: 'none of the conditions match'
		})
		expect(
			draftBranchMatch(flow('flow_input.amount > 1000'), schema, { amount: 1000 })?.reason
		).toBe('1000 is at most 1000')
	})

	it('predicts nothing when an earlier condition or the input cannot be checked', () => {
		expect(
			draftBranchMatch(flow('flow_input.name === "x"', 'flow_input.amount > 1'), schema, {
				amount: 5
			})
		).toBeUndefined()
		expect(draftBranchMatch(flow('flow_input.amount > 1'), schema, { amount: '5' })).toBeUndefined()
		const skipped = flow('flow_input.amount > 1')
		skipped.modules[0].skip_if = { expr: 'true' }
		expect(draftBranchMatch(skipped, schema, { amount: 5 })).toBeUndefined()
	})
})
