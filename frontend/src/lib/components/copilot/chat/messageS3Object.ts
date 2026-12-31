/**
 * The file a flow step's answer names, when the answer is an S3 object rather than text.
 *
 * Only `s3` and `storage` are kept: the result viewer picks its renderer from the keys it is
 * handed (`approvalPage`, `wm_renderer`, an agent trace, ...), and a stored message must not
 * choose how it is displayed.
 */
export function messageS3Object(content: string): { s3: string; storage?: string } | undefined {
	if (!content.startsWith('{')) return undefined
	let parsed: unknown
	try {
		parsed = JSON.parse(content)
	} catch {
		return undefined
	}
	if (!parsed || typeof parsed !== 'object') return undefined
	const { type, s3, storage } = parsed as Record<string, unknown>
	if (type !== 'windmill_s3_object' || typeof s3 !== 'string' || !s3) return undefined
	return typeof storage === 'string' && storage ? { s3, storage } : { s3 }
}
