import { describe, expect, it } from 'vitest'
import { describeUse, describeRunnableUse, describeStep, useKey } from './aiUsageLines'

describe('describeStep', () => {
	it('names each kind of step the usage records', () => {
		expect(describeStep('f/team/triage/classify')).toEqual({
			kind: 'flow',
			crumb: 'triage',
			title: 'classify',
			subtitle: 'f/team/triage',
			href: '/flows/edit/f/team/triage?selected=classify'
		})
		expect(describeStep('u/a/bot.chat/__wm_agent_root')).toEqual({
			kind: 'agent',
			title: 'Chats',
			subtitle: 'AI chats with this agent'
		})
		expect(describeStep('u/a/bot/__wm_agent_root')).toEqual({
			kind: 'agent',
			title: 'Direct runs',
			subtitle: 'Run form, API, schedules, Slack, apps'
		})
		expect(describeStep('u/a/bot/__wm_eval_agent')).toEqual({
			kind: 'agent',
			title: 'Evaluations',
			subtitle: 'Test cases and their judges',
			href: '/agents/get/u/a/bot?evals=true'
		})
		expect(useKey('u/a/bot/__wm_eval_judge_tone')).toBe('u/a/bot/__wm_eval_agent')
		expect(useKey('f/team/triage/classify')).toBe('f/team/triage/classify')
		expect(describeStep('tmp/main/solo')).toEqual({
			kind: 'flow',
			title: 'solo',
			subtitle: 'Flow preview without path'
		})
	})
})

describe('describeRunnableUse', () => {
	it('files a script or an app runnable under where it ran', () => {
		expect(describeRunnableUse('script:f/x/summarize', 'f/x/summarize').title).toBe('Direct runs')
		expect(describeRunnableUse('script:f/x/summarize', 'f/team/triage/a')).toMatchObject({
			kind: 'flow',
			crumb: 'triage',
			title: 'a'
		})
		expect(describeRunnableUse('script:f/x/summarize', 'u/a/bot/__wm_agent_root')).toMatchObject({
			crumb: 'bot',
			title: 'Direct runs'
		})
		expect(describeRunnableUse('app:f/x/portal', 'f/x/portal/ask')).toMatchObject({
			kind: 'app',
			title: 'ask'
		})
	})
})

describe('describeUse', () => {
	it('names the saved agent an inline use ran in', () => {
		expect(describeUse('u/a/bot/__wm_agent_root')).toMatchObject({
			crumb: 'bot',
			title: 'Direct runs',
			subtitle: 'u/a/bot'
		})
		expect(describeUse('u/a/bot.chat/__wm_agent_root')).toMatchObject({
			crumb: 'bot',
			title: 'Chats'
		})
	})
})
