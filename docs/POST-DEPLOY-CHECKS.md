# OpenBizStock 发后回归清单

> 发布标准第 4 条的落地清单。每次发布后跑完本清单才算发布完成；缺一项：修根因、重发、再查，循环到干净；修不好回滚上一版并报用户。
> 清单条目与 `docs/release-fix-registry.json` 的 probe 一一对应；新增线上修复时，同批在本清单加对应条目。

## 一、自动探活（脚本）

`scripts/post-deploy-check.sh [--expect-version X.Y.Z]`，零依赖（bash + curl），查线上官网通道：

1. 官网首页 `/` 与中文页 `/zh/` 返回 200。
2. `version.json` 返回 200；给了 `--expect-version` 时版本必须相等（应用内更新通道指向新版）。
3. 四平台下载直链 `/download/windows|mac|android|linux` 跟随跳转后返回 200。
4. 任一项红 → 退出码非零并打印修复指引。

## 二、登记册探针回归（逐条）

在本机或测试机对新版二进制逐条验 `release-fix-registry.json` 中每个条目的 probe，重点：

- 账本类：`cargo test --workspace` 中流水只追加、占用守恒、经销商价与拆单、提议确认、跨租户五组测试全绿（与 `docs/check-system.md` 的发布层清单一致；按先发后审规则在发布后后台补跑 `python3 scripts/check.py release` 全量）。
- 流程类：`scripts/test-flows.sh` 本机演示全流程绿（种子 → 查库存 → 提议 → 确认落账 → 发货 → 收款 → 欠款一致）。
- 页面类：管理台实拍核对——聊天主页首屏（汇报卡 + AI 气泡、对话栏固定底部）、顶栏纯色、兄弟墙仅三件套、页面契约禁词零命中。
- 渠道类：旧版应用打开后能检测到新版并走自动升级一轮，数据保留、同版不重复打扰。

## 三、通道专项

- `app` 通道：GitHub Release 四平台资产齐全且为本轮新构建（逐个核对文件哈希与本机构建一致，防旧包混入）；Android 包 versionCode/versionName 与待发版本一致。
- `site` 通道：下载直链指向最新 Release；199 配置申请表可提交且后台 KV 有记录（测后删除测试申请）。

## 四、记录

每轮回归结果记入当次发布说明：跑了哪几项、哪项红、如何修、何时转绿。回滚时写明回滚到哪一版与原因，并报用户。
