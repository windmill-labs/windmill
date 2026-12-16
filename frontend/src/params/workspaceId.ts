import type { ParamMatcher } from '@sveltejs/kit'
import { isWorkspaceId } from '$lib/utils/workspaceId'

export const match: ParamMatcher = (param) => isWorkspaceId(param)
