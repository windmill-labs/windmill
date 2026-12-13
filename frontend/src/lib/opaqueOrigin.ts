/**
 * True when this document has an opaque origin: an app rendered in its sandbox iframe
 * (`/app_embed`, or a raw app's wrapper). Such a document has no IndexedDB, Web Locks
 * or storage, cannot start a worker from a URL, and is cross-origin to the API.
 */
export function isOpaqueOrigin(): boolean {
	return typeof window !== 'undefined' && window.origin === 'null'
}
