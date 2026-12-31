# OpenBizStock iOS 壳

与安卓壳同构：同一个 Rust 服务、同一套管理端页面。区别只在进程模型——

- 安卓：Rust 二进制作为子进程随 APK 运行，壳用 WebView 打开 127.0.0.1:8787。
- iOS：系统不许子进程，Rust 服务编成静态库（`crates/stock-ios-bridge`，C 接口 `obs_start_server`）链进 Swift 壳，在进程内工作线程上跑，WKWebView 打开 127.0.0.1:18787（避开 8787：iOS 模拟器与宿主机共用回环口，8787 常被本机开发服务占用）。

数据同样只存本机（Documents 里的 SQLite），首次启动自动种入虚构演示数据，与安卓首启体验一致。管理端页面随 App 版本更新（苹果不允许应用内下载新包，内容更新走 App Store 更新通道，这一点与安卓的打开自动更新不同）。

## 构建（在 Mac 上）
```sh
scripts/build-ios-lib.sh iphonesimulator   # 或由 Xcode 构建阶段自动执行
xcodebuild -project ios/OpenBizStock.xcodeproj -scheme OpenBizStock \
  -destination 'platform=iOS Simulator,name=iPhone 17 Pro' build
```
工程要点：Bundle ID `app.openbizstock`，iOS 15.0 起，手动签名、团队留空（模拟器构建不需要团队；真机/TestFlight 需用户 Apple Developer 账号选团队）。启动屏用 Info.plist 的 UILaunchScreen（不走 storyboard，避开 ibtool 在无界面会话下不可用）。

商店备料见 `docs/app-store-connect.md` 与 `docs/store-listing-apple.md`。
