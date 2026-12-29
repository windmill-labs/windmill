import { deepEqual } from 'fast-equals'

/** What an edit can change without deciding what the schedule runs, or with what input. */
const TIMING_AND_DESCRIPTION = [
	'schedule',
	'timezone',
	'cron_version',
	'paused_until',
	'no_flow_overlap',
	'summary',
	'description',
	'labels',
	// Neither is part of a save's effect on the run: the path never changes on an edit, and the
	// rest is set by its own routes.
	'path',
	'enabled',
	'extra_perms',
	'permissioned_as',
	'preserve_permissioned_as'
]

/** Whether saving `cfg` over `deployed` leaves the schedule running as it does for an editor who
 * may not choose its run-as identity. Mirrors `runs_the_same` in
 * `backend/windmill-api-schedule/src/lib.rs`. */
export function keepsRunAs(
	cfg: Record<string, any>,
	deployed: Record<string, any> | undefined
): boolean {
	if (!deployed) return false
	const fields = new Set([...Object.keys(cfg), ...Object.keys(deployed)])
	return [...fields]
		.filter((f) => !TIMING_AND_DESCRIPTION.includes(f))
		.every((f) => deepEqual(cfg[f], deployed[f]))
}
