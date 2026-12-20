import type { FlowModule, OpenFlow } from '$lib/gen'

function outcome(id: string, label: string): FlowModule {
	return {
		id,
		summary: `Return “${label}”`,
		value: {
			type: 'rawscript',
			language: 'bun',
			content: `export async function main() {\n  return ${JSON.stringify(label)}\n}\n`,
			input_transforms: {}
		}
	}
}

// A local example must work without credentials or calls to other services.
export function expenseExample(): Pick<OpenFlow, 'schema' | 'value'> {
	return {
		schema: {
			type: 'object',
			properties: {
				amount: {
					type: 'number',
					title: 'Expense amount',
					default: 1250
				}
			},
			required: ['amount']
		},
		value: {
			modules: [
				{
					id: 'a',
					summary: 'Check the expense amount',
					value: {
						type: 'branchone',
						branches: [
							{
								summary: 'Above the limit',
								expr: 'flow_input.amount > 1000',
								modules: [outcome('b', 'Needs review')]
							}
						],
						default: [outcome('c', 'Within budget')]
					}
				}
			]
		}
	}
}
