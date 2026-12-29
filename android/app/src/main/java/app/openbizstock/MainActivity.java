package app.openbizstock;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageInstaller;
import android.graphics.Color;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebChromeClient;
import android.webkit.WebViewClient;
import android.provider.Settings;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.concurrent.TimeUnit;

/**
 * OpenBizStock Android shell: the full Rust server ships inside the APK as
 * jniLibs/arm64-v8a/libopenbizstock.so and runs as a child process bound to
 * 127.0.0.1; this Activity only starts it and shows the local admin UI in a
 * WebView. Data stays on the phone (SQLite in the app-private directory).
 */
public class MainActivity extends Activity {
    private Process server;
    private WebView web;
    private FrameLayout root;
    private LinearLayout banner;
    private TextView bannerText;
    private ProgressBar bannerBar;
    private Button bannerBtn;
    private String pendingVersion;
    private File pendingApk;
    private static MainActivity instance;
    private final Handler ui = new Handler(Looper.getMainLooper());
    private static final String VERSION_URL = "https://openbizstock.com/version.json";
    private static final String APK_URL = "https://openbizstock.com/download/android";
    private static final long PROMPT_COOLDOWN_MS = 24L * 60 * 60 * 1000;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        TextView loading = new TextView(this);
        loading.setText("OpenBizStock 启动中…\nAI 正在接管你的进销存");
        loading.setTextSize(18);
        loading.setPadding(48, 96, 48, 48);
        root = new FrameLayout(this);
        root.addView(loading);
        setContentView(root);
        instance = this;
        new Thread(this::startServer).start();
        new Thread(this::checkForUpdate).start();
    }

    private void startServer() {
        try {
            File bin = new File(getApplicationInfo().nativeLibraryDir, "libopenbizstock.so");
            File db = new File(getFilesDir(), "openbizstock.db");
            ProcessBuilder pb = new ProcessBuilder(bin.getAbsolutePath(), "serve");
            pb.directory(getFilesDir());
            pb.environment().put("OBS_BIND", "127.0.0.1");
            pb.environment().put("PORT", "8787");
            pb.environment().put("OBS_DB", db.getAbsolutePath());
            pb.environment().put("HOME", getFilesDir().getAbsolutePath());
            pb.environment().put("TMPDIR", getCacheDir().getAbsolutePath());
            pb.redirectErrorStream(true);
            server = pb.start();
            // Drain output so the pipe never blocks the server.
            new Thread(() -> {
                try (BufferedReader r = new BufferedReader(
                        new InputStreamReader(server.getInputStream()))) {
                    while (r.readLine() != null) { /* discard */ }
                } catch (Exception ignored) { }
            }).start();
            // Health-check until the admin UI answers, then show it.
            for (int i = 0; i < 75; i++) {
                if (!server.isAlive()) break;
                try {
                    HttpURLConnection c = (HttpURLConnection)
                            new URL("http://127.0.0.1:8787/").openConnection();
                    c.setConnectTimeout(500);
                    c.setReadTimeout(500);
                    if (c.getResponseCode() == 200) {
                        ui.post(this::showAdmin);
                        return;
                    }
                } catch (Exception ignored) { }
                Thread.sleep(200);
            }
            ui.post(() -> showError("本机服务启动失败，请完全关闭 App 后重开。"));
        } catch (Exception e) {
            ui.post(() -> showError("启动失败：" + e.getMessage()));
        }
    }

    private void showAdmin() {
        web = new WebView(this);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        // Admin UI ships inside the binary; never serve a stale cached page
        // after an app update. localStorage (the key) is kept.
        s.setCacheMode(WebSettings.LOAD_NO_CACHE);
        web.clearCache(true);
        // Brand colours are specified for light mode; stop WebView force-dark
        // from crushing the purple top bar to black.
        if (android.os.Build.VERSION.SDK_INT >= 29) {
            s.setForceDark(WebSettings.FORCE_DARK_OFF);
        }
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            s.setAlgorithmicDarkeningAllowed(false);
        }
        web.setWebViewClient(new WebViewClient());
        // JS prompt/confirm/alert (memory edit, payment entry) need a chrome client
        web.setWebChromeClient(new WebChromeClient());
        root.removeAllViews();
        root.addView(web);
        web.loadUrl("http://127.0.0.1:8787/");
    }

    private void showError(String msg) {
        TextView t = new TextView(this);
        t.setText(msg);
        t.setTextSize(16);
        t.setPadding(48, 96, 48, 48);
        root.addView(t);
    }

    // ---- 打开自动更新：检测 → 自动下载 → 系统安装确认（用户只点一次） ----
    // 安卓系统不允许非应用商店应用静默安装，做到极限即自动下载后
    // 弹出系统安装界面，用户点一次「安装」即可，数据保留。

    private String currentVersion() {
        try {
            return getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
        } catch (Exception e) {
            return "0.0.0";
        }
    }

    private static int compareVersion(String a, String b) {
        String[] pa = a.split("\\."), pb = b.split("\\.");
        for (int i = 0; i < Math.max(pa.length, pb.length); i++) {
            int va = i < pa.length ? parseInt(pa[i]) : 0;
            int vb = i < pb.length ? parseInt(pb[i]) : 0;
            if (va != vb) return Integer.compare(va, vb);
        }
        return 0;
    }

    private static int parseInt(String s) {
        try { return Integer.parseInt(s.replaceAll("[^0-9]", "")); }
        catch (Exception e) { return 0; }
    }

    private void checkForUpdate() {
        try {
            HttpURLConnection c = (HttpURLConnection) new URL(VERSION_URL).openConnection();
            c.setConnectTimeout(8000);
            c.setReadTimeout(8000);
            c.setRequestProperty("Cache-Control", "no-store");
            if (c.getResponseCode() != 200) return;
            StringBuilder sb = new StringBuilder();
            try (BufferedReader r = new BufferedReader(new InputStreamReader(c.getInputStream()))) {
                String line;
                while ((line = r.readLine()) != null) sb.append(line);
            }
            java.util.regex.Matcher m = java.util.regex.Pattern
                    .compile("\"version\"\\s*:\\s*\"([0-9.]+)\"").matcher(sb.toString());
            if (!m.find()) return;
            String latest = m.group(1);
            // 与真实包版本比较，同版本不提示、不循环
            if (compareVersion(latest, currentVersion()) <= 0) return;
            SharedPreferences prefs = getSharedPreferences("update", MODE_PRIVATE);
            // 用户上次取消了同一版本的安装：24 小时内不重复自动弹出
            if (latest.equals(prefs.getString("promptedVersion", ""))
                    && System.currentTimeMillis() - prefs.getLong("promptedAt", 0) < PROMPT_COOLDOWN_MS) {
                return;
            }
            pendingVersion = latest;
            downloadUpdate(latest);
        } catch (Exception ignored) {
            // 查不到新版不打扰使用，下次打开再查
        }
    }

    private void downloadUpdate(String version) {
        File apk = new File(getFilesDir(), "update-" + version + ".apk");
        pendingApk = apk;
        ui.post(() -> showBanner("正在自动更新到 " + version + "…", 0, null, null));
        try {
            if (!apk.exists() || apk.length() < 1024 * 1024) {
                HttpURLConnection c = (HttpURLConnection) new URL(APK_URL).openConnection();
                c.setConnectTimeout(15000);
                c.setReadTimeout(30000);
                c.setInstanceFollowRedirects(true);
                if (c.getResponseCode() != 200) throw new Exception("HTTP " + c.getResponseCode());
                long total = c.getContentLengthLong();
                File tmp = new File(getFilesDir(), "update-" + version + ".part");
                try (InputStream in = c.getInputStream();
                     OutputStream out = new FileOutputStream(tmp)) {
                    byte[] buf = new byte[65536];
                    long done = 0;
                    int n;
                    while ((n = in.read(buf)) > 0) {
                        out.write(buf, 0, n);
                        done += n;
                        if (total > 0) {
                            int pct = (int) (done * 100 / total);
                            ui.post(() -> showBanner(
                                    "正在自动更新到 " + version + "，已下载 " + pct + "%", pct, null, null));
                        }
                    }
                }
                if (!tmp.renameTo(apk)) throw new Exception("保存更新包失败");
            }
            ui.post(this::installPending);
        } catch (Exception e) {
            ui.post(() -> showBanner("自动更新下载未完成，可稍后重试，不影响使用。",
                    -1, "重新下载", v -> new Thread(() -> downloadUpdate(version)).start()));
        }
    }

    private void installPending() {
        if (pendingApk == null || !pendingApk.exists()) return;
        if (!getPackageManager().canRequestPackageInstalls()) {
            showBanner("新版已下载。首次更新需允许本应用安装更新，点按钮前往设置开启，返回后自动继续。",
                    -1, "去开启", v -> {
                        Intent i = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                Uri.parse("package:" + getPackageName()));
                        startActivity(i);
                    });
            return;
        }
        showBanner("新版 " + pendingVersion + " 已下载，点「安装」即可完成更新，数据保留。",
                -1, null, null);
        try {
            PackageInstaller installer = getPackageManager().getPackageInstaller();
            PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(
                    PackageInstaller.SessionParams.MODE_FULL_INSTALL);
            params.setAppPackageName(getPackageName());
            int sessionId = installer.createSession(params);
            try (PackageInstaller.Session session = installer.openSession(sessionId)) {
                try (OutputStream out = session.openWrite("update.apk", 0, pendingApk.length());
                     InputStream in = new java.io.FileInputStream(pendingApk)) {
                    byte[] buf = new byte[65536];
                    int n;
                    while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
                    session.fsync(out);
                }
                Intent intent = new Intent(this, InstallReceiver.class);
                PendingIntent pi = PendingIntent.getBroadcast(this, sessionId, intent,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
                session.commit(pi.getIntentSender());
            }
        } catch (Exception e) {
            showBanner("自动更新未完成，可稍后重试，不影响使用。",
                    -1, "重试安装", v -> installPending());
        }
    }

    static void onInstallResult(int status, String message) {
        MainActivity a = instance;
        if (a == null) return;
        a.ui.post(() -> {
            if (status == PackageInstaller.STATUS_SUCCESS) {
                a.getSharedPreferences("update", MODE_PRIVATE).edit().clear().apply();
                a.hideBanner();
            } else {
                // 用户取消或安装失败：记下版本与时间，24 小时内不重复自动弹出
                a.getSharedPreferences("update", MODE_PRIVATE).edit()
                        .putString("promptedVersion", a.pendingVersion)
                        .putLong("promptedAt", System.currentTimeMillis()).apply();
                a.showBanner("更新未安装，下次打开将再次提醒。需要时也可点按钮立即安装。",
                        -1, "立即安装", v -> a.installPending());
            }
        });
    }

    @Override
    protected void onResume() {
        super.onResume();
        // 从「允许安装」设置返回后自动继续安装
        if (pendingApk != null && pendingApk.exists()
                && getPackageManager().canRequestPackageInstalls()
                && banner != null && banner.getVisibility() == View.VISIBLE
                && bannerBtn != null && "去开启".contentEquals(bannerBtn.getText())) {
            installPending();
        }
    }

    private void showBanner(String text, int progress, String btnText, View.OnClickListener onClick) {
        if (banner == null) {
            banner = new LinearLayout(this);
            banner.setOrientation(LinearLayout.VERTICAL);
            banner.setBackgroundColor(Color.parseColor("#4E4BD6"));
            banner.setPadding(40, 28, 40, 28);
            bannerText = new TextView(this);
            bannerText.setTextColor(Color.WHITE);
            bannerText.setTextSize(15);
            banner.addView(bannerText);
            bannerBar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
            bannerBar.setMax(100);
            banner.addView(bannerBar);
            bannerBtn = new Button(this);
            banner.addView(bannerBtn);
            FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                    FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT);
            lp.gravity = Gravity.TOP;
            // 让开状态栏与软件顶栏，横幅不压字
            lp.topMargin = (int) (64 * getResources().getDisplayMetrics().density);
            root.addView(banner, lp);
        }
        bannerText.setText(text);
        bannerBar.setVisibility(progress >= 0 ? View.VISIBLE : View.GONE);
        if (progress >= 0) bannerBar.setProgress(progress);
        bannerBtn.setVisibility(btnText != null ? View.VISIBLE : View.GONE);
        if (btnText != null) {
            bannerBtn.setText(btnText);
            bannerBtn.setOnClickListener(onClick);
        }
        banner.setVisibility(View.VISIBLE);
        banner.bringToFront();
    }

    private void hideBanner() {
        if (banner != null) banner.setVisibility(View.GONE);
    }

    @Override
    public void onBackPressed() {
        if (web != null && web.canGoBack()) {
            web.goBack();
        } else {
            super.onBackPressed();
        }
    }

    @Override
    protected void onDestroy() {
        if (instance == this) instance = null;
        if (server != null) {
            server.destroy();
            try {
                if (!server.waitFor(1, TimeUnit.SECONDS)) server.destroyForcibly();
            } catch (Exception ignored) { }
        }
        super.onDestroy();
    }
}
