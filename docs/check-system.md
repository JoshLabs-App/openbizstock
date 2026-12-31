# OpenBizStock 检查体系（定版落地）

原则：没修改不重复检查；修改触发对应层；发布前完整检查；夜间只查当天有变更的。

## 分层
- 快速层 `python3 scripts/check.py fast`：按变更文件映射——改 Rust 跑全测试，改页面/官网跑页面契约；无变更直接跳过。
- 发布层 `python3 scripts/check.py release`：fmt + clippy -D warnings + 全测试 + 页面契约 + 依赖方向，发布前必跑，红不发布。
- 夜间变更层 `python3 scripts/check.py nightly`：只查当天有提交变更时跑全测试+页面契约，无变更跳过。

## 相关入口（工程档案）

- 流程测试入口：`scripts/test-flows.sh`——本机起服务（临时库 + 演示种子），用真实 HTTP 走完「查库存 → AI 提议 → 真人确认落账」全链并验权限红线（坏钥匙 401、AI 直写/自确认 403、确认后库存按提议变动），不连线上。
- 发后回归：`scripts/post-deploy-check.sh [--expect-version X.Y.Z]` 探线上官网通道（首页/中文页/version.json/四平台下载直链）；逐条清单见 `docs/POST-DEPLOY-CHECKS.md`，与 `docs/release-fix-registry.json` 的 probe 对应。
- 发布纪律：`docs/PUBLISH-STANDARD.md`（四条 + 先发布再审查）；架构：`docs/ARCHITECTURE.md`；术语：`docs/GLOSSARY.md`。

## 按本软件特殊性的检查内容
- 库存流水只追加：ledger_append_only_and_rebuildable、ledger_rebuild_property、double_reversal_rejected、atomicity_rollback_on_failure。
- 占用发货守恒：committable_formula、concurrency_never_over_reserves、reservation_lifecycle_partial_ship、cancel_reverses_reservation、double_confirm_rejected_reservation_once。
- 经销商价与拆单一致性：cabinet_loop、cabinet_pack_validation、price_snapshot_pinned、unit_conversion。
- MCP/提议确认：proposal_books_only_after_confirm（未确认不落账）、proposal_expiry_hash_and_version（过期/篡改/版本过期拒绝）、permission_scopes_enforced、cross_tenant_refused。
- 收款欠款提醒账本：payments_receivables_reminders_books。
- 页面契约：禁口头化/术语词、AI 自动化入口显形、兄弟墙三件套、数字块两段色、版本号单源、更新通道 version.json。
- 像素量测：真机/模拟器截图量测顶栏、边距、底栏、系列色，与兄弟软件 UI 模面规范对照（发布验收人工+脚本量色）。
- 组合矩阵：平台（安卓/桌面/官网）× 页面（今天/商品/订单/出入库/更多）× 状态（空/有数据/待确认/预警），发布层逐格截图核对，快速层只查变更格。
