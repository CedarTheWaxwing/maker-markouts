// Starts the Snapshot workflow (workflow_dispatch) on the cron in wrangler.toml.
// A failed dispatch throws, so it shows as an error in the Worker's cron logs.

export async function dispatch(env, fetchImpl = fetch) {
  if (!env.GH_DISPATCH_TOKEN) throw new Error('GH_DISPATCH_TOKEN is not set')
  const url = `https://api.github.com/repos/${env.REPO}/actions/workflows/${env.WORKFLOW}/dispatches`
  const res = await fetchImpl(url, {
    method: 'POST',
    headers: {
      Authorization: `Bearer ${env.GH_DISPATCH_TOKEN}`,
      Accept: 'application/vnd.github+json',
      'X-GitHub-Api-Version': '2022-11-28',
      'User-Agent': 'snapshot-trigger',
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ ref: env.REF }),
  })
  // GitHub answers 204 No Content when the run is queued.
  if (res.status !== 204) {
    throw new Error(`workflow dispatch failed: ${res.status} ${await res.text()}`)
  }
}

export default {
  async scheduled(_controller, env, ctx) {
    ctx.waitUntil(dispatch(env))
  },
}
