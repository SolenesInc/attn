import { chromium, expect } from "@playwright/test";

const [address] = process.argv.slice(2);
const browser = await chromium.launch({ headless: true });
try {
  const page = await browser.newPage();
  await page.goto(address);
  await expect(page.locator("#comment")).toBeVisible();
  console.log("Comment shows");
  await expect(page.locator("#comment")).toBeHidden();
  console.log("Comment hides");
} finally {
  await browser.close();
}
