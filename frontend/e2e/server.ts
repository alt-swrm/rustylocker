import { test as base } from '@playwright/test'
import { spawn } from 'node:child_process'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

/** Gives every test its own server with empty storage. */
export const test = base.extend({
  baseURL: async ({}, use, info) => {
    const dir = await mkdtemp(join(tmpdir(), 'rustylocker-'))
    const address = `127.0.0.1:${18600 + info.parallelIndex}`
    const server = spawn('../backend/target/debug/rustylocker', {
      env: { ...process.env, RL_LISTEN: address, RL_DATA: dir },
      stdio: ['ignore', 'ignore', 'inherit'],
    })
    const exited = new Promise((resolve) => server.once('exit', resolve))
    try {
      const url = `http://${address}`
      for (let tries = 0; ; tries++) {
        if (server.exitCode !== null) throw new Error('the server did not start')
        if (await fetch(`${url}/api/status`).then((r) => r.ok, () => false)) break
        if (tries > 100) throw new Error('the server does not answer')
        await new Promise((resolve) => setTimeout(resolve, 50))
      }
      await use(url)
    } finally {
      server.kill()
      await exited
      await rm(dir, { recursive: true })
    }
  },
})
export { expect } from '@playwright/test'
