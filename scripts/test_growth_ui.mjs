import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createServer } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const outputDir = path.join(root, "src-tauri", "target", "growth-ui");
await mkdir(outputDir, { recursive: true });

async function loadChromium() {
  const customModule = process.env.PLAYWRIGHT_MODULE;
  const mod = customModule
    ? await import(pathToFileURL(path.resolve(customModule)).href)
    : await import("playwright");
  return mod.chromium;
}

async function launchBrowser(chromium) {
  const candidates = [
    ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
      ? [
          {
            headless: true,
            executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
          },
        ]
      : []),
    { headless: true },
    { headless: true, channel: "chrome" },
    {
      headless: true,
      executablePath:
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    },
  ];
  let lastErr;
  for (const opts of candidates) {
    try {
      return await chromium.launch(opts);
    } catch (err) {
      lastErr = err;
    }
  }
  throw lastErr;
}

// --- Pure ISO/IEC 18004 Byte-mode Level-L QR SVG Path Decoder (for E3) ---
const QR_VERSION_SPECS = {
  1: { groups: [[1, 19]], align: [] },
  2: { groups: [[1, 34]], align: [6, 18] },
  3: { groups: [[1, 55]], align: [6, 22] },
  4: { groups: [[1, 80]], align: [6, 26] },
  5: { groups: [[1, 108]], align: [6, 30] },
  6: { groups: [[2, 68]], align: [6, 34] },
  7: { groups: [[2, 78]], align: [6, 22, 38] },
  8: { groups: [[2, 97]], align: [6, 24, 42] },
  9: { groups: [[2, 116]], align: [6, 26, 46] },
  10: { groups: [[2, 68], [2, 69]], align: [6, 28, 50] },
};

const QR_MASKS = [
  (r, c) => (r + c) % 2 === 0,
  (r) => r % 2 === 0,
  (_r, c) => c % 3 === 0,
  (r, c) => (r + c) % 3 === 0,
  (r, c) => (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0,
  (r, c) => ((r * c) % 2) + ((r * c) % 3) === 0,
  (r, c) => (((r * c) % 2) + ((r * c) % 3)) % 2 === 0,
  (r, c) => (((r + c) % 2) + ((r * c) % 3)) % 2 === 0,
];

function decodeQrGrid(grid) {
  const size = grid.length;
  const version = (size - 17) / 4;
  const spec = QR_VERSION_SPECS[version];
  assert.ok(spec, `Unsupported QR version ${version} (size=${size})`);

  // Read 15-bit format info around top-left finder
  const formatCoords = [
    [8, 0], [8, 1], [8, 2], [8, 3], [8, 4], [8, 5], [8, 7], [8, 8],
    [7, 8], [5, 8], [4, 8], [3, 8], [2, 8], [1, 8], [0, 8],
  ];
  let formatBits = 0;
  for (let i = 0; i < 15; i += 1) {
    const [r, c] = formatCoords[i];
    if (grid[r][c]) formatBits |= 1 << (14 - i);
  }
  const unmaskedFormat = formatBits ^ 0x5412;
  const ecBits = (unmaskedFormat >> 13) & 0x3;
  const maskId = (unmaskedFormat >> 10) & 0x7;
  assert.equal(ecBits, 0b01, `Expected Level-L QR EC bits, got ${ecBits}`);

  // Mark function modules
  const isFunc = Array.from({ length: size }, () => Array(size).fill(false));
  const markRect = (r0, c0, h, w) => {
    for (let r = r0; r < r0 + h; r += 1) {
      for (let c = c0; c < c0 + w; c += 1) {
        if (r >= 0 && r < size && c >= 0 && c < size) isFunc[r][c] = true;
      }
    }
  };
  // Finders + separators
  markRect(0, 0, 9, 9);
  markRect(0, size - 8, 9, 8);
  markRect(size - 8, 0, 8, 9);
  // Timing patterns
  for (let i = 0; i < size; i += 1) {
    isFunc[6][i] = true;
    isFunc[i][6] = true;
  }
  // Alignment patterns
  for (const ar of spec.align) {
    for (const ac of spec.align) {
      if ((ar <= 8 && ac <= 8) || (ar <= 8 && ac >= size - 8) || (ar >= size - 8 && ac <= 8)) {
        continue;
      }
      markRect(ar - 2, ac - 2, 5, 5);
    }
  }
  // Version info blocks (v7+)
  if (version >= 7) {
    markRect(0, size - 11, 6, 3);
    markRect(size - 11, 0, 3, 6);
  }

  // Read unmasked bitstream in standard zigzag order
  const bits = [];
  const maskFn = QR_MASKS[maskId];
  let upward = true;
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    for (let step = 0; step < size; step += 1) {
      const r = upward ? size - 1 - step : step;
      for (let dx = 0; dx < 2; dx += 1) {
        const c = right - dx;
        if (!isFunc[r][c]) {
          const val = grid[r][c];
          bits.push(maskFn(r, c) ? (val ? 0 : 1) : (val ? 1 : 0));
        }
      }
    }
    upward = !upward;
  }

  // Group into codewords and de-interleave data blocks
  const totalDataCw = spec.groups.reduce((s, [n, k]) => s + n * k, 0);
  const rawCodewords = [];
  for (let i = 0; i + 8 <= bits.length; i += 8) {
    let byte = 0;
    for (let b = 0; b < 8; b += 1) byte = (byte << 1) | bits[i + b];
    rawCodewords.push(byte);
  }
  const blockLengths = [];
  for (const [n, k] of spec.groups) {
    for (let i = 0; i < n; i += 1) blockLengths.push(k);
  }
  const blocks = blockLengths.map(() => []);
  const maxBlockLen = Math.max(...blockLengths);
  let cursor = 0;
  for (let col = 0; col < maxBlockLen; col += 1) {
    for (let b = 0; b < blockLengths.length; b += 1) {
      if (col < blockLengths[b] && cursor < totalDataCw) {
        blocks[b].push(rawCodewords[cursor++]);
      }
    }
  }
  const dataBytes = blocks.flat();
  const dataBits = [];
  for (const byte of dataBytes) {
    for (let b = 7; b >= 0; b -= 1) dataBits.push((byte >> b) & 1);
  }
  let pos = 0;
  const readBits = (n) => {
    let v = 0;
    for (let i = 0; i < n; i += 1) v = (v << 1) | (dataBits[pos++] ?? 0);
    return v;
  };
  const mode = readBits(4);
  assert.equal(mode, 0b0100, `Expected Byte mode (4), got ${mode}`);
  const countBits = version >= 10 ? 16 : 8;
  const charCount = readBits(countBits);
  const out = new Uint8Array(charCount);
  for (let i = 0; i < charCount; i += 1) {
    out[i] = readBits(8);
  }
  return new TextDecoder().decode(out);
}

// --- Browser-injected Tauri IPC Mock ---
function installGrowthMock(config) {
  localStorage.setItem("tako-switch-theme", config.theme ?? "light");
  localStorage.setItem("tako-switch-density", config.density ?? "compact");

  const clone = (v) => structuredClone(v);
  const calls = [];
  const clipboardWrites = [];
  const openUrls = [];
  window.__GROWTH_CALLS__ = calls;
  window.__CLIPBOARD_WRITES__ = clipboardWrites;
  window.__OPEN_URLS__ = openUrls;

  // Deterministic clipboard mock so headless Chromium tests can inspect copied text
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: {
      writeText: async (text) => {
        clipboardWrites.push(String(text));
      },
      write: async (items) => {
        if (config.failImageClipboard) {
          throw new Error("ClipboardItem image write blocked in test");
        }
        clipboardWrites.push(`[image:${items.length}]`);
      },
    },
  });

  const makeUsage = (overrides = {}) => ({
    schemaVersion: 1,
    generatedAt: 1796101200,
    quotaPerUnit: 500000,
    account: {
      remainQuota: 6170000,
      usedQuota: 44050000,
      remainUsd: 12.34,
      usedUsd: 88.1,
      planName: "Pro",
    },
    windows: [
      {
        name: "5h 滚动窗口",
        periodUnit: "hour",
        periodValue: 5,
        limitUsd: 10,
        usedUsd: 4.2,
        percent: 42,
        resetTime: Math.floor(Date.now() / 1000) + 5400,
        exceeded: false,
      },
      {
        name: "7 天周期",
        periodUnit: "day",
        periodValue: 7,
        limitUsd: 50,
        usedUsd: 15.5,
        percent: 31,
        resetTime: Math.floor(Date.now() / 1000) + 259200,
        exceeded: false,
      },
    ],
    mainQuota: null,
    range: {
      days: 7,
      start: 1795536000,
      end: 1796101200,
      dayBucket: "Asia/Shanghai",
    },
    todayConsumeUsd: 0.84,
    daily: [
      { date: "2026-11-26", consumeUsd: 0.65, creditUsd: 0 },
      { date: "2026-11-28", consumeUsd: 2.15, creditUsd: 0 },
      { date: "2026-11-30", consumeUsd: 1.48, creditUsd: 0 },
      { date: "2026-12-01", consumeUsd: 0.84, creditUsd: 0 },
    ],
    summary: {
      totalConsumeUsd: 5.12,
      requests: 1284,
    },
    topModels: [
      {
        model: "claude-sonnet-4-5",
        requests: 812,
        promptTokens: 9120000,
        completionTokens: 410000,
        costUsd: 3.1,
        share: 0.61,
      },
      {
        model: "gpt-5-codex",
        requests: 312,
        promptTokens: 4200000,
        completionTokens: 210000,
        costUsd: 1.28,
        share: 0.25,
      },
      {
        model: "gemini-2.5-pro",
        requests: 160,
        promptTokens: 1800000,
        completionTokens: 95000,
        costUsd: 0.74,
        share: 0.14,
      },
    ],
    topModelsTruncated: false,
    ...overrides,
  });

  const makeReferral = (overrides = {}) => ({
    schemaVersion: 1,
    code: "a1B2c3D4e5F6g7H8i9J0kL",
    signUpPath: "/sign-up?aff=",
    rewardsFrozen: false,
    inviterBound: false,
    program: {
      trialActive: true,
      trialUsd: "5",
      rebateRateBps: 500,
      availableSlots: 2,
      slotExpiringAt: 1765180800,
      rewardedInviteLimit: 0,
      rewardedInvitesUsed: 0,
    },
    stats: {
      inviteeTotal: 3,
      currentMonthRebateQuota: 600000,
      currentMonthRebateUsd: 1.2,
      totalRebateQuota: 2400000,
      totalRebateUsd: 4.8,
    },
    invites: [
      {
        inviteeKey: "9f2c1a0000000001",
        maskedUsername: "c***",
        registeredAt: 1764400000,
        trialUsd: 5.0,
        rewardEligible: true,
        ineligibleReason: "",
        paid: true,
        subscriptionActive: false,
        netRebateUsd: 0.6,
      },
      {
        inviteeKey: "9f2c1a0000000002",
        maskedUsername: "z***",
        registeredAt: 1763800000,
        trialUsd: 2.0,
        rewardEligible: true,
        ineligibleReason: "",
        paid: false,
        subscriptionActive: false,
        netRebateUsd: 0,
      },
    ],
    hasMore: false,
    ...overrides,
  });

  const scenario = config.scenario ?? "normal";
  const isEnterpriseScenario =
    scenario === "enterprise_capped" || scenario === "enterprise_unlimited";
  const isEnterpriseUnlimited = scenario === "enterprise_unlimited";
  const baseOrigin = config.baseUrl ?? "https://tako.shiroha.tech";
  let activeKeyId = config.initialKeyId ?? "key-a";

  const accountsByKey = {
    "key-a": {
      loggedIn: scenario !== "guest",
      baseUrl: baseOrigin,
      maskedKey: scenario === "guest" ? null : "cr_aaaa…1111",
      userName: scenario === "guest" ? null : "ShirohaAlice",
      keyName:
        scenario === "guest"
          ? null
          : isEnterpriseScenario
            ? "研发A-专属Key"
            : "takoswitch@mac-a1b2",
      activeKeyId: scenario === "guest" ? null : "key-a",
      activeKeyAlias: null,
      displayLabel:
        scenario === "guest"
          ? null
          : isEnterpriseScenario
            ? "ShirohaAlice - 研发A-专属Key"
            : "ShirohaAlice - 主力密钥",
      savedKeys:
        scenario === "guest"
          ? []
          : [
              {
                id: "key-a",
                maskedKey: "cr_aaaa…1111",
                userName: "ShirohaAlice",
                keyName: isEnterpriseScenario
                  ? "研发A-专属Key"
                  : "takoswitch@mac-a1b2",
                alias: null,
                displayLabel: isEnterpriseScenario
                  ? "ShirohaAlice - 研发A-专属Key"
                  : "ShirohaAlice - 主力密钥",
                authSource: isEnterpriseScenario ? "manual" : "oauth",
                active: true,
              },
              {
                id: "key-b",
                maskedKey: "cr_bbbb…2222",
                userName: "BetaBob",
                keyName: "takoswitch@win-b3c4",
                alias: "副号",
                displayLabel: "BetaBob - 副号",
                authSource: "manual",
                active: false,
              },
            ],
      planName: scenario === "guest" || isEnterpriseScenario ? null : "Pro",
      walletRemain:
        scenario === "guest" || isEnterpriseUnlimited
          ? null
          : isEnterpriseScenario
            ? 5000000
            : 6170000,
      walletUsed:
        scenario === "guest"
          ? null
          : isEnterpriseUnlimited
            ? 2500000
            : isEnterpriseScenario
              ? 1250000
              : 44050000,
      walletRemainUsd:
        scenario === "guest" || isEnterpriseUnlimited
          ? null
          : isEnterpriseScenario
            ? 10.0
            : config.walletRemainUsd ?? 12.34,
      walletUsedUsd:
        scenario === "guest"
          ? null
          : isEnterpriseUnlimited
            ? 5.0
            : isEnterpriseScenario
              ? 2.5
              : 88.1,
      quota:
        scenario === "guest" || isEnterpriseScenario
          ? null
          : {
              windowCostLimit: 10,
              windowUsed: 4.2,
              windowMinutes: 300,
              dailyCostLimit: 0,
              dailyUsed: 0,
              weeklyCostLimit: 50,
              weeklyUsed: 15.5,
            },
      growthSupported: scenario !== "unsupported",
      accountMode: isEnterpriseScenario ? "enterprise" : "personal",
      usageScope: isEnterpriseScenario ? "token" : "account",
      referralEnabled: !isEnterpriseScenario,
      tokenQuota: isEnterpriseScenario
        ? {
            id: isEnterpriseUnlimited ? 202 : 101,
            name: "研发A-专属Key",
            unlimitedQuota: isEnterpriseUnlimited,
            remainQuota: isEnterpriseUnlimited ? null : 5000000,
            usedQuota: isEnterpriseUnlimited ? 2500000 : 1250000,
            remainUsd: isEnterpriseUnlimited ? null : 10.0,
            usedUsd: isEnterpriseUnlimited ? 5.0 : 2.5,
            expiredTime: isEnterpriseUnlimited ? 0 : 1893427200,
          }
        : null,
      error: null,
    },
    "key-b": {
      loggedIn: true,
      baseUrl: baseOrigin,
      maskedKey: "cr_bbbb…2222",
      userName: "BetaBob",
      keyName: "takoswitch@win-b3c4",
      activeKeyId: "key-b",
      activeKeyAlias: "副号",
      displayLabel: "BetaBob - 副号",
      savedKeys: [
        {
          id: "key-a",
          maskedKey: "cr_aaaa…1111",
          userName: "ShirohaAlice",
          keyName: "takoswitch@mac-a1b2",
          alias: null,
          displayLabel: "ShirohaAlice - 主力密钥",
          authSource: "oauth",
          active: false,
        },
        {
          id: "key-b",
          maskedKey: "cr_bbbb…2222",
          userName: "BetaBob",
          keyName: "takoswitch@win-b3c4",
          alias: "副号",
          displayLabel: "BetaBob - 副号",
          authSource: "manual",
          active: true,
        },
      ],
      planName: "Lite",
      walletRemain: 20000000,
      walletUsed: 500000,
      walletRemainUsd: 40.0,
      walletUsedUsd: 1.0,
      quota: null,
      growthSupported: true,
      error: null,
    },
  };

  const buildSnapshotFor = (keyId, days) => {
    if (scenario === "unsupported") {
      return {
        supported: false,
        accountKey: "101",
        fetchedAtUnix: 0,
        stale: false,
        usage: null,
        referral: null,
        error: null,
      };
    }
    if (isEnterpriseScenario && keyId === "key-a") {
      const unlimited = isEnterpriseUnlimited;
      return {
        supported: true,
        accountKey: "101:ent",
        accountMode: "enterprise",
        usageScope: "token",
        fetchedAtUnix: 1796101200,
        stale: false,
        usage: makeUsage({
          accountMode: "enterprise",
          usageScope: "token",
          account: {
            remainQuota: unlimited ? 0 : 5000000,
            usedQuota: unlimited ? 2500000 : 1250000,
            remainUsd: unlimited ? 0 : 10.0,
            usedUsd: unlimited ? 5.0 : 2.5,
            planName: "",
          },
          token: {
            id: unlimited ? 202 : 101,
            name: "研发A-专属Key",
            unlimitedQuota: unlimited,
            remainQuota: unlimited ? 0 : 5000000,
            usedQuota: unlimited ? 2500000 : 1250000,
            remainUsd: unlimited ? 0 : 10.0,
            usedUsd: unlimited ? 5.0 : 2.5,
            expiredTime: unlimited ? 0 : 1893427200,
          },
          windows: [],
          mainQuota: null,
          range: { days, start: 1795536000, end: 1796101200, dayBucket: "Asia/Shanghai" },
          todayConsumeUsd: 0.62,
          daily: [
            { date: "2026-11-27", consumeUsd: 0.32, creditUsd: 0 },
            { date: "2026-11-28", consumeUsd: 0.48, creditUsd: 0 },
            { date: "2026-11-29", consumeUsd: 0.52, creditUsd: 0 },
            { date: "2026-11-30", consumeUsd: 0.56, creditUsd: 0 },
            { date: "2026-12-01", consumeUsd: 0.62, creditUsd: 0 },
          ],
          summary: { totalConsumeUsd: 2.5, requests: 210 },
          topModels: [
            {
              model: "claude-sonnet-4-5",
              requests: 126,
              promptTokens: 3200000,
              completionTokens: 165000,
              costUsd: 1.55,
              share: 0.62,
            },
            {
              model: "gpt-5-codex",
              requests: 54,
              promptTokens: 1450000,
              completionTokens: 78000,
              costUsd: 0.65,
              share: 0.26,
            },
            {
              model: "gemini-2.5-pro",
              requests: 30,
              promptTokens: 720000,
              completionTokens: 38000,
              costUsd: 0.3,
              share: 0.12,
            },
          ],
        }),
        referral: null,
        error: null,
      };
    }
    if (keyId === "key-b") {
      return {
        supported: true,
        accountKey: "202",
        fetchedAtUnix: 1764565300,
        stale: false,
        usage: makeUsage({
          account: {
            remainQuota: 20000000,
            usedQuota: 500000,
            remainUsd: 40.0,
            usedUsd: 1.0,
            planName: "Lite",
          },
          range: { days, start: 1795536000, end: 1796101200, dayBucket: "Asia/Shanghai" },
          todayConsumeUsd: 0.15,
          daily: [{ date: "2026-12-01", consumeUsd: 0.15, creditUsd: 0 }],
          summary: { totalConsumeUsd: 0.99, requests: 42 },
          topModels: [
            {
              model: "deepseek-r1",
              requests: 42,
              promptTokens: 50000,
              completionTokens: 20000,
              costUsd: 0.99,
              share: 1.0,
            },
          ],
        }),
        referral: makeReferral({
          code: "b9Z8y7X6w5V4u3T2s1R0qP",
          inviterBound: true,
          stats: {
            inviteeTotal: 9,
            currentMonthRebateQuota: 4500000,
            currentMonthRebateUsd: 9.0,
            totalRebateQuota: 12000000,
            totalRebateUsd: 24.0,
          },
          invites: [
            {
              inviteeKey: "bbbb0001",
              maskedUsername: "b***",
              registeredAt: 1764500000,
              trialUsd: 5.0,
              rewardEligible: true,
              ineligibleReason: "",
              paid: true,
              subscriptionActive: true,
              netRebateUsd: 3.2,
            },
          ],
        }),
        error: null,
      };
    }

    let usage = makeUsage({
      range: { days, start: 1795536000, end: 1796101200, dayBucket: "Asia/Shanghai" },
    });
    let referral = makeReferral();

    if (scenario === "no_trial") {
      referral = makeReferral({
        program: {
          trialActive: false,
          trialUsd: "0",
          rebateRateBps: 500,
          availableSlots: 0,
          slotExpiringAt: 0,
          rewardedInviteLimit: 0,
          rewardedInvitesUsed: 0,
        },
        invites: [
          {
            inviteeKey: "nt0001",
            maskedUsername: "n***",
            registeredAt: 1764400000,
            trialUsd: 0,
            rewardEligible: true,
            ineligibleReason: "",
            paid: true,
            subscriptionActive: false,
            netRebateUsd: 0.4,
          },
        ],
      });
    } else if (scenario === "empty") {
      usage = makeUsage({
        todayConsumeUsd: 0,
        daily: [],
        summary: { totalConsumeUsd: 0, requests: 0 },
        topModels: [],
      });
      referral = makeReferral({
        stats: {
          inviteeTotal: 0,
          currentMonthRebateQuota: 0,
          currentMonthRebateUsd: 0,
          totalRebateQuota: 0,
          totalRebateUsd: 0,
        },
        invites: [],
      });
    }

    return {
      supported: true,
      accountKey: "101",
      fetchedAtUnix: 1764565200,
      stale: scenario === "stale",
      usage,
      referral,
      error: scenario === "stale" ? "拉取用量失败: 请求超时" : null,
    };
  };

  let inviterBoundOverride = false;

  const state = {
    baseUrl: baseOrigin,
    manifestUrl: `${baseOrigin}/manifest.json`,
    fallbackManifestUrl: `${baseOrigin}/manifest.json`,
    autoCheckUpdates: false,
    preferChineseUi: true,
    showTrayBalance: true,
    bypassSystemProxy: true,
    telemetryEnabled: true,
    autoLaunchAtLogin: true,
    themePref: config.theme ?? "light",
    uiDensity: config.density ?? "compact",
    uiMode: config.uiMode ?? "developer",
    uiModeSelected: true,
    hideGrowthCard: Boolean(config.hideGrowthCard),
    mcp: {
      image: true,
      video: true,
      audio: true,
      search: true,
      consult: true,
      webPage: false,
      outputDir: "/tmp/tako-media",
      consultModel: "claude-sonnet-4-5",
    },
  };

  const apps = ["claude", "codex", "antigravity", "workbuddy", "dsh-tako"].map((id) => ({
    id,
    name: id,
    mode: "tako",
    mcpEnabled: true,
    hasBackup: true,
    running: false,
    chineseConfigured: true,
    install: {
      installed: true,
      version: "1.5.0",
      installPath: null,
      installKind: null,
    },
    diagnostic: { ok: true, issues: [], notes: [] },
    uiPatch: {
      status: "patched",
      patchVersion: "1.0.0",
      updateAvailable: false,
      hasValidBackup: true,
      targetAsarPath: null,
      note: null,
    },
  }));

  let callbackId = 0;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: () => {},
  };
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main", windowLabel: "main" },
    },
    transformCallback: () => ++callbackId,
    unregisterCallback: () => {},
    invoke: async (command, args = {}) => {
      calls.push({ command, args: clone(args) });
      if (command.startsWith("plugin:event|")) return ++callbackId;
      switch (command) {
        case "get_dashboard":
          return clone({
            account: accountsByKey[activeKeyId],
            state,
            apps,
            cachedManifest: null,
            localGatewayHealthy: true,
            localGatewayUrl: "http://127.0.0.1:18419",
            appVersion: "2.3.16",
            os: "macos",
            uiPatchPrompts: [],
          });
        case "get_running_states":
          return Object.fromEntries(apps.map((a) => [a.id, false]));
        case "sync_window_theme":
          return null;
        case "get_edgeone_status":
          return {
            nodeAvailable: true,
            nodeVersion: "v20.11.0",
            cliInstalled: false,
            cliVersion: null,
            authenticated: false,
            accountName: null,
            accountId: null,
            workspaceId: null,
            workspaceName: null,
            plan: null,
            workspaceStatus: null,
            workspaces: [],
            error: null,
          };
        case "list_edgeone_sites":
          return [];
        case "get_extensions_summary":
          return {
            mcpCount: 2,
            skillsCount: 3,
            skillsUpdatableCount: 0,
            pluginsCount: 1,
            promptsCount: 2,
          };
        case "save_settings":
          Object.assign(state, args.input);
          return clone(state);
        case "open_url":
          openUrls.push(args.url);
          return null;
        case "switch_saved_key":
          activeKeyId = args.keyId;
          return clone(accountsByKey[activeKeyId]);
        case "get_growth_summary": {
          const snap = buildSnapshotFor(activeKeyId, 7);
          if (inviterBoundOverride && snap.referral) {
            snap.referral.inviterBound = true;
          }
          return clone(snap);
        }
        case "get_growth_snapshot": {
          const capturedKey = activeKeyId;
          const days = args.days === 30 ? 30 : 7;
          // In race test, deliberately delay key-a's refresh response so key-b resolves first
          if (config.delayKeyARefreshMs && capturedKey === "key-a" && args.refresh) {
            await new Promise((r) => setTimeout(r, config.delayKeyARefreshMs));
          }
          const snap = buildSnapshotFor(capturedKey, days);
          if (inviterBoundOverride && snap.referral) {
            snap.referral.inviterBound = true;
          }
          return clone(snap);
        }
        case "bind_referral_inviter": {
          if (String(args.code).includes("BAD")) {
            throw "邀请码无效或已停用，请核对后再试";
          }
          inviterBoundOverride = true;
          const snap = buildSnapshotFor(activeKeyId, 7);
          if (snap.referral) snap.referral.inviterBound = true;
          return clone(snap);
        }
        case "save_share_poster":
          return "/Users/sandbox/Downloads/tako-share-20261201-150000.png";
        case "reveal_path":
          return null;
        case "track_growth_share":
          return null;
        default:
          return null;
      }
    },
  };
}

const server = await createServer({
  root,
  server: { host: "127.0.0.1", port: 0, strictPort: false },
});

let browser;
try {
  await server.listen();
  const address = server.httpServer.address();
  const port = typeof address === "object" && address ? address.port : 1420;
  const url = `http://127.0.0.1:${port}/`;

  const chromium = await loadChromium();
  browser = await launchBrowser(chromium);

  async function openPage(mockConfig, viewport = { width: 820, height: 680 }) {
    const context = await browser.newContext({ viewport });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    await page.addInitScript(installGrowthMock, mockConfig);
    await page.goto(url, { waitUntil: "networkidle" });
    return { context, page, pageErrors };
  }

  // =========================================================================
  // E1, E2, E3, E4 + Late-bind + Settings hideGrowthCard
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "normal",
      theme: "light",
      density: "compact",
      failImageClipboard: true,
    });

    // Overview card appears
    await page.getByTestId("overview-growth-card").waitFor({ state: "visible" });

    // E1: Open topbar popover -> popover-growth-strip visible -> click -> enters growth -> Esc returns home
    await page.getByTestId("topbar-key-switcher").click();
    const strip = page.getByTestId("popover-growth-strip");
    await strip.waitFor({ state: "visible" });
    await strip.click();

    await page.getByTestId("growth-panel").waitFor({ state: "visible" });
    assert.ok(
      await page.getByText("用量与邀请").first().isVisible(),
      "Subpage title should be 用量与邀请",
    );

    // E2: Copy invite link -> exact URL with utm_medium=copy
    await page.getByTestId("growth-copy-link").click();
    const copied = await page.evaluate(() => window.__CLIPBOARD_WRITES__.at(-1));
    assert.equal(
      copied,
      "https://tako.shiroha.tech/sign-up?aff=a1B2c3D4e5F6g7H8i9J0kL&utm_source=tako-switch&utm_medium=copy",
      "E2: Copied invite link must include utm_source=tako-switch&utm_medium=copy",
    );

    // E3: InviteCenter must NOT render a permanent QR code (PC-first layout)
    assert.equal(
      await page.getByTestId("growth-invite-qr").count(),
      0,
      "E3: InviteCenter must not show a permanent QR code in PC app",
    );

    // E4: Poster modal privacy defaults + decode actual rendered QR pixels on canvas
    await page.getByTestId("growth-open-poster").click();
    const modal = page.getByTestId("growth-poster-modal");
    await modal.waitFor({ state: "visible" });

    const posterQrGrid = await modal.evaluate((el) => {
      const canvas = el.querySelector("canvas");
      if (!canvas) return null;
      const ctx = canvas.getContext("2d");
      if (!ctx) return null;
      // White QR box interior in share-poster.ts: x=100 (padX 72 + 28), y=1056, size=194, r=20
      // Insetting by 8px keeps all 4 corners strictly inside the r=20 rounded white box (dist 16.97 < 20)
      const boxX = 100 + 8;
      const boxY = 1056 + 8;
      const boxSize = 194 - 16;
      const img = ctx.getImageData(boxX, boxY, boxSize, boxSize).data;
      const isDark = (x, y) => {
        const idx = (y * boxSize + x) * 4;
        return (img[idx] + img[idx + 1] + img[idx + 2]) / 3 < 128;
      };
      let minX = boxSize, minY = boxSize, maxX = -1, maxY = -1;
      for (let y = 0; y < boxSize; y += 1) {
        for (let x = 0; x < boxSize; x += 1) {
          if (isDark(x, y)) {
            if (x < minX) minX = x;
            if (y < minY) minY = y;
            if (x > maxX) maxX = x;
            if (y > maxY) maxY = y;
          }
        }
      }
      if (maxX < minX || maxY < minY) return null;
      // Top-left finder top border is 7 dark modules wide
      let finderPx = 0;
      while (minX + finderPx <= maxX && isDark(minX + finderPx, minY)) {
        finderPx += 1;
      }
      const cell = finderPx / 7;
      const size = Math.round((maxX - minX + 1) / cell);
      const grid = [];
      for (let r = 0; r < size; r += 1) {
        const row = [];
        const py = Math.min(boxSize - 1, Math.floor(minY + (r + 0.5) * cell));
        for (let c = 0; c < size; c += 1) {
          const px = Math.min(boxSize - 1, Math.floor(minX + (c + 0.5) * cell));
          row.push(isDark(px, py));
        }
        grid.push(row);
      }
      return grid;
    });
    assert.ok(posterQrGrid, "E3: Poster canvas must render a readable QR code");
    const decodedPosterQr = decodeQrGrid(posterQrGrid);
    const expectedPosterQr =
      "https://tako.shiroha.tech/sign-up?aff=a1B2c3D4e5F6g7H8i9J0kL&utm_source=tako-switch&utm_medium=poster";
    assert.equal(
      decodedPosterQr,
      expectedPosterQr,
      "E3: Decoded poster canvas QR must equal poster invite URL",
    );

    const defaultPosterAttrs = await modal.evaluate((el) => ({
      usageText: el.getAttribute("data-poster-usage-text") || "",
      allText: el.getAttribute("data-poster-all-text") || "",
      qrUrl: el.getAttribute("data-poster-qr-url") || "",
    }));
    assert.ok(
      !defaultPosterAttrs.usageText.includes("$"),
      `E4: Default poster usage text must not contain $: ${defaultPosterAttrs.usageText}`,
    );
    assert.ok(
      !defaultPosterAttrs.allText.includes("cr_"),
      "E4: Poster must never contain cr_ key",
    );
    assert.ok(
      !defaultPosterAttrs.allText.includes("ShirohaAlice"),
      "E4: Default poster must not contain nickname",
    );
    assert.ok(
      !defaultPosterAttrs.allText.includes("12.34"),
      "E4: Poster must never contain wallet balance",
    );
    assert.ok(
      !defaultPosterAttrs.allText.includes("takoswitch@mac"),
      "E4: Poster must never contain device/token name",
    );
    assert.equal(
      defaultPosterAttrs.qrUrl,
      "https://tako.shiroha.tech/sign-up?aff=a1B2c3D4e5F6g7H8i9J0kL&utm_source=tako-switch&utm_medium=poster",
    );

    // Verify toggling cost & nickname works safely (still masked nickname, never balance)
    await page.getByTestId("poster-toggle-cost").click();
    await page.getByTestId("poster-toggle-nickname").click();
    const toggledAttrs = await modal.evaluate((el) => ({
      usageText: el.getAttribute("data-poster-usage-text") || "",
      allText: el.getAttribute("data-poster-all-text") || "",
    }));
    assert.ok(toggledAttrs.usageText.includes("$5.12"), "Toggled cost should show spend $5.12");
    assert.ok(toggledAttrs.allText.includes("S***"), "Toggled nickname should show S***");
    assert.ok(!toggledAttrs.allText.includes("ShirohaAlice"), "Full nickname must never appear");
    assert.ok(!toggledAttrs.allText.includes("12.34"), "Wallet balance must never appear");

    // Copy image fallback (failImageClipboard=true -> auto saves PNG and shows reveal button)
    await page.getByTestId("growth-poster-copy").click();
    await page.getByTestId("growth-poster-saved-notice").waitFor({ state: "visible" });
    await page.getByTestId("growth-poster-reveal").click();

    // Esc closes poster modal ONLY, staying on growth subpage
    await page.keyboard.press("Escape");
    await modal.waitFor({ state: "hidden" });
    assert.ok(
      await page.getByTestId("growth-panel").isVisible(),
      "Esc from poster modal should stay on growth subpage",
    );

    // Late-bind inviter (State B): invalid code shows error; valid code hides banner
    await page.getByTestId("growth-bind-inviter-input").fill("BADCODE123");
    await page.getByTestId("growth-bind-inviter-submit").click();
    await page.getByTestId("growth-bind-inviter-error").waitFor({ state: "visible" });

    await page
      .getByTestId("growth-bind-inviter-input")
      .fill("https://tako.shiroha.tech/sign-up?aff=VALIDFRIENDCODE1234567");
    await page.getByTestId("growth-bind-inviter-submit").click();
    await page.getByTestId("growth-bind-inviter-banner").waitFor({ state: "hidden" });

    // Switch 7d -> 30d
    await page.getByTestId("growth-days-30").click();
    await page.waitForTimeout(100);

    // E1 part 2: Esc from growth subpage returns to overview
    await page.keyboard.press("Escape");
    await page.getByTestId("overview-growth-card").waitFor({ state: "visible" });

    assert.deepEqual(pageErrors, [], `Unexpected page errors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // E5: trial_usd="0" / trialActive=false -> zero "领 $" or "送 $" anywhere
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "no_trial",
      theme: "light",
      density: "compact",
    });

    await page.getByTestId("overview-growth-card").waitFor({ state: "visible" });
    const overviewText = await page.getByTestId("overview-growth-card").innerText();
    assert.ok(!overviewText.includes("领 $"), `E5 overview must not contain 领 $: ${overviewText}`);

    await page.getByTestId("topbar-key-switcher").click();
    const stripText = await page.getByTestId("popover-growth-strip").innerText();
    assert.ok(!stripText.includes("领 $"), `E5 popover strip must not contain 领 $: ${stripText}`);
    await page.getByTestId("popover-growth-strip").click();

    await page.getByTestId("growth-panel").waitFor({ state: "visible" });
    const panelText = await page.getByTestId("growth-panel").innerText();
    assert.ok(!panelText.includes("领 $"), `E5 panel must not contain 领 $: ${panelText}`);

    // Check all 3 share copy styles have zero "送 $" / "领 $"
    for (const style of ["concise", "report", "geek"]) {
      await page.getByTestId("growth-copy-text-trigger").click();
      await page.getByTestId(`growth-copy-style-${style}`).click();
      const text = await page.evaluate(() => window.__CLIPBOARD_WRITES__.at(-1));
      assert.ok(
        !text.includes("送 $") && !text.includes("领 $"),
        `E5 share copy (${style}) must not mention trial USD when disabled: ${text}`,
      );
    }

    // Check poster modal also has zero "领 $"
    await page.getByTestId("growth-open-poster").click();
    const allPosterText = await page
      .getByTestId("growth-poster-modal")
      .getAttribute("data-poster-all-text");
    assert.ok(
      !allPosterText?.includes("领 $") && !allPosterText?.includes("$"),
      `E5 poster must not contain $ when trial disabled and showCost off: ${allPosterText}`,
    );

    assert.deepEqual(pageErrors, [], `Unexpected E5 errors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // E6: Empty, Unsupported, Stale + Theme/Density/Width Matrix Screenshots
  // =========================================================================
  const matrix = [
    { scenario: "normal", theme: "light", density: "compact", width: 720, height: 640 },
    { scenario: "normal", theme: "dark", density: "comfortable", width: 1100, height: 760 },
    { scenario: "empty", theme: "light", density: "compact", width: 720, height: 640 },
    { scenario: "unsupported", theme: "dark", density: "compact", width: 720, height: 640 },
    { scenario: "stale", theme: "light", density: "comfortable", width: 1100, height: 760 },
  ];

  for (const cfg of matrix) {
    const { context, page, pageErrors } = await openPage(
      { scenario: cfg.scenario, theme: cfg.theme, density: cfg.density },
      { width: cfg.width, height: cfg.height },
    );

    if (cfg.scenario === "unsupported") {
      // Overview card is hidden when unsupported; enter via key switcher or verify hidden
      assert.equal(await page.getByTestId("overview-growth-card").count(), 0);
      await page.getByTestId("topbar-key-switcher").click();
      assert.equal(await page.getByTestId("popover-growth-strip").count(), 0);
    } else {
      await page.getByTestId("overview-growth-detail").click();
      await page.getByTestId("growth-panel").waitFor({ state: "visible" });

      if (cfg.scenario === "empty") {
        await page.getByTestId("growth-usage-empty").waitFor({ state: "visible" });
        await page.getByTestId("growth-invites-empty").waitFor({ state: "visible" });
        assert.equal(
          await page.getByTestId("growth-open-poster").isDisabled(),
          true,
          "E6: Poster button must be disabled when usage is empty",
        );
      } else if (cfg.scenario === "stale") {
        await page.getByTestId("growth-stale-banner").waitFor({ state: "visible" });
      }

      // Assert zero horizontal page overflow at both 720px and 1100px
      const overflowPx = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      assert.ok(
        overflowPx <= 1,
        `E6: Horizontal overflow ${overflowPx}px in ${cfg.scenario}/${cfg.theme}/${cfg.density}@${cfg.width}`,
      );

      await page.screenshot({
        path: path.join(
          outputDir,
          `growth-${cfg.scenario}-${cfg.theme}-${cfg.density}-${cfg.width}.png`,
        ),
        fullPage: false,
      });
    }

    assert.deepEqual(pageErrors, [], `Unexpected E6 errors (${cfg.scenario}): ${pageErrors.join("; ")}`);
    await context.close();
  }

  // Also test unsupported downgrade view directly on GrowthPanel (e.g. account.growthSupported=true initially, then /usage returns 404 -> supported=false)
  {
    const { context, page, pageErrors } = await openPage(
      { scenario: "normal", theme: "dark", density: "compact" },
      { width: 720, height: 640 },
    );
    await page.getByTestId("overview-growth-detail").click();
    await page.getByTestId("growth-panel").waitFor({ state: "visible" });
    // Now flip backend response to unsupported and click retry/refresh via topbar refresh
    await page.evaluate(() => {
      const orig = window.__TAURI_INTERNALS__.invoke;
      window.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
        if (cmd === "get_growth_snapshot") {
          return {
            supported: false,
            accountKey: "101",
            fetchedAtUnix: 0,
            stale: false,
            usage: null,
            referral: null,
            error: null,
          };
        }
        return orig(cmd, args);
      };
    });
    await page.getByTestId("growth-days-30").click();
    await page.getByTestId("growth-legacy-fallback").waitFor({ state: "visible" });
    await page.screenshot({
      path: path.join(outputDir, "growth-legacy-fallback-dark-720.png"),
      fullPage: false,
    });
    assert.deepEqual(pageErrors, []);
    await context.close();
  }

  // =========================================================================
  // E7: Switch Key on Growth Subpage -> zero cross-account flash / stale overwrite
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "normal",
      delayKeyARefreshMs: 450,
    });

    await page.getByTestId("overview-growth-detail").click();
    await page.getByTestId("growth-panel").waitFor({ state: "visible" });

    // Switch immediately to key-b while key-a's delayed refresh is still in flight
    await page.getByTestId("topbar-key-switcher").click();
    await page.getByText("BetaBob - 副号").click();

    await page.waitForFunction(
      () =>
        document
          .querySelector('[data-testid="growth-invite-code"]')
          ?.textContent?.includes("b9Z8"),
    );

    // Wait longer than key-a's delayed response and ensure key-a NEVER overwrites key-b!
    await page.waitForTimeout(600);
    const codeText = await page.getByTestId("growth-invite-code").innerText();
    const walletText = await page.getByTestId("growth-wallet-remain").innerText();
    assert.ok(
      codeText.includes("b9Z8"),
      `E7: Expected key-b invite code after delayed key-a settles, got ${codeText}`,
    );
    assert.equal(walletText, "$40.00", "E7: Expected key-b wallet balance $40.00");

    assert.deepEqual(pageErrors, [], `Unexpected E7 errors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // E8: Guest (State D) Onboarding + Invite Code Sign-Up Redirect
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "guest",
      theme: "light",
      density: "compact",
    });

    await page.getByTestId("overview-growth-card").waitFor({ state: "visible" });
    await page.getByTestId("overview-growth-detail").click();
    await page.getByTestId("growth-guest-onboarding").waitFor({ state: "visible" });

    await page
      .getByTestId("growth-guest-aff-input")
      .fill("https://tako.shiroha.tech/sign-up?aff=FRIENDCODE1234567890AB");
    await page.getByTestId("growth-guest-aff-submit").click();

    const opened = await page.evaluate(() => window.__OPEN_URLS__.at(-1));
    assert.equal(
      opened,
      "https://tako.shiroha.tech/sign-up?aff=FRIENDCODE1234567890AB",
      "E8: Guest invite submit must open /sign-up?aff=<extracted_code>",
    );

    await page.screenshot({
      path: path.join(outputDir, "growth-guest-light-compact-820.png"),
      fullPage: false,
    });

    assert.deepEqual(pageErrors, [], `Unexpected E8 errors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // E9: Simple Mode Bottom Growth Strip (Normal + Unsupported Fallback)
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage({
      scenario: "normal",
      uiMode: "simple",
      theme: "light",
      density: "compact",
    });

    const strip = page.getByTestId("simple-growth-strip");
    await strip.waitFor({ state: "visible" });
    const text = await strip.innerText();
    assert.ok(text.includes("$0.84"), `E9 simple strip must display today consume $0.84, got: ${text}`);
    assert.ok(text.includes("邀请好友"), `E9 simple strip must show 邀请好友 CTA, got: ${text}`);
    assert.ok(text.includes("永久返利") && text.includes("5%"), `E9 simple strip must display 5% permanent rebate hint, got: ${text}`);
    assert.ok(!text.includes("本月返利"), `E9 simple strip must omit 本月返利, got: ${text}`);
    assert.ok(text.includes("查看详情") && !text.includes("查看海报"), `E9 simple strip must say 查看详情 instead of 查看海报, got: ${text}`);
    await page.getByTestId("simple-growth-detail-btn").click();
    await page.getByTestId("growth-panel").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("share-poster-modal").count(), 0, "Clicking 查看详情 should land on growth-panel without auto-opening poster modal");

    assert.deepEqual(pageErrors, [], `Unexpected E9 normal errors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  {
    const { context, page, pageErrors } = await openPage({
      scenario: "unsupported",
      uiMode: "simple",
      theme: "light",
      density: "compact",
    });

    const strip = page.getByTestId("simple-growth-strip");
    await strip.waitFor({ state: "visible" });
    const text = await strip.innerText();
    assert.ok(
      text.includes("Web 返利页") && text.includes("Web 钱包"),
      `E9 unsupported simple strip must show Web fallback buttons, got: ${text}`,
    );
    await page.getByTestId("simple-growth-detail-btn").click();
    const opened = await page.evaluate(() => window.__OPEN_URLS__.at(-1));
    assert.equal(opened, "https://tako.shiroha.tech/wallet");

    assert.deepEqual(pageErrors, [], `Unexpected E9 unsupported errors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // E10: Enterprise Mode (Capped Key) — Topbar, Popover, Overview, Usage Detail, Settings, Simple Mode
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage(
      {
        scenario: "enterprise_capped",
        uiMode: "developer",
        theme: "light",
        density: "compact",
      },
      { width: 980, height: 740 },
    );

    // Topbar: no recharge button, enterprise badge + remaining token quota visible
    await page.getByTestId("topbar-enterprise-badge").waitFor({ state: "visible" });
    assert.equal(
      await page.getByTestId("topbar-recharge").count(),
      0,
      "E10: Enterprise mode must hide topbar recharge button",
    );
    const switcherText = await page.getByTestId("topbar-key-switcher").innerText();
    assert.ok(switcherText.includes("企业"), `E10: switcher should show 企业 badge, got: ${switcherText}`);
    assert.ok(switcherText.includes("$10.00"), `E10: switcher should show token remain $10.00, got: ${switcherText}`);

    // Popover: shows enterprise quota + enterprise usage strip, hides master wallet/referral/platform link
    await page.getByTestId("topbar-key-switcher").click();
    await page.getByTestId("popover-enterprise-badge").waitFor({ state: "visible" });
    const quotaBoxText = await page.getByTestId("popover-enterprise-quota").innerText();
    assert.ok(quotaBoxText.includes("当前密钥额度") && quotaBoxText.includes("$10.00") && quotaBoxText.includes("$2.50"), `E10 popover quota unexpected: ${quotaBoxText}`);
    assert.equal(await page.getByTestId("popover-growth-strip").count(), 0, "E10: must not show referral strip in popover");
    await page.getByTestId("popover-enterprise-usage-strip").waitFor({ state: "visible" });
    await page.keyboard.press("Escape");

    // Developer Overview card: single-key usage only, no invite/poster buttons
    const overviewCard = page.getByTestId("overview-growth-card");
    await overviewCard.waitFor({ state: "visible" });
    assert.equal(await overviewCard.getAttribute("data-account-mode"), "enterprise");
    const overviewText = await overviewCard.innerText();
    assert.ok(overviewText.includes("当前密钥用量"), `E10 overview title unexpected: ${overviewText}`);
    assert.ok(overviewText.includes("剩余额度 $10.00"), `E10 overview remain unexpected: ${overviewText}`);
    assert.ok(!overviewText.includes("邀请") && !overviewText.includes("返利"), `E10 overview must not mention referral/rebate: ${overviewText}`);
    assert.equal(await page.getByTestId("overview-growth-copy-link").count(), 0);
    assert.equal(await page.getByTestId("overview-growth-poster").count(), 0);

    // Open Enterprise Usage Detail page
    await page.getByTestId("overview-growth-detail").click();
    const growthPanel = page.getByTestId("growth-panel");
    await growthPanel.waitFor({ state: "visible" });
    assert.equal(await growthPanel.getAttribute("data-account-mode"), "enterprise");
    await page.getByTestId("growth-enterprise-overview").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("growth-token-remain").innerText(), "$10.00");
    assert.equal(await page.getByTestId("growth-token-used").innerText(), "$2.50");
    await page.getByTestId("growth-usage-trend").waitFor({ state: "visible" });
    await page.getByTestId("growth-top-models").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("growth-invite-center").count(), 0, "E10: InviteCenter must be hidden in enterprise mode");
    assert.equal(await page.getByTestId("growth-share-toolbox").count(), 0, "E10: ShareToolbox must be hidden in enterprise mode");
    assert.equal(await page.getByTestId("growth-invites-list").count(), 0, "E10: Recent invites must be hidden in enterprise mode");
    const detailText = await growthPanel.innerText();
    assert.ok(!detailText.includes("充值钱包") && !detailText.includes("钱包余额"), `E10 detail must not show wallet/recharge: ${detailText}`);

    await page.screenshot({
      path: path.join(outputDir, "growth-enterprise-capped-light.png"),
      fullPage: false,
    });

    // Check General Settings enterprise card & toggle labels
    await page.getByTestId("topbar-key-switcher").click();
    await page.getByRole("button", { name: "设置", exact: true }).click();
    const settingsQuota = page.getByTestId("settings-enterprise-quota");
    await settingsQuota.waitFor({ state: "visible" });
    const settingsCardText = await page.getByTestId("settings-account-keys-card").innerText();
    assert.ok(settingsCardText.includes("企业模式") && settingsCardText.includes("当前密钥额度") && settingsCardText.includes("$10.00"), `E10 settings unexpected: ${settingsCardText}`);
    assert.ok(!settingsCardText.includes("平台密钥管理") && !settingsCardText.includes("钱包余额"), `E10 settings must hide master console links/wallet: ${settingsCardText}`);

    assert.deepEqual(pageErrors, [], `Unexpected E10 errors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  // =========================================================================
  // E11: Enterprise Mode (Unlimited Key + Simple Mode Strip)
  // =========================================================================
  {
    const { context, page, pageErrors } = await openPage(
      {
        scenario: "enterprise_unlimited",
        uiMode: "simple",
        theme: "dark",
        density: "compact",
      },
      { width: 980, height: 740 },
    );

    assert.equal(await page.getByTestId("topbar-recharge").count(), 0);
    await page.getByTestId("topbar-token-unlimited").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("topbar-token-unlimited").innerText(), "无限额");

    const strip = page.getByTestId("simple-growth-strip");
    await strip.waitFor({ state: "visible" });
    assert.equal(await strip.getAttribute("data-account-mode"), "enterprise");
    const stripText = await strip.innerText();
    assert.ok(stripText.includes("企业密钥") && stripText.includes("$0.62") && stripText.includes("无限额"), `E11 simple strip unexpected: ${stripText}`);
    assert.ok(!stripText.includes("邀请好友") && !stripText.includes("返利"), `E11 simple strip must not show referral: ${stripText}`);

    await page.getByTestId("simple-growth-detail-btn").click();
    await page.getByTestId("growth-enterprise-overview").waitFor({ state: "visible" });
    assert.equal(await page.getByTestId("growth-token-remain").innerText(), "无限额");
    assert.equal(await page.getByTestId("growth-token-used").innerText(), "$5.00");
    assert.equal(await page.getByTestId("growth-invite-center").count(), 0);

    await page.screenshot({
      path: path.join(outputDir, "growth-enterprise-unlimited-dark.png"),
      fullPage: false,
    });

    assert.deepEqual(pageErrors, [], `Unexpected E11 errors: ${pageErrors.join("; ")}`);
    await context.close();
  }

  console.log("PASS: All Growth UI E2E checks (E1-E11) succeeded!");
} finally {
  if (browser) await browser.close();
  await server.close();
}
