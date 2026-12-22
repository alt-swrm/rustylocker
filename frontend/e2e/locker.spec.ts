import { setUp, signInDevice, upload } from './helpers'
import { expect, test } from './server'

test('the administrator sets up, adds a user, and the user sees their storage', async ({ page, browser, baseURL }) => {
  await setUp(page)
  await expect(page.getByText('Nothing stored yet')).toBeVisible()

  await page.getByRole('link', { name: 'Users' }).click()
  await page.getByRole('button', { name: 'Add user' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Username').fill('olena')
  await dialog.getByLabel('Password').fill('olena-password')
  await dialog.getByLabel('Quota in MB').fill('10')
  await dialog.getByRole('button', { name: 'Add user' }).click()
  await expect(page.getByRole('listitem').filter({ hasText: 'olena' })).toContainText('10 MB')

  // Olena's phone syncs, then she looks at the web UI.
  const context = await browser.newContext({ baseURL })
  const phone = await signInDevice(context.request, 'olena', 'olena-password', 'RustyBucket on Pixel 8')
  await upload(context.request, phone, 'RustyBucket/group/batch-1', 2048)
  await upload(context.request, phone, 'RustyCoin/group/batch-1', 1024)

  const olena = await context.newPage()
  await olena.goto('/')
  await olena.getByLabel('Username').fill('olena')
  await olena.getByLabel('Password').fill('olena-password')
  await olena.getByRole('button', { name: 'Sign in' }).click()
  await expect(olena.getByRole('heading', { name: 'Storage' })).toBeVisible()
  await expect(olena.getByRole('link', { name: 'Users' })).toHaveCount(0)
  await expect(olena.getByTestId('used')).toHaveText('3 KB')
  const bucket = olena.getByRole('listitem').filter({ hasText: 'RustyBucket' })
  await expect(bucket).toContainText('2 KB · 1 files')

  await bucket.getByRole('button', { name: 'Delete' }).click()
  await olena.getByRole('dialog').getByRole('button', { name: 'Delete' }).click()
  await expect(bucket).toHaveCount(0)
  await expect(olena.getByTestId('used')).toHaveText('1 KB')

  await olena.getByRole('link', { name: 'Devices' }).click()
  const device = olena.getByRole('listitem').filter({ hasText: 'RustyBucket on Pixel 8' })
  await device.getByRole('button', { name: 'Revoke' }).click()
  await olena.getByRole('dialog').getByRole('button', { name: 'Revoke' }).click()
  await expect(olena.getByText('No apps are signed in.')).toBeVisible()
  const denied = await context.request.get('/api/v1/account', { headers: { Authorization: `Bearer ${phone}` } })
  expect(denied.status()).toBe(401)
  await context.close()
})

test('an administrator edits and deletes users', async ({ page }) => {
  await setUp(page)
  await page.getByRole('link', { name: 'Users' }).click()
  await page.getByRole('button', { name: 'Add user' }).click()
  await page.getByRole('dialog').getByLabel('Username').fill('taras')
  await page.getByRole('dialog').getByLabel('Password').fill('short')
  await page.getByRole('dialog').getByRole('button', { name: 'Add user' }).click()
  await expect(page.getByRole('alert')).toHaveText('The password needs 8–128 characters.')
  await page.getByRole('dialog').getByLabel('Password').fill('taras-password')
  await page.getByRole('dialog').getByRole('button', { name: 'Add user' }).click()

  const taras = page.getByRole('listitem').filter({ hasText: 'taras' })
  await expect(taras).toContainText('no limit')
  await taras.getByRole('button', { name: 'Edit' }).click()
  await page.getByRole('dialog').getByLabel('Disabled').check()
  await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()
  await expect(taras.getByText('Disabled')).toBeVisible()
  const login = await page.request.post('/api/v1/sign-in', {
    data: { username: 'taras', password: 'taras-password', device_name: 'x' },
  })
  expect(login.status()).toBe(403)

  // Nobody can lock themselves out.
  const admin = page.getByRole('listitem').filter({ hasText: 'admin' })
  await expect(admin.getByRole('button', { name: 'Delete' })).toHaveCount(0)
  await admin.getByRole('button', { name: 'Edit' }).click()
  await page.getByRole('dialog').getByLabel('Can manage users').uncheck()
  await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()
  await expect(page.getByRole('alert')).toContainText('own administrator rights')
  await page.keyboard.press('Escape')

  await taras.getByRole('button', { name: 'Delete' }).click()
  await page.getByRole('dialog').getByRole('button', { name: 'Delete' }).click()
  await expect(taras).toHaveCount(0)
})

test('a user changes password and language, then signs out', async ({ page }) => {
  await setUp(page)
  await page.getByRole('link', { name: 'Account' }).click()
  await page.getByLabel('Current password').fill('admin-password')
  await page.getByLabel('New password').fill('better-password')
  await page.getByRole('button', { name: 'Change password' }).click()
  await expect(page.getByRole('status')).toHaveText('Password changed')

  await page.getByRole('button', { name: 'Українська' }).click()
  await expect(page.getByRole('heading', { name: 'Обліковий запис' })).toBeVisible()
  await page.getByRole('button', { name: 'Вийти' }).click()
  await expect(page.getByRole('heading', { name: 'Вхід' })).toBeVisible()
  await page.getByLabel('Логін').fill('admin')
  await page.getByLabel('Пароль').fill('better-password')
  await page.getByRole('button', { name: 'Увійти' }).click()
  await expect(page.getByRole('heading', { name: 'Сховище' })).toBeVisible()
})
