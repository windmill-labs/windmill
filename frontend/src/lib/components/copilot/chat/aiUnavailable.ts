import type { CopilotInfo } from '$lib/aiStore'

/** Why a chat on a workspace with this AI config cannot be used, as Markdown; empty when it can,
 * or when something else already says why. `info` is undefined while it loads and once that
 * failed. */
export function aiUnavailableMessage(
	info: CopilotInfo | undefined,
	{ failed, userDisabled, isAdmin }: { failed: boolean; userDisabled: boolean; isAdmin: boolean }
): string {
	if (!info) {
		return failed ? "Couldn't load this workspace's AI settings. Reload the page to try again." : ''
	}
	// A spent free grant is not an unconfigured workspace: AIChatDisplay already shows an
	// in-thread banner naming the real cause and linking to the key settings, so the generic
	// "enable Windmill AI" line would both duplicate it and misstate why the chat is off.
	if (info.enabled || info.freeTier?.exhausted) return ''
	if (info.workspaceDisabled) return 'Windmill AI is hidden in this workspace'
	if (userDisabled) return 'Windmill AI is disabled in your account settings'
	return isAdmin
		? 'Enable Windmill AI in your [workspace settings](/workspace_settings?tab=ai) to use this chat, or hide AI sessions there'
		: 'Ask an admin to enable Windmill AI in this workspace to use this chat'
}
