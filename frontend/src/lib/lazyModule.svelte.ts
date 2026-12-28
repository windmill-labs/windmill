/**
 * A module the app shell reaches only on a click (a drawer, a modal), imported dynamically so it
 * stays out of the shell's static imports: those all load and evaluate before the first page
 * renders. Nothing loads it ahead of its use: preloading every one of them would cost each visit
 * hundreds of requests for drawers it never opens. Call `warm` where the user is about to reach
 * for it, such as the hover on its button.
 */
export class LazyModule<T> {
	current: T | undefined = $state(undefined)
	#loader: () => Promise<T>
	#loading: Promise<T> | undefined

	constructor(loader: () => Promise<T>) {
		this.#loader = loader
	}

	load(): Promise<T> {
		this.#loading ??= this.#loader().then(
			(m) => (this.current = m),
			(e) => {
				// A failed chunk fetch is retried by the next call rather than cached.
				this.#loading = undefined
				throw e
			}
		)
		return this.#loading
	}

	/** Load it without reporting a failure: the `load` of the click that follows does. */
	warm(): void {
		this.load().catch(() => {})
	}
}

export function lazyModule<T>(loader: () => Promise<T>): LazyModule<T> {
	return new LazyModule(loader)
}
