// Monaco normally checks every model and extra lib in one program. Give native
// scripts separate roots so a Bun editor's ambient declarations can't reach them.
export function projectRoot(language: string | undefined) {
	return language === 'bunnative' || language === 'nativets'
		? `file:///__wm_${language}__`
		: 'file://'
}

const nativeRoots = [projectRoot('bunnative'), projectRoot('nativets')]

export function projectForFile(file: string) {
	return nativeRoots.find((root) => file.startsWith(root + '/')) ?? 'file://'
}
