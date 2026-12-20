import { getLocalSetting, storeLocalSetting } from '$lib/utils'

export type ExpressionView = 'guided' | 'javascript'

const KEY = 'flowExpressionView'

// A per-browser display preference: it decides whether a flow field that a guided view can
// show starts in that view or in its code. It never touches the flow itself.
let view = $state<ExpressionView>(getLocalSetting(KEY) === 'javascript' ? 'javascript' : 'guided')

export const expressionView = {
	get val(): ExpressionView {
		return view
	},
	set val(next: ExpressionView) {
		view = next
		try {
			storeLocalSetting(KEY, next === 'guided' ? undefined : next)
		} catch {}
	}
}
