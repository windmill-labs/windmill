<script lang="ts">
	import MenuLink from './MenuLink.svelte'
	import {
		superadmin,
		usedTriggerKinds,
		userStore,
		workspaceStore,
		isCriticalAlertsUIOpen,
		enterpriseLicense,
		devopsRole,
		roleCapabilities
	} from '$lib/stores'
	import { SIDEBAR_SHOW_SCHEDULES } from '$lib/consts'
	import { NAV_PAGES } from './navPages'
	import {
		BookOpen,
		ServerCog,
		Calendar,
		Eye,
		Logs,
		FolderCog,
		Github,
		HelpCircle,
		Newspaper,
		Route,
		Settings,
		UserCog,
		Plus,
		Unplug,
		AlertCircle,
		Database,
		MailIcon,
		Plug,
		Zap,
		KeyRound
	} from 'lucide-svelte'
	import { useLocalStorageValue } from '$lib/svelte5Utils.svelte'
	import UserMenu from './UserMenu.svelte'
	import DiscordIcon from '../icons/brands/Discord.svelte'
	import { twMerge } from 'tailwind-merge'
	import { page } from '$app/state'
	import { VariableService } from '$lib/gen'
	import SideBarNotification from './SideBarNotification.svelte'
	import KafkaIcon from '../icons/triggers/KafkaIcon.svelte'
	import NatsIcon from '../icons/triggers/NatsIcon.svelte'
	import MqttIcon from '../icons/triggers/MqttIcon.svelte'
	import AmqpIcon from '../icons/triggers/AmqpIcon.svelte'
	import AwsIcon from '../icons/triggers/AwsIcon.svelte'
	import {
		getAvailableNativeTriggerServices,
		getServiceConfig,
		getServiceIcon
	} from '../triggers/native/utils'
	import type { NativeServiceName } from '$lib/gen/types.gen'
	import { Menubar, Menu, MenuSingleItem, MenuItem } from '$lib/components/meltComponents'
	import MenuButton from './MenuButton.svelte'
	import SidebarSection, { flyoutRowClass } from './SidebarSection.svelte'
	import DropdownSubmenuItem from '$lib/components/DropdownSubmenuItem.svelte'
	import GoogleCloudIcon from '../icons/triggers/GoogleCloudIcon.svelte'
	import AzureIcon from '../icons/triggers/AzureIcon.svelte'
	import type { VisibilityKey } from '$lib/roleCapabilities'
	import { markChangelogsOpened, readRecentChangelogs } from './changelogs'

	const { recent: recentChangelogs, hasNew } = readRecentChangelogs()
	let hasNewChangelogs = $state(hasNew)
	let availableNativeServices = $state<
		Array<{ service: NativeServiceName; icon: any; config: any }>
	>([])

	async function loadAvailableNativeTriggers() {
		try {
			const services = await getAvailableNativeTriggerServices($workspaceStore!)
			const serviceData = await Promise.all(
				services.map(async (service) => ({
					service,
					icon: await getServiceIcon(service),
					config: getServiceConfig(service)
				}))
			)
			availableNativeServices = serviceData
		} catch (err) {
			console.error('Failed to load available native trigger services:', err)
			availableNativeServices = []
		}
	}

	$effect(() => {
		if ($workspaceStore) {
			loadAvailableNativeTriggers()
		}
	})

	const triggersCollapsed = useLocalStorageValue(
		'windmill_triggers_section_collapsed',
		false,
		'boolean'
	)

	function openChangelogs() {
		markChangelogsOpened()
		hasNewChangelogs = false
	}

	const thirdMenuLinks = [
		{
			label: 'Help',
			icon: HelpCircle,
			subItems: [
				{
					label: 'Docs',
					href: 'https://www.windmill.dev/docs/intro/',
					icon: BookOpen,
					external: true
				},
				{
					label: 'Feedbacks',
					href: 'https://discord.gg/V7PM2YHsPB',
					icon: DiscordIcon,
					external: true
				},
				{
					label: 'Issues',
					href: 'https://github.com/windmill-labs/windmill/issues/new',
					icon: Github,
					external: true
				},
				{
					label: 'Changelog',
					href: 'https://www.windmill.dev/changelog/',
					icon: Newspaper,
					external: true
				}
			]
		}
	]

	interface Props {
		numUnacknowledgedCriticalAlerts?: number
		isCollapsed?: boolean
		// Render the workspace-content nav (Home/Runs/Variables/… + triggers).
		showMain?: boolean
		// Render the bottom account group (User, Settings, Workers, Folders, Logs, Help).
		// Splitting these lets a host show content nav and account nav in separate rails.
		showSecondary?: boolean
		// Main-menu labels to omit here because the host renders them elsewhere
		// (e.g. the session-mode rail lifts Home/Runs up next to Favorites/Search).
		excludeMainLabels?: string[]
	}

	let {
		numUnacknowledgedCriticalAlerts = 0,
		isCollapsed = false,
		showMain = true,
		showSecondary = true,
		excludeMainLabels = []
	}: Props = $props()

	function computeAllNotificationsCount(menuItems: any[]) {
		let count = 0
		for (const menuItem of menuItems) {
			count += menuItem?.['notificationCount'] ?? 0
		}
		return count
	}

	function allows(key: VisibilityKey) {
		return $roleCapabilities.visibility[key]
	}

	const itemClass = twMerge(
		'text-secondary font-normal w-full block px-4 py-2 text-2xs data-[highlighted]:bg-surface-hover data-[highlighted]:text-primary'
	)
	// Labels, paths and icons come from the shared page table, so the nav and the page header's
	// breadcrumb always call a page the same thing. Everything else here is nav-only.
	const MAIN_MENU_EXTRAS: Record<string, { onclick?: () => void }> = {
		Home: {},
		Runs: {
			onclick: () => {
				setTimeout(() => {
					window.dispatchEvent(new Event('popstate'))
				}, 100)
			}
		},
		Variables: {},
		Resources: {},
		Assets: {}
	}
	let mainMenuLinks = $derived(
		NAV_PAGES.filter((p) => p.label in MAIN_MENU_EXTRAS)
			.map((p) => ({
				label: p.label,
				href: p.path === '/' ? `/` : `${p.path}`,
				icon: p.icon,
				disabled: p.visibilityKey ? !allows(p.visibilityKey) : false,
				...MAIN_MENU_EXTRAS[p.label]
			}))
			.filter((l) => !excludeMainLabels.includes(l.label))
	)
	// Jobs waiting on a vault the user is a member of: the link shows only while some do.
	let sealedRequestCount = $state(0)
	$effect(() => {
		const workspace = $workspaceStore
		if (!workspace) {
			sealedRequestCount = 0
			return
		}
		const poll = () =>
			document.visibilityState == 'visible' &&
			VariableService.listSealedRequests({ workspace })
				.then((r) => (sealedRequestCount = r.length))
				.catch((e) => {
					sealedRequestCount = 0
					// A build without `private` serves no sealed-secret route.
					if ((e as { status?: number })?.status == 404) clearInterval(timer)
				})
		const timer = setInterval(poll, 30_000)
		poll()
		return () => clearInterval(timer)
	})
	// Main-menu pages listed in a collapsible Data section of their own, as Triggers.
	const DATA_LABELS = ['Variables', 'Resources', 'Assets']
	let ungroupedMainLinks = $derived(mainMenuLinks.filter((l) => !DATA_LABELS.includes(l.label)))
	// A disabled MenuLink renders nothing, so its page leaves the section, and a section with no
	// page left leaves the nav.
	let dataLinks = $derived(
		mainMenuLinks.filter((l) => DATA_LABELS.includes(l.label) && !l.disabled)
	)
	const dataSectionCollapsed = useLocalStorageValue(
		'windmill_data_section_collapsed',
		false,
		'boolean'
	)
	let defaultExtraTriggerLinks = $derived([
		{
			label: 'HTTP',
			href: '/routes',
			icon: Route,
			disabled: !allows('triggers'),
			kind: 'http'
		},
		{
			label: 'WebSockets',
			href: '/websocket_triggers',
			icon: Unplug,
			disabled: !allows('triggers'),
			kind: 'ws'
		},
		{
			label: 'Postgres',
			href: '/postgres_triggers',
			icon: Database,
			disabled: !allows('triggers'),
			kind: 'postgres'
		},
		{
			label: 'Kafka' + ($enterpriseLicense ? '' : ' (EE)'),
			href: '/kafka_triggers',
			icon: KafkaIcon,
			disabled: !allows('triggers') || !$enterpriseLicense,
			kind: 'kafka'
		},
		{
			label: 'NATS' + ($enterpriseLicense ? '' : ' (EE)'),
			href: '/nats_triggers',
			icon: NatsIcon,
			disabled: !allows('triggers') || !$enterpriseLicense,
			kind: 'nats'
		},
		{
			label: 'SQS' + ($enterpriseLicense ? '' : ' (EE)'),
			href: '/sqs_triggers',
			icon: AwsIcon,
			disabled: !allows('triggers') || !$enterpriseLicense,
			kind: 'sqs'
		},
		{
			label: 'GCP Pub/Sub' + ($enterpriseLicense ? '' : ' (EE)'),
			href: '/gcp_triggers',
			icon: GoogleCloudIcon,
			disabled: !allows('triggers') || !$enterpriseLicense,
			kind: 'gcp'
		},
		{
			label: 'Azure Event Grid' + ($enterpriseLicense ? '' : ' (EE)'),
			href: '/azure_triggers',
			icon: AzureIcon,
			disabled: !allows('triggers') || !$enterpriseLicense,
			kind: 'azure'
		},
		{
			label: 'MQTT',
			href: '/mqtt_triggers',
			icon: MqttIcon,
			disabled: !allows('triggers'),
			kind: 'mqtt'
		},
		{
			label: 'AMQP',
			href: '/amqp_triggers',
			icon: AmqpIcon,
			disabled: !allows('triggers'),
			kind: 'amqp'
		},
		{
			label: 'Email',
			href: '/email_triggers',
			icon: MailIcon,
			disabled: !allows('triggers'),
			kind: 'email'
		}
	])

	let nativeTriggerLinks = $derived(
		availableNativeServices.map(({ service, icon, config }) => ({
			label: config?.serviceDisplayName || service,
			href: `/native_triggers/${service}`,
			icon: icon,
			disabled: !allows('triggers'),
			kind: service
		}))
	)

	let allTriggerLinks = $derived([...defaultExtraTriggerLinks, ...nativeTriggerLinks])

	let triggerMenuLinks = $derived([
		{
			label: 'MCP servers',
			href: '/mcp',
			icon: Plug,
			disabled: !allows('triggers')
		},
		{
			label: 'Schedules',
			href: '/schedules',
			icon: Calendar,
			disabled: !SIDEBAR_SHOW_SCHEDULES || !allows('schedules')
		},
		...allTriggerLinks.filter(
			(link) => $usedTriggerKinds.includes(link.kind) || page.url.pathname.includes(link.href)
		)
	])
	let extraTriggerLinks = $derived(
		allTriggerLinks.filter((link) => {
			return !page.url.pathname.includes(link.href) && !$usedTriggerKinds.includes(link.kind)
		})
	)
	let showAddTriggerMenu = $derived(extraTriggerLinks.length > 0 && allows('triggers'))
	let showTriggersGroup = $derived(
		showAddTriggerMenu || triggerMenuLinks.some((link) => !link.disabled)
	)
	let secondaryMenuLinks = $derived([
		// {
		// 	label: 'Workspace',
		// 	href: '/workspace_settings',
		// 	icon: Cog,
		// 	disabled: !$userStore?.is_admin && !$userStore?.is_super_admin
		// },
		{
			label: 'Settings',
			icon: Settings,
			subItems: [
				{
					label: 'Account',
					href: '#user-settings',
					icon: UserCog,
					faIcon: undefined
				},
				{
					label: 'Workspace',
					href: '/workspace_settings',
					icon: FolderCog,
					faIcon: undefined
				},
				...($superadmin
					? [
							{
								label: 'Instance',
								href: '#superadmin-settings',
								icon: ServerCog,
								faIcon: undefined
							}
						]
					: [])
			],
			disabled: !$roleCapabilities.code
		},
		{
			label: 'Workers',
			href: '/workers',
			icon: ServerCog,
			disabled: !allows('workers')
		},
		$devopsRole || $userStore?.is_admin
			? {
					label: 'Logs',
					icon: Logs,
					subItems: [
						{
							label: 'Audit logs',
							href: '/audit_logs',
							icon: Eye
						},
						...($devopsRole
							? [
									{
										label: 'Service logs',
										href: '/service_logs',
										icon: Logs
									}
								]
							: []),
						...($enterpriseLicense
							? [
									{
										label: 'Critical alerts',
										action: () => {
											isCriticalAlertsUIOpen.set(true)
										},
										icon: AlertCircle,
										notificationCount: numUnacknowledgedCriticalAlerts
									}
								]
							: [])
					]
				}
			: {
					label: 'Audit logs',
					href: '/audit_logs',
					icon: Eye,
					disabled: !allows('audit_logs')
				}
	])
</script>

<!-- Each section opens 10px under the one before, the gap the layout's scroll area puts between
     this nav and the sections after it. The rail spaces them the same, so a row keeps its place
     in every mode. -->
<nav class="flex flex-col overflow-x-hidden scrollbar-hidden px-2 gap-2">
	<div class={twMerge('flex flex-col')}>
		{#if showMain}
			<div class="space-y-0.5">
				{#each ungroupedMainLinks as menuLink (menuLink.href ?? menuLink.label)}
					<MenuLink class="!text-xs" {...menuLink} {isCollapsed} />
				{/each}
			</div>
		{/if}
		{#if showMain}
			{#if dataLinks.length > 0 || sealedRequestCount > 0}
				<!-- 8px: the layout's 2px gap above this nav makes it 10 under Runs. -->
				<div class="mt-2">
					<SidebarSection
						title="Data"
						icon={Database}
						folded={dataSectionCollapsed.val}
						onToggle={() => (dataSectionCollapsed.val = !dataSectionCollapsed.val)}
						{isCollapsed}
					>
						{#snippet children(inPopover, menu)}
							<div class="flex flex-col gap-0.5">
								{#each dataLinks as menuLink (menuLink.href)}
									<MenuLink
										class="!text-xs"
										{...menuLink}
										isCollapsed={isCollapsed && !inPopover}
										item={menu?.item}
									/>
								{/each}
								{#if sealedRequestCount > 0}
									<MenuLink
										class="!text-xs"
										label="Secret requests ({sealedRequestCount})"
										href="/sealed_requests"
										icon={KeyRound}
										isCollapsed={isCollapsed && !inPopover}
										item={menu?.item}
									/>
								{/if}
							</div>
						{/snippet}
					</SidebarSection>
				</div>
			{/if}
		{/if}
		{#if showMain && showTriggersGroup}
			{#snippet addTriggerMenu(createMenu: any, rail: boolean)}
				<Menu
					{createMenu}
					usePointerDownOutside
					placement={rail ? 'right-start' : 'bottom-start'}
					class="h-[30px]"
				>
					{#snippet triggr({ trigger })}
						<MenuButton
							icon={Plus}
							label="New trigger"
							isCollapsed={rail}
							buttonClass="data-[highlighted]:bg-surface-hover"
							{trigger}
						/>
					{/snippet}
					{#snippet children({ item })}
						{#each extraTriggerLinks as subItem (subItem.href ?? subItem.label)}
							<MenuItem
								href={subItem.disabled ? '' : subItem.href}
								class={twMerge(itemClass, subItem.disabled ? 'pointer-events-none opacity-50' : '')}
								{item}
								disabled={subItem.disabled}
							>
								<div class="flex flex-row items-center gap-2">
									{#if subItem.icon}
										<subItem.icon size={16} />
									{/if}
									{subItem.label}
								</div>
							</MenuItem>
						{/each}
					{/snippet}
				</Menu>
			{/snippet}
			<div class="mt-2.5">
				<SidebarSection
					title="Triggers"
					icon={Zap}
					folded={triggersCollapsed.val}
					onToggle={() => (triggersCollapsed.val = !triggersCollapsed.val)}
					{isCollapsed}
				>
					{#snippet children(inPopover, menu)}
						<div class="flex flex-col gap-0.5">
							{#if showAddTriggerMenu}
								{#if menu}
									<DropdownSubmenuItem
										item={{
											displayName: 'New trigger',
											icon: Plus,
											submenuItems: extraTriggerLinks.map((l) => ({
												displayName: l.label,
												icon: l.icon,
												href: l.disabled ? undefined : l.href,
												disabled: l.disabled
											}))
										}}
										builders={menu.builders}
										meltItem={menu.item}
										class={flyoutRowClass}
									/>
								{:else}
									<Menubar class="w-full">
										{#snippet children({ createMenu })}
											{@render addTriggerMenu(createMenu, isCollapsed)}
										{/snippet}
									</Menubar>
								{/if}
							{/if}
							{#each triggerMenuLinks as menuLink (menuLink.href ?? menuLink.label)}
								<MenuLink
									class="!text-xs"
									{...menuLink}
									isCollapsed={isCollapsed && !inPopover}
									item={menu?.item}
								/>
							{/each}
						</div>
					{/snippet}
				</SidebarSection>
			</div>
		{/if}
		{#if showSecondary}
			<div class="flex flex-col gap-2 mt-auto pt-4">
				<!-- Single Menubar so melt-ui's hover-to-switch spans the whole bottom
			     group (Settings/Workers/Folders/Logs AND Help). With Help in its own
			     Menubar the menus stack instead of switching (WIN-1993). Each group
			     keeps its own flex container for spacing. -->
				<Menubar class="flex flex-col gap-2">
					{#snippet children({ createMenu })}
						<div class="flex flex-col gap-1">
							<UserMenu {isCollapsed} {createMenu} />

							{#each secondaryMenuLinks as menuLink (menuLink.href ?? menuLink.label)}
								{#if menuLink.subItems}
									{@const notificationsCount = computeAllNotificationsCount(menuLink.subItems)}
									<Menu {createMenu} usePointerDownOutside>
										{#snippet triggr({ trigger })}
											<MenuButton
												class="!text-2xs"
												{...menuLink}
												{isCollapsed}
												{notificationsCount}
												showChevron
												{trigger}
											/>
										{/snippet}

										{#snippet children({ item })}
											{#each menuLink.subItems as subItem (subItem.href ?? subItem.label)}
												<MenuItem
													class={itemClass}
													href={subItem.href}
													{item}
													onClick={() => {
														subItem?.['action']?.()
													}}
												>
													<div class="flex flex-row items-center gap-2">
														{#if subItem.icon}
															<subItem.icon size={16} />
														{/if}
														{subItem.label}
														{#if subItem?.['notificationCount']}
															<div class="ml-auto">
																<SideBarNotification
																	notificationCount={subItem['notificationCount']}
																/>
															</div>
														{/if}
													</div>
												</MenuItem>
											{/each}
										{/snippet}
									</Menu>
								{:else}
									<MenuSingleItem>
										{#snippet children({})}
											<MenuLink class="!text-2xs" {...menuLink} {isCollapsed} />
										{/snippet}
									</MenuSingleItem>
								{/if}
							{/each}
						</div>

						<div class="flex flex-col gap-1">
							{#each thirdMenuLinks as menuLink (menuLink)}
								{#if menuLink.subItems}
									<Menu {createMenu} usePointerDownOutside>
										{#snippet triggr({ trigger })}
											<button
												class="relative w-full"
												onclick={() => {
													if (menuLink.label === 'Help') {
														openChangelogs()
													}
												}}
											>
												<MenuButton
													class="!text-2xs"
													{...menuLink}
													{isCollapsed}
													showChevron
													{trigger}
												/>
												{#if menuLink.label === 'Help' && hasNewChangelogs}
													<span
														class={twMerge(
															'flex h-2 w-2 absolute',
															isCollapsed ? 'top-1 right-1' : 'right-2 top-1/2 -translate-y-1/2'
														)}
													>
														<span
															class="animate-ping absolute inline-flex h-full w-full rounded-full bg-frost-400 opacity-75"
														></span>
														<span class="relative inline-flex rounded-full h-2 w-2 bg-frost-500"
														></span>
													</span>
												{/if}
											</button>
										{/snippet}
										{#snippet children({ item })}
											{#each menuLink.subItems as subItem (subItem.href ?? subItem.label)}
												<MenuItem
													href={subItem.href}
													class={itemClass}
													target={subItem.external !== false ? '_blank' : undefined}
													{item}
												>
													<div class="flex flex-row items-center gap-2">
														{#if subItem.icon}
															<subItem.icon size={16} />
														{/if}

														{subItem.label}
													</div>
												</MenuItem>
											{/each}
											{#if recentChangelogs.length > 0}
												<div class="w-full h-1 border-t"></div>
												<span class="text-xs px-4 font-bold"> Latest changelogs </span>
												{#each recentChangelogs as changelog}
													<MenuItem href={changelog.href} class={itemClass} target="_blank" {item}>
														<div class="flex flex-row items-center gap-2">
															{changelog.label}
														</div>
													</MenuItem>
												{/each}
											{/if}
										{/snippet}
									</Menu>
								{/if}
							{/each}
						</div>
					{/snippet}
				</Menubar>
			</div>
		{/if}
	</div></nav
>
