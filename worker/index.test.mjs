// node --test worker/  (no dependencies)
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { dispatch } from './index.js'

const env = { GH_DISPATCH_TOKEN: 't', REPO: 'owner/repo', WORKFLOW: 'snapshot.yml', REF: 'main' }

test('posts a workflow_dispatch for the configured ref', async () => {
  let seen
  await dispatch(env, async (url, init) => {
    seen = { url, init }
    return new Response(null, { status: 204 })
  })
  assert.equal(seen.url, 'https://api.github.com/repos/owner/repo/actions/workflows/snapshot.yml/dispatches')
  assert.equal(seen.init.method, 'POST')
  assert.equal(seen.init.headers.Authorization, 'Bearer t')
  assert.deepEqual(JSON.parse(seen.init.body), { ref: 'main' })
})

test('throws when GitHub refuses, so the cron log shows it', async () => {
  await assert.rejects(dispatch(env, async () => new Response('Bad credentials', { status: 401 })), /401 Bad credentials/)
})

test('throws without a token', async () => {
  await assert.rejects(dispatch({ ...env, GH_DISPATCH_TOKEN: '' }), /not set/)
})
