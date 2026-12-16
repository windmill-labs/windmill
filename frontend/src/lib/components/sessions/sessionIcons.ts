import {
	Bot,
	Bug,
	Calendar,
	ChartLine,
	Cloud,
	Code,
	Database,
	FileText,
	Flag,
	FlaskConical,
	Heart,
	Lightbulb,
	Lock,
	Mail,
	MessageSquare,
	Rocket,
	Search,
	Settings,
	ShieldCheck,
	Sparkles,
	Star,
	Users,
	Wrench,
	Zap
} from 'lucide-svelte'

// The icons a session row can carry. Keys are stored on the session and in its backup, so a key
// stays even if its glyph changes; removing one leaves the sessions that used it with no icon.
export const SESSION_ICONS = {
	star: { icon: Star, label: 'Star' },
	flag: { icon: Flag, label: 'Flag' },
	heart: { icon: Heart, label: 'Heart' },
	rocket: { icon: Rocket, label: 'Rocket' },
	zap: { icon: Zap, label: 'Bolt' },
	sparkles: { icon: Sparkles, label: 'Sparkles' },
	lightbulb: { icon: Lightbulb, label: 'Idea' },
	bug: { icon: Bug, label: 'Bug' },
	wrench: { icon: Wrench, label: 'Wrench' },
	settings: { icon: Settings, label: 'Settings' },
	code: { icon: Code, label: 'Code' },
	database: { icon: Database, label: 'Database' },
	cloud: { icon: Cloud, label: 'Cloud' },
	chart: { icon: ChartLine, label: 'Chart' },
	flask: { icon: FlaskConical, label: 'Experiment' },
	search: { icon: Search, label: 'Search' },
	file: { icon: FileText, label: 'Document' },
	mail: { icon: Mail, label: 'Mail' },
	message: { icon: MessageSquare, label: 'Message' },
	calendar: { icon: Calendar, label: 'Calendar' },
	users: { icon: Users, label: 'People' },
	bot: { icon: Bot, label: 'Bot' },
	lock: { icon: Lock, label: 'Lock' },
	shield: { icon: ShieldCheck, label: 'Shield' }
} as const

export type SessionIconKey = keyof typeof SESSION_ICONS

export function sessionIconOf(key: string | undefined) {
	return key && Object.hasOwn(SESSION_ICONS, key) ? SESSION_ICONS[key as SessionIconKey] : undefined
}
