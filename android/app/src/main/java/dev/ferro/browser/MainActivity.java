package dev.ferro.browser;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Debug;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.text.SpannableStringBuilder;
import android.text.Spanned;
import android.text.TextPaint;
import android.text.method.LinkMovementMethod;
import android.text.style.ClickableSpan;
import android.text.style.ForegroundColorSpan;
import android.text.style.QuoteSpan;
import android.text.style.RelativeSizeSpan;
import android.text.style.StyleSpan;
import android.text.style.TypefaceSpan;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.UnsupportedEncodingException;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLEncoder;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Single-tab dual-engine browser.
 * Lite (default): Java fetches with the OS network stack, Rust parses, and a recycling ListView
 * keeps only the on-screen rows as views. Full: a WebView that exists only while Full mode is on;
 * leaving Full destroys it, and the system may reclaim its renderer while the app is hidden.
 */
public final class MainActivity extends Activity {
    private static final String HOME = "ferro://home";
    private static final String UA = "Mozilla/5.0 (Linux; Android 10; Mobile) FerroBrowser/0.1 Lite";
    private static final int MAX_BYTES = 2_500_000; // same per-page cap as the Windows Lite engine
    private static final int MAX_REDIRECTS = 6;
    private static final int MAX_BACK = 50;
    private static final String RS = "\u001e", US = "\u001f";
    private static final int EX = Spanned.SPAN_EXCLUSIVE_EXCLUSIVE;

    private static final int BG = 0xFF202124, SURFACE = 0xFF303134, CODE_BG = 0xFF292A2D,
            TEXT = 0xFFE8EAED, MUTED = 0xFF9AA0A6, LINK = 0xFF8AB4F8, CODE = 0xFF81C995,
            WARN = 0xFFFDD663;

    private final ExecutorService io = Executors.newSingleThreadExecutor();
    private final Handler ui = new Handler(Looper.getMainLooper());
    private final ArrayDeque<String> back = new ArrayDeque<>();
    private final ArrayList<String[]> rows = new ArrayList<>();
    private final RowAdapter adapter = new RowAdapter();

    private EditText omnibox;
    private Button engine;
    private TextView status;
    private ListView list;
    private FrameLayout content;
    private WebView web; // non-null only in Full mode
    private String current = HOME;
    private int generation; // bumped by every Lite load so late results of older loads are dropped
    private boolean resumed;
    private boolean pendingFull; // the renderer was reclaimed while hidden; rebuild on return

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(BG);
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            // Android 15+ draws edge to edge: keep the UI clear of system bars and the keyboard.
            v.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                    insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
            return insets.consumeSystemWindowInsets();
        });

        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(8), dp(6), dp(8), dp(6));
        omnibox = new EditText(this);
        omnibox.setSingleLine(true);
        omnibox.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        omnibox.setImeOptions(EditorInfo.IME_ACTION_GO);
        omnibox.setSelectAllOnFocus(true);
        omnibox.setHint("Search or type URL");
        omnibox.setTextColor(TEXT);
        omnibox.setHintTextColor(MUTED);
        omnibox.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        omnibox.setBackground(pill(SURFACE));
        omnibox.setPadding(dp(16), dp(10), dp(16), dp(10));
        omnibox.setOnEditorActionListener((v, id, ev) -> {
            hideKeyboard();
            navigate(omnibox.getText().toString());
            return true;
        });
        bar.addView(omnibox, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        engine = new Button(this);
        engine.setAllCaps(false);
        engine.setTextColor(LINK);
        engine.setBackground(pill(SURFACE));
        engine.setMinWidth(0);
        engine.setMinimumWidth(0);
        engine.setPadding(dp(16), 0, dp(16), 0);
        engine.setOnClickListener(v -> setFull(web == null));
        LinearLayout.LayoutParams engineLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, dp(42));
        engineLp.leftMargin = dp(8);
        bar.addView(engine, engineLp);
        root.addView(bar);

        content = new FrameLayout(this);
        list = new ListView(this);
        list.setDivider(null);
        list.setAdapter(adapter);
        content.addView(list, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        root.addView(content, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));

        status = new TextView(this);
        status.setTextColor(MUTED);
        status.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        status.setSingleLine(true);
        status.setPadding(dp(14), dp(4), dp(14), dp(4));
        root.addView(status);

        setContentView(root);
        updateEngineLabel();
        Uri data = getIntent().getData();
        open(data != null ? data.toString() : HOME, true);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (intent.getData() != null) navigate(intent.getData().toString());
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
        if (web != null) web.onResume();
        if (pendingFull) setFull(true);
    }

    @Override
    protected void onPause() {
        resumed = false;
        if (web != null) web.onPause();
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        if (web != null) {
            web.destroy();
            web = null;
        }
        io.shutdownNow();
        super.onDestroy();
    }

    @Override
    public void onBackPressed() {
        if (web != null && web.canGoBack()) {
            web.goBack();
        } else if (!back.isEmpty()) {
            open(back.pop(), false);
        } else {
            super.onBackPressed();
        }
    }

    /** User navigation: records history, then opens in the current engine. */
    private void navigate(String input) {
        String url = Native.normalize(input);
        if (!url.equals(current)) {
            back.push(current);
            while (back.size() > MAX_BACK) back.removeLast();
        }
        open(url, true);
    }

    private void open(String url, boolean autoRoute) {
        current = url;
        omnibox.setText(url.startsWith("ferro://") ? "" : url);
        if (web == null && autoRoute && Native.recommendsFull(url)) {
            setFull(true);
        } else if (web != null && url.startsWith("ferro://")) {
            setFull(false); // Ferro pages exist only in Lite
        } else if (web != null) {
            web.loadUrl(url);
        } else {
            loadLite(url);
        }
    }

    private void setFull(boolean on) {
        pendingFull = false;
        if (on == (web != null)) return;
        if (on) {
            if (current.startsWith("ferro://")) {
                status.setText("Open a web page first, then switch to Full");
                return;
            }
            generation++; // drop any Lite load still in flight
            web = newWebView();
            content.addView(web, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            list.setVisibility(View.GONE);
            updateEngineLabel();
            web.loadUrl(current);
        } else {
            dropWebView();
            loadLite(current);
        }
    }

    /** Destroying (not hiding) the WebView is what releases its memory. */
    private void dropWebView() {
        content.removeView(web);
        web.destroy();
        web = null;
        list.setVisibility(View.VISIBLE);
        updateEngineLabel();
    }

    private void updateEngineLabel() {
        engine.setText(web != null ? "Full" : "Lite");
    }

    private WebView newWebView() {
        WebView w = new WebView(this);
        w.setBackgroundColor(BG);
        WebSettings s = w.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        if (Build.VERSION.SDK_INT >= 26) {
            // Let the system kill the renderer while the app is hidden; onRenderProcessGone rebuilds it.
            w.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_BOUND, true);
        }
        w.setWebViewClient(new WebViewClient() {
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
                omnibox.setText(url);
                status.setText("Full · loading…");
            }

            @Override
            public void onPageFinished(WebView v, String url) {
                status.setText("Full (WebView) · " + v.getTitle());
            }

            @Override
            public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail detail) {
                if (v != web) return true; // an older WebView we already dropped
                dropWebView();
                if (detail.didCrash()) {
                    Toast.makeText(MainActivity.this, "Full mode crashed on this page; showing Lite", Toast.LENGTH_SHORT).show();
                    loadLite(current);
                } else if (resumed) {
                    setFull(true);
                } else {
                    pendingFull = true;
                }
                return true; // returning false would kill the whole app
            }
        });
        return w;
    }

    private void loadLite(String url) {
        final int gen = ++generation;
        status.setText("Lite · loading…");
        io.execute(() -> {
            String page;
            if (url.startsWith("ferro://")) {
                page = Native.home();
            } else {
                try {
                    page = fetch(url);
                } catch (IOException | RuntimeException e) {
                    page = Native.errorPage(url, e.toString());
                }
            }
            String done = page;
            ui.post(() -> {
                if (gen == generation && web == null && !isFinishing()) show(done);
            });
        });
    }

    /** Follows redirects by hand (HttpURLConnection will not cross http to https) and reads at most MAX_BYTES. */
    private static String fetch(String url) throws IOException {
        long start = System.nanoTime();
        String u = url;
        for (int i = 0; i <= MAX_REDIRECTS; i++) {
            HttpURLConnection c = (HttpURLConnection) new URL(u).openConnection();
            try {
                c.setInstanceFollowRedirects(false);
                c.setConnectTimeout(15_000);
                c.setReadTimeout(20_000);
                c.setRequestProperty("User-Agent", UA);
                c.setRequestProperty("Accept", "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5");
                int code = c.getResponseCode();
                String location = c.getHeaderField("Location");
                if (code >= 300 && code < 400 && location != null) {
                    u = new URL(new URL(u), location).toString();
                    continue;
                }
                String type = c.getContentType();
                InputStream in = code >= 400 ? c.getErrorStream() : c.getInputStream();
                byte[] body = in == null ? new byte[0] : readCapped(in);
                long ms = (System.nanoTime() - start) / 1_000_000;
                return Native.parse(u, body, type == null ? "" : type, code, ms);
            } finally {
                c.disconnect();
            }
        }
        throw new IOException("Too many redirects");
    }

    private static byte[] readCapped(InputStream in) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(64 * 1024);
        byte[] buf = new byte[16 * 1024];
        try (InputStream s = in) {
            int n;
            while (out.size() < MAX_BYTES
                    && (n = s.read(buf, 0, Math.min(buf.length, MAX_BYTES - out.size()))) > 0) {
                out.write(buf, 0, n);
            }
        }
        return out.toByteArray();
    }

    private void show(String page) {
        String[] recs = page.split(RS, -1);
        String[] head = recs[0].split(US, -1); // T title url status load_ms bytes
        rows.clear();
        for (int i = 1; i < recs.length; i++) rows.add(recs[i].split(US, -1));
        adapter.notifyDataSetChanged();
        list.setSelection(0);
        current = at(head, 2).isEmpty() ? current : at(head, 2); // final URL after redirects
        omnibox.setText(current.startsWith("ferro://") ? "" : current);
        setTitle(at(head, 1));
        String base = String.format(Locale.US, "Lite · %s ms · %.1f KB",
                at(head, 4), parseLong(at(head, 5)) / 1024.0);
        status.setText(base);
        // Measured after the page is drawn, with the same total dumpsys meminfo reports
        // (including graphics), so the number is not flattered by measuring too early.
        final int gen = generation;
        ui.postDelayed(() -> io.execute(() -> {
            Debug.MemoryInfo mi = new Debug.MemoryInfo();
            Debug.getMemoryInfo(mi);
            int kb = mi.getTotalPss();
            ui.post(() -> {
                if (gen == generation && web == null) {
                    status.setText(String.format(Locale.US, "%s · app RAM %.1f MB (PSS)", base, kb / 1024.0));
                }
            });
        }), 800);
    }

    private final class RowAdapter extends BaseAdapter {
        @Override
        public int getCount() {
            return rows.size();
        }

        @Override
        public Object getItem(int i) {
            return rows.get(i);
        }

        @Override
        public long getItemId(int i) {
            return i;
        }

        @Override
        public View getView(int i, View convert, ViewGroup parent) {
            TextView tv = convert instanceof TextView ? (TextView) convert : newRow();
            bind(tv, rows.get(i));
            return tv;
        }
    }

    private TextView newRow() {
        TextView tv = new TextView(this);
        tv.setTextColor(TEXT);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        tv.setLineSpacing(0, 1.15f);
        tv.setMovementMethod(LinkMovementMethod.getInstance());
        return tv;
    }

    /** Rows are recycled, so every property a kind changes is reset here first. */
    private void bind(TextView tv, String[] f) {
        int h = dp(16);
        tv.setPadding(h, dp(6), h, dp(6));
        tv.setBackgroundColor(Color.TRANSPARENT);
        tv.setOnClickListener(null);
        CharSequence text;
        switch (f[0]) {
            case "H":
                text = heading(f);
                tv.setPadding(h, dp(14), h, dp(4));
                break;
            case "L":
                text = spans(f, 1).insert(0, "•  ");
                break;
            case "Q":
                text = whole(spans(f, 1), new QuoteSpan(MUTED));
                break;
            case "C":
                text = whole(new SpannableStringBuilder(at(f, 1)), new TypefaceSpan("monospace"),
                        new ForegroundColorSpan(CODE), new RelativeSizeSpan(0.9f));
                tv.setBackgroundColor(CODE_BG);
                tv.setPadding(h, dp(10), h, dp(10));
                break;
            case "D":
                text = whole(new SpannableStringBuilder("──────────"), new ForegroundColorSpan(MUTED));
                break;
            case "S":
                text = whole(new SpannableStringBuilder("🔍  " + at(f, 3)), new ForegroundColorSpan(LINK));
                tv.setOnClickListener(v -> askSearch(at(f, 1), at(f, 2), at(f, 3)));
                break;
            case "B":
                text = whole(new SpannableStringBuilder("⚠  This page needs JavaScript or failed in Lite.\nTap to open it in Full mode."),
                        new ForegroundColorSpan(WARN));
                tv.setOnClickListener(v -> setFull(true));
                break;
            default: // "P" and any kind a newer core might add
                text = spans(f, 1);
        }
        tv.setText(text);
    }

    private SpannableStringBuilder heading(String[] f) {
        int level = (int) parseLong(at(f, 1));
        float size = level <= 1 ? 1.6f : level == 2 ? 1.35f : level == 3 ? 1.15f : 1.05f;
        return whole(spans(f, 2), new RelativeSizeSpan(size), new StyleSpan(Typeface.BOLD));
    }

    /** Span fields come in triples: flags, href, text. */
    private SpannableStringBuilder spans(String[] f, int from) {
        SpannableStringBuilder sb = new SpannableStringBuilder();
        for (int i = from; i + 2 < f.length; i += 3) {
            String flags = f[i], href = f[i + 1];
            int s = sb.length();
            sb.append(f[i + 2]);
            int e = sb.length();
            if (s == e) continue;
            if (flags.indexOf('b') >= 0) sb.setSpan(new StyleSpan(Typeface.BOLD), s, e, EX);
            if (flags.indexOf('i') >= 0) sb.setSpan(new StyleSpan(Typeface.ITALIC), s, e, EX);
            if (flags.indexOf('c') >= 0) {
                sb.setSpan(new TypefaceSpan("monospace"), s, e, EX);
                sb.setSpan(new ForegroundColorSpan(CODE), s, e, EX);
            }
            if (!href.isEmpty()) sb.setSpan(new LinkSpan(href), s, e, EX);
        }
        return sb;
    }

    private static SpannableStringBuilder whole(SpannableStringBuilder sb, Object... styles) {
        for (Object st : styles) sb.setSpan(st, 0, sb.length(), EX);
        return sb;
    }

    private final class LinkSpan extends ClickableSpan {
        private final String url;

        LinkSpan(String url) {
            this.url = url;
        }

        @Override
        public void onClick(View v) {
            navigate(url);
        }

        @Override
        public void updateDrawState(TextPaint ds) {
            ds.setColor(LINK);
            ds.setUnderlineText(false);
        }
    }

    private void askSearch(String action, String param, String hint) {
        EditText q = new EditText(this);
        q.setHint(hint);
        q.setSingleLine(true);
        q.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        AlertDialog d = new AlertDialog.Builder(this, android.R.style.Theme_Material_Dialog_Alert)
                .setPositiveButton("Search", (di, w) -> submitSearch(action, param, q.getText().toString()))
                .setNegativeButton("Cancel", null)
                .create();
        d.setView(q, dp(20), dp(12), dp(20), 0);
        q.setOnEditorActionListener((v, id, ev) -> {
            d.dismiss();
            submitSearch(action, param, q.getText().toString());
            return true;
        });
        d.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_VISIBLE);
        d.show();
        q.requestFocus();
    }

    private void submitSearch(String action, String param, String query) {
        if (query.trim().isEmpty()) return;
        try {
            String sep = action.contains("?") ? "&" : "?";
            navigate(action + sep + param + "=" + URLEncoder.encode(query.trim(), "UTF-8"));
        } catch (UnsupportedEncodingException impossible) {
            throw new AssertionError(impossible); // UTF-8 is always supported
        }
    }

    private void hideKeyboard() {
        InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
        if (imm != null) imm.hideSoftInputFromWindow(omnibox.getWindowToken(), 0);
        omnibox.clearFocus();
    }

    private GradientDrawable pill(int color) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(color);
        g.setCornerRadius(dp(22));
        return g;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private static String at(String[] f, int i) {
        return i < f.length ? f[i] : "";
    }

    private static long parseLong(String s) {
        try {
            return Long.parseLong(s);
        } catch (NumberFormatException e) {
            return 0;
        }
    }
}
