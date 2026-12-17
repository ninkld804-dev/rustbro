package dev.ferro.browser;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.util.Locale;

/**
 * Full engine (system WebView) and the default activity. It runs in its own process, {@code :full},
 * which is kept alive between pages and launches so the HTTP cache and the loaded Chromium stay warm.
 * The Lite process never loads WebView.
 */
public final class FullActivity extends Activity {
    static final String EXTRA_URL = "url";

    private Ui ui;
    private WebView web;
    private static final String BASE = "https://ferro.local/";
    private static final String START_PAGE = "<!doctype html><meta charset=utf-8>"
            + "<meta name=viewport content='width=device-width,initial-scale=1'><title>Ferro</title><style>"
            + "body{margin:0;background:#131314;color:#e3e3e3;font:16px sans-serif;text-align:center}"
            + "h1{font-size:56px;font-weight:500;margin:15vh 0 24px;letter-spacing:1px}"
            + "form{margin:0 auto;max-width:560px;padding:0 16px}"
            + "input{box-sizing:border-box;width:100%;padding:14px 22px;border-radius:28px;border:1px solid #3c4043;"
            + "background:#303134;color:#e8eaed;font-size:16px;outline:0}"
            + "nav{display:flex;flex-wrap:wrap;justify-content:center;max-width:420px;margin:32px auto;padding:0 8px}"
            + "a{width:25%;color:#bdc1c6;text-decoration:none;font-size:12px;padding:10px 0}"
            + "i{display:block;width:44px;height:44px;margin:0 auto 6px;border-radius:50%;background:#303134;"
            + "line-height:44px;font:normal 20px/44px sans-serif;color:#8ab4f8}</style>"
            + "<h1>Ferro</h1><form action=/search><input name=q placeholder='Search or type URL' autocomplete=off></form><nav>"
            + tile("https://m.youtube.com/", "YouTube") + tile("https://www.google.com/", "Google")
            + tile("https://th.wikipedia.org/", "Wikipedia") + tile("https://pantip.com/", "Pantip")
            + tile("https://m.facebook.com/", "Facebook") + tile("https://github.com/", "GitHub")
            + tile("https://x.com/", "X") + tile("https://shopee.co.th/", "Shopee") + "</nav>";

    private static String tile(String href, String name) {
        return "<a href=" + href + "><i>" + name.charAt(0) + "</i>" + name + "</a>";
    }

    private String current = ""; // empty: the built-in start page
    private long startedAt;
    private boolean resumed;
    private boolean pendingRebuild; // the renderer was reclaimed while hidden; rebuild on return

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        // After a recreation, reopen the page the user was on, not the one Full started with.
        current = state != null ? state.getString(EXTRA_URL, "") : urlOf(getIntent());
        ui = new Ui(this, "Full", this::openLite, this::go);
        ui.showUrl(current);
        buildWebView();
    }

    private static String urlOf(Intent i) {
        Uri d = i.getData();
        String u = d != null ? d.toString() : i.getStringExtra(EXTRA_URL);
        return u != null ? u : "";
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        String u = urlOf(intent);
        if (!u.isEmpty()) load(u);
    }

    private void load(String url) {
        current = url;
        ui.showUrl(url);
        if (web != null) web.loadUrl(url);
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putString(EXTRA_URL, current);
    }

    private void go(String input) {
        String url = Native.normalizeFull(input);
        if (url.startsWith("ferro://")) openLite(); // Ferro pages exist only in Lite
        else load(url);
    }

    /** Opens the current page in Lite (reader / data-saver mode); Lite returns a URL if the user switches back. */
    private void openLite() {
        Intent i = new Intent(this, MainActivity.class).putExtra(MainActivity.EXTRA_FROM_FULL, true);
        if (!current.isEmpty()) i.setData(Uri.parse(current));
        startActivityForResult(i, 1);
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        String url = data != null ? data.getStringExtra(EXTRA_URL) : null;
        if (url != null && !url.isEmpty()) load(url);
    }

    @Override
    public void onBackPressed() {
        if (web != null && web.canGoBack()) web.goBack();
        else super.onBackPressed();
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
        if (web != null) web.onResume();
        if (pendingRebuild) buildWebView();
    }

    @Override
    protected void onPause() {
        resumed = false;
        if (web != null) web.onPause();
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        dropWebView();
        super.onDestroy();
    }

    private void dropWebView() {
        if (web == null) return;
        ui.content.removeView(web);
        web.destroy();
        web = null;
    }

    private void buildWebView() {
        pendingRebuild = false;
        web = new WebView(this);
        web.setBackgroundColor(Ui.BG);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setGeolocationEnabled(false);
        s.setCacheMode(WebSettings.LOAD_DEFAULT);
        s.setMediaPlaybackRequiresUserGesture(true);
        if (Build.VERSION.SDK_INT >= 23) s.setOffscreenPreRaster(true);
        if (Build.VERSION.SDK_INT >= 26) {
            // Let the system kill the renderer while hidden; onRenderProcessGone rebuilds it.
            web.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_BOUND, true);
        }
        web.setWebViewClient(new Client());
        ui.fill(web);
        if (current.isEmpty()) web.loadDataWithBaseURL(BASE, START_PAGE, "text/html", "utf-8", null);
        else web.loadUrl(current);
    }

    private final class Client extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
            if (!r.isForMainFrame() && Native.shouldBlock(r.getUrl().toString())) {
                return new WebResourceResponse("text/plain", "utf-8", new ByteArrayInputStream(new byte[0]));
            }
            return null;
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView v, String url) {
            if (url.startsWith(BASE + "search?")) {
                String q = Uri.parse(url).getQueryParameter("q");
                if (q != null && !q.trim().isEmpty()) go(q);
                return true;
            }
            String scheme = Uri.parse(url).getScheme();
            if (scheme == null) return false;
            switch (scheme.toLowerCase(Locale.ROOT)) {
                case "http": case "https": case "about": case "data": case "blob": case "javascript":
                    return false;
                case "intent": // never parse intent: URLs from web pages; they can target any component
                    return true;
                default: // mailto:, tel:, market: ... go to the app that handles them
                    try {
                        startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
                    } catch (ActivityNotFoundException ignored) {
                        // nothing installed handles it
                    }
                    return true;
            }
        }

        @Override
        public void onPageStarted(WebView v, String url, Bitmap icon) {
            startedAt = SystemClock.elapsedRealtime();
            if (url.startsWith(BASE) || url.startsWith("data:") || url.equals("about:blank")) {
                current = "";
            } else {
                current = url;
            }
            ui.showUrl(current);
            ui.status.setText("Full · loading…");
        }

        @Override
        public void onPageFinished(WebView v, String url) {
            if (current.isEmpty()) {
                ui.status.setText("Full · home");
                return;
            }
            String host = Uri.parse(url).getHost();
            ui.status.setText(String.format(Locale.ROOT, "Full · %d ms · %s",
                    SystemClock.elapsedRealtime() - startedAt, host == null ? "" : host));
        }

        @Override
        public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail detail) {
            if (v != web) return true; // an older WebView we already dropped
            dropWebView();
            if (detail.didCrash()) {
                Toast.makeText(FullActivity.this, "Full mode crashed on this page; opening Lite", Toast.LENGTH_SHORT).show();
                openLite();
            } else if (resumed) {
                buildWebView();
            } else {
                pendingRebuild = true;
            }
            return true; // returning false would kill the process
        }
    }
}
