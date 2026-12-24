// @vitest-environment-options { "url": "https://windmill.example.com/" }
import { describe, expect, it } from 'vitest'
import { faviconHostname } from './linkPreview'

// The only filter between a chat link and Google's favicon service.
describe('faviconHostname', () => {
	it.each([
		['https://www.github.com/o/r', 'github.com'],
		['https://acme.slack.com/archives/C1', 'slack.com'],
		['http://10.0.0.4/x', undefined],
		['http://[::1]:8080/', undefined],
		['http://localhost:3000/', undefined],
		['http://grafana/d/x', undefined],
		['https://grafana.internal/d/x', undefined],
		['https://nas.local/', undefined],
		['https://nas.local./', undefined],
		['https://nas.home.arpa/', undefined],
		['http://prometheus.monitoring.svc:9090/graph', undefined],
		['https://grafana./', undefined],
		['https://github.com./a/b', 'github.com'],
		['ftp://files.example.com/a', undefined],
		[`${window.location.origin}/run/abc`, undefined],
		[`http://${window.location.hostname}:8443/run/abc`, undefined],
		[`https://${window.location.hostname}./run/abc`, undefined]
	])('%s → %s', (href, expected) => {
		expect(faviconHostname(href)).toBe(expected)
	})
})
