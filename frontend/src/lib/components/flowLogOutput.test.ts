import { describe, expect, it } from 'vitest'
import { flowLogOutput, stepLogOutput } from './flowLogOutput'

const header =
	'job=01a284f7-4ae1-f329-a18a-3d4f938479ae tag=bun worker=wk-1 hostname=host isolation=none\n\n'

describe('flow log output', () => {
	it('folds worker setup without altering the script’s whitespace, colors or log-like messages', () => {
		const setup =
			'--- BUN INSTALL ---\n\nempty dependencies, skipping install\n\n--- BUN CODE EXECUTION ---\n\n'
		const output = '  \x1b[31mfailed\x1b[0m\n--- BUN CODE EXECUTION ---\n'
		expect(stepLogOutput(header + setup + output)).toBe(output)
		expect(
			stepLogOutput(
				header + 'loaded from local cache: /tmp/file\n\n--- BUN BUNDLE SNAPSHOT EXECUTION ---\n'
			)
		).toBe('')
	})

	it('keeps diagnostics ahead of an execution banner and preserves storage markers', () => {
		const warning = 'warning: failed to load cache\n--- BUN CODE EXECUTION ---\n'
		expect(stepLogOutput(header + warning)).toBe(warning)
		expect(stepLogOutput('[windmill] logs stored externally\n')).toBe(
			'[windmill] logs stored externally\n'
		)
	})

	it('suppresses only a standalone flow completion message', () => {
		expect(flowLogOutput('Flow job completed with error\n')).toBe('')
		const message = 'Flow job completed with error, and error handler was triggered.\n'
		expect(flowLogOutput(message)).toBe(message)
	})
})
