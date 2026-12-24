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

it('resets a fixed app input to the default when the linked source changes its type', () => {
	const schema: Schema = {
		$schema: undefined,
		type: 'object',
		required: [],
		properties: {
			db: { type: 'object', format: 'resource-mysql' },
			limit: { type: 'integer', default: 10 },
			page: { type: 'integer' }
		}
	}
	const fields = computeFields(
		schema,
		true,
		{
			db: {
				type: 'static',
				fieldType: 'object',
				format: 'resource-postgresql',
				value: '$res:u/admin/pg'
			},
			limit: { type: 'static', fieldType: 'string', value: 'abc' },
			page: { type: 'static', fieldType: 'number', value: 3 }
		},
		{ preserveSources: true }
	)

	expect(fields).toMatchObject({
		db: { type: 'static', value: undefined, format: 'resource-mysql' },
		limit: { type: 'static', value: 10 },
		page: { type: 'static', value: 3, fieldType: 'integer' }
	})
})

it('keeps the user resource permission across syncs until the resource type changes', () => {
	const schemaFor = (format: string): Schema => ({
		$schema: undefined,
		type: 'object',
		required: [],
		properties: { db: { type: 'object', format } }
	})
	const sync = (format: string, fields: Parameters<typeof computeFields>[2]) =>
		computeFields(schemaFor(format), true, fields, { preserveSources: true })
	const generated = { db: { type: 'user', value: undefined, allowUserResources: true } } as any

	const synced = sync('resource-postgresql', sync('resource-postgresql', generated))
	expect(synced).toMatchObject({ db: { allowUserResources: true, format: 'resource-postgresql' } })

	const savedWithoutFormat = { db: { ...generated.db, fieldType: 'object' } }
	expect(sync('resource-postgresql', savedWithoutFormat)).toMatchObject({
		db: { allowUserResources: true }
	})

	expect(sync('resource-mysql', synced)['db'].allowUserResources).toBeUndefined()

	const untypedOtherFormat = { db: { ...generated.db, format: 'resource-mysql' } }
	expect(sync('resource-postgresql', untypedOtherFormat)['db'].allowUserResources).toBeUndefined()
})
