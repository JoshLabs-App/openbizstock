# OpenBizStock — App Store Connect 建应用备料清单（2026-12-31）

状态：只备齐，不提审。提审等用户确认。

## 建议登记值
| 字段 | 建议值 | 说明 |
|---|---|---|
| 平台 | iOS | 与安卓线分开 |
| 名称 | OpenBizStock AI 进销存 | 见 `docs/store-listing-apple.md` |
| Bundle ID | `app.openbizstock` | 与安卓包名同口径；iOS 工程已按此构建 |
| SKU | `openbizstock-ios` | 后台内部标识，登记后不可改 |
| 主要语言 | 简体中文 | 次语言 English (U.S.)，文案随后补译 |
| 类别 | 主要：商务（Business）；次要：效率（Productivity） | 进销存属商务类 |
| 版本 | 0.1.23（构建号 24） | 工程 MARKETING_VERSION / CURRENT_PROJECT_VERSION 已设 |
| 最低系统 | iOS 15.0 | 工程部署目标 |

## 齐缺表
| 项 | 状态 |
|---|---|
| iOS 壳工程（WKWebView＋进程内 Rust 服务） | ✅ 已建，`ios/` |
| 模拟器构建＋装机＋首屏实拍 | ✅ 已验（iPhone 17 Pro；iOS 26.5 模拟器） |
| 真机目标静态库（aarch64-apple-ios） | ✅ 已构建通过 |
| App 图标 1024×1024（S 立方体正式图标） | ✅ 已由标志源文件真渲染 |
| 商店文案（名称/副标题/关键词/描述/推广文本） | ✅ 备稿 `docs/store-listing-apple.md` |
| 6.9 英寸截图 | ◐ 第 1 张已实拍（开通页）；其余 5 张需模拟器内操作后实拍，脚本已备 |
| 隐私政策网址 | ❌ 缺：官网 openbizstock.com/privacy 目前 404，提审前必须先上线隐私页 |
| App 隐私（数据收集申报） | ◐ 口径已定待填：业务数据只存用户设备；内置 AI 对话文本经官网代理转发至模型服务（不含账号标识），申报时按「与用户无关的数据—使用数据」如实勾选，提审前再逐项核对 |
| 年龄分级问卷 | ◐ 待填：无敏感内容，预计 4+ |
| 开发者账号签名团队（Team ID） | ❌ 卡点：需用户本人 Apple Developer 账号 |
| App Store Connect 建应用 | ❌ 卡点：需在用户账号下操作（网页后台），建好后才能传包 |
| 加密出口合规（ITSAppUsesNonExemptEncryption） | ◐ 待定：应用含 TLS（rustls），提审时按自用加密豁免口径申报 |

## 卡点（需用户本人/账号操作，单列）
1. Apple Developer 账号登录 App Store Connect，新建 App：填上表登记值（Bundle ID 需先在开发者后台注册）。
2. 给构建签名用的 Team ID（或由账号持有人在 Xcode 登录 Apple ID 后选团队）。
3. 隐私政策页上线后回填网址（官网线工作，本线已报缺口）。

以上三项到位后，本线可完成：Archive → 上传 TestFlight → 补齐其余截图与分级问卷 → 停在「提交审核」前等用户确认。
