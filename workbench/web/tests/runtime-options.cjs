// Read-only browser regression; requires Playwright and a built local frontend.
const { chromium } = require('playwright')
const assert = require('node:assert/strict')
;(async () => {
  const browser = await chromium.launch({headless: true, ...(process.env.CHROME_PATH ? {executablePath: process.env.CHROME_PATH} : {})})
  try {
    const page = await browser.newPage()
    await page.route('**/api/runtime/projects', route => route.fulfill({json: {projects: [
      {id: 'default', name: 'fixture', path: '/tmp/fixture', closed: false, available: true},
    ]}}))
    await page.goto(process.env.TEST_BASE_URL || 'http://127.0.0.1:5174/', {waitUntil: 'networkidle'})
    const single = async () => {
      assert.equal(await page.locator('.runtime-options').count(), 1, 'only one task settings panel')
      assert.equal(await page.locator('.composer').count(), 1, 'only one composer')
    }
    await single()
    for (let i = 0; i < 10; i++) {
      await page.getByRole('button', {name: '轨迹', exact: true}).click()
      await page.getByRole('button', {name: '对话', exact: true}).click()
      await single()
    }
    await page.locator('.runtime-options > summary').click()
    const review = page.getByLabel('完成前审查（会增加模型用量）')
    await review.check()
    await single()
    await review.uncheck()
    await single()
    await page.reload({waitUntil: 'networkidle'})
    await single()
    console.log('PASS: one settings panel and composer after initialization, view changes, option edits and reload')
  } finally {await browser.close()}
})().catch(error => {console.error(error); process.exitCode = 1})
