package app.openbizstock;

import android.app.Activity;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.TextView;

import java.io.BufferedReader;
import java.io.File;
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
    private final Handler ui = new Handler(Looper.getMainLooper());

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        TextView loading = new TextView(this);
        loading.setText("OpenBizStock 启动中…\nAI 正在接管你的进销存");
        loading.setTextSize(18);
        loading.setPadding(48, 96, 48, 48);
        setContentView(loading);
        new Thread(this::startServer).start();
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
        setContentView(web);
        web.loadUrl("http://127.0.0.1:8787/");
    }

    private void showError(String msg) {
        TextView t = new TextView(this);
        t.setText(msg);
        t.setTextSize(16);
        t.setPadding(48, 96, 48, 48);
        setContentView(t);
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
        if (server != null) {
            server.destroy();
            try {
                if (!server.waitFor(1, TimeUnit.SECONDS)) server.destroyForcibly();
            } catch (Exception ignored) { }
        }
        super.onDestroy();
    }
}
