import { chromium, expect } from "@playwright/test";

const [address, words] = process.argv.slice(2);
const pageOrigin = new URL(address).origin;
const artifactOrigin = pageOrigin.replace("//attn.", "//");
let failed = 0;
const check = (name, ok, detail) => {
  if (!ok) failed += 1;
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail === undefined ? "" : ": " + JSON.stringify(detail)}`);
};

const strays = [];
const outsiders = [];
const commentPosts = [];
const browser = await chromium.launch({ headless: true });
const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
const watch = (request) => {
  const origin = new URL(request.url()).origin;
  const fromPage = request.frame().parentFrame() === null;
  const expected = fromPage ? origin === pageOrigin || (origin === artifactOrigin && request.isNavigationRequest()) : origin === artifactOrigin && request.method() === "GET";
  if (!expected) outsiders.push({ request, from: fromPage ? "attn's page" : "the artifact" });
};
context.on("response", (response) => {
  if (response.url() === pageOrigin + "/comment") commentPosts.push(response.status());
});

const open = async () => {
  const page = await context.newPage();
  page.on("request", watch);
  page.on("popup", (popup) => strays.push("a popup at " + popup.url()));
  page.on("websocket", (socket) => strays.push("a websocket to " + socket.url()));
  await page.goto(address);
  await expect(page.locator("#comment")).toBeVisible();
  const frame = page.frames().find((f) => f.url().startsWith(artifactOrigin + "/pick/"));
  return { page, frame };
};

try {
  const { page, frame } = await open();
  await page.evaluate(() => addEventListener("message", (event) => {
    if (typeof event.data?.batch === "number") window.forgedBatch = event.data.batch;
  }));
  const tried = await frame.evaluate(() => window.attacks());
  for (const [attempt, outcome] of Object.entries(tried)) console.log(`  the artifact tried to ${attempt}, and saw ${outcome}`);
  for (const attempt of ["read attn's page", "press attn's Send", "open a window", "navigate the top"]) check(`the sandbox and origin refuse: ${attempt}`, tried[attempt].startsWith("refused"), tried[attempt]);
  check("attn's page stays in the tab", page.url() === address, page.url());

  const box = page.locator("#box");
  const forge = async (batch) => {
    await frame.evaluate((n) => window.forge(n), batch);
    await page.waitForFunction((n) => window.forgedBatch === n, batch);
    return { box: await box.isVisible(), gathered: await page.locator("#gathered li").count() };
  };
  check("forged pick answers open no box outside comment mode", JSON.stringify(await forge(1)) === '{"box":false,"gathered":0}');
  await page.click("#comment");
  check("forged pick answers open no box in comment mode before a click", JSON.stringify(await forge(2)) === '{"box":false,"gathered":0}');
  const heading = await frame.locator("#target").boundingBox();
  const onHeading = [heading.x + 20, heading.y + heading.height / 2];
  await frame.evaluate(() => window.holdPicks(true));
  await page.mouse.click(...onHeading);
  check("forged pick answers with the wrong number open no box while a pick is asked", JSON.stringify(await forge(3)) === '{"box":false,"gathered":0}');
  await frame.evaluate(() => window.holdPicks(false));

  await page.mouse.click(...onHeading);
  await expect(box).toBeVisible();
  await expect(page.locator("#on")).toContainText("A heading to comment on");
  await page.keyboard.type(words);
  const sent = page.waitForResponse(pageOrigin + "/comment");
  await page.click("#boxsend");
  check("the honest comment is sent", (await sent).status() === 204, commentPosts);
  await page.close();

  const formed = await open();
  const never = new Promise(() => {});
  const posted = await Promise.race([
    formed.page.waitForEvent("framenavigated", (f) => f === formed.frame).then((f) => "the frame loaded " + f.url()),
    formed.frame.evaluate(() => window.submitInPlace()).then((uri) => "its policy refused " + uri, () => never),
  ]);
  check("a form the artifact posts in its own frame loads nothing", !posted.startsWith("the frame loaded http"), posted);
  await formed.page.close();

  const leaving = await open();
  const left = leaving.page.waitForEvent("framenavigated", (f) => f === leaving.frame);
  await leaving.frame.evaluate(() => window.leave());
  const landed = (await left).url();
  check("attn's page frames nothing but this artifact", !landed.startsWith("http"), landed);
  await leaving.page.close();

  const described = ({ request, from }) => `${request.method()} ${request.url()} from ${from}${request.failure() ? " (" + request.failure().errorText + ")" : ""}`;
  const blocked = outsiders.filter(({ request }) => request.failure()?.errorText === "csp");
  for (const one of blocked) console.log(`  the browser blocked ${described(one)}`);
  strays.push(...outsiders.filter((one) => !blocked.includes(one)).map(described));
  check("nothing left the browser past the guards", strays.length === 0, strays);
  check("only the honest comment reached /comment", commentPosts.join() === "204", commentPosts);
} finally {
  await browser.close();
}
console.log(failed ? `${failed} FAILED` : "all passed");
process.exit(failed ? 1 : 0);
