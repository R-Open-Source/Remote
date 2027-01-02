"use strict";

(() => {
  const el = id => document.getElementById(id);
  const all = selector => [...document.querySelectorAll(selector)];
  const show = (id, visible) => { el(id).hidden = !visible; };
  const text = (id, value) => { el(id).textContent = value || ""; };
  const stage = el("stage"), canvas = el("image");
  const bridge = window.webkit?.messageHandlers?.remote || window.RemoteNative || window.chrome?.webview;
  let state = { phase: "offline" };
  const viewing = () => state.phase === "live" && state.role === "viewer";
  const interactive = () => viewing() && state.control && !canvas.hidden;
  const android = () => state.peer === "Android";
  let toastTimer;

  function notice(message) {
    clearTimeout(toastTimer);
    text("toast", message);
    show("toast", message);
    toastTimer = setTimeout(() => show("toast", false), 4500);
  }
  function send(type, data = {}) {
    if (!bridge) {
      notice("请从 Remote 应用中打开此页面");
      return;
    }
    bridge.postMessage(JSON.stringify({ type, ...data }));
  }
  function input(event) {
    if (interactive()) send("input", { event });
  }
  function status(message, error) {
    text("status", message);
    show("status", message);
    el("status").classList.toggle("error", error);
  }

  const issuer = el("issuer");
  let pairing = false;
  const pinValue = id => el(id).value.replace(/\s/g, "");
  const validPin = pin => /^[0-9a-f]{64}$/i.test(pin);

  function saved(open) {
    show("saved", open);
    el("recent").setAttribute("aria-expanded", String(open));
    if (open) show("forgetWarning", false);
  }
  function choose(address) {
    saved(false);
    status("");
    issuer.value = address;
    issuer.focus();
  }
  function suggestion(id, address) {
    const button = el(id);
    button.hidden = !address;
    button.replaceChildren();
    if (!address) return;
    const label = document.createElement("small");
    label.textContent = address === state.boundId ? "已配对的 ID" : "上次连接";
    const value = document.createElement("span");
    value.textContent = address;
    button.append(label, value);
  }
  el("recent").onclick = () => saved(el("saved").hidden);
  el("useSaved").onclick = () => choose(state.savedAddress);
  el("useId").onclick = () => choose(state.boundId);
  document.addEventListener("pointerdown", e => {
    if (!e.target.closest("#saved, #recent")) saved(false);
  });
  document.addEventListener("focusin", e => {
    if (!e.target.closest("#saved, #recent")) saved(false);
  });
  document.addEventListener("keydown", e => {
    if (e.key === "Escape" && !el("saved").hidden) {
      saved(false);
      el("recent").focus();
    }
  });
  issuer.oninput = () => status("");
  const lan = el("lan");
  let sequence = 0, search = null;
  function closeSearch() {
    if (!lan.open) return;
    if (search?.busy) send("cancelLan", { request: search.request });
    clearTimeout(search?.timer);
    search = null;
    lan.close();
    el("lanList").replaceChildren();
  }
  function startSearch() {
    if (state.phase !== "offline" || pairing || search?.busy) return;
    saved(false);
    show("forgetWarning", false);
    status("");
    search = { request: ++sequence, busy: true, seen: new Set() };
    el("lanList").replaceChildren();
    show("lanSpinner", true);
    show("lanRetry", false);
    text("lanStatus", "正在搜索附近的服务器…");
    if (!lan.open) lan.showModal();
    el("lanClose").focus();
    const request = search.request;
    search.timer = setTimeout(() => {
      if (search?.request === request && search.busy) {
        send("cancelLan", { request });
        searchResults({ request, addresses: [], done: true, message: "搜索超时，请检查本地网络权限。" });
      }
    }, 24000);
    send("discoverLan", { request });
  }
  function searchResults(event) {
    if (!lan.open || !search?.busy || event.request !== search.request) return;
    for (const address of event.addresses) {
      if (search.seen.has(address)) continue;
      search.seen.add(address);
      const button = document.createElement("button");
      button.type = "button";
      const icon = el("signin").querySelector(".address > svg").cloneNode(true);
      const arrow = icon.cloneNode(true);
      arrow.querySelector("use").setAttribute("href", "#arrowRight");
      button.append(icon, document.createTextNode(address.replace(/^route:\/\//, "")), arrow);
      button.onclick = () => { closeSearch(); choose(address); };
      el("lanList").append(button);
    }
    if (!event.done) return;
    clearTimeout(search.timer);
    search.busy = false;
    show("lanSpinner", false);
    show("lanRetry", true);
    text("lanStatus", search.seen.size ? "选择服务器填入地址" : event.message || "未找到服务器，请检查网络或手动输入地址。");
  }
  el("searchLan").onclick = el("lanRetry").onclick = startSearch;
  el("lanClose").onclick = closeSearch;
  lan.oncancel = e => { e.preventDefault(); closeSearch(); };
  lan.onclick = e => {
    if (e.target !== lan) return;
    const r = lan.getBoundingClientRect();
    if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom)
      closeSearch();
  };
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) closeSearch();
  });

  function switchPairing(active) {
    saved(false);
    pairing = active;
    show("direct", !active);
    show("pairing", active);
    show("forgetWarning", false);
    el("setup").dataset.phase = active ? "pairing" : "offline";
    if (!active) {
      el("offer").value = "";
      el("pairPin").value = "";
    }
    status("");
    window.scrollTo(0, 0);
  }

  el("signin").onsubmit = event => {
    event.preventDefault();
    if (state.phase !== "offline" || pairing || lan.open) return;
    saved(false);
    const value = issuer.value.trim();
    if (value.includes("#")) {
      issuer.value = "";
      return inspectLink(value);
    }
    const address = value.includes("://") ? value : "route://" + value;
    // The SDK validates the actual address. Never forward account URLs,
    // credentials, query strings, or an unbound permanent ID for discovery.
    if (!/^route:\/\/[^\s/?#@]+$/.test(address) && !(state.boundId && address === state.boundId)) {
      status(value.startsWith("route://id/") ? "请先在本机配对这个 ID。" :
        value ? "请检查地址或连接链接。" : "请输入地址或搜索局域网。", true);
      issuer.focus();
      return;
    }
    issuer.value = address;
    send("login", { issuer: address });
  };

  function inspectLink(value) {
    if (new TextEncoder().encode(value).length > 2300) return status("连接链接过长，请使用配对文件。", true);
    // Only the native SDK parses the fragment. Never navigate or normalize a QR link.
    send("link", { value });
  }
  el("scanCode").onclick = () => {
    if (state.phase === "offline" && !pairing) send("scan");
  };
  el("confirmLink").onclick = () => {
    if (state.phase === "review") send("confirmLink", { attempt: state.attempt });
  };

  el("showPairing").onclick = () => {
    switchPairing(true);
    if (!state.devicePublic) send("deviceKey");
  };
  el("backDirect").onclick = () => switchPairing(false);
  el("copyPublic").onclick = async () => {
    const field = el("devicePublic");
    if (!field.value) return;
    field.focus();
    field.select();
    try {
      if (!document.execCommand("copy")) throw Error();
      notice("已复制本机公钥");
    } catch {
      notice("已选中公钥，请手动复制");
    }
  };
  el("forget").onclick = () => {
    saved(false);
    show("forgetWarning", true);
    el("cancelForget").focus();
  };
  el("cancelForget").onclick = () => show("forgetWarning", false);
  el("confirmForget").onclick = () => {
    show("forgetWarning", false);
    issuer.value = "";
    send("forget", { confirm: true });
  };

  el("importPairing").onsubmit = event => {
    event.preventDefault();
    if (!pairing || state.phase !== "offline") return;
    const offer = el("offer").value.trim(), pin = pinValue("pairPin");
    if (offer.startsWith("route://")) {
      el("offer").value = "";
      return inspectLink(offer);
    }
    if (!state.devicePublic || !offer || new TextEncoder().encode(offer).length > 16384) {
      return status("请粘贴管理员为本机签发的完整配对配置，最大 16 KiB。", true);
    }
    if (!validPin(pin)) return status("请输入管理员提供的 64 位配对指纹。", true);
    send("login", { offer, pin });
  };
  el("verifyServer").onsubmit = event => {
    event.preventDefault();
    if (state.phase !== "trust") return;
    const pin = pinValue("operatorPin");
    if (!validPin(pin)) return status("请输入管理员提供的 64 位服务器指纹。", true);
    el("operatorPin").value = "";
    send("trust", { attempt: state.attempt, pin });
  };
  el("authorize").onsubmit = event => {
    event.preventDefault();
    if (state.phase !== "credentials") return;
    const username = el("username").value.trim(), password = el("password").value;
    if (!username || !password) return status("请输入账号和密码。", true);
    el("password").value = "";
    const allow = state.acceptsQuick && !el("loginQuickOption").hidden && el("loginQuick").checked;
    el("loginQuick").checked = false;
    send("authenticate", { attempt: state.attempt, username, password, ...(allow ? {allowQuick:true} : {}) });
  };

  function renderLogin(page, mobile) {
    const canApprove = page === "credentials" && !mobile && state.acceptsQuick === true;
    show("loginQuickOption", canApprove);
    if (!canApprove) el("loginQuick").checked = false;
    if (page === "offline") {
      if (pairing) el("setup").dataset.phase = "pairing";
      show("scanCode", mobile);
      show("recent", Boolean(state.savedAddress || state.boundId || state.devicePublic));
      suggestion("useSaved", state.savedAddress);
      suggestion("useId", state.savedAddress !== state.boundId && state.boundId);
      el("devicePublic").value = state.devicePublic || "";
      el("copyPublic").disabled = !state.devicePublic;
    } else if (page === "login") {
      text("progress", state.message || "正在连接 Reign");
    } else if (page === "trust" || page === "review" || page === "credentials") {
      if (pairing) {
        switchPairing(false);
        el("setup").dataset.phase = page;
      }
      const review = page === "review";
      const device = state.linkKind === "device";
      show("verifyServer", !review);
      show("reviewButtons", review);
      text("verifyTitle", review ? (device ? "确认设备专属码" : "确认服务器链接") : "核对服务器指纹");
      text("verifyHint", review
        ? "请核对" + (device ? "入口 ID 和配对指纹" : "服务器地址和根证书指纹") +
          "。仅在来源为可信管理页或已核实的管理员时继续。来源不明请取消。"
        : "首次连接，请通过可信渠道向管理员获取完整指纹，确认与下方一致。");
      all(".endpoint").forEach(item => { item.textContent = state.issuer; });
      el("serverPin").replaceChildren(...(state.serverPin?.match(/.{1,8}/g) || []).map(group => {
        const part = document.createElement("span");
        part.textContent = group;
        return part;
      }));
      if (page === "credentials") {
        text("authTitle", state.application + " 请求以下权限");
        el("scopes").replaceChildren(...state.permissions.map(permission => {
          const item = document.createElement("li");
          item.textContent = permission.label;
          item.title = permission.id;
          return item;
        }));
      }
    }
    if (page !== "credentials") {
      el("username").value = "";
      el("password").value = "";
      el("scopes").replaceChildren();
    }
    if (page !== "trust") el("operatorPin").value = "";
  }

  // Only the opaque ID is sent to the core. Display names are user-supplied
  // text, never HTML, addresses or authentication material.
  const home = el("idle");
  const list = el("deviceList");
  const rename = el("rename");
  const incoming = el("incoming");
  const accountOptions = el("accountOptions"), request = el("quickRequest");
  const profile = el("accountProfile"), quick = el("quickToggle");
  let quickTimer, shownRequest = "", submitted = "";
  const narrow = matchMedia("(max-width: 680px)");
  const platforms = { Windows: "pc", macOS: "mac", Android: "droid", iOS: "phone" };
  const statuses = { online: "在线", offline: "离线", busy: "连接中", unavailable: "未连接", loading: "同步中", legacy: "旧版服务" };
  const priority = { online: 0, busy: 1, offline: 2 };
  let selected = "", picked = false;
  const byId = id => (state.devices || []).find(row => row.id === id);
  function localDevice() {
    return { id: "local", name: state.deviceName || state.platform, platform: state.platform,
      status: state.directory === "ready" ? "online" : state.directory || "legacy" };
  }
  function tile(platform) {
    const badge = document.createElement("span");
    badge.className = "os-tile";
    badge.dataset.os = platform;
    const icon = el("refreshDevices").firstElementChild.cloneNode(true);
    icon.querySelector("use").setAttribute("href", "#" + (platforms[platform] || "display"));
    badge.append(icon);
    return badge;
  }
  function deviceRow(device) {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "device";
    row.dataset.id = device.id;
    row.dataset.status = device.status;
    row.title = device.name;
    const description = document.createElement("span");
    description.className = "rail-text";
    const name = document.createElement("strong");
    name.dir = "auto";
    name.textContent = device.name;
    const meta = document.createElement("small");
    const dot = document.createElement("i");
    dot.className = "dot";
    meta.append(dot, statuses[device.status] + " · " + device.platform);
    description.append(name, meta);
    row.append(tile(device.platform), description);
    if (device.id === "local") {
      const tag = document.createElement("span");
      tag.className = "local-tag";
      tag.textContent = "本机";
      row.append(tag);
    }
    row.onclick = () => {
      picked = true;
      selectDevice(device.id);
      if (narrow.matches) {
        home.classList.add("detail");
        el("allDevices").focus({ preventScroll: true });
      }
    };
    return row;
  }
  function selectDevice(id) {
    const row = byId(id) || localDevice();
    const local = row.id === "local";
    const online = row.status === "online";
    const changed = selected !== row.id;
    selected = row.id;
    for (const button of list.children) button.setAttribute("aria-pressed", String(button.dataset.id === selected));
    text("selectedName", row.name);
    el("selectedName").title = row.name;
    let detail = row.platform;
    if (local) detail += " · 本机";
    if (row.status === "offline" && row.lastLogin > 0) {
      const last = new Date(row.lastLogin * 1000);
      if (Number.isFinite(last.getTime())) detail += " · 上次登录 " + last.toLocaleString("zh-CN", { month:"numeric", day:"numeric", hour:"2-digit", minute:"2-digit" });
    }
    text("selectedSystem", detail);
    text("onlineStatus", statuses[row.status]);
    el("presence").dataset.status = el("devicePane").dataset.status = row.status;
    show("editName", local && online);
    show("localInfo", local);
    show("deviceActions", !local);
    show("artStatus", !online);
    text("artLabel", row.status === "busy" ? "设备正在使用" : row.status === "offline" ? "设备已离线"
      : row.status === "legacy" ? "请升级 Remote Server" : row.status === "loading" ? "正在同步设备" : "正在重新连接");
    text("localMessage", directoryMessage() || "在另一台设备上登录同一账号，即可向本机发起连接。");
    const watch = el("viewOnly");
    if (changed || row.platform === "iOS") watch.checked = row.platform === "iOS";
    watch.disabled = !online || row.platform === "iOS";
    el("connectDevice").disabled = local || !online;
    text("connectLabel", row.status === "offline" ? "设备离线" : row.status === "busy" ? "设备正忙" : watch.checked ? "观看屏幕" : "连接设备");
  }
  function directoryMessage() {
    if (state.directory === "legacy") return "请在 Reign 服务中心升级 Remote Server，以启用设备列表。";
    if (state.directory === "unavailable") return "设备列表连接中断，正在重试。";
    if (state.directory === "loading") return "正在同步设备…";
    return !state.devices?.length ? "在另一台设备登录同一个 Reign 账号，就能在这里看到它。" : "";
  }
  function closeSheets() {
    for (const sheet of [rename, incoming, accountOptions, request]) if (sheet.open) sheet.close();
  }
  function closeRequest() {
    clearTimeout(quickTimer);
    if (request.open) request.close();
    shownRequest = "";
    for (const id of ["quickApp", "quickUser", "quickDigits", "quickDetails", "quickPermissions"]) text(id, "");
  }
  function renderQuickLogin() {
    const config = state.phase === "idle" && ["macOS", "Windows"].includes(state.platform) && state.quickLogin;
    profile.disabled = !config;
    if (config) profile.title = "本机快捷登录";
    else profile.removeAttribute("title");
    quick.checked = config && ["starting", "on", "password"].includes(config.mode);
    quick.disabled = !config || config.mode === "starting" || (state.directory !== "ready" && !quick.checked);
    const confirm = config && config.mode === "password";
    show("quickVerify", confirm);
    if (!confirm) el("quickPassword").value = "";
    if (confirm && accountOptions.open && document.activeElement === quick) el("quickPassword").focus();
    const status = config && (config.mode === "starting" ? "正在连接…" : config.message);
    text("quickStatus", status);
    show("quickStatus", Boolean(status));
    if (!config && accountOptions.open) accountOptions.close();
    const next = config && config.mode === "on" && config.request;
    if (!next || next.clientId !== "rift-desktop" || next.username !== state.user ||
        next.expires * 1000 <= Date.now() || next.nonce === submitted) {
      closeRequest();
      return;
    }
    text("quickTitle", config.count > 1 ? "确认快捷登录（" + config.count + "）" : "确认快捷登录");
    if (shownRequest === next.nonce) return;
    closeSheets();
    closeRequest();
    shownRequest = next.nonce;
    text("quickApp", next.name);
    text("quickUser", next.username);
    text("quickDetails", next.clientId + " · " + new Date(next.expires * 1000).toLocaleTimeString("zh-CN", {hour12:false}) + " 过期");
    text("quickDigits", next.digits.slice(0, 3) + " " + next.digits.slice(3));
    el("quickPermissions").replaceChildren(...next.permissions.map(permission => {
      const li = document.createElement("li");
      li.textContent = permission.label + " · " + permission.id;
      return li;
    }));
    request.showModal();
    el("quickDeny").focus({preventScroll:true});
    quickTimer = setTimeout(closeRequest, Math.max(0, next.expires * 1000 - Date.now()));
  }
  profile.onclick = () => { if (!profile.disabled) accountOptions.showModal(); };
  quick.onchange = () => {
    quick.disabled = true;
    send("quickLogin", {enabled: quick.checked});
  };
  accountOptions.onclose = () => {
    el("quickPassword").value = "";
    if (state.phase === "idle" && state.quickLogin?.mode === "password") {
      send("quickLogin", {enabled:false});
    }
  };
  el("quickVerify").onsubmit = event => {
    event.preventDefault();
    const password = el("quickPassword").value;
    el("quickPassword").value = "";
    if (password && accountOptions.open && state.phase === "idle" && state.quickLogin?.mode === "password") {
      send("quickLogin", {enabled:true, password});
    }
  };
  function decide(approve) {
    const next = state.quickLogin?.request;
    if (state.phase === "idle" && request.open && next && shownRequest === next.nonce &&
        next.expires * 1000 > Date.now() && submitted !== next.nonce) {
      submitted = next.nonce;
      send("quickDecide", {nonce: submitted, approve});
    }
    closeRequest();
  }
  el("quickApprove").onclick = () => decide(true);
  el("quickDeny").onclick = () => decide(false);
  request.oncancel = e => { e.preventDefault(); decide(false); };
  function renderDevices(previous) {
    renderQuickLogin();
    const alert = state.quickLogin?.message;
    if (alert && !accountOptions.open && alert !== previous.quickLogin?.message) notice(alert);
    if (state.phase !== "idle") {
      closeSheets();
      if (state.phase === "offline") {
        picked = false;
        selected = "";
        list.replaceChildren();
        text("avatar", "");
        text("accountName", "");
        text("selectedName", "");
        el("nameField").value = "";
      }
      home.classList.remove("detail");
      return;
    }
    const rows = [...(state.devices || [])].sort((a, b) => priority[a.status] - priority[b.status] || a.name.localeCompare(b.name, "zh-CN"));
    const activeId = document.activeElement?.dataset.id;
    const offset = list.scrollTop;
    const local = localDevice();
    list.replaceChildren(...rows.map(deviceRow), deviceRow(local));
    list.scrollTop = offset;
    if (activeId) Array.from(list.children).find(node => node.dataset.id === activeId)?.focus({preventScroll:true});
    text("deviceCount", String(rows.length + 1));
    text("accountName", state.user);
    text("avatar", (Array.from(state.user || "")[0] || "R").toUpperCase());
    el("refreshDevices").disabled = state.directory === "loading";
    const hint = directoryMessage();
    text("directoryHint", hint);
    show("directoryHint", Boolean(hint));
    if (selected && selected !== local.id && !byId(selected) && state.directory === "ready") {
      picked = false;
      home.classList.remove("detail");
    }
    if (!selected || (!picked && !byId(selected))) {
      selected = rows.find(row => row.status === "online")?.id || rows[0]?.id || local.id;
    }
    if (state.directory !== "ready" && picked && selected !== local.id) {
      // A reconnect must not silently change the target of a pending click.
      home.classList.remove("detail");
      picked = false;
    }
    selectDevice(selected);
    if (state.incoming) {
      if (rename.open) rename.close();
      text("incomingCaller", state.incoming.name + " · " + state.incoming.platform);
      if (!incoming.open) incoming.showModal();
    } else if (incoming.open) incoming.close();
    if (state.message && (previous.message !== state.message || previous.phase !== state.phase)) notice(state.message);
  }

  el("allDevices").onclick = () => {
    home.classList.remove("detail");
    list.querySelector('[aria-pressed="true"]')?.focus({ preventScroll: true });
  };
  el("viewOnly").onchange = () => { picked = true; selectDevice(selected); };
  el("connectDevice").onclick = () => {
    if (state.phase !== "idle" || byId(selected)?.status !== "online") return;
    send("connectDevice", { id:selected, viewOnly:el("viewOnly").checked });
  };
  el("refreshDevices").onclick = () => send("refreshDevices");
  el("editName").onclick = () => {
    el("nameField").value = localDevice().name;
    rename.showModal();
    el("nameField").select();
  };
  el("renameForm").onsubmit = event => {
    event.preventDefault();
    const name = el("nameField").value.trim();
    if (!name) return el("nameField").focus();
    rename.close();
    if (name !== localDevice().name) send("renameDevice", { name });
  };
  el("broadcastNow").onclick = () => { if (state.incoming) send("acceptCall"); };
  el("rejectCall").onclick = () => send("stop");
  incoming.oncancel = event => { event.preventDefault(); send("stop"); };
  all("[data-dismiss]").forEach(button => button.onclick = () => button.closest("dialog").close());
  el("logout").onclick = () => send("logout");
  all(".stop").forEach(button => button.onclick = () => {
    if (viewing()) release();
    el("password").value = "";
    send("stop");
  });

  function permissions() {
    const canControl = state.control && state.platform !== "iOS";
    const control = canControl && el("control").checked;
    if (!control) el("rift").checked = false;
    el("rift").disabled = !control;
    show("controlRow", canControl);
    show("riftRow", canControl && state.rift);
    text("consent", !canControl ? "本机仅共享画面，对方无法操作屏幕。"
      : !control ? "默认仅共享画面。请先隐藏屏幕上的敏感内容。"
      : state.platform === "Android" ? "对方可以点击、滑动及输入文字。请仅向信任的设备授权，并按系统提示开启无障碍服务。"
      : "对方可以操作本机键盘和鼠标，包括使用终端和访问文件。请仅向信任的设备授权。");
    text("approve", state.role === "host" ? "指纹一致，开始共享" : "指纹一致，确认连接");
  }
  el("control").onchange = permissions;
  el("approve").onclick = () => {
    if (state.phase !== "verify" || !state.fingerprint) return;
    el("approve").disabled = true;
    if (state.role === "host") {
      const control = state.control && state.platform !== "iOS" && el("control").checked;
      send("approve", { control, rift: control && state.rift && el("rift").checked });
    } else {
      send("approve");
    }
  };

  function render(next) {
    const previous = state;
    const wasViewing = viewing();
    const host = next.role === "host";
    const page = next.phase === "live" && host ? "sharing" : next.phase;
    if (wasViewing && (next.phase !== "live" || next.role !== "viewer" ||
        next.control !== previous.control || next.path !== previous.path || next.peer !== previous.peer)) {
      resetViewer();
    }
    state = next;
    if (state.phase !== "offline") {
      closeSearch();
      saved(false);
      show("forgetWarning", false);
    }
    if (state.phase === "idle") {
      issuer.value = "";
      all(".endpoint").forEach(item => { item.textContent = ""; });
    }
    show("setup", !viewing() && page !== "idle");
    show("idle", page === "idle");
    renderDevices(previous);
    show("viewer", viewing());
    el("setup").dataset.phase = page;
    all(".peer").forEach(node => { node.textContent = state.peerName || state.peer; });
    all(".path").forEach(node => { node.textContent = state.path; });
    if (viewing()) {
      show("openRift", state.control && state.rift);
      show("keyboardBtn", state.control);
      show("android", state.control && android());
      text("mode", state.control ? "可控制" : "只读");
      if (!wasViewing || state.path !== previous.path || state.peer !== previous.peer ||
          state.control !== previous.control) {
        setupKeys();
        stage.focus({ preventScroll: true });
      }
      return;
    }

    for (const section of ["offline", "login", "trust", "credentials", "waiting", "verify", "connecting", "sharing"]) {
      show(section, page === section || (page === "review" && section === "trust"));
    }
    if (previous.phase !== state.phase) {
      document.activeElement?.blur();
      window.scrollTo(0, 0);
      if (page !== "idle" || !state.message) show("toast", false);
    }
    const mobile = ["iOS", "Android"].includes(state.platform);
    renderLogin(page, mobile);
    text("waitingTitle", state.peerName ? "正在连接 " + state.peerName : "正在连接设备");
    text("callTitle", state.peerName ? (host ? "收到连接请求" : "确认连接") : "核对设备指纹");
    text("fingerprint", state.fingerprint);
    show("stunInfo", Boolean(state.stun || state.serverProbe));
    text("stunInfo", state.stun ? " 确认后若无法直连，将向 " + state.stun +
      " 查询本机 UDP 公网地址。该服务可见 IP 和端口。" :
      state.serverProbe ? " 确认后，Remote Server 可通过 Reign 查询本机 IP 和 UDP 端口用于直连。" : "");
    if (page === "verify") {
      if (previous.fingerprint !== state.fingerprint || previous.phase !== page) {
        el("control").checked = el("rift").checked = false;
        el("approve").disabled = false;
      }
      show("permissions", host);
      permissions();
    }
    if (page === "sharing") {
      text("rights", !state.control ? "对方只能查看本机屏幕。"
        : state.rift ? "对方可控制本机，并可直接打开 Rift 终端。" : "对方可查看并控制本机。");
    }
    // The login and verification instructions are already present in the form.
    const duplicate = ["login", "verify", "sharing"].includes(page);
    status(duplicate ? "" : state.message, ["offline", "idle", "credentials", "trust", "review"].includes(page));
  }

  // One decode in flight, one replaceable latest frame. A late callback must
  // never paint an old peer's desktop after a disconnect or path change.
  let decoding = null, pending = null;
  function resizeCanvas() {
    if (canvas.hidden) return;
    const scale = Math.min(stage.clientWidth / canvas.width, stage.clientHeight / canvas.height);
    canvas.style.width = canvas.width * scale + "px";
    canvas.style.height = canvas.height * scale + "px";
  }
  new ResizeObserver(resizeCanvas).observe(stage);
  function draw(jpeg) {
    if (!viewing() || typeof jpeg !== "string" || jpeg.length > 2700000) return;
    if (decoding) {
      pending = jpeg;
      return;
    }
    const image = decoding = new Image();
    const finish = () => {
      if (decoding !== image) return;
      decoding = null;
      const next = pending;
      pending = null;
      if (next) draw(next);
    };
    image.onerror = finish;
    image.onload = () => {
      if (decoding !== image) return;
      const w = image.naturalWidth, h = image.naturalHeight;
      if (w && h && w * h <= 16777216) {
        const resize = canvas.hidden || canvas.width !== w || canvas.height !== h;
        if (resize) {
          canvas.width = w;
          canvas.height = h;
          show("image", true);
          show("awaitImage", false);
          resizeCanvas();
        }
        canvas.getContext("2d", { alpha: false }).drawImage(image, 0, 0);
      }
      finish();
    };
    image.src = "data:image/jpeg;base64," + jpeg;
  }

  // Only the screen surface forwards input. Never forward local controls,
  // keyboard composition in the editor, or clicks on the letterbox.
  let held = null, lastMove = 0, rightClick = false;
  const clamp = f => Math.max(0, Math.min(f, 1));
  function pointer(e, action) {
    const rect = canvas.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    input({ kind: "pointer", action, button: held?.button || 0,
      x: clamp((e.clientX - rect.left) / rect.width),
      y: clamp((e.clientY - rect.top) / rect.height) });
  }
  canvas.oncontextmenu = e => e.preventDefault();
  canvas.onpointerdown = e => {
    if (!interactive() || held || ![0, 2].includes(e.button)) return;
    e.preventDefault();
    stage.focus({ preventScroll: true });
    canvas.setPointerCapture(e.pointerId);
    held = { id: e.pointerId, button: rightClick ? 2 : e.button };
    pointer(e, "down");
  };
  canvas.onpointermove = e => {
    if (!interactive() || (held && e.pointerId !== held.id) || (!held && e.pointerType === "touch")) return;
    if (e.timeStamp - lastMove < 24) return;
    lastMove = e.timeStamp;
    pointer(e, "move");
  };
  canvas.onpointerup = e => {
    if (e.pointerId !== held?.id) return;
    pointer(e, "up");
    held = null;
    clearModifiers();
  };
  canvas.onlostpointercapture = canvas.onpointercancel = e => {
    if (e.pointerId === held?.id) release();
  };
  canvas.addEventListener("wheel", e => {
    if (!interactive()) return;
    e.preventDefault();
    const factor = [1, 20, stage.clientHeight][e.deltaMode] || 1;
    const delta = n => Math.max(-4000, Math.min(n * factor, 4000));
    input({ kind: "scroll", dx: delta(e.deltaX), dy: delta(e.deltaY) });
  }, { passive: false });

  const pressed = new Set();
  function key(code, down) { input({ kind: "key", code, down }); }
  stage.onkeydown = e => {
    if (!interactive() || e.isComposing || !e.code || e.code === "Unidentified") return;
    e.preventDefault();
    pressed.add(e.code);
    key(e.code, true);
  };
  document.addEventListener("keyup", e => {
    if (!pressed.delete(e.code)) return;
    e.preventDefault();
    key(e.code, false);
    clearModifiers();
  });
  stage.onblur = () => { if (pressed.size || held) release(); };
  function release() {
    held = null;
    pressed.clear();
    clearModifiers(false);
    input({ kind: "release" });
  }
  window.addEventListener("blur", release);
  document.addEventListener("visibilitychange", () => { if (document.hidden) release(); });
  el("openRift").onclick = () => {
    if (viewing() && state.control && state.rift) send("rift");
    stage.focus();
  };
  all("[data-action]").forEach(button => {
    button.onclick = () => {
      if (android()) input({ kind: "system", action: button.dataset.action });
      stage.focus();
    };
  });

  // The modifier buttons latch until the next tap, key or cancellation.
  const modifiers = new Map();
  function clearModifiers(sendUp = true) {
    modifiers.forEach((button, code) => {
      if (sendUp && code !== "right") key(code, false);
      button.setAttribute("aria-pressed", "false");
    });
    rightClick = false;
    modifiers.clear();
  }
  function setupKeys() {
    const common = [["Enter", "Enter"], ["⌫", "Backspace"], ["Tab", "Tab"], ["Esc", "Escape"],
      ["←", "ArrowLeft"], ["↑", "ArrowUp"], ["↓", "ArrowDown"], ["→", "ArrowRight"]];
    const shortcuts = [["右键", "right", true], [state.peer === "macOS" ? "⌘" : "Win", "MetaLeft", true],
      ["Ctrl", "ControlLeft", true], ["Alt", "AltLeft", true], ["Shift", "ShiftLeft", true]];
    const keys = android()
      ? common.filter(([, code]) => !["Tab", "ArrowUp", "ArrowDown"].includes(code))
      : [...shortcuts, ...common, ["向上滚动", "up"], ["向下滚动", "down"]];
    el("hotkeys").replaceChildren(...keys.map(([label, code, modifier]) => {
      const button = document.createElement("button");
      button.textContent = label;
      if (modifier) button.setAttribute("aria-pressed", "false");
      button.onclick = () => {
        if (!interactive()) return;
        if (modifier) {
          const active = !modifiers.has(code);
          if (active) modifiers.set(code, button);
          else modifiers.delete(code);
          button.setAttribute("aria-pressed", String(active));
          if (code === "right") rightClick = active;
          else key(code, active);
        } else {
          if (code === "up" || code === "down") {
            input({ kind: "scroll", dx: 0, dy: code === "up" ? -240 : 240 });
          } else {
            key(code, true);
            key(code, false);
          }
          clearModifiers();
        }
        stage.focus({ preventScroll: true });
      };
      return button;
    }));
  }
  el("keyboardBtn").onclick = () => {
    const open = el("keys").hidden;
    release();
    show("keys", open);
    el("keyboardBtn").setAttribute("aria-expanded", String(open));
    if (open) el("text").focus();
    else stage.focus();
  };
  el("sendText").onsubmit = e => {
    e.preventDefault();
    const value = el("text").value;
    if (!interactive() || !value) return;
    if (new TextEncoder().encode(value).length > 4096 || value.includes("\0")) {
      return notice("请分次发送，每次最多 4096 字节，不能包含空字符。");
    }
    clearModifiers();
    input({ kind: "text", text: value });
    el("text").value = "";
    el("text").focus();
  };
  function resetViewer() {
    release();
    decoding = pending = null;
    canvas.width = canvas.height = 0;
    show("image", false);
    show("awaitImage", true);
    show("keys", false);
    el("keyboardBtn").setAttribute("aria-expanded", "false");
    el("text").value = "";
  }

  window.remoteEvent = message => {
    switch (message.type) {
      case "state": render(message); break;
      case "lan": searchResults(message); break;
      case "frame": draw(message.jpeg); break;
      case "notice": notice(message.message); break;
    }
  };
  if (bridge) send("ready");
  else status("当前为页面预览。请从 Remote 应用连接设备。", false);
})();
