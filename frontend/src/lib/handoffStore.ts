import { get, writable, type Writable } from 'svelte/store'

const handoffs: Writable<unknown>[] = []

/** A store that carries something to the page being opened, which empties it. A reload loses it. */
export function handoffStore<T>(): Writable<T | undefined> {
	const store = writable<T | undefined>(undefined)
	handoffs.push(store as Writable<unknown>)
	return store
}

export function hasPendingHandoff(): boolean {
	return handoffs.some((store) => get(store) !== undefined)
}
