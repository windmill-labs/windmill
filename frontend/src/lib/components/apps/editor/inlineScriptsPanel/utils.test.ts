import { expect, it } from 'vitest'
import type { Schema } from '$lib/common'
import { collectStaticFields } from '../commonAppUtils'
import { computeFields } from './utils'

it('keeps a fixed app input out of viewer control when the linked source adds an option', () => {
	const schema: Schema = {
		$schema: undefined,
		type: 'object',
		required: [],
		properties: {
			tenant: { type: 'string', enum: ['internal', 'support', 'sales'], default: 'support' },
			limit: { type: 'number' }
		}
	}
	const fields = computeFields(
		schema,
		true,
		{
			tenant: {
				type: 'static',
				fieldType: 'select',
				selectOptions: ['internal', 'support'],
				value: 'internal'
			}
		},
		{ preserveSources: true }
	)

	expect(collectStaticFields(fields)).toEqual({ tenant: 'internal' })
	expect(fields).toMatchObject({
		tenant: { selectOptions: schema.properties.tenant.enum },
		limit: { type: 'user' }
	})
})
