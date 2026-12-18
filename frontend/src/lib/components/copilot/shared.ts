export function setGlobalCSS(id: string, cssCode: string) {
	let styleTag = document.getElementById(id)
	if (!styleTag) {
		styleTag = document.createElement('style')
		styleTag.id = id
		document.head.appendChild(styleTag)
	}
	styleTag.textContent = cssCode
}
