export const apiTokenApps: Record<
	string,
	{ img?: string; instructions: string[]; linkedSecret?: string }
> = {
	airtable: {
		img: '/airtable_connect.png',
		instructions: [
			'Go to <a href="https://airtable.com/create/tokens" target="_blank" rel=”noopener noreferrer”>https://airtable.com/create/tokens</a>',
			'Click on "Create new token"',
			'Set a name, specify the scopes or the access level and click on "Create token"',
			'Copy the token'
		]
	},
	discord_webhook: {
		img: '/discord_webhook.png',
		instructions: ['Click on Server Settings', 'Click on Integration', 'Find "Webhooks"'],
		linkedSecret: 'webhook_url'
	},
	toggl: {
		img: '/toggl_connect.png',
		instructions: [
			'Go to <a href="https://track.toggl.com/profile" target="_blank" rel=”noopener noreferrer”>https://track.toggl.com/profile</a>',
			'Find "API Token"'
		]
	},
	mailchimp: {
		img: '/mailchimp_connect.png',
		instructions: [
			'Go to <a href="https://admin.mailchimp.com/account/api" target="_blank" rel=”noopener noreferrer”>https://admin.mailchimp.com/account/api</a>',
			'Find "Your API Keys"'
		]
	},
	sendgrid: {
		img: '/sendgrid_connect.png',
		instructions: [
			'Go to <a href="https://app.sendgrid.com/settings/api_keys" target="_blank" rel=”noopener noreferrer”>https://app.sendgrid.com/settings/api_keys</a>',
			'Create an API key',
			'Copy your key'
		]
	},
	supabase: {
		img: '/supabase_connect.png',
		instructions: ['Go to the API Settings of your app to find the project URL and key']
	},

	square: {
		img: '/square_connect.gif',
		instructions: [
			'Go to <a href="https://developer.squareup.com/apps" target="_blank" rel=”noopener noreferrer”>https://developer.squareup.com/apps</a>',
			'In the left pane, choose Credentials',
			'At the top of the page, choose Production mode for a production access token or Sandbox mode for a Sandbox access token.'
		]
	}
}

const SECRET_NAME = /secret|password|passphrase|token|private_?key|api_?key/i
// A bare `key` is the credential of a type that has nothing else (`azure_blob`, `supabase`),
// and the public half of one that does (`trello`'s `key` beside its `token`, `s3`'s `accessKey`).
const WEAK_SECRET_NAME = /key|pass/i
// Identifiers and public halves of a credential: `private_key_id`, `tokenId`, `public_key`,
// `token_uri`, `api_key_header` name a secret's neighbour, not the secret. `Id` is matched
// case-sensitively so `paid` or `valid` stay secrets.
const NOT_SECRET_NAME = /public|header|type|endpoint|ur[il]$/i
const ID_SUFFIX = /(_id|Id|ID)$/

/** Fields stored in a secret variable unless the user turns them off. Most hub types do not set
 * `password: true`, so a name that reads as a credential counts too; a flagged field always does,
 * whatever its name. Every string field can still be toggled by hand. */
export function defaultSecretFields(
	resourceType: string,
	props: Record<string, { type?: string; password?: boolean } | undefined>
): string[] {
	// A type with one known credential keeps it alone, so its secret stays the same-path variable
	// that is deleted and renamed with the resource.
	const forced = resourceType == 'git_repository' ? 'url' : apiTokenApps[resourceType]?.linkedSecret
	if (forced && props[forced]?.type == 'string') return [forced]
	const fields = Object.entries(props).filter(([, p]) => p?.type == 'string')
	const named = (re: RegExp) =>
		fields
			.filter(([k]) => re.test(k) && !NOT_SECRET_NAME.test(k) && !ID_SUFFIX.test(k))
			.map(([k]) => k)
	const strong = fields
		.filter(([, p]) => p?.password)
		.map(([k]) => k)
		.concat(named(SECRET_NAME))
	return [...new Set(strong.length ? strong : named(WEAK_SECRET_NAME))]
}
