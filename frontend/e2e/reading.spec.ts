import type { APIRequestContext } from '@playwright/test'
import { setUp, signInDevice } from './helpers'
import { expect, test } from './server'

async function handIn(request: APIRequestContext, token: string, size: number) {
  const picture = Buffer.concat([Buffer.from([0xff, 0xd8, 0xff]), Buffer.alloc(size - 3)])
  const reply = await request.post('/api/v1/reader/jobs', {
    headers: { Authorization: `Bearer ${token}` },
    data: picture,
  })
  expect(reply.status()).toBe(202)
}

test.describe('with a reader', () => {
  test.use({ reads: true })

  test('users see their own photos, the administrator everyone’s', async ({ page, browser, baseURL, model }, info) => {
    await setUp(page)
    const added = await page.request.post('/api/admin/users', {
      headers: { Origin: baseURL! },
      data: { username: 'olena', password: 'olena-password' },
    })
    expect(added.status()).toBe(201)
    await page.getByRole('link', { name: 'Reading' }).click()
    await expect(page.getByText('Nothing is being read.')).toBeVisible()
    const main = page.getByRole('main')
    await expect(main.getByText('On', { exact: true })).toBeVisible()
    await expect(main).toContainText('Model: glm-ocr')
    // It notices when the model goes away.
    model.installed = false
    await expect(main.getByText('Model unavailable')).toBeVisible()
    await expect(main.getByRole('alert')).toBeVisible()
    model.installed = true
    await expect(main.getByText('On', { exact: true })).toBeVisible()

    const context = await browser.newContext({ baseURL })
    const admins = await signInDevice(context.request, 'admin', 'admin-password', 'RustyCoin on Laptop')
    const olenas = await signInDevice(context.request, 'olena', 'olena-password', 'RustyCoin on Pixel 8')
    await handIn(context.request, admins, 2048)
    await handIn(context.request, olenas, 3072)

    // It appears without reloading.
    const items = page.getByRole('main').getByRole('listitem')
    await expect(items).toHaveCount(2)
    await expect(items.nth(0)).toContainText('admin · RustyCoin on Laptop')
    await expect(items.nth(0)).toContainText('Reading now')
    await expect(items.nth(1)).toContainText('olena')
    await expect(items.nth(1)).not.toContainText('Pixel')
    await expect(items.nth(1)).toContainText('1 before it')
    await expect(items.nth(1)).toContainText('Waiting')
    await page.screenshot({ path: info.outputPath('reading-admin.png') })

    const olena = await context.newPage()
    await olena.goto('/reading')
    await olena.getByLabel('Username').fill('olena')
    await olena.getByLabel('Password').fill('olena-password')
    await olena.getByRole('button', { name: 'Sign in' }).click()
    await olena.getByRole('link', { name: 'Reading' }).click()
    const mine = olena.getByRole('main').getByRole('listitem')
    await expect(mine).toHaveCount(1)
    await expect(mine).toContainText('RustyCoin on Pixel 8')
    await expect(mine).toContainText('3 KB')
    await expect(olena.getByRole('main')).not.toContainText('admin')

    model.finish()
    await expect(mine).toContainText('Reading now')
    await expect(mine).not.toContainText('before it')
    await expect(items).toHaveCount(1)
    model.finish()
    await expect(olena.getByText('Nothing is being read.')).toBeVisible()
    await expect(page.getByText('Nothing is being read.')).toBeVisible()

    await page.getByRole('link', { name: 'Account' }).click()
    await page.getByRole('button', { name: 'Українська' }).click()
    await handIn(context.request, admins, 2048)
    await handIn(context.request, olenas, 3072)
    await page.getByRole('link', { name: 'Читання' }).click()
    await expect(items).toHaveCount(2)
    await page.screenshot({ path: info.outputPath('reading-uk.png') })
    // All five sections fit on a small phone.
    await page.setViewportSize({ width: 360, height: 640 })
    for (const link of await page.getByRole('navigation').getByRole('link').all()) {
      expect(await link.evaluate((a) => a.scrollWidth <= a.clientWidth)).toBe(true)
    }
    await page.screenshot({ path: info.outputPath('reading-small.png') })
    await context.close()
  })
})

test('without a reader only the administrator sees that it is off', async ({ page, baseURL }, info) => {
  await setUp(page)
  await page.getByRole('link', { name: 'Reading' }).click()
  await expect(page.getByRole('main').getByText('Off', { exact: true })).toBeVisible()
  await expect(page.getByText('RL_READER_URL')).toBeVisible()
  await expect(page.getByText('Nothing is being read.')).toHaveCount(0)
  await page.screenshot({ path: info.outputPath('reading-off.png') })

  const added = await page.request.post('/api/admin/users', {
    headers: { Origin: baseURL! },
    data: { username: 'olena', password: 'olena-password' },
  })
  expect(added.status()).toBe(201)
  await page.getByRole('link', { name: 'Account' }).click()
  await page.getByRole('button', { name: 'Sign out' }).click()
  await page.getByLabel('Username').fill('olena')
  await page.getByLabel('Password').fill('olena-password')
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('link', { name: 'Devices' })).toBeVisible()
  await expect(page.getByRole('link', { name: 'Reading' })).toHaveCount(0)
})
