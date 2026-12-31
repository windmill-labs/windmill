import { getContext, setContext } from 'svelte'

// A low-code app open in an editor before the viewer chose to run it (AppRenderTrustGate):
// the editor shows the app's structure and code, but nothing of it runs. While `held`, no
// component mounts (each draws a placeholder), so neither their runnables, expressions and
// custom code nor the libraries that compile their settings (Vega, ag-grid formatters) run,
// and background runnables stay unmounted. Expressions and runs wait on `released` as well,
// for any caller outside a component.
const APP_RUN_HOLD_CONTEXT_KEY = 'appRunHold'

export type AppRunHold = {
	readonly held: boolean
	readonly released: Promise<void>
}

export function setAppRunHold(hold: AppRunHold) {
	setContext(APP_RUN_HOLD_CONTEXT_KEY, hold)
}

/** Call during init. */
export function getAppRunHold(): AppRunHold | undefined {
	return getContext<AppRunHold | undefined>(APP_RUN_HOLD_CONTEXT_KEY)
}

export async function waitForAppRun(hold: AppRunHold | undefined): Promise<void> {
	if (hold?.held) await hold.released
}
