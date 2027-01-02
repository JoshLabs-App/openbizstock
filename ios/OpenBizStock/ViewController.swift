import UIKit
import WebKit

/// OpenBizStock iOS shell — the Android shell's twin.
/// Android runs the Rust server as a child process (jniLibs binary);
/// iOS forbids child processes, so the same Rust server is linked in
/// as a static library and runs in-process on a worker thread, bound to
/// 127.0.0.1. This controller only starts it and shows the local admin
/// UI in a WKWebView. Data stays on the phone (SQLite in Documents).
final class ViewController: UIViewController, WKNavigationDelegate {
    private var webView: WKWebView?
    private let statusLabel = UILabel()
    private let port: UInt16 = 18787 // not 8787: the iOS Simulator shares the host loopback, where other dev servers commonly sit on 8787

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0x4E/255, green: 0x4B/255, blue: 0xD6/255, alpha: 1)

        statusLabel.text = "OpenBizStock 启动中…\nAI 正在接管你的进销存"
        statusLabel.numberOfLines = 0
        statusLabel.textAlignment = .center
        statusLabel.textColor = .white
        statusLabel.font = .systemFont(ofSize: 18)
        statusLabel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(statusLabel)
        NSLayoutConstraint.activate([
            statusLabel.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            statusLabel.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            statusLabel.leadingAnchor.constraint(greaterThanOrEqualTo: view.leadingAnchor, constant: 24),
            statusLabel.trailingAnchor.constraint(lessThanOrEqualTo: view.trailingAnchor, constant: -24),
        ])

        startServer()
        pollUntilReady(attempt: 0)
    }

    private func startServer() {
        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let dbPath = docs.appendingPathComponent("openbizstock.db").path
        let rc = obs_start_server(dbPath, port)
        if rc != 0 {
            showError("本机服务启动失败，请完全关闭 App 后重开。")
        }
    }

    /// Health-check until the admin UI answers, then show it — same
    /// 15-second budget as the Android shell (75 × 200 ms).
    private func pollUntilReady(attempt: Int) {
        guard webView == nil else { return }
        let url = URL(string: "http://127.0.0.1:\(port)/health")!
        var req = URLRequest(url: url)
        req.timeoutInterval = 0.5
        URLSession.shared.dataTask(with: req) { [weak self] _, resp, _ in
            guard let self else { return }
            let ok = (resp as? HTTPURLResponse)?.statusCode == 200
            DispatchQueue.main.async {
                if ok {
                    self.showAdmin()
                } else if attempt < 75 {
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) {
                        self.pollUntilReady(attempt: attempt + 1)
                    }
                } else {
                    self.showError("本机服务启动失败，请完全关闭 App 后重开。")
                }
            }
        }.resume()
    }

    private func showAdmin() {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .default()
        let web = WKWebView(frame: view.bounds, configuration: config)
        web.navigationDelegate = self
        web.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        web.allowsBackForwardNavigationGestures = true
        view.addSubview(web)
        // The admin UI ships inside the Rust library; never serve a
        // stale cached page after an app update. localStorage (the
        // key) is kept — same rule as the Android shell.
        var req = URLRequest(url: URL(string: "http://127.0.0.1:\(port)/")!)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        web.load(req)
        webView = web
        statusLabel.isHidden = true
    }

    private func showError(_ message: String) {
        statusLabel.text = message
    }
}
