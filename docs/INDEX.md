# OpenBizStock 工程档案索引

**一句话架构**：Rust 单二进制的通用 AI 进销存内核——只追加账本 + 提议确认，SQLite 单写存储，REST 为真相接口、MCP 为薄适配，行业逻辑只进行业包（橱柜包第一）。

**当前版本**：0.1.23（官网 `version.json` 为更新通道真相源）

**历史**：2027-01-01 起仓库只有一条历史——GitHub 发布线与本地线已正式合并（合并提交 4f38045），本地线独有的生产模块、日结、HR 同步、iOS 壳均在 main 内，不再有第二套未推送历史。

| 要找什么 | 去哪里 |
|---|---|
| 架构说明 | `docs/ARCHITECTURE.md` |
| 领域术语表 | `docs/GLOSSARY.md` |
| 发布标准（四条 + 先发后审） | `docs/PUBLISH-STANDARD.md` |
| 已上线修复登记册 | `docs/release-fix-registry.json` |
| 发后回归清单 / 探活脚本 | `docs/POST-DEPLOY-CHECKS.md` / `scripts/post-deploy-check.sh` |
| 检查分层（快/发布/夜间） | `docs/check-system.md` / `scripts/check.py` |
| 流程测试入口 | `scripts/test-flows.sh` |
| 备份恢复 / 规则包闭环 / 配置申请 | `docs/backup-restore.md` / `docs/rule-pack-policy-loop.md` / `docs/setup-requests.md` |

日常只读本页定位，明细按需打开对应文件。
