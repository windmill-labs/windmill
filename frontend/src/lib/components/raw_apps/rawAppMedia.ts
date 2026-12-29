/**
 * Camera and microphone for a sandboxed full-code app. `getUserMedia` refuses an opaque origin
 * whatever the frame's `allow` attribute says, and a track cannot be posted to one, so this page
 * captures and sends the stream over a peer connection between the two documents. No server is
 * involved. The app's half is in `raw_app_wrapper_html` (apps.rs).
 */

/** Resolves once the description holds every candidate: the app gets it in one message. */
function gathered(pc: RTCPeerConnection): Promise<void> {
	return new Promise((resolve) => {
		const check = () => pc.iceGatheringState === 'complete' && resolve()
		pc.addEventListener('icegatheringstatechange', check)
		check()
		setTimeout(resolve, 3000)
	})
}

const describe = (track: MediaStreamTrack) => ({
	settings: track.getSettings(),
	// Not in Firefox.
	capabilities: track.getCapabilities?.() ?? {},
	constraints: track.getConstraints()
})

export async function captureForApp(
	constraints: MediaStreamConstraints,
	onended: (mid: string) => void
) {
	const stream = await navigator.mediaDevices.getUserMedia(constraints)
	let pc: RTCPeerConnection | undefined = undefined
	function close() {
		for (const track of stream.getTracks()) track.stop()
		pc?.close()
	}
	try {
		pc = new RTCPeerConnection()
		for (const track of stream.getTracks()) {
			// Scanning needs the resolution asked for more than the frame rate.
			if (track.kind === 'video') track.contentHint = 'detail'
			pc.addTrack(track, stream)
		}
		// The app's document can go away without a word; its connection then fails.
		pc.addEventListener('connectionstatechange', () => {
			if (pc?.connectionState === 'failed' || pc?.connectionState === 'closed') close()
		})
		await pc.setLocalDescription()
		await gathered(pc)
		const tracks = new Map(
			pc.getTransceivers().map((t) => [t.mid as string, t.sender.track as MediaStreamTrack])
		)
		for (const [mid, track] of tracks) track.addEventListener('ended', () => onended(mid))
		return {
			offer: pc.localDescription?.toJSON(),
			tracks: [...tracks].map(([mid, t]) => ({ mid, label: t.label, ...describe(t) })),
			target: {
				connect: (answer: RTCSessionDescriptionInit) => pc?.setRemoteDescription(answer),
				stopTrack(mid: string) {
					tracks.get(mid)?.stop()
					if ([...tracks.values()].every((t) => t.readyState === 'ended')) close()
				},
				async applyConstraints(mid: string, constraints: MediaTrackConstraints) {
					const track = tracks.get(mid)
					if (!track) throw new TypeError(`Unknown track ${mid}`)
					await track.applyConstraints(constraints)
					return describe(track)
				},
				close
			}
		}
	} catch (e) {
		close()
		throw e
	}
}
