export const triggerablesByAi = $state<TriggerablesMap>({})

export type TriggerablesMap = Record<
	string,
	{
		description: string
		onTrigger: ((value?: string) => void) | undefined
		/** Moves the user somewhere (a link, a tab, a menu opening) or does nothing; anything
		 * else is an action the chat asks the user about before triggering. */
		navigation: boolean
	}
>
