<script lang="ts">
	import { Upload } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import Label from '$lib/components/Label.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import IconSelectInput from './settingsPanel/inputEditor/IconSelectInput.svelte'
	import AppIconBadge from '$lib/components/apps/AppIconBadge.svelte'
	import WorkspaceItemKindIcon from '$lib/components/WorkspaceItemKindIcon.svelte'
	import { sendUserToast } from '$lib/toast'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { onDestroy, untrack } from 'svelte'
	import AppIconCrop from './AppIconCrop.svelte'
	import {
		appIconImageSrc,
		defaultIconColor,
		loadIconSource,
		type AppIcon,
		type IconSource
	} from '$lib/components/apps/appIcon'

	let {
		icon = $bindable(),
		workspace,
		path
	}: {
		/** Undefined for none: the app keeps its kind glyph. */
		icon: AppIcon | undefined
		/** Where the app lives, which picks a new Lucide icon's starting color. */
		workspace: string
		path: string
	} = $props()

	type Kind = 'none' | 'lucide' | 'image'
	// Choosing Image shows the upload before there is an image to set.
	let awaitingUpload = $state(false)
	const kind = $derived<Kind>(awaitingUpload ? 'image' : (icon?.kind ?? 'none'))
	// Remembered across switches, so trying another kind and coming back restores the pick.
	let lastLucide = $state<{ name: string; color: string } | undefined>()
	let lastImage = $state<string | undefined>()
	const lucide = $derived(
		icon?.kind === 'lucide'
			? { name: icon.name, color: icon.color }
			: (lastLucide ?? { name: 'app-window', color: defaultIconColor(`${workspace}/${path}`) })
	)
	let fileInput: HTMLInputElement | undefined = $state()

	// An image read from a list (the app's page) carries only its hash, and the page saves each
	// choice to the app at once: its data is read now, while it is still the app's icon, so that
	// coming back to Image restores it after another kind has replaced it on the server.
	const storedImage = untrack(() =>
		icon?.kind === 'image' && !icon.src ? readImageData(icon) : undefined
	)
	async function readImageData(
		image: Extract<AppIcon, { kind: 'image' }>
	): Promise<string | undefined> {
		const url = appIconImageSrc(image, workspace, path)
		if (!url) return undefined
		try {
			const res = await fetch(url)
			if (!res.ok) return undefined
			const blob = await res.blob()
			return await new Promise((resolve) => {
				const reader = new FileReader()
				reader.onload = () => resolve(reader.result as string)
				reader.onerror = () => resolve(undefined)
				reader.readAsDataURL(blob)
			})
		} catch {
			return undefined
		}
	}

	function useImage(src: string) {
		lastImage = src
		awaitingUpload = false
		icon = { kind: 'image', src }
		logFeatureUsage('app_icon', 'set', { key: 'image' })
	}

	function choose(next: Kind) {
		if (icon?.kind === 'lucide') lastLucide = { name: icon.name, color: icon.color }
		if (icon?.kind === 'image' && icon.src) lastImage = icon.src
		awaitingUpload = false
		if (next === 'none') icon = undefined
		else if (next === 'lucide') {
			icon = { kind: 'lucide', ...lucide }
			logFeatureUsage('app_icon', 'set', { key: 'lucide' })
		} else if (lastImage) useImage(lastImage)
		else {
			awaitingUpload = true
			void storedImage?.then((src) => {
				// Only if Image is still waiting: another choice or an upload since then wins.
				if (src && awaitingUpload && !cropping) useImage(src)
			})
		}
	}

	function setLucide(change: Partial<{ name: string; color: string }>) {
		const next = { ...lucide, ...change }
		// The icon list reports its value again after each pick; in the low-code editor every
		// write is a write to the whole app, so an unchanged pick writes nothing.
		if (icon?.kind === 'lucide' && icon.name === next.name && icon.color === next.color) return
		icon = { kind: 'lucide', ...next }
	}

	/** The uploaded image while the crop dialog is open. */
	let cropping = $state.raw<IconSource | undefined>()

	async function upload(input: HTMLInputElement) {
		const file = input.files?.[0]
		input.value = ''
		if (!file) return
		try {
			cropping = await loadIconSource(file)
		} catch (e) {
			sendUserToast(`Could not read this image: ${(e as Error).message}`, true)
		}
	}

	function closeCrop() {
		if (cropping) URL.revokeObjectURL(cropping.src)
		cropping = undefined
	}
	// Closing the popover mid-crop unmounts the setting without Cancel.
	onDestroy(closeCrop)

	function applyCrop(next: AppIcon) {
		icon = next
		awaitingUpload = false
		logFeatureUsage('app_icon', 'set', { key: 'image' })
		closeCrop()
	}
</script>

<Label label="Icon" tooltip="Shown on the home page, in the app's header and in its browser tab.">
	{#if cropping}
		<AppIconCrop source={cropping} onApply={applyCrop} onCancel={closeCrop} />
	{:else}<div class="flex items-start gap-3">
			<!-- Always 48px, so switching kinds never moves the toggle. -->
			{#if icon}
				<AppIconBadge {icon} {workspace} {path} size={48}>
					{#snippet fallback()}<WorkspaceItemKindIcon kind="app" size={48} />{/snippet}
				</AppIconBadge>
			{:else}
				<span
					class="flex h-12 w-12 shrink-0 items-center justify-center rounded-[22%] bg-surface-secondary"
				>
					<WorkspaceItemKindIcon kind="app" size={32} />
				</span>
			{/if}
			<div class="flex flex-col gap-2 min-w-0 grow">
				<ToggleButtonGroup selected={kind} onSelected={(v) => choose(v as Kind)} noWFull>
					{#snippet children({ item })}
						<ToggleButton value="none" label="Default" small {item} />
						<ToggleButton value="lucide" label="Icon" small {item} />
						<ToggleButton value="image" label="Image" small {item} />
					{/snippet}
				</ToggleButtonGroup>
				<!-- One fixed height for every kind, Default's empty row included, so the popover
					keeps its size when the kind changes. -->
				<div class="flex h-8 items-center gap-2">
					{#if kind === 'lucide'}
						<div class="min-w-0">
							<IconSelectInput
								bind:value={() => lucide.name, (v) => v && setLucide({ name: v })}
								floatingConfig={{ strategy: 'fixed', placement: 'bottom-start' }}
							/>
						</div>
						<input
							type="color"
							class="!w-16 h-8 shrink-0 cursor-pointer"
							aria-label="Icon color"
							value={lucide.color}
							oninput={(e) => setLucide({ color: e.currentTarget.value })}
						/>
					{:else if kind === 'image'}
						<Button
							unifiedSize="sm"
							variant="default"
							startIcon={{ icon: Upload }}
							onclick={() => fileInput?.click()}
							>{icon?.kind === 'image' ? 'Replace image' : 'Upload image'}</Button
						>
						<span class="text-2xs text-secondary">PNG, JPG, WebP or SVG</span>
						<input
							bind:this={fileInput}
							type="file"
							accept="image/png,image/jpeg,image/svg+xml,image/webp"
							class="hidden no-default-style"
							onchange={(e) => upload(e.currentTarget)}
						/>
					{/if}
				</div>
			</div>
		</div>{/if}
</Label>
