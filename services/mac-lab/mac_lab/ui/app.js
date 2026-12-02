(function () {
  "use strict";

  const TABS = [
    { key: "overview", path: "/mac-lab", label: "门禁矩阵" },
    { key: "runs", path: "/mac-lab/runs", label: "测试记录" },
    { key: "candidates", path: "/mac-lab/candidates", label: "上游版本与日志" },
    { key: "hq", path: "/mac-lab/hq", label: "HQ 事件上报" },
  ];

  const state = {
    tab: "overview",
    overview: null,
    runs: [],
    selectedRun: null,
    candidates: null,
    hqEvents: [],
    busy: false,
    toast: null,
  };

  function inferTabFromPath(pathname) {
    const p = (pathname || "").replace(/^\/api\/plugins\/[^/]+/, "");
    if (p.includes("/runs")) return "runs";
    if (p.includes("/candidates")) return "candidates";
    if (p.includes("/hq")) return "hq";
    return "overview";
  }

  const embed = window.OpsConsoleEmbed.init({
    pluginId: "mac-lab",
    onNavigate: function (path) {
      const next = inferTabFromPath(path);
      if (next !== state.tab) {
        state.tab = next;
        void loadActiveTab();
      }
    },
  });
  state.tab = inferTabFromPath(window.location.pathname);

  function esc(v) {
    return String(v == null ? "" : v)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function badgeClass(status) {
    const s = String(status || "").toLowerCase();
    if (s === "pass" || s === "sent" || s === "approved" || s === "ok") return "b-pass";
    if (s === "warn" || s === "deduped") return "b-warn";
    if (s === "fail" || s === "error" || s === "failed") return "b-fail";
    if (s === "running" || s === "queued") return "b-running";
    return "b-neutral";
  }

  function fmtTime(iso) {
    if (!iso) return "-";
    try {
      return new Date(iso).toLocaleString("zh-CN", { hour12: false });
    } catch {
      return iso;
    }
  }

  function setToast(msg, isErr) {
    state.toast = { msg, isErr: !!isErr };
    render();
    setTimeout(function () {
      if (state.toast && state.toast.msg === msg) {
        state.toast = null;
        render();
      }
    }, 5000);
  }

  async function apiGet(path) {
    const resp = await embed.apiFetch(path);
    const data = await resp.json();
    if (!resp.ok || data.ok === false) throw new Error(data.error || "请求失败 (" + resp.status + ")");
    return data.data;
  }

  async function apiPost(path, body) {
    const resp = await embed.apiFetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body || {}),
    });
    const data = await resp.json();
    if (!resp.ok || data.ok === false) throw new Error(data.error || "操作失败 (" + resp.status + ")");
    return data.data;
  }

  async function loadActiveTab() {
    try {
      state.overview = await apiGet("/api/overview");
      if (state.tab === "runs") {
        const d = await apiGet("/api/runs?limit=60");
        state.runs = (d && d.items) || [];
        const qsRun = new URLSearchParams(window.location.search).get("id");
        if (qsRun && !state.selectedRun) {
          state.selectedRun = await apiGet("/api/runs/" + encodeURIComponent(qsRun));
        }
      } else if (state.tab === "candidates") {
        state.candidates = await apiGet("/api/candidates");
      } else if (state.tab === "hq") {
        const d = await apiGet("/api/hq/events?limit=80");
        state.hqEvents = (d && d.items) || [];
      }
    } catch (err) {
      setToast(err.message || String(err), true);
    }
    render();
  }

  async function trigger(kind, appId) {
    state.busy = true;
    render();
    try {
      if (kind === "gate") {
        await apiPost("/api/runs/gate", { app_id: appId, apply_real_patch: true, report_hq: true });
        setToast("已入队 macOS 三门禁+真汉化实测：" + appId);
      } else if (kind === "smoke") {
        await apiPost("/api/runs/smoke", { app_id: appId, apply_patch: true, hold_seconds: 15, report_hq: true });
        setToast("已入队 macOS 补丁后冷启动冒烟：" + appId);
      } else if (kind === "check") {
        await apiPost("/api/candidates/check", { report_hq: false });
        setToast("已入队上游候选版本巡检");
      }
      await loadActiveTab();
    } catch (err) {
      setToast(err.message || String(err), true);
    } finally {
      state.busy = false;
      render();
    }
  }

  function renderRunDetail(run) {
    if (!run) return "";
    const art = run.artifacts || {};
    const files = art.files || [];
    const diff = art.i18nDiff || {};
    const patch = art.realPatch || (run.smoke && run.smoke.patchResult) || {};
    let extraHtml = "";
    if (diff && diff.totalKeys) {
      extraHtml +=
        "<div style='margin-top:8px'><b>汉化覆盖率：</b>" +
        esc(diff.coveredKeys + "/" + diff.totalKeys + " (" + diff.coveragePct + "%)，未翻译 " + diff.missingCount + " 条") +
        "</div>";
    }
    if (patch && patch.engine) {
      extraHtml +=
        "<div style='margin-top:4px'><b>真汉化实测：</b>" +
        esc(patch.engine + " | ok=" + patch.ok + " | codesign=" + patch.codesignOk + (patch.error ? " | " + patch.error : "")) +
        "</div>";
    }
    if (files.length) {
      extraHtml += "<div style='margin-top:8px;display:flex;gap:8px;flex-wrap:wrap'>";
      files.forEach(function (f) {
        const href = embed.apiUrl("/api/runs/" + encodeURIComponent(run.id) + "/artifacts/" + encodeURIComponent(f));
        extraHtml += "<a class='btn' target='_blank' href='" + esc(href) + "'>下载产物：" + esc(f) + "</a>";
        if (f.endsWith(".png")) {
          extraHtml += "<div style='width:100%'><img class='shot' src='" + esc(href) + "' alt='smoke screenshot' /></div>";
        }
      });
      extraHtml += "</div>";
    }
    return (
      "<div class='card' style='margin-top:14px'>" +
      "<div class='row'><b>任务详情 · " + esc(run.id) + " (" + esc(run.app_id + " " + run.target_version) + ")</b>" +
      "<span class='badge " + badgeClass(run.status) + "'>" + esc(run.status) + "</span></div>" +
      "<div class='meta' style='margin-top:4px'>" + esc(run.summary) + "</div>" +
      extraHtml +
      "<pre style='margin-top:10px'>" + esc(run.log_text || JSON.stringify(run.gates || run.smoke || {}, null, 2)) + "</pre>" +
      "</div>"
    );
  }

  function render() {
    const root = document.getElementById("app");
    const ov = state.overview;
    if (!ov) {
      root.innerHTML = "<div class='lab-loading'>正在加载 macOS 测试台…</div>";
      return;
    }
    const host = ov.host || {};
    let html =
      "<div class='hdr'>" +
      "<div><h1>macOS 测试台 · Tako Mac Lab</h1>" +
      "<div class='meta'>" +
      esc(host.hostname || "-") + " · macOS " + esc(host.macVersion || host.osRelease || "") + " (" + esc(host.arch || "") + ")" +
      " · 剩余磁盘 " + esc(host.diskFreeGB) + " GB · 真汉化执行器 " +
      (host.patcherReady ? "<span class='badge b-pass'>已就绪</span>" : "<span class='badge b-warn'>仅静态检查</span>") +
      "</div></div>" +
      "<div style='display:flex;gap:8px'>" +
      "<button class='btn' data-act='check' " + (state.busy ? "disabled" : "") + ">上游巡检</button>" +
      "<button class='btn primary' data-act='gate-all' " + (state.busy ? "disabled" : "") + ">全量三门禁</button>" +
      "</div></div>";

    if (!embed.hostNav) {
      html += "<div class='tabs'>";
      TABS.forEach(function (t) {
        html += "<button class='tab " + (state.tab === t.key ? "active" : "") + "' data-tab='" + t.key + "'>" + esc(t.label) + "</button>";
      });
      html += "</div>";
    }

    if (state.tab === "overview") {
      html += "<div class='grid'>";
      (ov.matrix || []).forEach(function (m) {
        const g = m.latestGate;
        const s = m.latestSmoke;
        html +=
          "<div class='card'>" +
          "<div class='row'><b>" + esc(m.displayName) + "</b><span class='badge " + badgeClass(m.pinnedStatus) + "'>v" + esc(m.pinnedVersion || "-") + "</span></div>" +
          "<div class='meta' style='margin:6px 0'>三门禁：<span class='badge " + badgeClass(g && g.status) + "'>" + esc((g && g.status) || "未运行") + "</span>" +
          " · 实机冒烟：<span class='badge " + badgeClass(s && s.status) + "'>" + esc((s && s.status) || "未运行") + "</span></div>" +
          "<div style='display:flex;gap:6px;margin-top:10px'>" +
          "<button class='btn' data-gate='" + esc(m.appId) + "' " + (state.busy ? "disabled" : "") + ">跑三门禁+汉化</button>" +
          "<button class='btn' data-smoke='" + esc(m.appId) + "' " + (state.busy ? "disabled" : "") + ">跑补丁后冒烟</button>" +
          "</div></div>";
      });
      html += "</div>";
      html += "<div class='card'><b>最近任务</b><table><thead><tr><th>ID</th><th>客户端</th><th>类型</th><th>版本</th><th>状态</th><th>摘要</th><th>时间</th></tr></thead><tbody>";
      (ov.recentRuns || []).forEach(function (r) {
        html +=
          "<tr style='cursor:pointer' data-open-run='" + esc(r.id) + "'>" +
          "<td><code>" + esc(r.id) + "</code></td><td>" + esc(r.app_id) + "</td><td>" + esc(r.kind) + "</td>" +
          "<td>" + esc(r.target_version) + "</td><td><span class='badge " + badgeClass(r.status) + "'>" + esc(r.status) + "</span></td>" +
          "<td>" + esc(r.summary) + "</td><td>" + esc(fmtTime(r.started_at)) + "</td></tr>";
      });
      html += "</tbody></table></div>";
      html += renderRunDetail(state.selectedRun);
    } else if (state.tab === "runs") {
      html += "<div class='card'><table><thead><tr><th>ID</th><th>客户端</th><th>类型</th><th>版本</th><th>状态</th><th>耗时</th><th>摘要</th></tr></thead><tbody>";
      (state.runs || []).forEach(function (r) {
        html +=
          "<tr style='cursor:pointer' data-open-run='" + esc(r.id) + "'>" +
          "<td><code>" + esc(r.id) + "</code></td><td>" + esc(r.app_id) + "</td><td>" + esc(r.kind) + "</td>" +
          "<td>" + esc(r.target_version) + "</td><td><span class='badge " + badgeClass(r.status) + "'>" + esc(r.status) + "</span></td>" +
          "<td>" + esc(Math.round((r.duration_ms || 0) / 1000) + "s") + "</td><td>" + esc(r.summary) + "</td></tr>";
      });
      html += "</tbody></table></div>" + renderRunDetail(state.selectedRun);
    } else if (state.tab === "candidates") {
      const c = state.candidates || {};
      html += "<div class='card'><div class='meta'>上次巡检：" + esc(fmtTime(c.checked_at)) + "</div><pre>" + esc(c.report_md || "暂无巡检记录") + "</pre></div>";
    } else if (state.tab === "hq") {
      html += "<div class='card'><table><thead><tr><th>时间</th><th>事件</th><th>状态</th><th>标题</th><th>工单</th></tr></thead><tbody>";
      (state.hqEvents || []).forEach(function (e) {
        html +=
          "<tr><td>" + esc(fmtTime(e.created_at)) + "</td><td>" + esc(e.event_type) + "</td>" +
          "<td><span class='badge " + badgeClass(e.status) + "'>" + esc(e.status) + "</span></td>" +
          "<td>" + esc(e.title) + "</td><td>" + esc(e.ticket_id || "-") + "</td></tr>";
      });
      html += "</tbody></table></div>";
    }

    if (state.toast) {
      html += "<div class='toast " + (state.toast.isErr ? "err" : "") + "'>" + esc(state.toast.msg) + "</div>";
    }
    root.innerHTML = html;

    root.querySelectorAll("[data-tab]").forEach(function (el) {
      el.addEventListener("click", function () {
        state.tab = el.getAttribute("data-tab");
        const found = TABS.find(function (t) { return t.key === state.tab; });
        if (found) embed.notifyRoute(found.path);
        void loadActiveTab();
      });
    });
    root.querySelectorAll("[data-gate]").forEach(function (el) {
      el.addEventListener("click", function () { void trigger("gate", el.getAttribute("data-gate")); });
    });
    root.querySelectorAll("[data-smoke]").forEach(function (el) {
      el.addEventListener("click", function () { void trigger("smoke", el.getAttribute("data-smoke")); });
    });
    const checkBtn = root.querySelector("[data-act='check']");
    if (checkBtn) checkBtn.addEventListener("click", function () { void trigger("check", "all"); });
    const allBtn = root.querySelector("[data-act='gate-all']");
    if (allBtn) allBtn.addEventListener("click", function () { void trigger("gate", "all"); });
    root.querySelectorAll("[data-open-run]").forEach(function (el) {
      el.addEventListener("click", async function () {
        try {
          state.selectedRun = await apiGet("/api/runs/" + encodeURIComponent(el.getAttribute("data-open-run")));
          render();
        } catch (err) {
          setToast(err.message || String(err), true);
        }
      });
    });
  }

  void loadActiveTab();
  setInterval(function () {
    if (state.overview && state.overview.activeRunId) {
      void loadActiveTab();
    }
  }, 4000);
})();
