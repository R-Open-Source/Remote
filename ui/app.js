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
    }, 15000);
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
    send("authenticate", { attempt: state.attempt, username, password });
  };

  function renderLogin(page, mobile) {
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

  el("join").onsubmit = event => {
    event.preventDefault();
    const code = el("code").value.replace(/\s/g, "");
    if (!/^\d{8}$/.test(code)) {
      status("请填写对方显示的 8 位数字共享码。", true);
      el("code").focus();
      return;
    }
    send("join", { code });
  };
  el("host").onclick = () => send("host");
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
    if (state.phase === "idle") issuer.value = "";
    show("setup", !viewing());
    show("viewer", viewing());
    el("setup").dataset.phase = page;
    all(".peer").forEach(node => { node.textContent = state.peer; });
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

    for (const section of ["offline", "login", "trust", "credentials", "idle", "waiting", "verify", "connecting", "sharing"]) {
      show(section, page === section || (page === "review" && section === "trust"));
    }
    if (previous.phase !== state.phase) {
      document.activeElement?.blur();
      window.scrollTo(0, 0);
      show("toast", false);
      if (page !== "idle") el("code").value = "";
    }
    const mobile = ["iOS", "Android"].includes(state.platform);
    renderLogin(page, mobile);
    show("broadcast", state.platform === "iOS");
    show("account", page === "idle");
    text("accountName", state.user ? state.user + " · " + state.issuer : "");
    el("accountName").title = el("accountName").textContent;
    show("invite", host && state.code);
    show("joining", !host || !state.code);
    text("inviteCode", state.code?.replace(/^(\d{4})(\d{4})$/, "$1 $2"));
    text("fingerprint", state.fingerprint);
    show("stunInfo", Boolean(state.stun || state.serverProbe));
    text("stunInfo", state.stun ? " 确认后若无法直连，将向 " + state.stun +
      " 查询本机 UDP 公网地址。该服务可见 IP 和端口。" :
      state.serverProbe ? " 双方确认后，必要时 Remote Server 会通过 Reign 获取本机的 IP 和 UDP 端口，用于尝试直连。" : "");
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
    const duplicate = ["login", "verify", "sharing"].includes(page) || (page === "waiting" && state.code);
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
