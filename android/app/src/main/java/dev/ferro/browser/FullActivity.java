package dev.ferro.browser;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Process;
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
 * Full engine (WebView) in its own process, {@code :full} in the manifest. Once a WebView starts,
 * Chromium's browser side stays loaded in its process even after {@code destroy()}; measured on
 * API 35 the app went 29 MB to 89 MB and never came back. Killing this process when Full closes
 * returns all of it, so the Lite process never loads WebView at all.
 */
public final class FullActivity extends Activity {
    static final String EXTRA_URL = "url";

    private Ui ui;
    private WebView web;
    private String current;
    private boolean resumed;
    private boolean pendingRebuild; // the renderer was reclaimed while hidden; rebuild on return

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        // After a recreation, reopen the page the user was on, not the one Full started with.
        current = state != null ? state.getString(EXTRA_URL) : getIntent().getStringExtra(EXTRA_URL);
        if (current == null) {
            finish();
            return;
        }
        ui = new Ui(this, "Full", () -> backToLite(current), this::go);
        ui.showUrl(current);
        buildWebView();
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        out.putString(EXTRA_URL, current);
    }

    private void go(String input) {
        String url = Native.normalize(input);
        if (url.startsWith("ferro://")) backToLite(url); // Ferro pages exist only in Lite
        else web.loadUrl(url);
    }

    /** Hands the page back to the Lite activity and ends this process (see onDestroy). */
    private void backToLite(String url) {
        setResult(RESULT_OK, new Intent().putExtra(EXTRA_URL, url));
        finish();
    }

    @Override
    public void onBackPressed() {
        if (web != null && web.canGoBack()) web.goBack();
        else super.onBackPressed(); // Lite still shows the page it had before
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
        // This process exists only for Full mode; ending it frees the Chromium code and heaps that
        // destroy() leaves behind. The result was already handed to the system by finish().
        if (isFinishing()) Process.killProcess(Process.myPid());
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
        if (Build.VERSION.SDK_INT >= 26) {
            // Let the system kill the renderer while hidden; onRenderProcessGone rebuilds it.
            web.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_BOUND, true);
        }
        web.setWebViewClient(new Client());
        ui.fill(web);
        web.loadUrl(current);
    }

    private final class Client extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
            if (Native.shouldBlock(r.getUrl().toString())) {
                return new WebResourceResponse("text/plain", "utf-8", new ByteArrayInputStream(new byte[0]));
            }
            return null;
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView v, String url) {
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
            current = url;
            ui.showUrl(url);
            ui.status.setText("Full · loading…");
        }

        @Override
        public void onPageFinished(WebView v, String url) {
            ui.status.setText("Full (WebView) · " + v.getTitle());
        }

        @Override
        public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail detail) {
            if (v != web) return true; // an older WebView we already dropped
            dropWebView();
            if (detail.didCrash()) {
                Toast.makeText(FullActivity.this, "Full mode crashed on this page; showing Lite", Toast.LENGTH_SHORT).show();
                backToLite(current);
            } else if (resumed) {
                buildWebView();
            } else {
                pendingRebuild = true;
            }
            return true; // returning false would kill the process
        }
    }
}
