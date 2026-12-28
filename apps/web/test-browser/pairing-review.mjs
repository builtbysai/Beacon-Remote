import assert from "node:assert/strict";

export async function reviewPairing({
  browser,
  click,
  key,
  waitFor,
  screenshot,
  origin,
  setMode,
  releaseCreate,
  releaseStatus,
  fixture,
}) {
  async function waitFixture(predicate) {
    for (let attempt = 0; attempt < 50; attempt++) {
      if (predicate(fixture())) return;
      await new Promise((done) => setTimeout(done, 100));
    }
    throw new Error("Pairing fixture did not reach the expected state");
  }
  await browser.goto(`${origin}/#computers`);
  await browser.evaluate(
    "Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async value=>{window.fixtureClipboard=value}}})",
  );
  await click(".heading > button");
  await waitFor(
    "document.querySelector('.pairing-code-copy [aria-label]')?.textContent.includes('/add#')",
  );
  assert.equal(
    await browser.evaluate("document.activeElement.id"),
    "pairing-title",
  );
  await click(".pairing-code-copy");
  assert.equal(
    await browser.evaluate("window.fixtureClipboard"),
    await browser.evaluate(
      "location.protocol+'//'+document.querySelector('.pairing-code-copy code').textContent",
    ),
  );
  for (const [width, height] of [
    [1440, 900],
    [1920, 1080],
    [1024, 600],
    [768, 600],
    [390, 640],
    [320, 480],
    [844, 390],
    [640, 240],
  ]) {
    await browser.command("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile: false,
    });
    assert.equal(
      await browser.evaluate(
        "document.documentElement.scrollWidth<=innerWidth",
      ),
      true,
      `Pairing overflow ${width}x${height}`,
    );
    await click(".dialog-top h2");
    if (width === 1440 || width === 320)
      await screenshot(`pairing-waiting-${width}`);
  }
  // The code field for the other way round is always there; the QR code only when asked for.
  assert.equal(
    await browser.evaluate(
      "!!document.querySelector('#device-code')&&!document.querySelector('.pairing-qr')",
    ),
    true,
  );
  await click(".pairing-more button");
  await waitFor("document.querySelector('.pairing-qr')");
  await screenshot("pairing-qr");
  setMode("waiting");
  await click(".dialog-close");
  await waitFor("!document.querySelector('.pairing-panel')");
  setMode("unavailable");
  await click(".heading > button");
  await waitFor(
    "document.querySelector('.pairing-panel [role=status]')?.textContent==='This code is no longer available.'",
  );
  assert.equal(
    await browser.evaluate("!!document.querySelector('.pairing-code-copy')"),
    false,
  );
  await click(".dialog-close");
  await waitFor("!document.querySelector('.pairing-panel')");
  setMode("waiting");
  await waitFor(
    "document.activeElement===document.querySelector('.heading > button')",
  );

  setMode("expired");
  await click(".heading > button");
  await waitFor(
    "document.querySelector('.pairing-panel [role=status]')?.textContent==='This code expired.'",
  );
  assert.equal(
    await browser.evaluate("!!document.querySelector('.pairing-code-copy')"),
    false,
  );
  setMode("hold-status");
  await click(".pairing-again");
  await waitFixture((state) => state.heldStatuses > 0);
  setMode("claim-on-cancel");
  await click(".dialog-close");
  await waitFor("!document.querySelector('.pairing-panel')");
  // The computer used the code just before the window was closed: it is in the list all the same.
  await waitFor(
    "document.querySelector('.device-name')?.textContent.includes('New fixture computer')",
  );
  releaseStatus();

  setMode("claim");
  await click(".heading > button");
  await waitFor(
    "document.querySelector('#pairing-title')?.textContent==='It’s paired'",
  );
  await screenshot("pairing-completed");
  // The phone's Back closes the window and stays on the page.
  await browser.evaluate("history.back()");
  await waitFor("!document.querySelector('.pairing-panel')");
  assert.equal(await browser.evaluate("location.hash"), "#computers");

  setMode("late-create");
  const before = fixture().pairingCancels;
  await click(".heading > button");
  await waitFixture((state) => state.heldCreates > 0);
  await click(".dialog-close");
  await waitFor("!document.querySelector('.pairing-panel')");
  setMode("waiting");
  releaseCreate();
  await waitFixture((state) => state.pairingCancels > before);
  assert.equal(
    await browser.evaluate("!!document.querySelector('.pairing-panel')"),
    false,
  );

  setMode("status-error");
  await click(".heading > button");
  await waitFor(
    "document.querySelector('.pairing-panel [role=alert]')?.textContent.includes('Couldn’t check pairing')",
  );
  setMode("waiting");
  await waitFor("!document.querySelector('.pairing-panel [role=alert]')");
  await browser.evaluate("document.querySelector('.dialog-close').focus()");
  await key(" ", "Space");
  await waitFor("!document.querySelector('.pairing-panel')");

  // A computer opened the site to ask: the code leaves the address, survives a reload, and only Add answers it.
  const asking =
    "document.querySelector('#approve-title')?.textContent==='Add New fixture computer?'";
  await browser.command("Emulation.setDeviceMetricsOverride", {
    width: 1280,
    height: 900,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await browser.goto(`${origin}/?asked#pair=AB3K-9PQ2`);
  await waitFor(asking);
  assert.equal(await browser.evaluate("location.hash"), "#computers");
  assert.equal(
    await browser.evaluate(
      "document.querySelector('[aria-label=\"Code on the computer\"]').textContent",
    ),
    "AB3K-9PQ2",
  );
  await screenshot("approve-computer");
  await browser.goto(`${origin}/?again#computers`);
  await waitFor(asking);
  await click(".approve-actions button.secondary");
  await waitFor("!document.querySelector('.pairing-panel')");
  await browser.goto(`${origin}/?asked-again#pair=AB3K-9PQ2`);
  await waitFor(asking);
  await click(".approve-actions button");
  await waitFor(
    "document.querySelector('#approve-title')?.textContent==='New fixture computer is added'",
  );
  await screenshot("approve-computer-added");
  await browser.goto(`${origin}/?ended#pair=ZZZZ-9999`);
  await waitFor(
    "document.querySelector('#approve-title')?.textContent==='This request has ended'",
  );
  await click(".pairing-heading button");
  await waitFor("!document.querySelector('.pairing-panel')");

  // What the new device sees at that address.
  await browser.goto(`${origin}/add#AB3K-9PQ2`);
  await waitFor(
    "document.querySelector('.add-device a[href^=\"beaconremote:\"]')",
  );
  assert.match(
    await browser.evaluate(
      "document.querySelector('.add-device a[href^=\"beaconremote:\"]').getAttribute('href')",
    ),
    /code=AB3K-9PQ2&server=/,
  );
  await screenshot("add-device");
  await browser.goto(`${origin}/add?none`);
  await waitFor(
    "document.querySelector('.add-device h1')?.textContent==='This address has no code'",
  );
}
