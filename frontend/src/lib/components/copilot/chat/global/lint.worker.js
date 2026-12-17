import {
	TypeScriptWorker,
	ts
} from '@codingame/monaco-vscode-standalone-typescript-language-features/worker'
import processStdContent from '$lib/process.d.ts.txt?raw'

self.onmessage = async ({ data: { code, rtNamespace, libs, compilerOptions } }) => {
	const file = 'file:///main.ts'
	const extraLibs = {
		[file]: { content: code, version: 1 },
		'rt.d.ts': { content: rtNamespace, version: 1 },
		'process.d.ts': { content: processStdContent, version: 1 }
	}
	for (const [path, content] of Object.entries(libs)) {
		extraLibs['file://' + path] = { content, version: 1 }
	}
	const worker = new TypeScriptWorker(
		{ getMirrorModels: () => [] },
		{
			compilerOptions: {
				...compilerOptions,
				moduleDetection: ts.typescript.ModuleDetectionKind.Force
			},
			extraLibs
		}
	)
	self.postMessage([
		...(await worker.getSyntacticDiagnostics(file)),
		...(await worker.getSemanticDiagnostics(file))
	])
}
