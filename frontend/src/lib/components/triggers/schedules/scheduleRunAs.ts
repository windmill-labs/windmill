import { deepEqual } from 'fast-equals'

type Fields = Record<string, any>

/** Unset, as the server reads it. */
function set(v: unknown): unknown {
	const empty =
		v === null ||
		v === false ||
		v === '' ||
		(typeof v === 'object' && !Array.isArray(v) && Object.keys(v).length === 0)
	return empty ? undefined : v
}

/** Whether saving `cfg` over `stored`, the schedule as the server returned it, leaves it running as
 * it does for an editor who may not choose its run-as identity: only its timing or description
 * changed. Mirrors `runs_the_same` in `backend/windmill-api-schedule/src/lib.rs`: change both.
 * The server also hands over a schedule whose author's runs are refused, which is not known here. */
export function keepsRunAs(cfg: Fields, stored: Fields | undefined): boolean {
	if (!stored) return false
	const same = (f: string) => deepEqual(set(cfg[f]), set(stored[f]))
	const sameTimes = (f: string) => (cfg[f] ?? 1) === (stored[f] ?? 1)
	return (
		[
			'script_path',
			'is_flow',
			'args',
			'ws_error_handler_muted',
			'retry',
			'tag',
			'dynamic_skip',
			'on_failure',
			'on_recovery',
			'on_success'
		].every(same) &&
		(!stored.on_failure ||
			(sameTimes('on_failure_times') &&
				same('on_failure_exact') &&
				same('on_failure_extra_args'))) &&
		(!stored.on_recovery || (sameTimes('on_recovery_times') && same('on_recovery_extra_args'))) &&
		(!stored.on_success || same('on_success_extra_args'))
	)
}
