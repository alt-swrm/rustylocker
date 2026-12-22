import type { APIRequestContext, Page } from '@playwright/test'
import { expect } from './server'

export async function setUp(page: Page) {
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Create the administrator' })).toBeVisible()
  await page.getByLabel('Username').fill('admin')
  await page.getByLabel('Password').fill('admin-password')
  await page.getByRole('button', { name: 'Create and sign in' }).click()
  await expect(page.getByRole('heading', { name: 'Storage' })).toBeVisible()
}

/** Signs an app in, like a phone would, and returns its token. */
export async function signInDevice(request: APIRequestContext, username: string, password: string, name: string) {
  const reply = await request.post('/api/v1/sign-in', { data: { username, password, device_name: name } })
  expect(reply.status()).toBe(201)
  return (await reply.json()).token as string
}

/** Uploads a file the way rustykit does. */
export async function upload(request: APIRequestContext, token: string, path: string, size: number) {
  const headers = { Authorization: `Bearer ${token}` }
  const dir = path.split('/').slice(0, -1).join('/')
  expect((await request.put(`/api/v1/dirs/${dir}`, { headers })).status()).toBe(204)
  const put = await request.put(`/api/v1/files/${path}`, { headers, data: Buffer.alloc(size) })
  expect(put.status()).toBe(204)
}
