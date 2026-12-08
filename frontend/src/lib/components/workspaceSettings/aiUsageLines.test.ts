import { describe, expect, it } from 'vitest'
import { describeStep } from './aiUsageLines'

describe('describeStep', () => {
	it('names each kind of step the usage records', () => {
		expect(describeStep('f/team/triage/classify')).toEqual({
			kind: 'step',
			title: 'classify',
			subtitle: 'f/team/triage',
			href: '/flows/edit/f/team/triage?selected=classify',
			runs: 'f/team/triage'
		})
		expect(describeStep('u/a/bot.chat/__wm_agent_root')).toMatchObject({
			kind: 'agent',
			href: '/agents/get/u/a/bot'
		})
		expect(describeStep('u/a/bot/__wm_eval_agent')).toMatchObject({
			title: 'Evaluations',
			subtitle: 'u/a/bot'
		})
		expect(describeStep('u/a/bot/__wm_eval_judge_tone')).toMatchObject({
			title: 'Judge tone',
			subtitle: 'u/a/bot'
		})
		expect(describeStep('tmp/main/solo')).toEqual({
			kind: 'preview',
			title: 'solo',
			subtitle: 'Preview without path'
		})
	})
})
