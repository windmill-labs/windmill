import { describe, expect, it } from 'vitest'
import { describeStep } from './aiUsageLines'

describe('describeStep', () => {
	it('names each kind of step the usage records', () => {
		expect(describeStep('f/team/triage/classify')).toEqual({
			kind: 'flow',
			title: 'classify',
			subtitle: 'f/team/triage',
			href: '/flows/edit/f/team/triage?selected=classify'
		})
		expect(describeStep('u/a/bot.chat/__wm_agent_root')).toEqual({
			kind: 'agent',
			title: 'Conversations',
			href: '/agents/get/u/a/bot'
		})
		expect(describeStep('u/a/bot/__wm_eval_agent')).toEqual({
			kind: 'agent',
			title: 'Evaluations',
			href: '/agents/get/u/a/bot'
		})
		expect(describeStep('u/a/bot/__wm_eval_judge_tone')).toEqual({
			kind: 'agent',
			title: 'Judge tone',
			href: '/agents/get/u/a/bot'
		})
		expect(describeStep('tmp/main/solo')).toEqual({
			kind: 'flow',
			title: 'solo',
			subtitle: 'Preview without path'
		})
	})
})
