import {
	Boxes,
	Calendar,
	DollarSign,
	Eye,
	FolderOpen,
	Home,
	HardHat,
	KeyRound,
	Play,
	Plug,
	Pyramid,
	Unplug,
	Users
} from 'lucide-svelte'
import type { VisibilityKey } from '$lib/roleCapabilities'

/**
 * The names the page header's breadcrumb gives the workspace's own pages, and the rows the
 * sidebar's main group is built from.
 *
 * Every entry names a page for the breadcrumb, and its `icon` goes there too. Only the entries
 * `SidebarContent`'s `MAIN_MENU_EXTRAS` also lists become sidebar links from here — Schedules,
 * HTTP routes, MCP servers, Workers and Audit logs are grouped differently there and carry their own row,
 * so for those five the `visibilityKey` below goes unread. Keep the labels in step with those rows
 * by hand.
 */
export type NavPage = {
	label: string
	/** Path under `base`, matched against the current route by longest prefix. */
	path: string
	icon: any
	/** The role visibility flag that shows the page, when the page has one. */
	visibilityKey?: VisibilityKey
}

export const NAV_PAGES: NavPage[] = [
	{ label: 'Home', path: '/', icon: Home },
	{ label: 'Runs', path: '/runs', icon: Play, visibilityKey: 'runs' },
	{ label: 'Variables', path: '/variables', icon: DollarSign, visibilityKey: 'variables' },
	{ label: 'Resources', path: '/resources', icon: Boxes, visibilityKey: 'resources' },
	{ label: 'Assets', path: '/assets', icon: Pyramid, visibilityKey: 'assets' },
	{ label: 'Secret requests', path: '/sealed_requests', icon: KeyRound },
	{ label: 'Folders', path: '/folders', icon: FolderOpen, visibilityKey: 'folders' },
	{ label: 'Groups', path: '/groups', icon: Users, visibilityKey: 'groups' },
	{ label: 'Schedules', path: '/schedules', icon: Calendar, visibilityKey: 'schedules' },
	// "Triggers" is the group the sidebar files this under, not the page: the row there reads HTTP.
	{ label: 'HTTP routes', path: '/routes', icon: Unplug, visibilityKey: 'triggers' },
	{
		label: 'Integration triggers',
		path: '/native_triggers',
		icon: undefined,
		visibilityKey: 'triggers'
	},
	{ label: 'MCP servers', path: '/mcp', icon: Plug, visibilityKey: 'triggers' },
	{ label: 'Workers', path: '/workers', icon: HardHat, visibilityKey: 'workers' },
	{ label: 'Audit logs', path: '/audit_logs', icon: Eye, visibilityKey: 'audit_logs' }
]

/**
 * The page a route belongs to. Longest match wins, so `/runs/f/demo/x` is still Runs, and a route
 * the table does not name falls back to its first segment (`/service_logs` → "Service logs").
 */
export function navPageFor(path: string): NavPage | undefined {
	const match = NAV_PAGES.filter(
		(p) => p.path === path || (p.path !== '/' && path.startsWith(p.path + '/'))
	).sort((a, b) => b.path.length - a.path.length)[0]
	if (match) return match
	const first = path.split('/').filter(Boolean)[0]
	if (!first) return undefined
	const label = first.replace(/_/g, ' ')
	return {
		label: label.charAt(0).toUpperCase() + label.slice(1),
		path: `/${first}`,
		icon: undefined
	}
}
