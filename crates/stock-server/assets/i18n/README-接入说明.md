# OpenBizStock 多语言资源包（待接入）

现状审计（2026-12-30）：商家端 `admin.html` 为单文件中文界面（`<html lang="zh">`，
含中文界面字符串 557 条/40 字以内口径），此前无任何 i18n 机制；官网 `site/` 已有
英文版与 `site/zh/` 中文版两套静态页（营销站双语已具备，缺繁體與法語）。

本目录为低侵入资源包，未改动 `admin.html` 本体（并行线正在改该文件，避免冲突）：

- `en.json` / `zh-Hant.json` / `fr.json`：以简体中文原文为键（与 OpenBizBooks 同一口径），
  首批 90 条高频界面词（导航、聊天首页、库存、出入库、订单、通用按钮与提示），三语齐全。
- `zh-Hans.json`：空对象——简体即原文，无需词条。
- `i18n.js`：运行时翻译层。语言存 `localStorage: obs_ui_lang`，缺词回退英文并登记
  `window.__i18nMissing`；含 `ObsI18n.fmtMoney / fmtDate`（Intl，随语言切 locale）。

## 接入步骤（待并行线收口后执行，约半小时）

1. 服务端把 `assets/i18n/` 整目录按静态资源下发（路径 `/i18n/*.json`、`/i18n/i18n.js`）。
2. `admin.html` 在 `</body>` 前加一行 `<script src="i18n/i18n.js"></script>`，
   并在顶栏设置区加语言切换（调用 `ObsI18n.setLang('en'|'zh-Hans'|'zh-Hant'|'fr')`，
   选项自称：English / 简体中文 / 繁體中文 / Français）。
3. 金额、日期渲染改走 `ObsI18n.fmtMoney / fmtDate`。
4. 打开各语言跑一遍聊天首页与库存列表，把 `window.__i18nMissing` 导出补词，
   直到高频页面缺词清单为空；剩余长尾字符串按同一口径分批补入 JSON。

覆盖率口径：首批 90 / 557 条短字符串 ≈ 16%，但按出现频次计为高频优先；
全量补齐需在接入后按缺词登记逐批推进（预估总量 700–900 条含长句）。
