// Payments and commerce
import { isNumber, own, segments } from './helpers'
import type { Service, ServiceIcon, ServicePreview } from './types'

const STRIPE_OBJECTS: Record<string, [ServiceIcon, string]> = {
	payments: ['payment', 'Stripe payment'],
	customers: ['contact', 'Stripe customer'],
	invoices: ['invoice', 'Stripe invoice'],
	subscriptions: ['invoice', 'Stripe subscription'],
	quotes: ['invoice', 'Stripe quote'],
	products: ['package', 'Stripe product'],
	prices: ['package', 'Stripe price'],
	coupons: ['invoice', 'Stripe coupon'],
	payouts: ['payment', 'Stripe payout'],
	refunds: ['payment', 'Stripe refund'],
	disputes: ['alert', 'Stripe dispute'],
	'payment-links': ['link', 'Stripe payment link'],
	events: ['record', 'Stripe event'],
	logs: ['record', 'Stripe request log']
}

const SHOPIFY_OBJECTS: Record<string, [ServiceIcon, string]> = {
	orders: ['order', 'Shopify order'],
	draft_orders: ['order', 'Shopify draft order'],
	products: ['package', 'Shopify product'],
	customers: ['contact', 'Shopify customer'],
	collections: ['folder', 'Shopify collection'],
	discounts: ['invoice', 'Shopify discount']
}

function shopifyCard(
	store: string,
	kind: string | undefined,
	id: string | undefined
): ServicePreview | undefined {
	const object = own(SHOPIFY_OBJECTS, kind)
	return object && isNumber(id)
		? { icon: object[0], context: `Shopify · ${store}`, title: object[1] }
		: undefined
}

const QUICKBOOKS_KINDS: Record<string, [ServiceIcon, string]> = {
	invoice: ['invoice', 'QuickBooks invoice'],
	bill: ['invoice', 'QuickBooks bill'],
	expense: ['payment', 'QuickBooks expense'],
	estimate: ['invoice', 'QuickBooks estimate'],
	salesreceipt: ['invoice', 'QuickBooks sales receipt'],
	purchaseorder: ['order', 'QuickBooks purchase order'],
	journal: ['record', 'QuickBooks journal entry'],
	customerdetail: ['contact', 'QuickBooks customer'],
	vendordetail: ['company', 'QuickBooks vendor']
}

export const paymentServices: Service[] = [
	{
		name: 'Stripe',
		hosts: ['dashboard.stripe.com'],
		routes: [
			{
				// Paths may start with `acct_…/` (a connected account) and `test/` (test mode).
				path: ':first',
				card: ({ url }) => {
					const parts = segments(url)
					const [kind, id] = parts.filter((p) => p !== 'test' && !p.startsWith('acct_'))
					const object = own(STRIPE_OBJECTS, kind)
					if (!object || !id?.includes('_')) return undefined
					return {
						icon: object[0],
						context: 'Stripe',
						title: object[1],
						detail: parts.includes('test') ? 'Test mode' : undefined
					}
				}
			}
		]
	},
	{
		name: 'PayPal',
		hosts: ['paypal.com', 'paypal.me'],
		routes: [
			{
				path: 'activity/payment/:id',
				card: ({ params }) => ({
					icon: 'payment',
					context: 'PayPal',
					ref: params.id,
					title: 'PayPal payment'
				})
			},
			{
				path: 'paypalme/:user',
				card: ({ params }) => ({
					icon: 'payment',
					context: 'PayPal',
					title: `paypal.me/${params.user}`
				})
			},
			{
				path: ':user',
				card: ({ params, url }) =>
					url.hostname === 'paypal.me'
						? { icon: 'payment', context: 'PayPal', title: `paypal.me/${params.user}` }
						: undefined
			}
		]
	},
	{
		name: 'Shopify',
		hosts: ['admin.shopify.com', '*.myshopify.com'],
		faviconHost: 'shopify.com',
		routes: [
			{
				path: 'store/:store/:kind/:id',
				card: ({ params }) => shopifyCard(params.store!, params.kind, params.id)
			},
			{
				path: 'admin/:kind/:id',
				card: ({ params, subdomain }) => shopifyCard(subdomain, params.kind, params.id)
			}
		]
	},
	{
		name: 'QuickBooks',
		hosts: ['app.qbo.intuit.com'],
		routes: [
			{
				path: 'app/:kind',
				card: ({ params, url }) => {
					const kind = own(QUICKBOOKS_KINDS, params.kind)
					const q = url.searchParams
					return kind && (q.has('txnId') || q.has('nameId'))
						? { icon: kind[0], context: 'QuickBooks', title: kind[1] }
						: undefined
				}
			}
		]
	}
]
