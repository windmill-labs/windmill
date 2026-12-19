import { isWorkspaceItemPath, itemRoute } from './itemPath'
import { sendUserToast } from './toast'

/** The page a workspace's default app opens at, or undefined (with a toast) when the stored path
 * is not an app path. The setting is stored by a workspace admin and opened by every member who
 * cannot write code, so it is checked here as well as when saved. */
export function defaultAppRoute(defaultApp: {
	default_app_path?: string
	default_app_raw?: boolean
}): string | undefined {
	const path = defaultApp.default_app_path
	if (!path) return undefined
	if (!isWorkspaceItemPath(path)) {
		sendUserToast(`The workspace default app '${path}' is not an app path and was not opened`, true)
		return undefined
	}
	return itemRoute(defaultApp.default_app_raw ? '/apps_raw/get' : '/apps/get', path)
}
