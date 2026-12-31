import { describe, expect, it } from 'vitest'
import { messageS3Object } from './messageS3Object'

describe('messageS3Object', () => {
	it('reads the file of an s3 object answer', () => {
		expect(messageS3Object('{"type":"windmill_s3_object","s3":"out/report.pdf"}')).toEqual({
			s3: 'out/report.pdf'
		})
		expect(
			messageS3Object('{"type":"windmill_s3_object","s3":"a.png","storage":"secondary"}')
		).toEqual({ s3: 'a.png', storage: 'secondary' })
	})

	it('keeps only the file fields, whatever else the answer carries', () => {
		const content = JSON.stringify({
			type: 'windmill_s3_object',
			s3: 'a.png',
			resume: '/x',
			cancel: '/y',
			approvalPage: 'https://example.com',
			wm_renderer: 'html',
			html: '<b>hi</b>',
			presigned: 'a=b'
		})
		expect(messageS3Object(content)).toEqual({ s3: 'a.png' })
	})

	it('leaves any other answer to the text renderer', () => {
		expect(messageS3Object('hello')).toBeUndefined()
		expect(messageS3Object('{not json')).toBeUndefined()
		expect(messageS3Object('{"type":"other","s3":"a.png"}')).toBeUndefined()
		expect(messageS3Object('{"type":"windmill_s3_object","s3":{"k":1}}')).toBeUndefined()
		expect(messageS3Object('{"type":"windmill_s3_object","s3":""}')).toBeUndefined()
		expect(messageS3Object('{"type":"windmill_s3_object","s3":"a.png","storage":3}')).toEqual({
			s3: 'a.png'
		})
	})
})
