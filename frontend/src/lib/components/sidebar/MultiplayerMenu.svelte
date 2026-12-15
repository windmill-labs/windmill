<script lang="ts">
	import { run } from 'svelte/legacy'
	import { onDestroy } from 'svelte'

	import { enterpriseLicense, userStore, workspaceStore, awarenessStore } from '$lib/stores'

	import * as Y from 'yjs'
	import type { Awareness } from 'y-protocols/awareness'
	import { page } from '$app/stores'
	import { slide } from 'svelte/transition'
	import { MultiplayerConnection } from '$lib/multiplayerConnection'
	import { userColorClass, userInitials } from '../userInitials'

	let awareness: Awareness | undefined = $state(undefined)
	let connection: MultiplayerConnection | undefined = undefined

	let connected = $state(false)

	function updateLocalState() {
		if (!awareness || !$userStore?.username) return
		awareness.setLocalState({
			name: $userStore.username,
			url: $page.url.pathname
		})
	}
	// Bumped on every disconnect, so a connection that finishes opening after the
	// workspace changed or the menu unmounted is dropped instead of reconnecting forever.
	let connectGeneration = 0
	function disconnectWorkspace() {
		connectGeneration++
		if (connection) {
			connection.destroy()
			connection = undefined
		}
		connected = false
		awareness = undefined
	}
	async function connectWorkspace(workspace: string) {
		disconnectWorkspace()
		const generation = connectGeneration

		let opened: MultiplayerConnection
		try {
			opened = await MultiplayerConnection.open(workspace, workspace, new Y.Doc())
		} catch (e) {
			console.error('Failed to sign multiplayer request:', e)
			return
		}
		if (generation !== connectGeneration) {
			opened.destroy()
			return
		}
		connection = opened
		opened.provider.on('sync', (isSynced: boolean) => {
			connected = true
		})

		awareness = opened.provider.awareness

		updateLocalState()

		function setPeers() {
			if (!awareness) return
			const states = Array.from(awareness.getStates().values()).filter((x) => x.name)
			const peerMap: Record<string, string> = {}
			for (const state of states) {
				if (state.name === $userStore?.username) {
					// For current user, always use this tab's URL to avoid multi-tab flickering
					peerMap[state.name] = $page.url.pathname
				} else if (!Object.prototype.hasOwnProperty.call(peerMap, state.name)) {
					// For other users, keep first seen URL per username (stable dedup)
					peerMap[state.name] = state.url
				}
			}
			$awarenessStore = peerMap
		}

		setPeers()
		// You can observe when a user updates their awareness information
		awareness?.on('change', (changes) => {
			setPeers()
		})
	}
	run(() => {
		updateLocalState()
	})
	run(() => {
		$enterpriseLicense && $workspaceStore && connectWorkspace($workspaceStore)
	})

	onDestroy(() => {
		disconnectWorkspace()
	})

	let peers = $derived(
		Object.entries($awarenessStore ?? {}).filter(
			([user]) => user && user !== 'undefined' && user !== 'null'
		)
	)

	function showActivity(url: string) {
		if (url.startsWith('/scripts/add')) {
			return 'Creating a script'
		} else if (url.startsWith('/scripts/edit')) {
			return 'Editing a script'
		} else if (url.startsWith('/scripts/get')) {
			return 'Viewing a script'
		} else if (url.startsWith('/flows/add')) {
			return 'Creating a flow'
		} else if (url.startsWith('/flows/edit')) {
			return 'Editing a flow'
		} else if (url.startsWith('/flows/get')) {
			return 'Viewing a flow'
		} else if (url.startsWith('/apps/add')) {
			return 'Creating an app'
		} else if (url.startsWith('/apps/edit')) {
			return 'Editing an app'
		} else if (url.startsWith('/runs')) {
			return 'Exploring runs'
		} else if (url.startsWith('/variables')) {
			return 'Exploring variables'
		} else if (url.startsWith('/resources')) {
			return 'Exploring runs'
		} else if (url == '/') {
			return 'On the home page'
		} else {
			return ''
		}
	}
</script>

{#if connected}
	<div class="divide-gray-100 border-t" role="none">
		<div class="px-2 text-xs text-secondary font-normal mt-1">Live activity</div>
		<div class="py-1 flex flex-col gap-y-1 max-h-48 overflow-auto" transition:slide>
			{#each peers as [user, url] (user)}
				<div class="inline-flex gap-2 px-2 items-center">
					<span
						class="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-full text-[9px] font-semibold text-white {userColorClass(
							user
						)}"
						title={user}
					>
						{userInitials(user)}
					</span>
					<div class="flex flex-col">
						<span class="text-xs text-primary truncate">{user}</span>
						<span class="text-2xs text-secondary truncate">{showActivity(url ?? '')}</span>
					</div>
				</div>
			{/each}
		</div>
	</div>
{/if}
