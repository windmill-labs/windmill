/** The `NewScript` fields `write_script` sets through `settings`. Mirrors `SCRIPT_SETTINGS_KEYS`
 * in `ai_session_tools/workspace.rs`, which validates them. */
export const SCRIPT_SETTINGS_KEYS = [
	'description',
	'kind',
	'tag',
	'labels',
	'envs',
	'timeout',
	'priority',
	'concurrent_limit',
	'concurrency_time_window_s',
	'concurrency_key',
	'on_concurrency_limit',
	'debounce_delay_s',
	'debounce_key',
	'debounce_args_to_accumulate',
	'max_total_debouncing_time',
	'max_total_debounces_amount',
	'cache_ttl',
	'cache_ignore_s3_path',
	'delete_after_secs',
	'dedicated_worker',
	'restart_unless_cancelled',
	'ws_error_handler_muted',
	'visible_to_runner_only'
] as const

/** The settings stored on a `Flow` beside its value, which `patch_flow_json` edits.
 * Mirrors `FLOW_WRAPPER_SETTINGS_KEYS` in `ai_session_tools/workspace.rs`. */
export const FLOW_WRAPPER_SETTINGS_KEYS = ['tag', 'labels'] as const
