import { test as base } from '@playwright/test'
import { spawn } from 'node:child_process'
import { createServer, type ServerResponse } from 'node:http'
import type { AddressInfo } from 'node:net'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

/** Stands in for Ollama: every picture is being read until the test finishes it. */
export interface Model {
  url: string
  /** Whether it has the model. */
  installed: boolean
  finish: () => void
}

interface Fixtures {
  model: Model
  /** Whether the server reads pictures. */
  reads: boolean
}

/** Gives every test its own server with empty storage. */
export const test = base.extend<Fixtures>({
  reads: [false, { option: true }],
  model: async ({}, use) => {
    const reading: ServerResponse[] = []
    const server = createServer((request, response) => {
      request.resume()
      request.on('end', () => {
        if (request.url !== '/api/tags') return reading.push(response)
        response.setHeader('Content-Type', 'application/json')
        response.end(JSON.stringify({ models: model.installed ? [{ name: 'glm-ocr:latest' }] : [] }))
      })
    })
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
    const model: Model = {
      url: `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
      installed: true,
      finish: () => {
        const response = reading.shift()
        if (!response) throw new Error('nothing is being read')
        response.setHeader('Content-Type', 'application/json')
        response.end(JSON.stringify({ message: { content: 'text' } }))
      },
    }
    await use(model)
    server.closeAllConnections()
    server.close()
  },
  baseURL: async ({ model, reads }, use, info) => {
    const dir = await mkdtemp(join(tmpdir(), 'rustylocker-'))
    const address = `127.0.0.1:${18600 + info.parallelIndex}`
    const server = spawn('../backend/target/debug/rustylocker', {
      env: { ...process.env, RL_LISTEN: address, RL_DATA: dir, RL_READER_URL: reads ? model.url : '' },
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
