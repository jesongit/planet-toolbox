import { buildCatalog } from './catalog.mjs'
import { buildWorld } from './world.mjs'
import { validateData } from './validate.ts'

export function prepare(files: Record<string, unknown>) {
  const data = { ...buildCatalog(files), ...buildWorld(files) }
  return { data, ids: validateData(data, files) }
}
