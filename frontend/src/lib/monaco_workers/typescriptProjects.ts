// Monaco normally checks every model and extra lib in one program. Give native
// scripts separate roots so a Bun editor's ambient declarations can't reach them.
export function projectRoot(language: string | undefined) {
	return language === 'bunnative' || language === 'nativets'
		? `file:///__wm_${language}__`
		: 'file://'
}

export function workspaceSdkPath(language: string | undefined) {
	// The augmentation must resolve windmill-client in the same project as the script.
	return `${projectRoot(language)}/node_modules/windmill-client/__wm_workspace.d.ts`
}

const nativeRoots = [projectRoot('bunnative'), projectRoot('nativets')]

export function projectForFile(file: string) {
	return nativeRoots.find((root) => file.startsWith(root + '/')) ?? 'file://'
}
