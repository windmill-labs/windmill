export const SLACK_SOCKET_MODE_LABEL = 'Slack cannot reach this instance (Socket Mode)'
export const SLACK_SOCKET_MODE_TOOLTIP =
	'Windmill opens the connection to Slack instead of receiving requests from it, so the instance needs no public URL. The Slack app must have Socket Mode on, and the signing secret is still needed. Switching this off removes the app-level token.'

/** Requested on top of the usual ones when a workspace connects with AI agents enabled. */
export const SLACK_AGENT_SCOPES = ['users:read', 'users:read.email', 'channels:read']

/**
 * The Slack app manifest Windmill expects, for `baseUrl` (the instance's URL). It declares the
 * agent scopes too: an app may declare more than a connection asks for, never fewer.
 *
 * With `socketMode`, Slack delivers over the connection Windmill opens with the app-level token,
 * so the manifest names no request URL and `baseUrl` need not be reachable from Slack. The OAuth
 * redirect URLs stay: the admin's browser follows them, not Slack.
 */
export function slackAppManifest(baseUrl: string, socketMode = false): string {
	const requestUrl = (indent: string, key: string, path: string) =>
		socketMode ? '' : `\n${indent}${key}: ${baseUrl}${path}`
	return `display_information:
  name: Windmill
  description: Run Windmill scripts, flows and AI agents from Slack
  background_color: '#3b82f6'
features:
  app_home:
    home_tab_enabled: true
    messages_tab_enabled: true
    messages_tab_read_only_enabled: false
  bot_user:
    display_name: Windmill
    always_online: true
  slash_commands:
    - command: /windmill${requestUrl('      ', 'url', '/api/oauth/slack_command')}
      description: Trigger the script set in your workspace settings for Slack
      usage_hint: the text that will be passed to the script
      should_escape: false
oauth_config:
  redirect_urls:
    - ${baseUrl}/oauth/callback_slack
    - ${baseUrl}/oauth/callback_slack/instance
  scopes:
    bot:
      - chat:write
      - chat:write.public
      - channels:join
      - files:write
      - commands
      - app_mentions:read
      - im:history
      - im:read
${SLACK_AGENT_SCOPES.map((s) => `      - ${s}`).join('\n')}
      - groups:read
settings:
  event_subscriptions:${requestUrl('    ', 'request_url', '/api/oauth/slack_events')}
    bot_events:
      - app_mention
      - message.im
  interactivity:
    is_enabled: true${requestUrl('    ', 'request_url', '/api/slack')}
  org_deploy_enabled: false
  socket_mode_enabled: ${socketMode}
  token_rotation_enabled: false
`
}
