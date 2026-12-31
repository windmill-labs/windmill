import { get } from 'svelte/store'
import { UserService } from '$lib/gen'
import { globalEmailInvite, superadmin } from '$lib/stores'
import { sendUserToast } from '$lib/toast'
import { isCloudHosted } from '$lib/cloud'
import { goto } from '$lib/navigation'

/**
 * The one toast for adding or inviting an email to the workspace. When the email has no instance
 * account the person cannot log in yet, and only a superadmin can create that account, so the
 * toast says so instead of reporting success.
 */
export async function toastMemberAdded(email: string, verb: 'Added' | 'Invited'): Promise<void> {
	const hasAccount = isCloudHosted() || (await UserService.existsEmail({ email }).catch(() => true))
	if (hasAccount) {
		sendUserToast(`${verb} ${email}`)
		return
	}
	// The toast hides anything past 160 characters behind "Show more". The longer message below is
	// 115 characters plus the email, so it shows in full for an email of up to 45 characters.
	const cannotLogIn = `${verb} ${email}. They can't log in until`
	if (get(superadmin)) {
		sendUserToast(
			`${cannotLogIn} you create their account in Instance settings > Users, or they use SSO.`,
			'warning',
			[
				{
					label: 'Add user to the instance',
					callback: () => {
						globalEmailInvite.set(email)
						goto('#superadmin-settings')
					}
				}
			],
			undefined,
			15000
		)
	} else {
		sendUserToast(
			`${cannotLogIn} a superadmin creates their account in Instance settings > Users, or they use SSO.`,
			'warning',
			[],
			undefined,
			15000
		)
	}
}
