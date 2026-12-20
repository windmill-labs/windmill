import { scopedKey } from '$lib/userScopedStorage'

type TestTarget = {
	step?: string
	through?: string
	iteration?: { index?: number }
	subflow?: string
	revision?: string
	schemaRevision?: string
}
type Preview = TestTarget & { origin: string }

// A preview's runtime path controls imports and WM_FLOW_PATH. It can be a proposed name
// belonging to another flow. Only exact job ids connect those tests to the editor that ran them.
export class PreviewHistory {
	#key: string | undefined
	#tests = new Map<string, Preview>()

	constructor(
		readonly workspace: string | undefined,
		readonly origin: string
	) {
		this.#key = workspace && origin ? scopedKey(`flow-previews:${workspace}`) : undefined
		this.refresh()
	}

	refresh() {
		if (!this.#key) return
		try {
			const saved = localStorage.getItem(this.#key)
			this.#tests = new Map(saved ? JSON.parse(saved) : [])
		} catch {
			// Embedded editors may only have in-memory history.
			this.#key = undefined
		}
	}

	record(id: string, target: TestTarget) {
		if (!id) return
		// Other tabs can run tests while the editor stays mounted.
		this.refresh()
		this.#tests.set(id, { ...target, origin: this.origin })
		this.#tests = new Map([...this.#tests].slice(-100))
		this.#save()
	}

	moveTo(destination: string) {
		if (!destination || destination === this.origin) return
		this.refresh()
		for (const test of this.#tests.values()) {
			if (test?.origin === this.origin) test.origin = destination
		}
		this.#save()
	}

	#save() {
		try {
			if (this.#key) localStorage.setItem(this.#key, JSON.stringify([...this.#tests]))
		} catch {
			this.#key = undefined
		}
	}

	test(id: string): TestTarget | undefined {
		const test = this.#tests.get(id)
		return test?.origin === this.origin ? test : undefined
	}

	flowSchemaRevision(id: string): string | undefined {
		const target = this.test(id)
		if (target?.step != null || target?.iteration || target?.subflow) return
		return target?.schemaRevision
	}

	belongsElsewhere(id: string): boolean {
		return this.#tests.has(id) && !this.test(id)
	}

	ids(step?: string): string[] {
		return [...this.#tests]
			.filter(([, test]) => test?.origin === this.origin && (!step || test.step === step))
			.map(([id]) => id)
			.reverse()
	}
}
