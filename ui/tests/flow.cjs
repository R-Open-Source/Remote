// Run with a local Playwright install, e.g. node ui/tests/flow.cjs.
// BROWSER=webkit selects WebKit. BROWSER_BINARY overrides the executable.
// PREVIEWS=1 also saves the two initial screens. No external connections.
const { chromium, webkit } = require("playwright-core");
const { pathToFileURL } = require("node:url");
const { resolve } = require("node:path");
const { mkdirSync } = require("node:fs");
const assert = require("node:assert/strict");

const index = pathToFileURL(resolve(__dirname, "../index.html")).href;
const previewDir = process.env.PREVIEW_DIR || resolve(__dirname, "../../dist/previews");
const engine = process.env.BROWSER === "webkit" ? webkit : chromium;
const errors = [];
// WebKit screenshots inject an inline "body {}" stylesheet for animation
// synchronization. Keep the real application CSP enabled in both engines.
const previews = process.env.PREVIEWS && engine === chromium;

async function run(browser, platform, width, height) {
  const mobile = platform === "iOS" || platform === "Android";
  const context = await browser.newContext({ viewport: { width, height }, hasTouch: mobile, offline: true });
  const page = await context.newPage();
  page.setDefaultTimeout(3000);
  page.on("pageerror", e => errors.push(e.message));
  page.on("console", msg => { if (msg.type() === "error") errors.push(msg.text()); });
  await page.addInitScript(platform => {
    window.sent = [];
    const bridge = { postMessage(data) { window.sent.push(JSON.parse(data)); } };
    if (platform === "Windows") {
      window.chrome ||= {};
      window.chrome.webview = bridge;
    } else if (platform === "Android") {
      window.RemoteNative = bridge;
    } else {
      window.webkit = { messageHandlers: { remote: bridge } };
    }
  }, platform);
  await page.goto(index);
  // Inline SVG references are resolved against the entire document, even
  // when their definitions live in different views.
  assert.deepEqual(await page.evaluate(() => {
    const issues = [];
    const ids = new Set();
    for (const {id} of document.querySelectorAll("[id]")) {
      if (ids.has(id)) issues.push("duplicate " + id);
      ids.add(id);
    }
    for (const node of document.querySelectorAll("[clip-path]")) {
      const clip = node.getAttribute("clip-path").match(/^url\(#(.+)\)$/)?.[1];
      if (document.getElementById(clip)?.localName !== "clipPath") issues.push("invalid clip " + clip);
    }
    for (const use of document.querySelectorAll('svg use[href^="#"]')) {
      const id = use.getAttribute("href").slice(1);
      if (!ids.has(id)) issues.push("missing " + id);
    }
    return issues;
  }), []);
  const events = () => page.evaluate(() => window.sent.splice(0));
  const click = selector => page.locator(selector).click();
  const state = (phase, data = {}) => page.evaluate(values => window.remoteEvent(values),
    { type: "state", platform, phase, control: false, rift: false, user: "", issuer: "", message: "", ...data });
  assert.deepEqual(await events(), [{ type: "ready" }]);
  await state("offline");
  assert(await page.locator("#offline").isVisible());
  const logo = page.locator(".brand img");
  assert(await logo.isVisible());
  assert(await logo.evaluate(img => img.complete && img.naturalWidth >= img.width &&
    img.naturalWidth === img.naturalHeight));
  assert.equal(await page.inputValue("#issuer"), "");
  assert.equal(await page.getAttribute("#issuer", "placeholder"), null);
  assert.equal(await page.locator("#setup header").count(), 0);
  assert(!(await page.isVisible("#recent")));
  assert(!(await page.locator("#offline").innerText()).includes("Remote"));
  assert(await page.isVisible("#searchLan"));
  if (previews && (platform === "macOS" || platform === "iOS")) {
    mkdirSync(previewDir, { recursive: true });
    await page.screenshot({ caret: "initial", path: resolve(previewDir, (mobile ? "phone" : "desktop") + ".png") });
  }
  async function checkForm(name) {
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth));
    const buttons = page.locator("#panel .buttons:visible > button");
    if (await buttons.count() === 2) {
      const [a, b] = await Promise.all([buttons.first().boundingBox(), buttons.last().boundingBox()]);
      assert.equal(a.y, b.y);
      assert.equal(a.height, b.height);
    }
    if (previews) {
      mkdirSync(previewDir, { recursive: true });
      await page.screenshot({ caret: "initial", path: resolve(previewDir, platform + "-" + name + ".png"), fullPage: true });
    }
  }
  for (const invalid of ["http://reign.example.net", "route://user:pass@evil.test", "route://id/unpaired",
      "route://demo?token=123", "route://host/path", ""]) {
    await page.fill("#issuer", invalid);
    await click("#signin .primary");
    assert.equal((await events()).length, 0);
    assert(!(await page.isVisible("#password")));
  }
  assert(!(await page.innerText("#status")).includes("192.168."));
  const lan = (request, addresses, done = true) => page.evaluate(
    msg => window.remoteEvent(msg), { type: "lan", request, addresses, done });
  const hit = "route://192.168.123.42:8788";
  await page.fill("#issuer", "keep-me");
  await click("#searchLan");
  assert.deepEqual(await events(), [{ type: "discoverLan", request: 1 }]);
  assert(await page.isVisible("#lanSpinner"));
  await lan(1, [hit], false);
  assert.equal(await page.locator("#lanList button").count(), 1);
  await page.keyboard.press("Escape");
  assert.deepEqual(await events(), [{ type:"cancelLan", request:1 }]);
  assert.equal(await page.inputValue("#issuer"), "keep-me");
  await click("#searchLan");
  assert.deepEqual(await events(), [{ type:"discoverLan", request:2 }]);
  await lan(1, [hit]);
  assert.equal(await page.locator("#lanList button").count(), 0);
  await lan(2, []);
  assert(await page.isVisible("#lanRetry"));
  assert(!(await page.isVisible("#lanSpinner")));
  assert.match(await page.innerText("#lanStatus"), /未找到/);
  await click("#lanRetry");
  assert.deepEqual(await events(), [{ type:"discoverLan", request:3 }]);
  await lan(3, [hit,hit], false);
  await lan(3, [hit,"route://192.168.123.29:8788"]);
  assert.equal(await page.locator("#lanList button").count(), 2);
  await checkForm("lan");
  await click("#lanList button:first-child");
  assert(!(await page.isVisible("#lan")));
  assert.equal(await page.inputValue("#issuer"),hit);
  assert.deepEqual(await events(), []);
  await click("#signin .primary");
  assert.deepEqual(await events(), [{ type:"login",issuer:hit }]);
  await click("#searchLan");
  assert.deepEqual(await events(), [{ type:"discoverLan", request:4 }]);
  await lan(4, [hit], false);
  await click("#lanList button");
  assert.deepEqual(await events(), [{type:"cancelLan", request:4}]);
  await lan(4, [hit]);
  assert(!(await page.isVisible("#lan")));
  await click("#searchLan");
  await events();
  await state("login");
  assert(!(await page.isVisible("#lan")));
  assert.deepEqual(await events(), [{type:"cancelLan", request:5}]);
  await state("offline");
  const address = "route://reign.example.net:8788";
  const pin = "a3c00ca156b3eda9".repeat(4);
  assert.equal(await page.isVisible("#scanCode"), mobile);
  if (mobile) {
    await click("#scanCode");
    assert.deepEqual(await events(), [{ type: "scan" }]);
  }
  const rawLink = "route://enc/v1/" + "A".repeat(1770) + "#reign-v1=opaque&sha256=" + pin;
  for (const value of [address + "#sha256=" + pin, "route://test#fragment", rawLink]) {
    await page.fill("#issuer", value);
    await click("#signin .primary");
    assert.deepEqual(await events(), [{ type: "link", value }]);
    assert.equal(await page.inputValue("#issuer"), "");
  }
  await state("review", { issuer: "route://id/7KMP4WQ8NX2B9RDF", linkKind: "device", serverPin: pin, attempt: "qr" });
  assert(!(await page.isVisible("#operatorPin")));
  assert(!(await page.isVisible("#password")));
  await checkForm("review");
  assert.deepEqual(await events(), []);
  await click("#confirmLink");
  assert.deepEqual(await events(), [{ type:"confirmLink",attempt:"qr" }]);
  await state("offline");
  await page.fill("#issuer", address);
  await state("offline");
  await click("#signin .primary");
  assert.deepEqual(await events(), [{ type: "login", issuer: address }]);
  await state("login");
  await click("#login .stop");
  assert.deepEqual(await events(), [{ type: "stop" }]);
  await state("trust", { serverPin: pin, issuer: address, attempt: "a" });
  await checkForm("trust");
  assert.equal(await page.locator("#serverPin span").count(), 8);
  assert.equal(await page.textContent("#serverPin"), pin);
  assert(!(await page.isVisible("#password")));
  await click("#verifyServer .primary");
  assert.deepEqual(await events(), []);
  await page.fill("#operatorPin", pin);
  await click("#verifyServer .primary");
  assert.deepEqual(await events(), [{ type: "trust", pin, attempt: "a" }]);
  const consent = { issuer: address, application: mobile ? "Remote 移动端" : "Remote 桌面端",
    permissions: [{ id: "offline_access", label: "保持登录，最长 30 天" },
      { id: "profile", label: "读取账号基本资料" },
      { id: "remote:connect", label: "配对同一账号的设备并中继加密数据，屏幕共享和控制需被控设备确认" }],
    attempt: "b" };
  await state("credentials", consent);
  assert(!await page.isVisible("#loginQuickOption"));
  await checkForm("credentials");
  assert.equal(await page.locator("#scopes li").count(), 3);
  await page.fill("#username", "remote");
  await page.fill("#password", "demo-password");
  await click("#authorize .primary");
  assert.deepEqual(await events(), [{ type: "authenticate", attempt:"b", username:"remote", password:"demo-password" }]);
  assert.equal(await page.inputValue("#password"), "");
  await state("credentials",{...consent, acceptsQuick:true});
  assert.equal(await page.isVisible("#loginQuickOption"), !mobile);
  if (!mobile) {
    assert(!await page.isChecked("#loginQuick"));
    await click("#loginQuickOption");
    await page.fill("#username","remote");
    await page.fill("#password","test-only");
    await click("#authorize .primary");
    assert.deepEqual(await events(),[{type:"authenticate",attempt:"b",username:"remote",password:"test-only",allowQuick:true}]);
    assert(!await page.isChecked("#loginQuick"));
  }
  await page.fill("#password", "do-not-retain");
  await state("offline", { savedAddress: address });
  assert.equal(await page.inputValue("#password"), "");
  await click("#showPairing");
  assert.deepEqual(await events(), [{type:"deviceKey"}]);
  const devicePublic = "a".repeat(43);
  await state("offline", { devicePublic });
  assert.equal(await page.inputValue("#devicePublic"), devicePublic);
  await checkForm("pairing");
  const offer = '{"format":2}';
  await page.fill("#offer", offer);
  await page.fill("#pairPin", pin);
  await click("#importPairing .primary");
  assert.deepEqual(await events(), [{ type:"login", pin, offer }]);
  await state("credentials", { ...consent, application: "<test>", permissions:[{id:"test",label:"<img>"}] });
  assert.equal(await page.locator("#scopes img").count(), 0);
  assert.equal(await page.inputValue("#offer"), "");
  await click("#authorize .stop");
  assert.deepEqual(await events(), [{type:"stop"}]);
  const boundId = "route://id/" + "d".repeat(43);
  await state("offline");
  await page.fill("#issuer", "");
  await state("offline", {savedAddress:address, devicePublic, boundId});
  assert.equal(await page.inputValue("#issuer"), "");
  await click("#recent");
  await click("#useSaved");
  assert.equal(await page.inputValue("#issuer"), address);
  await click("#recent");
  await click("#useId");
  assert.equal(await page.inputValue("#issuer"), boundId);
  await page.fill("#issuer", "still-typing");
  await state("offline", {savedAddress:boundId, devicePublic, boundId});
  assert.equal(await page.inputValue("#issuer"), "still-typing");
  await click("#recent");
  assert(!(await page.isVisible("#useId")));
  await click("#useSaved");
  await click("#signin .primary");
  assert.deepEqual(await events(), [{type:"login",issuer:boundId}]);
  await click("#recent");
  await click("#forget");
  assert.deepEqual(await events(), []);
  await click("#confirmForget");
  assert.deepEqual(await events(), [{type:"forget",confirm:true}]);
  const roster = {
    user:"Ran", issuer:"route://reign.home:8788", deviceName:mobile ? "我的手机" : "书房的电脑",
    quickLogin: mobile ? undefined : {mode:"off"},
    directory:"ready", devices: [
      {name:"客厅的 MacBook Pro", platform:"macOS", id:"mac", status:"online"},
      {name:"阳台工作站", platform:"Windows", id:"win", status:"online"},
      {name:"Pixel 9 Pro", platform:"Android", id:"pixel", status:"online"},
      {name:"iPhone 16 Pro", platform:"iOS", id:"ios", status:"offline",lastLogin:1798914801}
    ]
  };
  const compact = width <= 680;
  const back = async () => { if (compact) await click("#allDevices"); };
  await state("idle", roster);
  assert.equal(await page.locator("#code, #join, #host, #assist, #accountServer").count(),0);
  assert.equal(await page.textContent("#accountName"), "Ran");
  assert(!/reign\.home|route:\/\/|共享码|临时协助/.test(await page.textContent("#idle")));
  assert(!await page.isVisible("#setup"));
  assert.equal(await page.locator("#deviceList .device").count(), 5);
  assert.equal(await page.textContent("#selectedName"), "客厅的 MacBook Pro");
  assert.deepEqual(await events(), []);
  assert.equal(await page.isDisabled("#accountProfile"), mobile);
  assert.equal(await page.locator(".endpoint").allTextContents().then(a => a.join("")), "");
  if (!mobile) {
    await click("#accountProfile");
    assert(!await page.isChecked("#quickToggle"));
    assert(!/reign\.home|route:\/\//.test(await page.textContent("#accountOptions")));
    await click("#quickOption");
    assert.deepEqual(await events(), [{type:"quickLogin",enabled:true}]);
    const showConfig = quickLogin => state("idle", {...roster,quickLogin});
    await showConfig({mode:"off",message:"当前 Reign 未开放快捷登录，请在 Rift 中登录。"});
    assert(await page.isVisible("#quickStatus"));
    assert(!await page.isChecked("#quickToggle"));
    await click("#quickOption");
    assert.deepEqual(await events(), [{type:"quickLogin",enabled:true}]);
    await showConfig({mode:"password"});
    assert(await page.isVisible("#quickVerify"));
    await page.fill("#quickPassword","temporary-test");
    await click("#quickVerify button");
    assert.equal(await page.inputValue("#quickPassword"),"");
    assert.deepEqual(await events(), [{type:"quickLogin",enabled:true,password:"temporary-test"}]);
    await showConfig({mode:"on"});
    assert(await page.isChecked("#quickToggle"));
    await click("#accountOptions [data-dismiss]");
    const ask = (nonce, expires = Math.floor(Date.now()/1000)+90) => showConfig({
      mode:"on",request:{username:"Ran",name:"Rift",clientId:"rift-desktop",digits:"061239",expires,nonce,
        permissions:[["profile","读取账号资料"],["offline_access","保持登录"],["rift:connect","连接设备"],
          ["rift:sync","同步连接库"],["rift:manage","管理连接库"]].map(([id,label]) => ({id,label}))}
    });
    await ask("expired", 1);
    assert(!await page.isVisible("#quickRequest"));
    await ask("first");
    assert.equal(await page.textContent("#quickDigits"),"061 239");
    assert.equal(await page.locator("#quickPermissions li").count(),5);
    assert(await page.locator("#quickDeny").evaluate(el => el === document.activeElement));
    assert.deepEqual(await events(), []);
    if (previews) await page.screenshot({path:resolve(previewDir,platform+"-quick-"+width+".png")});
    await page.keyboard.press("Escape");
    assert.deepEqual(await events(),[{type:"quickDecide",nonce:"first",approve:false}]);
    await ask("first");
    assert(!await page.isVisible("#quickRequest"));
    await ask("second");
    await click("#quickApprove");
    assert.deepEqual(await events(),[{type:"quickDecide",nonce:"second",approve:true}]);
    await ask("third");
    await state("waiting",{role:"viewer"});
    assert(!await page.isVisible("#quickRequest"));
    assert.equal(await page.textContent("#quickDigits"),"");
    assert.deepEqual(await events(),[]);
    await state("idle",roster);
  }
  const checkHeight = async () => {
    const dims = await page.evaluate(() => ["html", "#devicePane", "#idle"].map(s => {
      const e = document.querySelector(s);
      return [s, e.scrollHeight - e.clientHeight, e.scrollWidth - e.clientWidth];
    }));
    for (const [q, vertical, horizontal] of dims) {
      assert(vertical <= 1 && horizontal <= 1, JSON.stringify({platform, width, height, q, vertical, horizontal}));
    }
  };
  await checkHeight();
  if (previews) {
    await page.waitForTimeout(190);
    await page.screenshot({ path: resolve(previewDir, platform + "-devices.png") });
  }
  await click('[data-id="mac"]');
  await checkHeight();
  assert(await page.isVisible("#connectDevice"));
  await click("#viewSetting");
  await click("#connectDevice");
  assert.deepEqual(await events(), [{ type:"connectDevice", id:"mac", viewOnly:true }]);
  await back();
  await click('[data-id="win"]');
  assert.equal(await page.textContent("#selectedName"), "阳台工作站");
  assert(!await page.isChecked("#viewOnly"));
  await click("#connectDevice");
  assert.deepEqual(await events(), [{ type:"connectDevice", id:"win", viewOnly:false }]);
  const withStatus = (id, status) => state("idle", { ...roster, devices:roster.devices.map(d => d.id === id ? {...d, status} : d) });
  await withStatus("win", "busy");
  assert(await page.isDisabled("#connectDevice"));
  assert.equal(await page.textContent("#onlineStatus"), "连接中");
  await back();
  await click('[data-id="ios"]');
  assert(await page.isDisabled("#connectDevice"));
  await withStatus("ios", "online");
  assert(await page.isChecked("#viewOnly") && await page.isDisabled("#viewOnly"));
  await click("#connectDevice");
  assert.deepEqual(await events(), [{ type:"connectDevice", id:"ios", viewOnly:true }]);
  await back();
  await click('[data-id="local"]');
  assert(!await page.isVisible("#connectDevice"));
  await click("#editName");
  await page.fill("#nameField", "我的设备 2");
  await click("#rename button.primary");
  assert.deepEqual(await events(), [{ type:"renameDevice", name:"我的设备 2" }]);
  await back();
  await click("#refreshDevices");
  assert.deepEqual(await events(), [{type:"refreshDevices"}]);
  const many = Array.from({ length:31 }, (_, i) => ({
    id:"host" + i, name:"<img src=x>" + "很长的名字".repeat(6) + i, platform:"Windows", status:"online"
  }));
  await state("idle", { ...roster, devices:many });
  await checkHeight();
  assert(await page.locator("#deviceList").evaluate(e => e.scrollHeight > e.clientHeight && !e.querySelector("img")));
  assert((await page.locator("#logout").boundingBox()).y < height - 15);
  await click('[data-id="host30"]');
  assert((await page.textContent("#selectedName")).endsWith("30"));
  await back();
  await state("idle", { ...roster, devices:[] });
  assert.equal(await page.locator("#deviceList button").count(), 1);
  await state("idle", { ...roster, directory:"legacy", devices:[] });
  assert.match(await page.textContent("#localMessage"), /升级 Remote Server/);
  assert(!await page.isVisible("#connectDevice"));
  if (platform === "iOS") {
    await state("idle", { ...roster, incoming:roster.devices[0] });
    assert(await page.isVisible("#incoming"));
    await click("#broadcastNow");
    assert.deepEqual(await events(), [{type:"acceptCall"}]);
    await click("#rejectCall");
    assert.deepEqual(await events(), [{type:"stop"}]);
  }
  await state("waiting", { role:"viewer", peerName:"客厅的 MacBook Pro" });
  assert.match(await page.textContent("#waitingTitle"), /客厅的 MacBook Pro/);
  assert(!await page.isVisible("#incoming"));
  const verify = { role: "host", peer: "macOS", control: true, rift: true, fingerprint: "149F 00FA DF19" };
  await state("verify", { ...verify, peerName:"客厅的 MacBook Pro", serverProbe: true });
  const anchor = await page.locator("#approve").boundingBox();
  assert(anchor.y + anchor.height <= height + 1, JSON.stringify({platform,width,height,anchor}));
  assert.equal(await page.textContent("#verify .peer"), "客厅的 MacBook Pro");
  assert(await page.isVisible("#stunInfo"));
  assert.match(await page.textContent("#stunInfo"), /Remote Server.*Reign.*IP 和 UDP 端口/);
  await state("verify", { ...verify, stun: "stun.example.net:3478" });
  assert(await page.isVisible("#stunInfo"));
  assert.match(await page.textContent("#stunInfo"), /stun\.example\.net:3478.*IP 和端口/);
  await state("verify", verify);
  assert(!(await page.isVisible("#stunInfo")));
  assert.equal(await page.textContent("#stunInfo"), "");
  assert(!(await page.isChecked("#control")));
  assert(await page.isDisabled("#rift"));
  if (platform !== "iOS") {
    await click("#control");
    await click("#rift");
    await state("verify", verify);
    assert(await page.isChecked("#rift"));
  }
  await click("#approve");
  assert.deepEqual(await events(), [{ type: "approve", control: platform !== "iOS", rift: platform !== "iOS" }]);
  await state("connecting");
  await state("live", { ...verify, path: "P2P · QUIC" });
  await click("#sharing button");
  assert.deepEqual(await events(), [{ type: "stop" }]);

  await state("idle");
  await state("verify", { ...verify, role: "viewer" });
  await click("#approve");
  assert.deepEqual(await events(), [{ type: "approve" }]);
  const desktop = { role: "viewer", peer: "macOS", path: "Relay", control: true, rift: true };
  const frame = async () => {
    await page.evaluate(() => {
      const c = document.createElement("canvas");
      c.width = 640;
      c.height = 360;
      window.remoteEvent({ type: "frame", jpeg: c.toDataURL("image/jpeg").split(",")[1] });
    });
    await page.waitForSelector("#image");
  };
  await state("live", desktop);
  await frame();
  const screen = await page.locator("#image").boundingBox();
  assert(Math.abs(screen.width / screen.height - 16 / 9) < 0.01);
  assert(screen.width > 0 && screen.height > 0 && screen.width <= width && screen.height < height);
  const x = screen.x + screen.width / 2, y = screen.y + screen.height / 2;
  if (mobile) await page.touchscreen.tap(x, y);
  else await page.mouse.click(x, y);
  const pointer = (await events()).find(cmd => cmd.event.action === "down");
  assert(pointer && Math.abs(pointer.event.x - .5) < .01 && Math.abs(pointer.event.y - .5) < .01);
  // Drag past the edge. A pointer-up must reach the host, clamped to
  // the last visible pixel of the screen rather than the letterbox.
  await page.mouse.move(x, y);
  await page.mouse.down({ button: "right" });
  await page.mouse.move(2, height - 1, { steps: 4 });
  await page.mouse.up({ button: "right" });
  const up = (await events()).find(cmd => cmd.event?.action === "up");
  assert(up?.event.button === 2 && up.event.x >= 0 && up.event.x < .1 &&
    up.event.y > .9 && up.event.y <= 1);
  await page.dispatchEvent("#image", "wheel", { deltaX: 0, deltaY: 60 });
  assert((await events()).some(cmd => cmd.event?.kind === "scroll" && cmd.event.dy > 0));
  await page.keyboard.press("a");
  const key = (await events()).filter(cmd => cmd.event.kind === "key").map(cmd => cmd.event.down);
  assert.deepEqual(key, [true, false]);
  await click("#openRift");
  assert((await events()).some(cmd => cmd.type === "rift"));
  await click("#keyboardBtn");
  await page.fill("#text", "终端");
  await click("#sendText button");
  assert((await events()).some(cmd => cmd.event?.text === "终端"));
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  assert((await events()).some(cmd => cmd.event?.kind === "release"));
  await state("connecting");
  assert(!(await page.isVisible("#image")));
  await state("live", { ...desktop, peer: "Android", rift: false });
  await frame();
  await click("[data-action=home]");
  assert((await events()).some(cmd => cmd.event?.action === "home"));
  await state("idle");
  await state("live", { role: "viewer", peer: "iOS", path: "P2P · TCP" });
  await frame();
  assert(!(await page.isVisible("#openRift")) && !(await page.isVisible("#keyboardBtn")));
  await events();
  await page.mouse.click(x, y);
  await page.keyboard.press("a");
  assert.equal((await events()).length, 0);
  await click("#viewer .stop");
  assert.deepEqual(await events(), [{ type: "stop" }]);
  await state("idle");
  await click("#logout");
  assert.deepEqual(await events(), [{ type: "logout" }]);
  await context.close();
  console.log(platform + " bridge and UI OK (" + width + "×" + height + ")");
}

(async () => {
  const browser = await engine.launch({ executablePath: process.env.BROWSER_BINARY, ignoreDefaultArgs:["--hide-scrollbars"] });
  try {
    for (const args of [["macOS", 1040, 700], ["iOS", 390, 844], ["Android", 320, 568], ["Windows", 791, 324], ["Windows", 1186, 485]]) {
      await run(browser, ...args);
    }
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
})().catch(err => { console.error(err, errors); process.exitCode = 1; });
